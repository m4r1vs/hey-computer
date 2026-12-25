# checks.nixos-server-module: evaluates the public-safe NixOS server module
# (`services.hey-computer`) in a minimal NixOS configuration with all server
# sub-features enabled and verifies security/nginx/systemd/TOML invariants.
{
  pkgs,
  nixpkgs,
  module,
}: let
  inherit (pkgs) lib;
  system = pkgs.stdenv.hostPlatform.system;

  stubBridge = pkgs.writeShellScriptBin "hey-computer-bridge" ''echo "bridge stub: $*"'';
  stubObsidianHeadless = pkgs.writeShellScriptBin "ob" ''echo "ob stub: $*"'';
  stubGoogleWorkspace = pkgs.writeShellScriptBin "workspace-mcp" ''echo "workspace-mcp stub: $*"'';

  # Stands in for the real APK, whose SDK is unfree. Signing needs no more than
  # a manifest with a minimum SDK version, and aapt2 needs a framework that
  # knows that attribute.
  stubApk = pkgs.runCommand "stub.apk" {nativeBuildInputs = [pkgs.aapt];} ''
    mkdir -p res/values
    echo '<resources><public type="attr" name="minSdkVersion" id="0x0101020c"/><attr name="minSdkVersion" format="integer"/></resources>' > res/values/attrs.xml
    echo '<manifest package="android"/>' > framework.xml
    echo '<manifest xmlns:android="http://schemas.android.com/apk/res/android" package="com.example.stub"><uses-sdk android:minSdkVersion="33"/></manifest>' > stub.xml
    aapt2 compile -o attrs.flata res/values/attrs.xml
    aapt2 link --manifest framework.xml -o framework.apk attrs.flata
    aapt2 link -I framework.apk --manifest stub.xml -o $out
  '';
  # Google publishes aapt2 for Linux on x86_64 only.
  testSigning = pkgs.stdenv.hostPlatform.isx86_64;

  # Made up: the signing test below puts that of its own key in its place.
  stubFingerprint = lib.concatStrings (lib.genList (_: "A1") 32);
  android = {
    enable = true;
    apk =
      if testSigning
      then stubApk
      else pkgs.emptyFile;
    certFingerprints = [stubFingerprint];
    keystoreFile = "/run/agenix/hc-android-keystore";
    keystorePasswordFile = "/run/agenix/hc-android-keystore-password";
  };

  evalServer = extraConfig:
    (nixpkgs.lib.nixosSystem {
      inherit system;
      modules = [
        module
        {
          system.stateVersion = "25.11";
          boot.loader.grub.enable = false;
          fileSystems."/" = {
            device = "/dev/disk/by-label/nixos";
            fsType = "ext4";
          };
          networking.hostName = "hc-server-test";
          security.acme = {
            acceptTerms = true;
            defaults.email = "admin@example.com";
          };
        }
        extraConfig
      ];
    }).config;

  full = evalServer {
    users.users.hey-computer.uid = 1000;
    services.hey-computer = {
      enable = true;
      vaultDir = "/var/lib/hey-computer/vault";
      memory = {
        file = "/run/agenix/hc-memory.md";
        extraFiles = ["/var/lib/hey-computer/state/memory.md"];
      };
      onFailureUnits = ["alert-unit-failed@%n.service"];
      environmentFiles = ["/run/agenix/hc-env"];
      extraServiceEnv = {
        RUST_LOG = "hey_computer=info";
      };
      mcp = {
        oauthTokensFile = "/var/lib/hey-computer/state/mcp_oauth_tokens.json";
        servers.demo = {
          command = "/bin/true";
          args = ["--stdio"];
          env = {
            PLAIN = "ok";
            API_TOKEN.file = "/run/agenix/demo-token";
          };
        };
      };
      googleWorkspace = {
        enable = true;
        package = stubGoogleWorkspace;
        accounts = ["alice@example.com"];
      };
      headlessKeyring = {
        enable = true;
        passwordFile = "/run/agenix/hc-keyring-password";
      };
      messengerBridge = {
        enable = true;
        package = stubBridge;
        extraBindReadOnlyPaths = ["/run/agenix/hc-wa-allow"];
        settings = {
          whatsapp.enabled = true;
          signal.enabled = true;
        };
      };
      obsidianSync = {
        enable = true;
        package = stubObsidianHeadless;
      };
      sandboxRunner = {
        enable = true;
        memoryHigh = "3G";
        memoryMax = "4.5G";
        cpuQuota = "150%";
        tasksMax = 512;
      };
      nginx = {
        enable = true;
        apiDomain = "api.hc.example.com";
        dashboardDomain = "hc.example.com";
        enableACME = true;
        rateLimitPerMin = 20;
      };
      inherit android;
      settings = {
        automation.base_url = "http://127.0.0.1:8765";
      };
    };
  };

  badBridgeWrite = evalServer {
    services.hey-computer = {
      enable = true;
      server = {
        rpId = "hc.example.com";
        rpOrigin = "https://hc.example.com";
      };
      messengerBridge = {
        enable = true;
        package = stubBridge;
        settings.read_only = false;
      };
    };
  };

  badSharedDomain = evalServer {
    services.hey-computer = {
      enable = true;
      nginx = {
        enable = true;
        apiDomain = "hc.example.com";
        dashboardDomain = "hc.example.com";
      };
    };
  };

  badKeyringNoPw = evalServer {
    services.hey-computer = {
      enable = true;
      server = {
        rpId = "hc.example.com";
        rpOrigin = "https://hc.example.com";
      };
      headlessKeyring.enable = true;
    };
  };

  badBridgeOverlapState = evalServer {
    services.hey-computer = {
      enable = true;
      server = {
        rpId = "hc.example.com";
        rpOrigin = "https://hc.example.com";
      };
      messengerBridge = {
        enable = true;
        package = stubBridge;
        stateDir = "/var/lib/hey-computer/state/bridge";
      };
    };
  };

  badObsidianOverlapState = evalServer {
    services.hey-computer = {
      enable = true;
      vaultDir = "/var/lib/hey-computer/vault";
      server = {
        rpId = "hc.example.com";
        rpOrigin = "https://hc.example.com";
      };
      obsidianSync = {
        enable = true;
        package = stubObsidianHeadless;
        stateDir = "/var/lib/hey-computer/state/obsidian";
      };
    };
  };

  customPki = evalServer {
    services.hey-computer = {
      enable = true;
      vaultDir = "/var/lib/hey-computer/vault";
      server = {
        pkiDir = "/var/lib/hey-computer-pki";
      };
      messengerBridge = {
        enable = true;
        package = stubBridge;
      };
      obsidianSync = {
        enable = true;
        package = stubObsidianHeadless;
      };
      sandboxRunner.enable = true;
      nginx = {
        enable = true;
        apiDomain = "api.hc.example.com";
        dashboardDomain = "hc.example.com";
      };
    };
  };

  unpinnedKeyring = evalServer {
    services.hey-computer = {
      enable = true;
      server = {
        rpId = "hc.example.com";
        rpOrigin = "https://hc.example.com";
      };
      headlessKeyring = {
        enable = true;
        passwordFile = "/run/agenix/hc-keyring-password";
      };
    };
  };

  # The message of the assertion that fails when the `android` options, or
  # those of nginx, are replaced by the given ones.
  androidFailures = {
    nginx ? {},
    android' ? {},
  }:
    lib.concatStringsSep "; " (failedAssertionsOf (evalServer {
      services.hey-computer = {
        enable = true;
        server = {
          rpId = "hc.example.com";
          rpOrigin = "https://hc.example.com";
        };
        nginx =
          {
            enable = true;
            apiDomain = "api.hc.example.com";
            dashboardDomain = "hc.example.com";
          }
          // nginx;
        android = android // android';
      };
    }));

  failedAssertionsOf = cfg: map (a: a.message) (lib.filter (a: !a.assertion) cfg.assertions);

  initPkiSvc = full.systemd.services.hey-computer-init-pki;
  keyringSvc = full.systemd.services.hey-computer-keyring;
  mainSvc = full.systemd.services.hey-computer;
  unpinnedKeyringSvc = unpinnedKeyring.systemd.services.hey-computer-keyring;
  unpinnedMainSvc = unpinnedKeyring.systemd.services.hey-computer;
  bridgeSvc = full.systemd.services.hey-computer-messenger-bridge;
  obsidianSvc = full.systemd.services.hey-computer-obsidian-sync;
  sandboxSvc = full.systemd.services.hc-sandbox-runner;
  sandboxSlice = full.systemd.slices.hc-sandbox;
  apkSvc = full.systemd.services.hey-computer-apk-sign;
  nginxSvc = full.systemd.services.nginx;
  apiVhost = full.services.nginx.virtualHosts."api.hc.example.com";
  dashVhost = full.services.nginx.virtualHosts."hc.example.com";

  pinnedKeyringUnit = pkgs.writeText "pinned-keyring.service" full.systemd.units."hey-computer-keyring.service".text;
  pinnedMainUnit = pkgs.writeText "pinned-main.service" full.systemd.units."hey-computer.service".text;
  unpinnedKeyringUnit = pkgs.writeText "unpinned-keyring.service" unpinnedKeyring.systemd.units."hey-computer-keyring.service".text;
  unpinnedMainUnit = pkgs.writeText "unpinned-main.service" unpinnedKeyring.systemd.units."hey-computer.service".text;

  configFile = lib.head mainSvc.restartTriggers;
  bridgeConfigFile = lib.head bridgeSvc.restartTriggers;
  package = full.services.hey-computer.package;

  evaluated = assert lib.assertMsg (failedAssertionsOf full == [])
  "full NixOS server config must pass all assertions, failed: ${lib.concatStringsSep "; " (failedAssertionsOf full)}";
  assert lib.assertMsg (lib.any (lib.hasSuffix "/skills/hosts") full.services.hey-computer.settings.instructions.skills)
  "the server links the hosts skill by default";
  assert lib.assertMsg (failedAssertionsOf customPki == [])
  "customPki NixOS server config must pass all assertions, failed: ${lib.concatStringsSep "; " (failedAssertionsOf customPki)}";
  assert lib.assertMsg (failedAssertionsOf unpinnedKeyring == [])
  "unpinnedKeyring NixOS server config must pass all assertions, failed: ${lib.concatStringsSep "; " (failedAssertionsOf unpinnedKeyring)}";
  assert lib.assertMsg (lib.any (lib.hasInfix "SEC-9") (failedAssertionsOf badBridgeWrite))
  "messengerBridge.settings.read_only = false must fail SEC-9 assertion";
  assert lib.assertMsg (lib.any (lib.hasInfix "distinct hostnames") (failedAssertionsOf badSharedDomain))
  "apiDomain == dashboardDomain must fail zero-shared-auth-surface assertion";
  assert lib.assertMsg (lib.any (lib.hasInfix "passwordFile") (failedAssertionsOf badKeyringNoPw))
  "headlessKeyring.enable without passwordFile must fail assertion";
  assert lib.assertMsg (lib.any (lib.hasInfix "messengerBridge.stateDir must not overlap") (failedAssertionsOf badBridgeOverlapState))
  "messengerBridge.stateDir overlapping stateDir must fail assertion";
  assert lib.assertMsg (lib.any (lib.hasInfix "obsidianSync.stateDir must not overlap") (failedAssertionsOf badObsidianOverlapState))
  "obsidianSync.stateDir overlapping stateDir must fail assertion";
  # tmpfiles.rules: always emit runtimeDir, pkiDir, googleWorkspace parent + credentialsDir, and obsidianSync.stateDir
  assert lib.assertMsg (
    lib.elem "d /run/hey-computer 0750 hey-computer hey-computer -" full.systemd.tmpfiles.rules
    && lib.elem "d /var/lib/hey-computer/state/pki 0700 hey-computer hey-computer -" full.systemd.tmpfiles.rules
    && lib.elem "d /var/lib/hey-computer/state/google-workspace-mcp 0700 hey-computer hey-computer -" full.systemd.tmpfiles.rules
    && lib.elem "d /var/lib/hey-computer/state/google-workspace-mcp/credentials 0700 hey-computer hey-computer -" full.systemd.tmpfiles.rules
    && lib.elem "d /var/lib/hey-computer/obsidian 0700 hey-computer hey-computer -" full.systemd.tmpfiles.rules
  )
  "systemd.tmpfiles.rules must always include /run/hey-computer, pkiDir, googleWorkspace parent + credentialsDir, and obsidianSync.stateDir";
  # Init PKI ordering, ReadWritePaths (including custom pkiDir), & export
  assert lib.assertMsg (
    initPkiSvc.serviceConfig.Type
    == "oneshot"
    && lib.elem "nginx.service" initPkiSvc.before
    && lib.elem "hey-computer.service" initPkiSvc.before
    && lib.elem "nginx.service" initPkiSvc.requiredBy
    && lib.elem "/var/lib/hey-computer/state/pki" initPkiSvc.serviceConfig.ReadWritePaths
    && lib.elem "/var/lib/hey-computer-pki" customPki.systemd.services.hey-computer-init-pki.serviceConfig.ReadWritePaths
    && lib.hasInfix "server init-pki --export-ca /var/lib/hey-computer-ca/ca.crt" initPkiSvc.serviceConfig.ExecStart
  )
  "hey-computer-init-pki.service must run oneshot Before=nginx.service, include pkiDir in ReadWritePaths, and export public ca.crt";
  # Headless keyring with pinned UID 1000 (never `%U`, which expands to PID 1 UID 0 in system units)
  assert lib.assertMsg (
    keyringSvc.serviceConfig.User
    == "hey-computer"
    && keyringSvc.serviceConfig.LoadCredential == "keyring_pw:/run/agenix/hc-keyring-password"
    && keyringSvc.serviceConfig.Restart == "always"
    && lib.elem "user@1000.service" keyringSvc.after
    && lib.elem "user@1000.service" keyringSvc.wants
    && lib.elem "DBUS_SESSION_BUS_ADDRESS=unix:path=/run/user/1000/bus" keyringSvc.serviceConfig.Environment
    && lib.elem "XDG_RUNTIME_DIR=/run/user/1000" keyringSvc.serviceConfig.Environment
    && lib.elem "-/run/user/1000" keyringSvc.serviceConfig.ReadWritePaths
    && !(lib.hasInfix "%U" full.systemd.units."hey-computer-keyring.service".text)
    && full.users.users.hey-computer.linger == true
  )
  "hey-computer-keyring.service with pinned uid=1000 must use /run/user/1000, user@1000.service ordering, Restart=always, LoadCredential, and zero %U";
  # Main server service with pinned UID 1000
  assert lib.assertMsg (
    mainSvc.serviceConfig.User
    == "hey-computer"
    && mainSvc.serviceConfig.NoNewPrivileges == true
    && mainSvc.serviceConfig.ProtectSystem == "strict"
    && mainSvc.serviceConfig.RuntimeDirectory == "hey-computer"
    && mainSvc.serviceConfig.RuntimeDirectoryPreserve == "yes"
    && lib.elem "DBUS_SESSION_BUS_ADDRESS=unix:path=/run/user/1000/bus" mainSvc.serviceConfig.Environment
    && lib.elem "XDG_RUNTIME_DIR=/run/user/1000" mainSvc.serviceConfig.Environment
    && lib.elem "-/run/user/1000" mainSvc.serviceConfig.ReadWritePaths
    && !(lib.hasInfix "%U" full.systemd.units."hey-computer.service".text)
    && mainSvc.onFailure == ["alert-unit-failed@%n.service"]
    && mainSvc.environment.HEY_COMPUTER_BRIDGE_SOCKET == "/run/hey-computer/bridge.sock"
    && mainSvc.environment.HEY_COMPUTER_BRIDGE_CONFIG == "/etc/hey-computer/bridge.toml"
    && lib.elem "hey-computer-init-pki.service" mainSvc.after
    && lib.elem "hey-computer-keyring.service" mainSvc.after
  )
  "hey-computer.service with pinned uid=1000 must enforce hardening, RuntimeDirectoryPreserve, /run/user/1000, bridge env vars, zero %U, dependencies, and onFailureUnits";
  # Unpinned UID fallback: resolves UID via ExecStart wrapper and uses -/run/user without %U
  assert lib.assertMsg (
    !(unpinnedKeyringSvc.serviceConfig ? Environment)
    && !(unpinnedMainSvc.serviceConfig ? Environment)
    && !(lib.any (lib.hasPrefix "user@") unpinnedKeyringSvc.after)
    && !(lib.any (lib.hasPrefix "user@") unpinnedKeyringSvc.wants)
    && lib.elem "-/run/user" unpinnedKeyringSvc.serviceConfig.ReadWritePaths
    && lib.elem "-/run/user" unpinnedMainSvc.serviceConfig.ReadWritePaths
    && !(lib.hasInfix "%U" unpinnedKeyring.systemd.units."hey-computer-keyring.service".text)
    && !(lib.hasInfix "%U" unpinnedKeyring.systemd.units."hey-computer.service".text)
  )
  "unpinned UID fallback must avoid %U, use -/run/user ReadWritePaths, omit static user@ ordering, and resolve UID inside ExecStart";
  # Bridge service hardening & isolation from stateDir / custom pkiDir
  assert lib.assertMsg (
    bridgeSvc.serviceConfig.NoNewPrivileges
    == true
    && bridgeSvc.serviceConfig.ProtectSystem == "strict"
    && bridgeSvc.serviceConfig.ProtectHome == "tmpfs"
    && bridgeSvc.serviceConfig.RuntimeDirectory == "hey-computer"
    && bridgeSvc.serviceConfig.RuntimeDirectoryPreserve == "yes"
    && lib.elem "/var/lib/hey-computer/state" bridgeSvc.serviceConfig.InaccessiblePaths
    && !(lib.elem "/var/lib/hey-computer/state/pki" bridgeSvc.serviceConfig.InaccessiblePaths)
    && lib.elem "/var/lib/hey-computer-pki" customPki.systemd.services.hey-computer-messenger-bridge.serviceConfig.InaccessiblePaths
    && full.environment.etc."hey-computer/bridge.toml".enable == true
    && full.environment.etc."hey-computer/bridge.toml".source == bridgeConfigFile
    && full.environment.etc."hey-computer/bridge.toml".mode == "0444"
    && lib.hasInfix "--socket /run/hey-computer/bridge.sock daemon" bridgeSvc.serviceConfig.ExecStart
  )
  "hey-computer-messenger-bridge.service must preserve runtimeDir, install /etc/hey-computer/bridge.toml (0444), isolate stateDir/pkiDir via InaccessiblePaths, and use configured socket";
  # Obsidian sync hardening & dedicated stateDir isolation
  assert lib.assertMsg (
    obsidianSvc.serviceConfig.User
    == "hey-computer"
    && obsidianSvc.serviceConfig.ProtectSystem == "strict"
    && obsidianSvc.environment.XDG_CONFIG_HOME == "/var/lib/hey-computer/obsidian/config"
    && obsidianSvc.environment.XDG_DATA_HOME == "/var/lib/hey-computer/obsidian/data"
    && obsidianSvc.serviceConfig.ReadWritePaths == ["/var/lib/hey-computer/vault" "/var/lib/hey-computer/obsidian"]
    && lib.elem "/var/lib/hey-computer/state" obsidianSvc.serviceConfig.InaccessiblePaths
    && !(lib.elem "/var/lib/hey-computer/state/pki" obsidianSvc.serviceConfig.InaccessiblePaths)
    && lib.elem "/var/lib/hey-computer-pki" customPki.systemd.services.hey-computer-obsidian-sync.serviceConfig.InaccessiblePaths
    && lib.hasInfix "ob sync --continuous" obsidianSvc.serviceConfig.ExecStart
  )
  "hey-computer-obsidian-sync.service must use isolated stateDir, isolate stateDir/pkiDir via InaccessiblePaths, and run ob sync --continuous";
  # Sandbox runner + slice (SEC-7)
  assert lib.assertMsg (
    sandboxSvc.serviceConfig.User
    == "hc-sandbox"
    && sandboxSvc.serviceConfig.Group == "hey-computer"
    && sandboxSvc.serviceConfig.Delegate == true
    && sandboxSvc.serviceConfig.Slice == "hc-sandbox.slice"
    && sandboxSvc.serviceConfig.NoNewPrivileges == true
    && sandboxSvc.serviceConfig.ProtectSystem == "strict"
    && sandboxSvc.serviceConfig.ProtectHome == true
    && lib.elem "/var/lib/hey-computer" sandboxSvc.serviceConfig.InaccessiblePaths
    && lib.elem "/var/lib/hey-computer/state" sandboxSvc.serviceConfig.InaccessiblePaths
    && lib.elem "/var/lib/hey-computer/state/pki" sandboxSvc.serviceConfig.InaccessiblePaths
    && lib.elem "-/run/agenix" sandboxSvc.serviceConfig.InaccessiblePaths
    && lib.elem "-/run/agenix.d" sandboxSvc.serviceConfig.InaccessiblePaths
    && lib.elem "-/run/secrets" sandboxSvc.serviceConfig.InaccessiblePaths
    && lib.elem "/var/lib/hey-computer/bridge" sandboxSvc.serviceConfig.InaccessiblePaths
    && lib.elem "-/var/lib/hey-computer/vault" sandboxSvc.serviceConfig.InaccessiblePaths
    && lib.elem "/var/lib/hey-computer/obsidian" sandboxSvc.serviceConfig.InaccessiblePaths
    && lib.elem "/var/lib/hey-computer-pki" customPki.systemd.services.hc-sandbox-runner.serviceConfig.InaccessiblePaths
    && sandboxSlice.sliceConfig.MemoryHigh == "3G"
    && sandboxSlice.sliceConfig.MemoryMax == "4.5G"
    && sandboxSlice.sliceConfig.CPUQuota == "150%"
    && sandboxSlice.sliceConfig.TasksMax == 512
  )
  "hc-sandbox-runner and hc-sandbox.slice must enforce SEC-7 delegation, ProtectHome, dynamic InaccessiblePaths, and cgroup caps";
  # Nginx dual-surface mTLS + Passkey config
  assert lib.assertMsg (
    full.services.nginx.sslProtocols
    == "TLSv1.3"
    && lib.hasInfix "limit_req_zone $binary_remote_addr zone=hc_auth:10m rate=20r/m;" full.services.nginx.appendHttpConfig
    && apiVhost.enableACME == true
    && apiVhost.forceSSL == true
    && lib.hasInfix "ssl_protocols TLSv1.3;" apiVhost.extraConfig
    && lib.hasInfix "client_max_body_size 25m;" apiVhost.extraConfig
    && lib.hasInfix "ssl_client_certificate /var/lib/hey-computer-ca/ca.crt;" apiVhost.extraConfig
    && lib.hasInfix "ssl_verify_client on;" apiVhost.extraConfig
    && lib.hasInfix "ssl_verify_depth 1;" apiVhost.extraConfig
    && lib.hasInfix "proxy_set_header X-Forwarded-For $remote_addr;" apiVhost.locations."/".extraConfig
    && !(lib.hasInfix "$proxy_add_x_forwarded_for" apiVhost.locations."/".extraConfig)
    && lib.hasInfix "proxy_set_header X-SSL-Client-Verify $ssl_client_verify;" apiVhost.locations."/".extraConfig
    && lib.hasInfix "proxy_set_header X-SSL-Client-Cert $ssl_client_escaped_cert;" apiVhost.locations."/".extraConfig
    && lib.hasInfix "proxy_read_timeout 3600s;" apiVhost.locations."= /v1/rpc".extraConfig
    && lib.hasInfix "proxy_buffering off;" apiVhost.locations."= /v1/rpc/ndjson".extraConfig
    && lib.hasInfix "proxy_cache off;" apiVhost.locations."= /v1/rpc/ndjson".extraConfig
    && lib.hasInfix "proxy_http_version 1.1;" apiVhost.locations."= /v1/rpc/ndjson".extraConfig
    && lib.hasInfix ''proxy_set_header Connection "";'' apiVhost.locations."= /v1/rpc/ndjson".extraConfig
    && lib.hasInfix "proxy_read_timeout 3600s;" apiVhost.locations."= /v1/rpc/ndjson".extraConfig
    && lib.hasInfix "proxy_read_timeout 3600s;" apiVhost.locations."= /v1/ws".extraConfig
    && lib.hasInfix "proxy_read_timeout 3600s;" apiVhost.locations."/v1/coding/".extraConfig
    && apiVhost.locations."= /v1/ws".proxyWebsockets == true
    && apiVhost.locations."/v1/coding/".proxyWebsockets == true
  )
  "api.hc.example.com Nginx vhost must enforce global TLS 1.3, 25m body limit, X-Forwarded-For=$remote_addr, mandatory mTLS, unbuffered NDJSON, and 3600s RPC/WS/PTY timeouts";
  assert lib.assertMsg (
    dashVhost.enableACME
    == true
    && dashVhost.forceSSL == true
    && lib.hasInfix "ssl_protocols TLSv1.3;" dashVhost.extraConfig
    && lib.hasInfix "client_max_body_size 25m;" dashVhost.extraConfig
    && lib.hasInfix "Strict-Transport-Security" dashVhost.extraConfig
    && lib.hasInfix "proxy_set_header X-Forwarded-For $remote_addr;" dashVhost.locations."/".extraConfig
    && !(lib.hasInfix "$proxy_add_x_forwarded_for" dashVhost.locations."/".extraConfig)
    && lib.hasInfix "limit_req zone=hc_auth burst=10 nodelay;" dashVhost.locations."/api/v1/auth/".extraConfig
    && lib.hasInfix "limit_req zone=hc_auth burst=10 nodelay;" dashVhost.locations."/api/v1/enroll".extraConfig
    && !(dashVhost.locations ? "= /api/v1/rpc")
    && !(dashVhost.locations ? "= /api/v1/rpc/ndjson")
    && !(dashVhost.locations ? "= /api/v1/ws")
    && !(dashVhost.locations ? "/api/v1/coding/")
    && lib.hasInfix "proxy_buffering off;" dashVhost.locations."~ ^/api/v1/integrations/(whatsapp|signal)/pair/stream$".extraConfig
    && lib.hasInfix "proxy_read_timeout 3600s;" dashVhost.locations."~ ^/api/v1/integrations/(whatsapp|signal)/pair/stream$".extraConfig
  )
  "hc.example.com Nginx vhost must enforce TLS 1.3, 25m body limit, X-Forwarded-For=$remote_addr, HSTS, auth rate-limiting, and unbuffered pairing SSE, with no RPC/WS/PTY locations";
  # Android app: options
  assert lib.assertMsg (androidFailures {} == "")
  "the android options of the check must pass all assertions, failed: ${androidFailures {}}";
  assert lib.assertMsg (lib.hasInfix "requires services.hey-computer.nginx.enable" (androidFailures {nginx.enable = false;}))
  "android.enable without nginx must fail assertion";
  assert lib.assertMsg (lib.hasInfix "derives it from the QR code" (androidFailures {nginx.apiDomain = "device.hc.example.com";}))
  "android.enable with an apiDomain the app cannot derive must fail assertion";
  assert lib.assertMsg (lib.all (certFingerprints: lib.hasInfix "certFingerprints must hold" (androidFailures {android' = {inherit certFingerprints;};}))
    [[] ["A1:A1"] [stubFingerprint "SHA256:${stubFingerprint}"]])
  "android.certFingerprints without a fingerprint, or with something else, must fail assertion";
  assert lib.assertMsg (lib.all (android': lib.hasInfix "outside the Nix store" (androidFailures {inherit android';})) [
    {keystoreFile = "${pkgs.emptyFile}";}
    {keystorePasswordFile = "${pkgs.emptyFile}";}
    {keystoreFile = "secrets/keystore";}
  ])
  "android key files in the Nix store must fail assertion";
  # Android app: the daemon can neither read the key nor replace the APK
  assert lib.assertMsg (
    !(lib.elem apkSvc.serviceConfig.User ["root" "hey-computer" "nginx" "hc-sandbox"])
    && full.users.users.${apkSvc.serviceConfig.User}.group == apkSvc.serviceConfig.Group
    && lib.all (u: u.name == apkSvc.serviceConfig.User || !(lib.elem apkSvc.serviceConfig.Group ([u.group] ++ u.extraGroups))) (lib.attrValues full.users.users)
    && full.users.groups.${apkSvc.serviceConfig.Group}.members == []
    && apkSvc.serviceConfig.StateDirectory == "hey-computer-apk"
    && apkSvc.serviceConfig.StateDirectoryMode == "0755"
    && !(lib.any (lib.hasInfix "hey-computer-apk") (full.systemd.tmpfiles.rules ++ mainSvc.serviceConfig.ReadWritePaths))
    && apkSvc.serviceConfig.LoadCredential == ["keystore:/run/agenix/hc-android-keystore" "keystore-password:/run/agenix/hc-android-keystore-password"]
    && lib.elem "/var/lib/hey-computer/state" apkSvc.serviceConfig.InaccessiblePaths
    && lib.elem "/var/lib/hey-computer/state/pki" apkSvc.serviceConfig.InaccessiblePaths
  )
  "hey-computer-apk-sign.service must run as a user of its own, whose group nobody else is in, and be the only writer of its directory";
  # Android app: a failure is reported and stops nothing else
  assert lib.assertMsg (
    apkSvc.onFailure
    == ["alert-unit-failed@%n.service"]
    && apkSvc.wantedBy == ["multi-user.target"]
    && !(apkSvc.unitConfig ? ConditionPathExists)
    && lib.all (l: l == []) [apkSvc.requiredBy apkSvc.before]
    && !(lib.any (lib.hasInfix "apk-sign") (lib.concatMap (svc: svc.after ++ svc.wants ++ svc.requires ++ svc.bindsTo) [nginxSvc mainSvc]))
  )
  "hey-computer-apk-sign.service must alert on failure, and neither nginx nor hey-computer.service may depend on it";
  # Android app: static locations
  assert lib.assertMsg (
    lib.all (
      name:
        dashVhost.locations.${name}.proxyPass
        == null
        && lib.all (header: lib.hasInfix header dashVhost.locations.${name}.extraConfig) [
          ''Strict-Transport-Security "max-age=63072000; includeSubDomains" always;''
          "X-Content-Type-Options nosniff always;"
          "Cache-Control no-cache always;"
        ]
    ) ["= /pair" "= /pair/hey-computer.apk" "= /pair/hey-computer.apk.sha256" "= /.well-known/assetlinks.json"]
    && lib.hasInfix "limit_req zone=hc_apk" dashVhost.locations."= /pair/hey-computer.apk".extraConfig
    && lib.hasInfix "zone=hc_apk:1m" full.services.nginx.appendHttpConfig
  )
  "the android locations must be served by nginx itself, with the headers a location drops from its server block";
  assert lib.assertMsg (
    !(lib.any (lib.hasInfix "/pair") (lib.remove "~ ^/api/v1/integrations/(whatsapp|signal)/pair/stream$" (lib.attrNames customPki.services.nginx.virtualHosts."hc.example.com".locations)))
    && !(customPki.services.nginx.virtualHosts."hc.example.com".locations ? "= /.well-known/assetlinks.json")
    && !(lib.hasInfix "hc_apk" customPki.services.nginx.appendHttpConfig)
    && !(customPki.systemd.services ? hey-computer-apk-sign)
    && !(customPki.users.users ? hc-apk-signer)
  )
  "without android.enable the server must have none of it"; true;
in
  assert evaluated;
    pkgs.runCommand "hey-computer-nixos-server-module-check" {
      nativeBuildInputs = [pkgs.jq] ++ lib.optionals testSigning [pkgs.apksigner pkgs.openssl];
    } ''
      set -euo pipefail
      # `set -e` ignores a failing `! command`.
      refuse() {
        if "$@"; then
          echo "must fail: $*" >&2
          exit 1
        fi
      }
      hc=${lib.getExe package}

      # Default server package is headless: provides hey-computer and hc-sandbox-runner without desktop viewer.
      test -x ${package}/bin/hey-computer
      test -x ${package}/bin/hc-sandbox-runner
      test ! -e ${package}/bin/hey-computer-viewer

      # Rendered systemd units contain zero %U specifiers.
      refuse grep -q '%U' ${pinnedKeyringUnit}
      refuse grep -q '%U' ${pinnedMainUnit}
      refuse grep -q '%U' ${unpinnedKeyringUnit}
      refuse grep -q '%U' ${unpinnedMainUnit}

      # Unpinned ExecStart wrappers resolve runtime UID via id -u and exec cleanly.
      grep -q 'id -u' ${unpinnedKeyringSvc.serviceConfig.ExecStart}
      grep -q 'export XDG_RUNTIME_DIR="/run/user/\$uid"' ${unpinnedKeyringSvc.serviceConfig.ExecStart}
      grep -q 'export DBUS_SESSION_BUS_ADDRESS="unix:path=/run/user/\$uid/bus"' ${unpinnedKeyringSvc.serviceConfig.ExecStart}
      grep -q 'exec .*gnome-keyring-daemon' ${unpinnedKeyringSvc.serviceConfig.ExecStart}

      grep -q 'id -u' ${unpinnedMainSvc.serviceConfig.ExecStart}
      grep -q 'export XDG_RUNTIME_DIR="/run/user/\$uid"' ${unpinnedMainSvc.serviceConfig.ExecStart}
      grep -q 'export DBUS_SESSION_BUS_ADDRESS="unix:path=/run/user/\$uid/bus"' ${unpinnedMainSvc.serviceConfig.ExecStart}
      grep -q 'exec .*hey-computer' ${unpinnedMainSvc.serviceConfig.ExecStart}

      # Generated server config.toml passes strict Rust validation.
      $hc --config ${configFile} debug config > /dev/null
      grep -qx 'enabled = true' ${configFile}
      grep -qx 'api_listen = "127.0.0.1:8443"' ${configFile}
      grep -qx 'dashboard_listen = "127.0.0.1:8444"' ${configFile}
      grep -qx 'trust_proxy_mtls_headers = true' ${configFile}
      grep -qx 'rp_id = "hc.example.com"' ${configFile}
      grep -qx 'rp_origin = "https://hc.example.com"' ${configFile}
      grep -qx 'memory_file = "/run/agenix/hc-memory.md"' ${configFile}
      grep -q 'API_TOKEN = "/run/agenix/demo-token"' ${configFile}

      # Generated bridge.toml strictly enforces read_only = true (SEC-9).
      grep -qx 'read_only = true' ${bridgeConfigFile}
      grep -qx 'state_dir = "/var/lib/hey-computer/bridge"' ${bridgeConfigFile}

      # Verify init-pki command works end-to-end against the generated config (overriding state dir into TMPDIR).
      mkdir -p "$TMPDIR/state" "$TMPDIR/public-ca"
      sed "s|/var/lib/hey-computer/state|$TMPDIR/state|g" ${configFile} > "$TMPDIR/server.toml"
      $hc --config "$TMPDIR/server.toml" server init-pki --export-ca "$TMPDIR/public-ca/ca.crt" > /dev/null
      grep -q 'BEGIN CERTIFICATE' "$TMPDIR/public-ca/ca.crt"
      refuse grep -q 'PRIVATE KEY' "$TMPDIR/public-ca/ca.crt"

      # Android reads the fingerprint in upper case with colons.
      jq -e '.[0].target.sha256_cert_fingerprints == ["${lib.concatStringsSep ":" (lib.genList (_: "A1") 32)}"]' \
        ${dashVhost.locations."= /.well-known/assetlinks.json".alias} > /dev/null

      # The download page has no script and loads nothing from elsewhere.
      refuse grep -qiE '<script|https?:|url\(|[[:space:]]on[a-z]+=' ${./pair.html}

      ${lib.optionalString testSigning ''
        # The signing script itself, with a key made here.
        export CREDENTIALS_DIRECTORY="$TMPDIR/credentials" STATE_DIRECTORY="$TMPDIR/apk"
        mkdir "$CREDENTIALS_DIRECTORY" "$STATE_DIRECTORY"
        apk="$STATE_DIRECTORY/hey-computer.apk"
        printf 'made-up passphrase' > "$CREDENTIALS_DIRECTORY/keystore-password"
        openssl req -x509 -newkey rsa:2048 -nodes -days 2 -subj /CN=stub -keyout key.pem -out cert.pem 2> /dev/null
        openssl pkcs12 -export -name heycomputer-dev -inkey key.pem -in cert.pem \
          -passout "file:$CREDENTIALS_DIRECTORY/keystore-password" -out "$CREDENTIALS_DIRECTORY/keystore"
        fingerprint="$(openssl x509 -in cert.pem -outform DER | sha256sum | cut -d ' ' -f 1)"
        sed "s/${lib.toLower stubFingerprint}/$fingerprint/" ${apkSvc.serviceConfig.ExecStart} > sign
        grep -q "$fingerprint" sign

        bash sign > log
        grep -qx "published, certificate SHA-256 $fingerprint" log
        test "$(wc -l < log)" = 1
        test "$(stat -c %a "$apk")" = 644
        apksigner verify "$apk"
        test "$(ls -A "$STATE_DIRECTORY")" = "$(printf 'hey-computer.apk\nhey-computer.apk.sha256')"
        test "$(stat -c %a "$apk.sha256")" = 644
        test "$(cat "$apk.sha256")" = "$(sha256sum "$apk" | cut -d ' ' -f 1)"

        # Phones compare hashes: signing the same APK again, as at every boot,
        # must not look like an update.
        cp "$apk.sha256" first.sha256
        bash sign > /dev/null
        cmp first.sha256 "$apk.sha256"

        # Another key and a wrong passphrase both leave the published file. By
        # inode, because signing the same APK again gives the same bytes.
        published="$(stat -c %i "$apk")"
        refuse bash ${apkSvc.serviceConfig.ExecStart} 2> log
        grep -q "not published: certificate SHA-256 '$fingerprint'" log
        echo wrong > "$CREDENTIALS_DIRECTORY/keystore-password"
        refuse bash sign 2> log
        grep -q 'password was incorrect' log
        test "$(stat -c %i "$apk")" = "$published"
        cmp first.sha256 "$apk.sha256"
        test "$(ls -A "$STATE_DIRECTORY")" = "$(printf 'hey-computer.apk\nhey-computer.apk.sha256')"
      ''}

      touch $out
    ''
