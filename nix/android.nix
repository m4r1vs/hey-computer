{
  pkgs,
  rustBin,
  root,
}: let
  inherit (pkgs) lib;
  inherit (pkgs.stdenv.hostPlatform) isDarwin isLinux isx86_64;

  jdk = pkgs.jdk21;
  gradle = pkgs.gradle_9.override {java = jdk;};

  platformVersion = "37.2";
  buildToolsVersion = "37.0.0";
  cmdLineToolsVersion = "23.0";
  ndkVersion = "30.0.16248370";
  minSdk = 33; # as in android/app/build.gradle.kts
  rustVersion = "1.99.1";
  systemImageType = "google_apis_ps16k";
  abiVersion =
    if pkgs.stdenv.hostPlatform.isAarch64
    then "arm64-v8a"
    else "x86_64";
  avdName = "hey_computer_api_37_2";

  extraLicenses = [
    "android-googletv-license"
    "android-sdk-arm-dbt-license"
    "android-sdk-license"
    "android-sdk-preview-license"
    "google-gdk-license"
    "intel-android-extra-license"
    "intel-android-sysimage-license"
    "mips-android-sysimage-license"
  ];

  androidSdkBuild =
    (pkgs.androidenv.composeAndroidPackages {
      inherit cmdLineToolsVersion extraLicenses;
      platformToolsVersion = "latest";
      buildToolsVersions = [buildToolsVersion];
      platformVersions = [platformVersion];
      includeEmulator = false;
      includeSystemImages = false;
      includeNDK = false;
      includeCmake = false;
    }).androidsdk;
  androidSdkBuildRoot = "${androidSdkBuild}/libexec/android-sdk";
  aapt2BuildPath = "${androidSdkBuildRoot}/build-tools/${buildToolsVersion}/aapt2";

  androidSdkDev =
    (pkgs.androidenv.composeAndroidPackages {
      inherit cmdLineToolsVersion extraLicenses;
      platformToolsVersion = "latest";
      buildToolsVersions = [buildToolsVersion];
      platformVersions = [platformVersion];
      includeEmulator = "if-supported";
      emulatorVersion = "latest";
      includeSystemImages = true;
      systemImageTypes = [systemImageType];
      abiVersions = [abiVersion];
      includeNDK = false;
      includeCmake = false;
    }).androidsdk;
  androidSdkDevRoot = "${androidSdkDev}/libexec/android-sdk";
  aapt2DevPath = "${androidSdkDevRoot}/build-tools/${buildToolsVersion}/aapt2";

  # The NDK is only a linker here: the Rust crates contain no C code.
  ndk =
    (pkgs.androidenv.composeAndroidPackages {
      inherit cmdLineToolsVersion extraLicenses ndkVersion;
      includeNDK = true;
      includeEmulator = false;
      includeSystemImages = false;
      includeCmake = false;
    }).ndk-bundle;

  # Every phone the app supports is arm64. x86_64 is only for the emulator on an x86_64 host, so an
  # APK built on a Mac, whose emulator is arm64, does not carry it.
  rustTargets =
    {arm64-v8a = "aarch64-linux-android";}
    // lib.optionalAttrs isx86_64 {x86_64 = "x86_64-linux-android";};

  rustToolchain = rustBin.stable.${rustVersion}.minimal.override {
    targets = ["aarch64-linux-android" "x86_64-linux-android"];
  };

  eulerFont = root + "/assets/fonts/Euler-Math.otf";
  turnLook = root + "/assets/turn.json";
  faceLook = root + "/assets/face.json";
  sharedCopy = root + "/assets/copy.json";
  codeLook = root + "/assets/code.json";
  scenes = lib.fileset.toSource {
    root = root + "/assets/scenes";
    fileset = lib.fileset.fileFilter (file: file.hasExt "webp") (root + "/assets/scenes");
  };

  # `<abi>/libhc_markdown.so`, the layout of Gradle's `jniLibs`. A plain derivation, because
  # `buildRustPackage` builds for its stdenv's platform only and `pkgsCross` would compile rustc.
  jniLibs = pkgs.stdenv.mkDerivation {
    pname = "hey-computer-android-jnilibs";
    version = "0.1.0";
    src = lib.fileset.toSource {
      inherit root;
      fileset =
        lib.fileset.difference
        (root + "/android/native")
        (lib.fileset.maybeMissing (root + "/android/native/target"));
    };

    cargoRoot = "android/native";
    cargoDeps = pkgs.rustPlatform.importCargoLock {
      lockFile = root + "/android/native/Cargo.lock";
      outputHashes = {
        "markdown-reformed-0.1.0" = "sha256-iGamUqu3ktAGnG/hiiDSSmAAwIwSHnmeV036jSZKuk4=";
      };
    };
    nativeBuildInputs = [rustToolchain pkgs.rustPlatform.cargoSetupHook];

    buildPhase = ''
      runHook preBuild
      cd "$cargoRoot"
      ndkBin=$(echo ${ndk}/libexec/android-sdk/ndk/${ndkVersion}/toolchains/llvm/prebuilt/*/bin)
      ${lib.concatMapAttrsStringSep "\n" (_: target: let
          envName = lib.toUpper (lib.replaceStrings ["-"] ["_"] target);
        in ''
          export CARGO_TARGET_${envName}_LINKER="$ndkBin/${target}${toString minSdk}-clang"
          # Devices with 16 KB pages refuse a library aligned to less. The build directory has a
          # random name, which panic locations would carry into the library.
          export CARGO_TARGET_${envName}_RUSTFLAGS="-Clink-arg=-Wl,-z,max-page-size=16384 --remap-path-prefix=$NIX_BUILD_TOP=/build"
          cargo build --release --frozen --target ${target}
        '')
        rustTargets}
      runHook postBuild
    '';

    installPhase = ''
      runHook preInstall
      ${lib.concatMapAttrsStringSep "\n" (abi: target: ''
          install -Dm644 target/${target}/release/libhc_markdown.so "$out/${abi}/libhc_markdown.so"
        '')
        rustTargets}
      runHook postInstall
    '';

    # The host's strip and patchelf have no business in Android libraries.
    dontFixup = true;
  };

  androidSrc = lib.fileset.toSource {
    root = root + "/android";
    fileset =
      lib.fileset.difference
      (root + "/android")
      (lib.fileset.unions [
        (lib.fileset.maybeMissing (root + "/android/.android"))
        (lib.fileset.maybeMissing (root + "/android/.gradle"))
        (lib.fileset.maybeMissing (root + "/android/.idea"))
        (lib.fileset.maybeMissing (root + "/android/.kotlin"))
        (lib.fileset.maybeMissing (root + "/android/build"))
        (lib.fileset.maybeMissing (root + "/android/core/build"))
        (lib.fileset.maybeMissing (root + "/android/app/build"))
        (lib.fileset.maybeMissing (root + "/android/wear/build"))
        (lib.fileset.maybeMissing (root + "/android/local.properties"))
        (lib.fileset.maybeMissing (root + "/android/deps.json"))
        # Built by `jniLibs`.
        (root + "/android/native")
        (lib.fileset.maybeMissing (root + "/android/app/src/main/jniLibs"))
        # Documentation is no build input.
        (lib.fileset.maybeMissing (root + "/android/README.md"))
        (lib.fileset.maybeMissing (root + "/android/AGENTS.md"))
      ]);
  };

  openapiJson = lib.fileset.toSource {
    inherit root;
    fileset = root + "/docs/openapi.json";
  };

  # The cases that every host tests with.
  sharedFixtures = lib.fileset.toSource {
    inherit root;
    fileset = root + "/tests/fixtures";
  };

  gradleInitScript = pkgs.writeText "empty-init-script.gradle" "";

  gradleEnv = {
    JAVA_HOME = "${jdk}";
    ANDROID_HOME = androidSdkBuildRoot;
    ANDROID_SDK_ROOT = androidSdkBuildRoot;
    NO_PROXY = "127.0.0.1,localhost";
    no_proxy = "127.0.0.1,localhost";
  };

  gradleFlags = [
    "-Dorg.gradle.java.home=${jdk}"
    "-Dorg.gradle.java.installations.auto-detect=false"
    "-Dorg.gradle.java.installations.auto-download=false"
    "-Dorg.gradle.java.installations.paths=${jdk}"
    "-Pandroid.aapt2FromMavenOverride=${aapt2BuildPath}"
    "-Pandroid.builder.sdkDownload=false"
    "-Pkotlin.compiler.execution.strategy=in-process"
    "--no-configuration-cache"
    "-Dhc.openapi.path=${openapiJson}/docs/openapi.json"
  ];

  # For the builds that run tests, so that a release does not depend on the fixtures.
  gradleTestFlags = gradleFlags ++ ["-Dhc.fixtures.path=${sharedFixtures}/tests/fixtures"];

  apk = pkgs.stdenvNoCC.mkDerivation (finalAttrs: {
    pname = "hey-computer-android";
    version = "0.1.0";
    src = androidSrc;

    nativeBuildInputs = [
      gradle
      jdk
      androidSdkBuild
    ];

    mitmCache = gradle.fetchDeps {
      pkg = finalAttrs.finalPackage;
      data = ../android/deps.json;
      silent = false;
    };

    inherit gradleInitScript;
    gradleFlags = gradleTestFlags;
    gradleBuildTask = ":app:assembleDebug";
    gradleCheckTask = ":core:testDebugUnitTest :app:testDebugUnitTest";
    doCheck = true;
    # `deps.json` serves the release and Wear builds as well.
    gradleUpdateTask = ":core:testDebugUnitTest :app:assembleDebug :app:assembleRelease :app:testDebugUnitTest :wear:assembleDebug :wear:assembleRelease :wear:testDebugUnitTest";

    env = gradleEnv;

    preConfigure = ''
      unset XDG_DATA_HOME HC_ANDROID_KEYSTORE HC_ANDROID_KEYSTORE_PASS_FILE
      export HOME="$TMPDIR/home"
      export ANDROID_USER_HOME="$TMPDIR/android-home"
      mkdir -p "$HOME" "$ANDROID_USER_HOME"

      cp -r --no-preserve=mode ${jniLibs} app/src/main/jniLibs
      # In git links to the repository's one copy, which is outside this source.
      rm app/src/main/assets/fonts/Euler-Math.otf app/src/main/assets/scenes/*.webp core/src/main/resources/{turn,face,copy,code}.json
      cp --no-preserve=mode ${eulerFont} app/src/main/assets/fonts/Euler-Math.otf
      cp --no-preserve=mode ${scenes}/*.webp app/src/main/assets/scenes/
      cp --no-preserve=mode ${turnLook} core/src/main/resources/turn.json
      cp --no-preserve=mode ${faceLook} core/src/main/resources/face.json
      cp --no-preserve=mode ${sharedCopy} core/src/main/resources/copy.json
      cp --no-preserve=mode ${codeLook} core/src/main/resources/code.json
    '';

    installPhase = ''
      runHook preInstall
      install -Dm644 app/build/outputs/apk/debug/app-debug.apk "$out/hey-computer-debug.apk"
      runHook postInstall
    '';

    dontFixup = true;

    meta = with lib; {
      description = "Android app and voice overlay for Hey Computer";
      homepage = "https://github.com/m4r1vs/hey-computer";
      license = licenses.mit;
      platforms = ["x86_64-linux" "aarch64-darwin"];
      sourceProvenance = with sourceTypes; [
        fromSource
        binaryBytecode
      ];
    };
  });

  # The APK for a phone that belongs to one server: its `https://<appLinkHost>/pair` links open the
  # app. Unsigned, because the key is not Nix's business. `apk` runs the unit tests.
  mkRelease = appLinkHost:
  # Android compares the host of a link case-sensitively and without its port.
    assert lib.assertMsg (builtins.match "[a-z0-9-]+(\\.[a-z0-9-]+)+" appLinkHost != null)
    "mkAndroidRelease: appLinkHost must be a lower-case host name without scheme, port or path, not '${appLinkHost}'";
      apk.overrideAttrs (_: {
        pname = "hey-computer-android-release";
        gradleBuildTask = ":app:assembleRelease";
        gradleFlags = gradleFlags ++ ["-PhcAppLinkHost=${appLinkHost}"];
        doCheck = false;
        installPhase = ''
          runHook preInstall
          install -Dm644 app/build/outputs/apk/release/app-release-unsigned.apk "$out/hey-computer-release-unsigned.apk"
          runHook postInstall
        '';
        # A server that serves this APK must not receive the SDK with it.
        allowedReferences = [];
      });

  wearApk = pkgs.stdenvNoCC.mkDerivation {
    pname = "hey-computer-wear";
    version = "0.1.0";
    src = androidSrc;

    nativeBuildInputs = [
      gradle
      jdk
      androidSdkBuild
    ];

    inherit (apk) mitmCache;
    inherit gradleInitScript;
    gradleFlags = gradleTestFlags;
    gradleBuildTask = ":wear:assembleDebug";
    gradleCheckTask = ":core:testDebugUnitTest :wear:testDebugUnitTest";
    doCheck = true;

    env = gradleEnv;

    preConfigure = ''
      unset XDG_DATA_HOME HC_ANDROID_KEYSTORE HC_ANDROID_KEYSTORE_PASS_FILE
      export HOME="$TMPDIR/home"
      export ANDROID_USER_HOME="$TMPDIR/android-home"
      mkdir -p "$HOME" "$ANDROID_USER_HOME"

      rm core/src/main/resources/{turn,face,copy,code}.json
      cp --no-preserve=mode ${turnLook} core/src/main/resources/turn.json
      cp --no-preserve=mode ${faceLook} core/src/main/resources/face.json
      cp --no-preserve=mode ${sharedCopy} core/src/main/resources/copy.json
      cp --no-preserve=mode ${codeLook} core/src/main/resources/code.json
    '';

    installPhase = ''
      runHook preInstall
      install -Dm644 wear/build/outputs/apk/debug/wear-debug.apk "$out/hey-computer-wear-debug.apk"
      runHook postInstall
    '';

    dontFixup = true;

    meta = with lib; {
      description = "Wear OS companion app prototype for Hey Computer";
      homepage = "https://github.com/m4r1vs/hey-computer";
      license = licenses.mit;
      platforms = ["x86_64-linux" "aarch64-darwin"];
      sourceProvenance = with sourceTypes; [
        fromSource
        binaryBytecode
      ];
    };
  };

  normalizeAndroidHome = ''
    if [ -z "''${ANDROID_USER_HOME:-}" ]; then
      if [ -d "$PWD/android" ]; then
        ANDROID_USER_HOME="$PWD/android/.android"
      else
        ANDROID_USER_HOME="$PWD/.android"
      fi
    fi
    export ANDROID_USER_HOME
    export ANDROID_AVD_HOME="''${ANDROID_AVD_HOME:-$ANDROID_USER_HOME/avd}"
  '';

  avdCreate = pkgs.writeShellApplication {
    name = "android-avd-create";
    runtimeInputs = [
      androidSdkDev
      jdk
      pkgs.coreutils
      pkgs.gnugrep
    ];
    text = ''
      export JAVA_HOME="${jdk}"
      export ANDROID_HOME="${androidSdkDevRoot}"
      export ANDROID_SDK_ROOT="${androidSdkDevRoot}"
      ${normalizeAndroidHome}

      AVD_NAME="''${1:-${avdName}}"
      SYS_IMAGE="system-images;android-${platformVersion};${systemImageType};${abiVersion}"

      mkdir -p "$ANDROID_AVD_HOME"

      echo "Creating AVD '$AVD_NAME' ($SYS_IMAGE) in $ANDROID_AVD_HOME..."
      avdmanager create avd \
        --force \
        --name "$AVD_NAME" \
        --package "$SYS_IMAGE" \
        --device "pixel_8" \
        --path "$ANDROID_AVD_HOME/$AVD_NAME.avd" <<< "no"

      CONFIG_INI="$ANDROID_AVD_HOME/$AVD_NAME.avd/config.ini"
      {
        echo "hw.gpu.enabled=yes"
        echo "hw.gpu.mode=host"
        echo "hw.keyboard=yes"
        echo "hw.ramSize=4096"
        echo "vm.heapSize=512"
        echo "disk.dataPartition.size=4096M"
      } >> "$CONFIG_INI"

      echo "AVD '$AVD_NAME' is ready."
    '';
  };

  emulator = pkgs.writeShellApplication {
    name = "android-emulator";
    runtimeInputs = [
      androidSdkDev
      avdCreate
      pkgs.coreutils
      pkgs.gnugrep
    ];
    text = ''
      export ANDROID_HOME="${androidSdkDevRoot}"
      export ANDROID_SDK_ROOT="${androidSdkDevRoot}"
      ${normalizeAndroidHome}

      AVD_NAME="''${ANDROID_AVD_NAME:-${avdName}}"

      if [ ! -d "$ANDROID_AVD_HOME/$AVD_NAME.avd" ]; then
        android-avd-create "$AVD_NAME"
      fi

      ${lib.optionalString isLinux ''
        if [ ! -r /dev/kvm ] || [ ! -w /dev/kvm ]; then
          echo "Warning: /dev/kvm is not read/write accessible. Emulator performance may be degraded." >&2
        fi
      ''}

      GPU_MODE="''${ANDROID_EMULATOR_GPU:-host}"

      exec "$ANDROID_HOME/emulator/emulator" \
        -avd "$AVD_NAME" \
        -gpu "$GPU_MODE" \
        -no-boot-anim \
        -no-metrics \
        "$@"
    '';
  };

  keystorePaths = ''
    KEYSTORE_DIR="''${XDG_DATA_HOME:-$HOME/.local/share}/hey-computer"
    KEYSTORE="''${HC_ANDROID_KEYSTORE:-$KEYSTORE_DIR/android-dev.p12}"
    PASS_FILE="''${HC_ANDROID_KEYSTORE_PASS_FILE:-$KEYSTORE_DIR/android-dev.pass}"
    KEY_ALIAS="heycomputer-dev"
  '';

  keystoreInit = pkgs.writeShellApplication {
    name = "android-keystore-init";
    runtimeInputs = [
      jdk
      pkgs.coreutils
      pkgs.gnugrep
    ];
    text = ''
      umask 077
      ${keystorePaths}

      if [ -e "$KEYSTORE" ] && [ ! -e "$PASS_FILE" ]; then
        echo "Error: keystore exists at '$KEYSTORE' but passphrase file '$PASS_FILE' is missing." >&2
        exit 1
      fi
      if [ ! -e "$KEYSTORE" ] && [ -e "$PASS_FILE" ]; then
        echo "Error: passphrase file exists at '$PASS_FILE' but keystore '$KEYSTORE' is missing." >&2
        exit 1
      fi

      if [ ! -e "$KEYSTORE" ]; then
        KS_DIR="$(dirname "$KEYSTORE")"
        PF_DIR="$(dirname "$PASS_FILE")"
        mkdir -p "$KS_DIR" "$PF_DIR"
        chmod 700 "$KS_DIR" "$PF_DIR"

        head -c 32 /dev/urandom | base64 | tr -d '\n' > "$PASS_FILE"
        chmod 600 "$PASS_FILE"

        echo "Generating persistent PKCS12 signing keystore at $KEYSTORE..."
        keytool -genkeypair \
          -keystore "$KEYSTORE" \
          -storetype PKCS12 \
          -alias "$KEY_ALIAS" \
          -keyalg RSA \
          -keysize 3072 \
          -sigalg SHA256withRSA \
          -validity 10000 \
          -dname "CN=Hey Computer Local Dev, OU=Android, O=hey-computer" \
          -storepass:file "$PASS_FILE" >/dev/null
        chmod 600 "$KEYSTORE"
      fi

      FINGERPRINT="$(keytool -list -v -keystore "$KEYSTORE" -storetype PKCS12 -alias "$KEY_ALIAS" -storepass:file "$PASS_FILE" | grep -m1 'SHA256:' | sed 's/^[[:space:]]*//')"
      echo "Keystore: $KEYSTORE"
      echo "$FINGERPRINT"
    '';
  };

  sign = pkgs.writeShellApplication {
    name = "android-sign";
    runtimeInputs = [
      keystoreInit
      jdk
      androidSdkBuild
      pkgs.coreutils
      pkgs.gnugrep
    ];
    text = ''
      umask 077
      export JAVA_HOME="${jdk}"
      export PATH="${androidSdkBuildRoot}/build-tools/${buildToolsVersion}:$PATH"
      ${keystorePaths}

      android-keystore-init

      IN_APK="''${1:-${apk}/hey-computer-debug.apk}"
      if [ $# -ge 2 ]; then
        OUT_APK="$2"
      elif [ -d "$PWD/android" ]; then
        OUT_APK="$PWD/android/build/hey-computer-signed.apk"
      else
        OUT_APK="$PWD/hey-computer-signed.apk"
      fi

      if [ ! -f "$IN_APK" ]; then
        echo "Error: input APK not found: $IN_APK" >&2
        exit 1
      fi

      mkdir -p "$(dirname "$OUT_APK")"

      apksigner sign \
        --ks "$KEYSTORE" \
        --ks-type PKCS12 \
        --ks-key-alias "$KEY_ALIAS" \
        --ks-pass "file:$PASS_FILE" \
        --v1-signing-enabled false \
        --v2-signing-enabled true \
        --v3-signing-enabled true \
        --out "$OUT_APK" \
        "$IN_APK"

      apksigner verify --print-certs "$OUT_APK"
      echo "Signed APK written to: $OUT_APK"
    '';
  };

  mkInstall = {
    name,
    defaultApk,
  }:
    pkgs.writeShellApplication {
      inherit name;
      runtimeInputs = [
        sign
        androidSdkBuild
        pkgs.coreutils
        pkgs.gnugrep
        pkgs.gawk
      ];
      text = ''
        export PATH="${androidSdkBuildRoot}/platform-tools:$PATH"

        SERIAL="''${ANDROID_SERIAL:-}"
        REINSTALL=0
        IN_APK=""

        while [ $# -gt 0 ]; do
          case "$1" in
            -s)
              if [ $# -lt 2 ]; then
                echo "Error: -s requires a device serial" >&2
                exit 1
              fi
              SERIAL="$2"
              shift 2
              ;;
            --reinstall)
              REINSTALL=1
              shift
              ;;
            -h|--help)
              echo "Usage: ${name} [-s <serial>] [--reinstall] [apk-path]"
              exit 0
              ;;
            *)
              IN_APK="$1"
              shift
              ;;
          esac
        done

        if [ -z "$SERIAL" ]; then
          DEVICES_OUTPUT="$(adb devices -l | awk 'NR > 1 && $2 == "device"')"
          if [ -z "$DEVICES_OUTPUT" ]; then
            echo "Error: no online ADB devices found." >&2
            exit 1
          fi
          DEVICE_COUNT="$(printf '%s\n' "$DEVICES_OUTPUT" | wc -l)"
          if [ "$DEVICE_COUNT" -eq 1 ]; then
            SERIAL="$(printf '%s\n' "$DEVICES_OUTPUT" | awk '{print $1}')"
          else
            UNIQUE_MODELS="$(printf '%s\n' "$DEVICES_OUTPUT" | sed -n 's/.*\(model:[^ ]* device:[^ ]*\).*/\1/p' | sort -u | wc -l)"
            if [ "$UNIQUE_MODELS" -eq 1 ]; then
              IP_SERIAL="$(printf '%s\n' "$DEVICES_OUTPUT" | awk '$1 ~ /^[0-9]+\.[0-9]+\.[0-9]+\.[0-9]+:[0-9]+$/ {print $1; exit}')"
              if [ -n "$IP_SERIAL" ]; then
                SERIAL="$IP_SERIAL"
              else
                SERIAL="$(printf '%s\n' "$DEVICES_OUTPUT" | awk 'NR==1 {print $1}')"
              fi
            else
              echo "Error: multiple distinct ADB devices found; specify one with -s <serial>:" >&2
              printf '%s\n' "$DEVICES_OUTPUT" >&2
              exit 1
            fi
          fi
        fi

        TMP_DIR="$(mktemp -d)"
        trap 'rm -rf "$TMP_DIR"' EXIT
        SIGNED_APK="$TMP_DIR/hey-computer-signed.apk"

        if [ -n "$IN_APK" ]; then
          android-sign "$IN_APK" "$SIGNED_APK"
        else
          android-sign "${defaultApk}" "$SIGNED_APK"
        fi

        echo "Target device: $SERIAL"
        if [ "$REINSTALL" -eq 1 ]; then
          adb -s "$SERIAL" uninstall io.github.m4r1vs.heycomputer || true
        fi
        # By default adb reports success while it still streams the APK. If the connection drops then,
        # Android removes the app together with its data.
        adb -s "$SERIAL" install --no-streaming -r "$SIGNED_APK"
      '';
    };

  install = mkInstall {
    name = "android-install";
    defaultApk = "${apk}/hey-computer-debug.apk";
  };

  wearInstall = mkInstall {
    name = "wear-install";
    defaultApk = "${wearApk}/hey-computer-wear-debug.apk";
  };

  devShell = pkgs.mkShell {
    name = "hey-computer-android-dev";

    packages =
      [
        androidSdkDev
        jdk
        gradle
        pkgs.kotlin
        keystoreInit
        sign
        install
        wearInstall
      ]
      ++ lib.optionals (isx86_64 || isDarwin) [
        avdCreate
        emulator
      ];

    JAVA_HOME = "${jdk}";
    ANDROID_HOME = androidSdkDevRoot;
    ANDROID_SDK_ROOT = androidSdkDevRoot;
    GRADLE_OPTS = "-Dorg.gradle.project.android.aapt2FromMavenOverride=${aapt2DevPath}";

    shellHook = ''
      ${normalizeAndroidHome}
      export PATH="$ANDROID_HOME/emulator:$ANDROID_HOME/platform-tools:$ANDROID_HOME/cmdline-tools/${cmdLineToolsVersion}/bin:$ANDROID_HOME/build-tools/${buildToolsVersion}:$PATH"

      mkdir -p "$ANDROID_AVD_HOME"

      echo "Hey Computer Android dev shell ready:"
      echo "  JAVA_HOME:    $JAVA_HOME"
      echo "  ANDROID_HOME: $ANDROID_HOME"
      echo "  SDK API:      ${platformVersion} (build-tools ${buildToolsVersion}, ${systemImageType}/${abiVersion})"
      echo "  Signing:      android-keystore-init, android-sign, android-install, wear-install"
    '';
  };
in {
  inherit apk wearApk mkRelease jniLibs avdCreate emulator keystoreInit sign install wearInstall devShell;
}
