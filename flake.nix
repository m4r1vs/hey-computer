{
  description = "Hey Computer: a daemon that keeps Computer warm, locally or as a central mTLS server with host nodes";

  inputs = {
    # A consuming flake should make this follow its own nixpkgs; the package
    # needs nothing newer than a Rust toolchain that knows edition 2024.
    nixpkgs.url = "github:nixos/nixpkgs/nixos-unstable";

    # Only for checking the Home Manager module here (checks.module); the
    # module itself does not use it. A consumer should make it follow its own.
    home-manager = {
      url = "github:nix-community/home-manager";
      inputs.nixpkgs.follows = "nixpkgs";
    };

    # The Obsidian skills linked into the agent's directory. Pinned to a
    # commit so that what the agent is told does not change under it.
    obsidian-skills = {
      url = "github:obsidianmd/obsidian-skills/b110b2f8e9eb1f287892f937050dfd40af862cbb";
      flake = false;
    };

    # rust-lang's own builds of the compiler: for nix/android.nix, because
    # nixpkgs' rustc has no standard library for Android targets, and for the
    # Linux packages, see `rustPlatformFor`.
    rust-overlay = {
      url = "github:oxalica/rust-overlay";
      inputs.nixpkgs.follows = "nixpkgs";
    };
  };

  outputs = {
    self,
    nixpkgs,
    home-manager,
    obsidian-skills,
    rust-overlay,
    ...
  }: let
    supportedSystems = [
      "x86_64-linux"
      "aarch64-linux"
      "aarch64-darwin"
    ];
    forAllSystems = nixpkgs.lib.genAttrs supportedSystems;
    pkgsFor = system: import nixpkgs {inherit system;};
    pkgsAndroidFor = system:
      import nixpkgs {
        inherit system;
        config = {
          allowUnfree = true;
          android_sdk.accept_license = true;
        };
      };
    androidFor = system:
      import ./nix/android.nix rec {
        pkgs = pkgsAndroidFor system;
        rustBin = rust-overlay.lib.mkRustBin {} pkgs;
        root = ./.;
      };

    # Tools the daemon itself shells out to. The agent's own PATH (agy and
    # whatever it should be able to run) is the service's business.
    runtimeTools = pkgs:
      pkgs.lib.optionals pkgs.stdenv.hostPlatform.isLinux [
        pkgs.libnotify # notify-send, the default notifier
      ];

    # Only what the build reads, so editing docs or Nix files does not rebuild
    # the program, and editing tests does not rebuild the release packages.
    # `AGENTS.md` files sit next to the code they are about and are no input.
    # Neither are the menus where they are not compiled, so that a change to one
    # does not deploy a server. Cargo takes the missing files for a feature
    # that is off.
    srcFor = pkgs: {
      withTests ? false,
      withMenus ? true,
    }:
      pkgs.lib.fileset.toSource {
        root = ./.;
        fileset =
          pkgs.lib.fileset.difference
          (pkgs.lib.fileset.unions (
            [
              ./Cargo.toml
              ./Cargo.lock
              ./rustfmt.toml
              ./src
              ./skills
              ./assets
              ./dashboard/dist
            ]
            ++ pkgs.lib.optional withTests ./tests
            # `server::openapi`'s drift test `include_str!`s it.
            ++ pkgs.lib.optional withTests ./docs/openapi.json
            # `code_colors`'s Android golden drift test reads it.
            ++ pkgs.lib.optional withTests ./android/app/src/test/resources/markdown-golden.json
          ))
          (pkgs.lib.fileset.unions (
            [(pkgs.lib.fileset.fileFilter (file: file.name == "AGENTS.md") ./.)]
            ++ pkgs.lib.optionals (!withMenus) [./src/menus ./src/bin/hey-computer-menus.rs]
          ));
      };

    # rust-lang builds the compiler for Linux with PGO, BOLT and LTO, nixpkgs without. It is the same
    # version, and takes a third less time. On macOS the difference is small.
    rustToolchainFor = pkgs: let
      toolchains = (rust-overlay.lib.mkRustBin {} pkgs).stable;
      inherit (pkgs.rustc) version;
      toolchain = toolchains.${version}.minimal.override {extensions = ["clippy"];};
    in
      # A consumer's nixpkgs may be newer than our rust-overlay
      if pkgs.stdenv.hostPlatform.isLinux && toolchains ? ${version}
      then {
        cargo = toolchain;
        rustc = toolchain;
        clippy = toolchain;
      }
      else {inherit (pkgs) cargo rustc clippy;};

    rustPlatformFor = pkgs: pkgs.makeRustPlatform {inherit (rustToolchainFor pkgs) cargo rustc;};

    cargoLock = {
      lockFile = ./Cargo.lock;
      outputHashes = {
        "markdown-reformed-0.1.0" = "sha256-iGamUqu3ktAGnG/hiiDSSmAAwIwSHnmeV036jSZKuk4=";
        "markdown-reformed-gtk4-0.1.0" = "sha256-iGamUqu3ktAGnG/hiiDSSmAAwIwSHnmeV036jSZKuk4=";
        "wayland-shell-daemon-0.1.0" = "sha256-YhRrMRDtcjdfgMxlml7UuMwIJ90ZyLJIxOfXGE39Fa8=";
        "wayland-shell-protocol-0.1.0" = "sha256-YhRrMRDtcjdfgMxlml7UuMwIJ90ZyLJIxOfXGE39Fa8=";
      };
    };

    cargoArtifacts = pkgs:
      import ./nix/cargo-artifacts.nix {
        inherit (pkgs) lib stdenv zstd;
        root = ./.;
      };

    dashboardSrc = pkgs:
      pkgs.lib.fileset.toSource {
        root = ./dashboard;
        fileset = pkgs.lib.fileset.unions [
          ./dashboard/package.json
          ./dashboard/package-lock.json
          ./dashboard/tsconfig.json
          ./dashboard/vite.config.ts
          ./dashboard/svelte.config.js
          ./dashboard/index.html
          ./dashboard/public
          ./dashboard/src
        ];
      };

    mkDashboard = pkgs:
      pkgs.buildNpmPackage {
        pname = "hey-computer-dashboard";
        version = "0.1.0";
        src = dashboardSrc pkgs;
        nodejs = pkgs.nodejs_22;
        npmDepsHash = "sha256-vmqhBDgo5v64ghZWMI/phxp6TEKiN5mopDmPwoULYOs=";

        buildPhase = ''
          runHook preBuild
          export HOME="$TMPDIR"
          npm run build
          runHook postBuild
        '';

        installPhase = ''
          runHook preInstall
          cp -r build $out
          runHook postInstall
        '';

        meta = with pkgs.lib; {
          description = "Embedded Passkey-gated Svelte 5 web dashboard for hey-computer";
          homepage = "https://github.com/m4r1vs/hey-computer";
          license = licenses.mit;
          platforms = platforms.linux;
        };
      };

    # With the dependencies compiled in a derivation of their own
    withCargoArtifacts = pkgs: package: let
      artifacts = cargoArtifacts pkgs;
    in
      artifacts.use (artifacts.build package) package;

    mkPackage = pkgs: withCargoArtifacts pkgs (mkPlainPackage pkgs);

    mkPlainPackage = pkgs: let
      inherit (pkgs.stdenv.hostPlatform) isLinux;
    in
      (rustPlatformFor pkgs).buildRustPackage (
        {
          pname = "hey-computer";
          version = "0.1.0";
          src = srcFor pkgs {withMenus = isLinux;};
          outputs =
            if isLinux
            then ["out" "bridge"]
            else ["out"];

          inherit cargoLock;
          cargoBuildFlags =
            if isLinux
            then [
              "--bin"
              "hey-computer"
              "--bin"
              "hey-computer-viewer"
              "--bin"
              "hey-computer-overlay"
              "--bin"
              "hey-computer-menus"
              "--bin"
              "hey-computer-bridge"
              "--bin"
              "hc-sandbox-runner"
            ]
            else [
              "--no-default-features"
              "--bin"
              "hey-computer"
            ];
          # Tests run in `checks.build` (debug profile) so system rebuilds stay
          # fast and never fail on test-harness timing.
          doCheck = false;

          nativeBuildInputs =
            [
              pkgs.makeWrapper
              pkgs.pkg-config
            ]
            ++ pkgs.lib.optional isLinux pkgs.wrapGAppsHook4;
          buildInputs =
            [pkgs.sqlite]
            ++ pkgs.lib.optionals isLinux [
              pkgs.glib-networking
              pkgs.gtk4
              pkgs.gtk4-layer-shell
              pkgs.webp-pixbuf-loader
            ];

          postInstall =
            if isLinux
            then ''
              mkdir -p $bridge/bin
              mv $out/bin/hey-computer-bridge $bridge/bin/hey-computer-bridge
              mkdir -p $out/share/hey-computer
              cp -r skills $out/share/hey-computer/skills
              cp -r assets $out/share/hey-computer/assets
            ''
            else ''
              mkdir -p $out/share/hey-computer
              cp -r skills $out/share/hey-computer/skills
              cp -r assets $out/share/hey-computer/assets
            '';

          meta = with pkgs.lib; {
            description = "Hey Computer: local daemon, CLI, and central mTLS server with host nodes";
            homepage = "https://github.com/m4r1vs/hey-computer";
            license = licenses.mit;
            platforms = platforms.linux ++ platforms.darwin;
            mainProgram = "hey-computer";
          };
        }
        // pkgs.lib.optionalAttrs isLinux {
          preBuild = ''
            rm -rf dashboard/dist
            cp -r ${mkDashboard pkgs} dashboard/dist
            chmod -R u+w dashboard/dist
          '';

          # Wrap the two programs with windows with GApps/GTK4 environment variables
          # while keeping `hey-computer` (the daemon & CLI) free of GUI wrapper
          # variables that would otherwise leak into `agy acp`.
          dontWrapGApps = true;

          postFixup = let
            gdkPixbufCache = pkgs.runCommand "hc-gdk-pixbuf-loaders.cache" {} ''
              cat \
                ${pkgs.gdk-pixbuf}/lib/gdk-pixbuf-2.0/2.10.0/loaders.cache \
                ${pkgs.webp-pixbuf-loader}/lib/gdk-pixbuf-2.0/2.10.0/webp-loaders.cache \
                > $out
            '';
          in ''
            wrapProgram $out/bin/hey-computer \
              --prefix PATH : "${pkgs.lib.makeBinPath (runtimeTools pkgs)}"
            # pw-play is for the sounds of the overlay
            for program in hey-computer-viewer hey-computer-overlay; do
              wrapProgram $out/bin/$program \
                --suffix PATH : "${pkgs.lib.makeBinPath [pkgs.pipewire]}" \
                "''${gappsWrapperArgs[@]}" \
                --set GDK_PIXBUF_MODULE_FILE "${gdkPixbufCache}" \
                --set-default HC_VIEWER_ASSETS_DIR "$out/share/hey-computer/assets"
            done
          '';
        }
      );

    mkServerPackage = pkgs: withCargoArtifacts pkgs (mkPlainServerPackage pkgs);

    mkPlainServerPackage = pkgs:
      (rustPlatformFor pkgs).buildRustPackage {
        pname = "hey-computer-server";
        version = "0.1.0";
        src = srcFor pkgs {withMenus = false;};
        outputs = ["out" "bridge"];

        inherit cargoLock;
        cargoBuildFlags = [
          "--no-default-features"
          "--bin"
          "hey-computer"
          "--bin"
          "hc-sandbox-runner"
          "--bin"
          "hey-computer-bridge"
        ];
        doCheck = false;

        nativeBuildInputs = [
          pkgs.pkg-config
        ];
        buildInputs = [
          pkgs.sqlite
        ];

        preBuild = ''
          rm -rf dashboard/dist
          cp -r ${mkDashboard pkgs} dashboard/dist
          chmod -R u+w dashboard/dist
        '';

        postInstall = ''
          mkdir -p $bridge/bin
          mv $out/bin/hey-computer-bridge $bridge/bin/hey-computer-bridge
          mkdir -p $out/share/hey-computer
          cp -r skills $out/share/hey-computer/skills
          cp -r assets $out/share/hey-computer/assets
        '';

        meta = with pkgs.lib; {
          description = "Headless server daemon and sandbox runner for Hey Computer (without desktop UI dependencies)";
          homepage = "https://github.com/m4r1vs/hey-computer";
          license = licenses.mit;
          platforms = platforms.linux;
          mainProgram = "hey-computer";
        };
      };

    mkBaileysReader = pkgs:
      pkgs.buildNpmPackage {
        pname = "hey-computer-baileys-reader";
        version = "0.1.0";
        src = ./bridge/baileys-reader;
        nodejs = pkgs.nodejs_22;
        npmDepsHash = "sha256-6r70im6uK0Bha+UWmg1Bst4QA2kjjd0+dmbM3dP+kZs=";
        npmFlags = ["--ignore-scripts"];
        dontNpmBuild = true;
        nativeBuildInputs = [pkgs.makeWrapper];

        installPhase = ''
          runHook preInstall
          mkdir -p $out/lib/hey-computer-baileys-reader $out/bin
          cp -r index.mjs package.json node_modules $out/lib/hey-computer-baileys-reader/
          makeWrapper ${pkgs.nodejs_22}/bin/node $out/bin/hey-computer-baileys-reader \
            --add-flags "$out/lib/hey-computer-baileys-reader/index.mjs"
          runHook postInstall
        '';

        meta = with pkgs.lib; {
          description = "Strictly read-only WhatsApp Web linked-device reader for hey-computer-bridge";
          homepage = "https://github.com/m4r1vs/hey-computer";
          license = licenses.mit;
          platforms = platforms.linux;
          mainProgram = "hey-computer-baileys-reader";
        };
      };

    mkBridgePackage = pkgs: let
      base = mkServerPackage pkgs;
      baileysReader = mkBaileysReader pkgs;
    in
      pkgs.runCommand "hey-computer-messenger-bridge-0.1.0" {
        nativeBuildInputs = [pkgs.makeWrapper];
        meta = with pkgs.lib; {
          description = "Strictly read-only WhatsApp and Signal messenger bridge for hey-computer";
          homepage = "https://github.com/m4r1vs/hey-computer";
          license = licenses.mit;
          platforms = platforms.linux;
          mainProgram = "hey-computer-bridge";
        };
      } ''
        mkdir -p $out/bin
        makeWrapper ${base.bridge}/bin/hey-computer-bridge $out/bin/hey-computer-bridge \
          --prefix PATH : "${pkgs.lib.makeBinPath [baileysReader pkgs.signal-cli pkgs.qrencode pkgs.sqlcipher]}"
        ln -s ${baileysReader}/bin/hey-computer-baileys-reader $out/bin/hey-computer-baileys-reader
      '';

    mkTtsPackage = pkgs:
      pkgs.stdenv.mkDerivation {
        pname = "hey-computer-tts";
        version = "0.1.0";
        src = ./tts;
        buildInputs = [pkgs.sherpa-onnx];
        buildPhase = ''
          runHook preBuild
          $CXX -O2 -std=c++17 -Wall -Wextra \
            -I${pkgs.sherpa-onnx}/include \
            hey-computer-tts.cpp \
            -L${pkgs.sherpa-onnx}/lib -lsherpa-onnx-c-api \
            -Wl,-rpath,${pkgs.sherpa-onnx}/lib \
            -o hey-computer-tts
          runHook postBuild
        '';
        installPhase = ''
          runHook preInstall
          install -Dm755 hey-computer-tts "$out/bin/hey-computer-tts"
          runHook postInstall
        '';
        meta = with pkgs.lib; {
          description = "Warm idle-reaping Supertonic 3 TTS server and client for hey-computer";
          homepage = "https://github.com/m4r1vs/hey-computer";
          license = licenses.mit;
          platforms = platforms.linux;
          mainProgram = "hey-computer-tts";
        };
      };

    # The icon theme entry and the status bar font, see icons/README.md.
    mkIcons = pkgs:
      pkgs.runCommand "hey-computer-icons-0.1.0" {
        nativeBuildInputs = [(pkgs.python3.withPackages (ps: [ps.fonttools]))];
        meta = with pkgs.lib; {
          description = "Icons of hey-computer: icon theme entry, status bar font and menu bar image";
          homepage = "https://github.com/m4r1vs/hey-computer";
          license = licenses.mit;
          platforms = platforms.all;
        };
      } ''
        install -Dm644 ${./icons/hey-computer.png} $out/share/icons/hicolor/512x512/apps/hey-computer.png
        install -Dm644 ${./icons/menubar.svg} $out/share/hey-computer/menubar.svg
        install -Dm644 ${./icons/macos/tile.png} $out/share/hey-computer/tile.png
        mkdir -p $out/share/fonts/opentype
        python3 ${./icons}/font.py ${./icons} $out/share/fonts/opentype/HeyComputerIcons.otf
      '';

    darwinViewerSrc = pkgs:
      pkgs.lib.fileset.toSource {
        root = ./.;
        fileset =
          pkgs.lib.fileset.difference
          (pkgs.lib.fileset.unions [
            ./macos/HeyComputerViewer
            ./assets
            ./icons/macos/Assets.car
            ./icons/macos/AppIcon.icns
          ])
          (pkgs.lib.fileset.unions [
            (pkgs.lib.fileset.maybeMissing ./macos/HeyComputerViewer/.build)
            (pkgs.lib.fileset.maybeMissing ./macos/HeyComputerViewer/.swiftpm)
          ]);
      };

    mkDarwinViewerPackage = pkgs:
      pkgs.stdenv.mkDerivation {
        pname = "hey-computer-viewer-darwin";
        version = "0.1.0";
        src = darwinViewerSrc pkgs;

        # Preserve ad-hoc codesign signatures on the app and CLI.
        dontFixup = true;

        buildPhase = ''
          runHook preBuild
          export HOME="$TMPDIR/home"
          mkdir -p "$HOME"
          env -u LD -u CC -u CXX -u DEVELOPER_DIR -u SDKROOT -u MACOSX_DEPLOYMENT_TARGET -u NIX_LDFLAGS -u NIX_CFLAGS_COMPILE \
            HOME="$HOME" \
            PATH="/usr/bin:/usr/sbin:/bin:/sbin:$PATH" \
            /usr/bin/swift build \
            -c release \
            --disable-sandbox \
            --package-path macos/HeyComputerViewer \
            --scratch-path "$TMPDIR/swift-build"
          runHook postBuild
        '';

        installPhase = ''
          runHook preInstall
          export HOME="$TMPDIR/home"
          BIN_DIR="$(
            env -u LD -u CC -u CXX -u DEVELOPER_DIR -u SDKROOT -u MACOSX_DEPLOYMENT_TARGET -u NIX_LDFLAGS -u NIX_CFLAGS_COMPILE \
              HOME="$HOME" \
              PATH="/usr/bin:/usr/sbin:/bin:/sbin:$PATH" \
              /usr/bin/swift build \
              -c release \
              --disable-sandbox \
              --package-path macos/HeyComputerViewer \
              --scratch-path "$TMPDIR/swift-build" \
              --show-bin-path
          )"

          APP_DIR="$out/Applications/Hey Computer.app"
          mkdir -p "$APP_DIR/Contents/MacOS" "$APP_DIR/Contents/Resources/fonts" "$APP_DIR/Contents/Resources/scenes" "$out/bin"

          cp "$BIN_DIR/HeyComputerViewer" "$APP_DIR/Contents/MacOS/Hey Computer"
          chmod +x "$APP_DIR/Contents/MacOS/Hey Computer"
          cp macos/HeyComputerViewer/Info.plist.template "$APP_DIR/Contents/Info.plist"

          cp icons/macos/Assets.car icons/macos/AppIcon.icns "$APP_DIR/Contents/Resources/"

          for asset in viewer.css markdown.css markdown.js turn.json face.json code.json; do
            cp "assets/$asset" "$APP_DIR/Contents/Resources/$asset"
          done
          for sound in assets/sounds/*.wav; do
            [ -e "$sound" ] || continue
            mkdir -p "$APP_DIR/Contents/Resources/sounds"
            cp "$sound" "$APP_DIR/Contents/Resources/sounds/"
          done
          cp assets/fonts/Euler-Math.otf "$APP_DIR/Contents/Resources/fonts/Euler-Math.otf"
          cp assets/scenes/*.webp "$APP_DIR/Contents/Resources/scenes/"
          cp -r assets/sounds "$APP_DIR/Contents/Resources/sounds"

          /usr/bin/codesign --force --deep --sign - \
            --identifier io.github.m4r1vs.hey-computer-viewer \
            "$APP_DIR"
          /usr/bin/codesign --verify --deep --strict "$APP_DIR"

          cp "$BIN_DIR/hey-computer-viewer" "$out/bin/hey-computer-viewer"
          chmod +x "$out/bin/hey-computer-viewer"
          runHook postInstall
        '';

        meta = with pkgs.lib; {
          description = "Native macOS SwiftUI + Liquid Glass app for Hey Computer";
          homepage = "https://github.com/m4r1vs/hey-computer";
          license = licenses.mit;
          platforms = platforms.darwin;
          mainProgram = "hey-computer-viewer";
        };
      };

    homeManagerModule = import ./nix/home-manager.nix {
      inherit self;
      obsidianSkills = obsidian-skills;
    };

    nixosServerModule = import ./nix/nixos-server.nix {
      inherit self obsidian-skills;
    };
  in {
    # The unsigned release APK for one server's dashboard host, for a consuming flake that signs it.
    # Not a package, because the host is not known here.
    lib.mkAndroidRelease = {
      system,
      appLinkHost,
    }:
      (androidFor system).mkRelease appLinkHost;

    overlays.default = final: prev:
      {
        hey-computer = mkPackage final;
        hey-computer-icons = mkIcons final;
      }
      // prev.lib.optionalAttrs prev.stdenv.hostPlatform.isLinux {
        hey-computer-server = mkServerPackage final;
        hey-computer-messenger-bridge = mkBridgePackage final;
        hey-computer-tts = mkTtsPackage final;
      }
      // prev.lib.optionalAttrs prev.stdenv.hostPlatform.isDarwin {
        hey-computer-viewer-darwin = mkDarwinViewerPackage final;
      };

    packages = forAllSystems (system: let
      pkgs = pkgsFor system;
      inherit (pkgs.stdenv.hostPlatform) isDarwin isLinux isx86_64;
      android = androidFor system;
    in
      {
        default = mkPackage pkgs;
        icons = mkIcons pkgs;
        android = android.apk;
        wear = android.wearApk;
        android-jnilibs = android.jniLibs;
      }
      // pkgs.lib.optionalAttrs isLinux {
        server = mkServerPackage pkgs;
        dashboard = mkDashboard pkgs;
        messenger-bridge = mkBridgePackage pkgs;
        tts = mkTtsPackage pkgs;
      }
      // pkgs.lib.optionalAttrs (isDarwin || isx86_64) {
        android-avd-create = android.avdCreate;
        android-emulator = android.emulator;
      }
      // pkgs.lib.optionalAttrs (!isLinux) {
        viewer = mkDarwinViewerPackage pkgs;
      });

    apps = forAllSystems (system: let
      pkgs = pkgsFor system;
      inherit (pkgs.stdenv.hostPlatform) isDarwin isx86_64;
      android = androidFor system;
    in
      {
        android-update-deps = {
          type = "app";
          program = "${android.apk.mitmCache.updateScript}";
          meta.description = "Update android/deps.json offline Gradle dependency lockfile";
        };
        android-sign = {
          type = "app";
          program = "${android.sign}/bin/android-sign";
          meta.description = "Sign the Android APK with the persistent local PKCS12 keystore";
        };
        android-install = {
          type = "app";
          program = "${android.install}/bin/android-install";
          meta.description = "Sign and install the Android APK onto a connected ADB device";
        };
        wear-install = {
          type = "app";
          program = "${android.wearInstall}/bin/wear-install";
          meta.description = "Sign and install the Wear OS APK onto a connected ADB device";
        };
      }
      // pkgs.lib.optionalAttrs (isDarwin || isx86_64) {
        android-emulator = {
          type = "app";
          program = "${android.emulator}/bin/android-emulator";
          meta.description = "Launch the hey-computer Android emulator";
        };
      });

    homeManagerModules.default = homeManagerModule;
    nixosModules = {
      server = nixosServerModule;
      default = self.nixosModules.server;
    };

    checks = forAllSystems (system: let
      pkgs = pkgsFor system;
      inherit (pkgs.stdenv.hostPlatform) isLinux;
      artifacts = cargoArtifacts pkgs;

      tests = (mkPlainPackage pkgs).overrideAttrs (old:
        {
          pname = "${old.pname}-tests";
          src = srcFor pkgs {withTests = true;};
          outputs = ["out"];
          cargoCheckType = "debug";
          # `cargo test` builds the binaries it needs. With `cargo build` before it, whose features
          # are not the same, the crate was compiled once more.
          buildPhase = ''
            runHook preBuild
            runHook postBuild
          '';
          doCheck = true;
          nativeBuildInputs = old.nativeBuildInputs ++ [(rustToolchainFor pkgs).clippy];
          nativeCheckInputs = (old.nativeCheckInputs or []) ++ [pkgs.git pkgs.sqlcipher];
          cargoTestFlags = ["--workspace"];
          installPhase = "touch $out";
          dontFixup = true;
          env =
            (old.env or {})
            // {
              # Nothing reads what these would write, and a backtrace needs no more than lines
              CARGO_INCREMENTAL = "0";
              CARGO_PROFILE_DEV_DEBUG = "line-tables-only";
              # Nothing of a user is in a build, see `src/menus/test.rs`
              ISOLATED = "1";
            };
        }
        // pkgs.lib.optionalAttrs (!isLinux) {
          cargoCheckNoDefaultFeatures = true;
          cargoTestFlags = ["--workspace" "--features" "markdown-reformed/math-layout" "--lib" "--bin" "hey-computer"];
        });

      # Called as `cargoCheckHook` calls `cargo test`, so that both share build scripts and macros
      clippyPhase = ''
        runHook preBuild
        ${pkgs.rust.envVars.setEnv} cargo clippy --offline \
          --target ${pkgs.stdenv.hostPlatform.rust.rustcTargetSpec} --workspace ${
          if isLinux
          then "--all-targets --all-features"
          else "--no-default-features --features markdown-reformed/math-layout --lib --bin hey-computer"
        } -- -D warnings
        runHook postBuild
      '';

      checkArtifacts = artifacts.build (tests.overrideAttrs {buildPhase = clippyPhase;});
    in
      {
        # Runs unit and integration tests (the mock agent included) in debug mode
        # so check binaries don't pay release optimization costs; the release
        # package itself is exercised by `checks.module`.
        build = artifacts.use checkArtifacts tests;

        clippy = artifacts.use checkArtifacts (tests.overrideAttrs {
          pname = "hey-computer-clippy";
          buildPhase = clippyPhase;
          doCheck = false;
        });

        fmt = let
          rust = pkgs.lib.fileset.toSource {
            root = ./.;
            fileset = pkgs.lib.fileset.unions [
              ./src
              ./tests
              (pkgs.lib.fileset.maybeMissing ./android/native/src)
            ];
          };
        in
          pkgs.runCommand "hey-computer-fmt" {
            nativeBuildInputs = [pkgs.rustfmt pkgs.alejandra];
          } ''
            find ${rust} -name '*.rs' -exec rustfmt --check --edition 2024 {} +
            alejandra --check --quiet ${./flake.nix} ${./nix}
            touch $out
          '';
      }
      // pkgs.lib.optionalAttrs isLinux {
        # Verifies the Svelte 5 / TypeScript / Vite dashboard completely
        # offline inside the Nix sandbox.
        dashboard = (mkDashboard pkgs).overrideAttrs (_old: {
          pname = "hey-computer-dashboard-check";
          buildPhase = ''
            runHook preBuild
            export HOME="$TMPDIR"
            npm run check
            npm test
            npm run build
            runHook postBuild
          '';
          installPhase = ''
            runHook preInstall
            touch $out
            runHook postInstall
          '';
        });

        # The Home Manager module in minimal Linux (daemon + node) and Darwin (node) configurations.
        module = import ./nix/module-check.nix {
          inherit pkgs nixpkgs home-manager;
          module = homeManagerModule;
        };

        # The NixOS centralized server module with all sub-features enabled.
        nixos-server-module = import ./nix/nixos-server-check.nix {
          inherit pkgs nixpkgs;
          module = nixosServerModule;
        };
      });

    formatter = forAllSystems (system: (pkgsFor system).alejandra);

    devShells = forAllSystems (system: let
      pkgs = pkgsFor system;
      inherit (pkgs.stdenv.hostPlatform) isLinux;
    in
      {
        default = pkgs.mkShell {
          nativeBuildInputs = [pkgs.pkg-config];
          buildInputs =
            [pkgs.sqlite]
            ++ pkgs.lib.optionals isLinux [
              pkgs.glib-networking
              pkgs.gtk4
              pkgs.gtk4-layer-shell
              pkgs.webp-pixbuf-loader
            ];
          packages = with pkgs;
            [
              (rustToolchainFor pkgs).cargo
              (rustToolchainFor pkgs).rustc
              (rustToolchainFor pkgs).clippy
              rustfmt
              rust-analyzer
              alejandra
              jq
              nodejs_22
              socat
              sqlcipher
            ]
            # For scripts/menus-isolated.sh
            ++ pkgs.lib.optionals isLinux [bubblewrap dbus]
            ++ (runtimeTools pkgs);

          env = {
            RUST_LOG = "hey_computer=debug,info";
            RUST_SRC_PATH = "${pkgs.rustPlatform.rustLibSrc}";
          };

          shellHook = let
            gdkPixbufCache = pkgs.runCommand "hc-gdk-pixbuf-loaders.cache" {} ''
              cat \
                ${pkgs.gdk-pixbuf}/lib/gdk-pixbuf-2.0/2.10.0/loaders.cache \
                ${pkgs.webp-pixbuf-loader}/lib/gdk-pixbuf-2.0/2.10.0/webp-loaders.cache \
                > $out
            '';
          in
            pkgs.lib.optionalString isLinux ''
              export GIO_EXTRA_MODULES="${pkgs.glib-networking}/lib/gio/modules''${GIO_EXTRA_MODULES:+:$GIO_EXTRA_MODULES}"
              export GDK_PIXBUF_MODULE_FILE="${gdkPixbufCache}"
            '';
        };
      }
      // {
        android = (androidFor system).devShell;
      });
  };
}
