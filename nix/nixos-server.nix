# The NixOS server module: services.hey-computer.
#
# `self` is this flake (for default packages), `obsidian-skills` the pinned
# checkout of github:obsidianmd/obsidian-skills.
{
  self,
  obsidian-skills,
}: {
  config,
  lib,
  pkgs,
  ...
}: let
  inherit (lib) mkOption mkEnableOption mkIf mkDefault types literalExpression;

  cfg = config.services.hey-computer;
  tomlFormat = pkgs.formats.toml {};
  system = pkgs.stdenv.hostPlatform.system;

  effectiveVaultDir =
    if cfg.vaultDir != null
    then cfg.vaultDir
    else cfg.obsidianSync.vaultDir;

  # From obsidian-skills, the ones that require no npm tools. Not obsidian-cli:
  # it talks to a running Obsidian, and there is none on a server.
  obsidianSkillDirs =
    map (name: "${obsidian-skills}/plugins/obsidian/skills/${name}")
    ["obsidian-markdown" "obsidian-bases" "json-canvas"];

  skillDirs =
    lib.optionals cfg.skills.enable (
      [
        "${cfg.package}/share/hey-computer/skills/hosts"
        "${cfg.package}/share/hey-computer/skills/phone"
        "${cfg.package}/share/hey-computer/skills/recall"
        "${cfg.package}/share/hey-computer/skills/schedule"
        "${cfg.package}/share/hey-computer/skills/day-plan"
        "${cfg.package}/share/hey-computer/skills/defuddle"
        "${cfg.package}/share/hey-computer/skills/projects"
        "${cfg.package}/share/hey-computer/skills/coding"
      ]
      ++ lib.optionals cfg.messengerBridge.enable ["${cfg.package}/share/hey-computer/skills/messenger"]
      ++ lib.optionals (effectiveVaultDir != null) obsidianSkillDirs
    )
    ++ map toString cfg.skills.extra;

  # Translate services.hey-computer.mcp.servers into settings.mcp.<name>,
  # routing `{ file = "/abs/path"; }` entries into env_files / header_files so
  # secrets never land in config.toml or /nix/store (SEC-10).
  translateMcpKv = attrs: let
    entries =
      if builtins.isAttrs attrs
      then attrs
      else {};
  in {
    inline = lib.filterAttrs (_: v: builtins.isString v) entries;
    files = lib.mapAttrs (_: v: toString v.file) (
      lib.filterAttrs (
        _: v:
          builtins.isAttrs v
          && v ? file
          && (builtins.isString v.file || builtins.isPath v.file)
      )
      entries
    );
  };

  translateMcpOauth = raw: let
    oauth =
      if builtins.isAttrs raw
      then raw
      else {};
    clientId = oauth.clientId or (oauth.client_id or null);
    rawSecret = oauth.clientSecret or (oauth.client_secret or null);
    rawSecretFile = oauth.clientSecretFile or (oauth.client_secret_file or null);
    secretIsFileRef =
      builtins.isAttrs rawSecret
      && rawSecret ? file
      && (builtins.isString rawSecret.file || builtins.isPath rawSecret.file);
    secretFile =
      if rawSecretFile != null && (builtins.isString rawSecretFile || builtins.isPath rawSecretFile)
      then toString rawSecretFile
      else if secretIsFileRef
      then toString rawSecret.file
      else null;
    secretInline =
      if builtins.isString rawSecret && rawSecret != ""
      then rawSecret
      else null;
  in
    lib.optionalAttrs (builtins.isString clientId && clientId != "") {
      client_id = clientId;
    }
    // lib.optionalAttrs (secretInline != null) {
      client_secret = secretInline;
    }
    // lib.optionalAttrs (secretFile != null) {
      client_secret_file = secretFile;
    };

  translatedMcpServers =
    lib.mapAttrs (
      _: server: let
        envSplit = translateMcpKv (server.env or null);
        headerSplit = translateMcpKv (server.headers or null);
        oauthCfg = translateMcpOauth (server.oauth or null);
        command = server.command or null;
        args = server.args or null;
        url = server.url or null;
        transport = server.transport or null;
        disabled = server.disabled or null;
        enabledOpt = server.enabled or null;
        icon = server.icon or null;
        toolIcons = server.toolIcons or (server.tool_icons or null);
        enabled =
          if builtins.isBool disabled
          then !disabled
          else if builtins.isBool enabledOpt
          then enabledOpt
          else true;
      in
        {inherit enabled;}
        // lib.optionalAttrs (builtins.isString command && command != "") {
          inherit command;
        }
        // lib.optionalAttrs (builtins.isList args && args != []) {
          inherit args;
        }
        // lib.optionalAttrs (envSplit.inline != {}) {
          env = envSplit.inline;
        }
        // lib.optionalAttrs (envSplit.files != {}) {
          env_files = envSplit.files;
        }
        // lib.optionalAttrs (builtins.isString url && url != "") {
          inherit url;
        }
        // lib.optionalAttrs (builtins.isString transport && transport != "") {
          inherit transport;
        }
        // lib.optionalAttrs (headerSplit.inline != {}) {
          headers = headerSplit.inline;
        }
        // lib.optionalAttrs (headerSplit.files != {}) {
          header_files = headerSplit.files;
        }
        // lib.optionalAttrs (oauthCfg != {}) {
          oauth = oauthCfg;
        }
        // lib.optionalAttrs (builtins.isString icon) {
          inherit icon;
        }
        // lib.optionalAttrs (builtins.isAttrs toolIcons && toolIcons != {}) {
          tool_icons = toolIcons;
        }
    )
    cfg.mcp.servers;

  parseCpuQuotaPercent = raw: let
    stripped = lib.removeSuffix "%" raw;
    parsed = builtins.tryEval (lib.toInt stripped);
  in
    if parsed.success && parsed.value >= 10 && parsed.value <= 1600
    then parsed.value
    else 150;

  serverBasics = with pkgs; [
    bashInteractive
    coreutils
    diffutils
    findutils
    gawk
    git
    gnugrep
    gnused
    jq
    openssh
    procps
    ripgrep
    curl
    util-linux
  ];

  servicePath =
    [cfg.package]
    ++ lib.optional cfg.messengerBridge.enable cfg.messengerBridge.package
    ++ lib.optional (cfg.obsidianSync.enable && cfg.obsidianSync.package != null) cfg.obsidianSync.package
    ++ lib.optional cfg.sandboxRunner.enable pkgs.bubblewrap
    ++ cfg.extraPackages
    ++ serverBasics;

  # Validate generated server config.toml at build time via `hey-computer debug config`.
  checkedConfig = settings: let
    toml = tomlFormat.generate "hey-computer-server-config.toml" settings;
  in
    pkgs.runCommand "hey-computer-server-config.toml" {} ''
      ${lib.getExe cfg.package} --config ${toml} debug config > /dev/null
      cp ${toml} $out
    '';

  configFile = checkedConfig cfg.settings;

  # Strictly enforce `read_only = true` in bridge.toml (SEC-9).
  bridgeSettings =
    (lib.recursiveUpdate {
        state_dir = cfg.messengerBridge.stateDir;
      }
      cfg.messengerBridge.settings)
    // {
      read_only = true;
    };

  bridgeConfigFile = tomlFormat.generate "hey-computer-bridge.toml" bridgeSettings;

  # In systemd *system* units, `%U` expands to PID 1's UID (`0`), not `User=`.
  # Prefer the configured numeric UID when pinned on `users.users.<user>.uid`;
  # otherwise resolve `$(id -u)` at runtime inside the ExecStart wrapper.
  userUid = (config.users.users.${cfg.user} or {}).uid or null;
  userRuntimeDir =
    if userUid != null
    then "/run/user/${toString userUid}"
    else null;
  userRuntimeReadWritePath =
    if userRuntimeDir != null
    then "-${userRuntimeDir}"
    else "-/run/user";
  userDbusEnv = lib.optionals (userRuntimeDir != null) [
    "DBUS_SESSION_BUS_ADDRESS=unix:path=${userRuntimeDir}/bus"
    "XDG_RUNTIME_DIR=${userRuntimeDir}"
  ];

  keyringUnlockScript = pkgs.writeShellScript "hey-computer-keyring-unlock" ''
    set -euo pipefail
    ${lib.optionalString (userRuntimeDir == null) ''
      uid="$(${pkgs.coreutils}/bin/id -u)"
      export XDG_RUNTIME_DIR="/run/user/$uid"
      export DBUS_SESSION_BUS_ADDRESS="unix:path=/run/user/$uid/bus"
    ''}
    if [ ! -d "$XDG_RUNTIME_DIR" ]; then
      echo "hey-computer-keyring: runtime directory $XDG_RUNTIME_DIR does not exist" >&2
      exit 1
    fi
    if [ ! -S "$XDG_RUNTIME_DIR/bus" ]; then
      echo "hey-computer-keyring: user session D-Bus socket $XDG_RUNTIME_DIR/bus does not exist" >&2
      exit 1
    fi
    exec ${pkgs.gnome-keyring}/bin/gnome-keyring-daemon \
      --replace \
      --unlock \
      --foreground \
      --components=secrets \
      < "$CREDENTIALS_DIRECTORY/keyring_pw"
  '';

  mainDaemonStartScript = pkgs.writeShellScript "hey-computer-server-start" ''
    set -euo pipefail
    uid="$(${pkgs.coreutils}/bin/id -u)"
    export XDG_RUNTIME_DIR="/run/user/$uid"
    export DBUS_SESSION_BUS_ADDRESS="unix:path=/run/user/$uid/bus"
    exec ${lib.getExe cfg.package} --config ${configFile} --socket ${cfg.runtimeDir}/hey-computer.sock daemon
  '';

  mainDaemonExecStart =
    if cfg.headlessKeyring.enable && userRuntimeDir == null
    then "${mainDaemonStartScript}"
    else "${lib.getExe cfg.package} --config ${configFile} --socket ${cfg.runtimeDir}/hey-computer.sock daemon";

  publicCaDir = builtins.dirOf cfg.server.publicCaCertPath;

  stripTrailingSlashes = p: let
    trimmed = lib.removeSuffix "/" p;
  in
    if trimmed == "" || trimmed == p
    then p
    else stripTrailingSlashes trimmed;

  pathsOverlap = a: b: let
    na = stripTrailingSlashes a;
    nb = stripTrailingSlashes b;
  in
    na
    == nb
    || na == "/"
    || nb == "/"
    || lib.hasPrefix "${na}/" nb
    || lib.hasPrefix "${nb}/" na;

  apiProxyHeaders = ''
    proxy_set_header Host $host;
    proxy_set_header X-Real-IP $remote_addr;
    proxy_set_header X-Forwarded-For $remote_addr;
    proxy_set_header X-Forwarded-Proto $scheme;
    proxy_set_header X-SSL-Client-Verify $ssl_client_verify;
    proxy_set_header X-SSL-Client-Cert $ssl_client_escaped_cert;
  '';

  dashboardProxyHeaders = ''
    proxy_set_header Host $host;
    proxy_set_header X-Real-IP $remote_addr;
    proxy_set_header X-Forwarded-For $remote_addr;
    proxy_set_header X-Forwarded-Proto $scheme;
    proxy_set_header X-SSL-Client-Verify "";
    proxy_set_header X-SSL-Client-Cert "";
  '';

  # The Android app: `/pair`, what it links to and what installed apps update
  # themselves from. nginx serves these files by itself, so none of it can reach
  # the daemon or its cookies.
  apkUser = "hc-apk-signer";
  apkDir = "/var/lib/hey-computer-apk";

  # `apksigner` prints lower case without colons, Android's assetlinks.json
  # wants upper case with them.
  apkFingerprints = map (fp: lib.toLower (lib.replaceStrings [":"] [""] fp)) cfg.android.certFingerprints;
  assetlinksFile = pkgs.writeText "assetlinks.json" (builtins.toJSON [
    {
      relation = ["delegate_permission/common.handle_all_urls"];
      target = {
        namespace = "android_app";
        package_name = "io.github.m4r1vs.heycomputer";
        sha256_cert_fingerprints =
          map (fp: lib.toUpper (lib.concatStringsSep ":" (lib.genList (i: lib.substring (2 * i) 2 fp) 32)))
          apkFingerprints;
      };
    }
  ]);

  pairPageStyleHash = builtins.convertHash {
    hash = builtins.hashString "sha256" (
      lib.head (lib.splitString "</style>" (lib.elemAt (lib.splitString "<style>" (builtins.readFile ./pair.html)) 1))
    );
    hashAlgo = "sha256";
    toHashFormat = "base64";
  };

  # An `add_header` in a location drops those of the server block, and these
  # locations bypass the daemon, which sets the rest.
  staticHeaders = ''
    add_header Strict-Transport-Security "max-age=63072000; includeSubDomains" always;
    add_header X-Content-Type-Options nosniff always;
    add_header X-Frame-Options DENY always;
    add_header Referrer-Policy no-referrer always;
    add_header Cache-Control no-cache always;
  '';

  apkSignScript = pkgs.writeShellScript "hey-computer-apk-sign" ''
    set -euo pipefail

    # Next to the target, so that publishing is a rename: whoever downloads
    # gets the old file or the new one, and a failure leaves the old one.
    work="$STATE_DIRECTORY/.work"
    rm -rf "$work"
    trap 'rm -rf "$work"' EXIT
    mkdir -m 0700 "$work"

    apksigner sign \
      --ks "$CREDENTIALS_DIRECTORY/keystore" \
      --ks-type PKCS12 \
      --ks-key-alias heycomputer-dev \
      --ks-pass "file:$CREDENTIALS_DIRECTORY/keystore-password" \
      --v1-signing-enabled false \
      --v2-signing-enabled true \
      --v3-signing-enabled true \
      --out "$work/hey-computer.apk" \
      ${lib.escapeShellArg "${cfg.android.apk}"}

    digest="$(apksigner verify --print-certs "$work/hey-computer.apk" \
      | sed -n 's/^.* certificate SHA-256 digest: //p' | sort -u)"
    # Android refuses an update from another key, and assetlinks.json names
    # these. No digest and more than one do not match either.
    case ${lib.escapeShellArg " ${lib.concatStringsSep " " apkFingerprints} "} in
      *" $digest "*) ;;
      *)
        echo "not published: certificate SHA-256 '$digest' is not in certFingerprints" >&2
        exit 1
        ;;
    esac

    # What the installed app compares itself with. After the APK: a phone that
    # reads the old hash in between sees no update yet, or refuses the download
    # and tries again.
    sha256sum < "$work/hey-computer.apk" | cut -d ' ' -f 1 > "$work/hey-computer.apk.sha256"

    chmod 0644 "$work/hey-computer.apk" "$work/hey-computer.apk.sha256"
    mv -T "$work/hey-computer.apk" "$STATE_DIRECTORY/hey-computer.apk"
    mv -T "$work/hey-computer.apk.sha256" "$STATE_DIRECTORY/hey-computer.apk.sha256"
    echo "published, certificate SHA-256 $digest"
  '';

  apiUpstream = "http://${cfg.server.apiListen}";
  dashboardUpstream = "http://${cfg.server.dashboardListen}";
in {
  options.services.hey-computer = {
    enable = mkEnableOption "centralized hey-computer HTTPS/WSS server daemon";

    package = mkOption {
      type = types.package;
      default = self.packages.${system}.server;
      defaultText = literalExpression "hey-computer.packages.\${system}.server";
      description = "The hey-computer server package (providing `hey-computer` and `hc-sandbox-runner`).";
    };

    user = mkOption {
      type = types.str;
      default = "hey-computer";
      description = "Dedicated system user running the hey-computer server daemon.";
    };

    group = mkOption {
      type = types.str;
      default = "hey-computer";
      description = "Dedicated system group for hey-computer services and controlled runner/caller sockets.";
    };

    stateDir = mkOption {
      type = types.str;
      default = "/var/lib/hey-computer/state";
      description = "Private `0700` state directory holding SQLite WAL DB, private CA, and agent workspaces.";
    };

    runtimeDir = mkOption {
      type = types.str;
      default = "/run/hey-computer";
      description = "Runtime directory for `hey-computer.sock`, `bridge.sock`, `caller.sock`, and `active-work.lock`.";
    };

    vaultDir = mkOption {
      type = types.nullOr types.str;
      default = null;
      example = "/var/lib/hey-computer/vault";
      description = "Optional Obsidian vault directory accessible to the server agent (`instructions.vault`).";
    };

    extraPackages = mkOption {
      type = types.listOf types.package;
      default = [];
      description = "Additional packages placed on the hey-computer server and sandbox runner `PATH` (e.g. `agy`, `claude-agent-acp`).";
    };

    environmentFiles = mkOption {
      type = types.listOf (types.either types.path types.str);
      default = [];
      example = ["/run/agenix/hey-computer-env"];
      description = "Optional runtime systemd `EnvironmentFile` paths loaded by `hey-computer.service` (never copied into `/nix/store`).";
    };

    extraServiceEnv = mkOption {
      type = types.attrsOf types.str;
      default = {};
      description = "Additional non-secret environment variables set on `hey-computer.service`.";
    };

    onFailureUnits = mkOption {
      type = types.listOf types.str;
      default = [];
      example = ["alert-unit-failed@%n.service"];
      description = "Systemd `OnFailure=` units wired onto all hey-computer server services for off-host failure alerting.";
    };

    skills = {
      enable = mkOption {
        type = types.bool;
        default = true;
        description = "Link bundled server-relevant skills and (when a vault is configured) `obsidian-skills`.";
      };

      extra = mkOption {
        type = types.listOf (types.either types.path types.str);
        default = [];
        description = "Additional skill directories added to `instructions.skills`.";
      };
    };

    memory = {
      file = mkOption {
        type = types.nullOr types.str;
        default = null;
        example = "/run/agenix/hey-computer-memory.md";
        description = "Optional runtime path to the primary Markdown memory file (`instructions.memory_file`; never copied into `/nix/store`).";
      };

      extraFiles = mkOption {
        type = types.listOf types.str;
        default = [];
        example = ["/var/lib/hey-computer/state/memory.md"];
        description = "Additional runtime Markdown memory file paths (`instructions.memory_files`; never copied into `/nix/store`).";
      };
    };

    mcp = {
      servers = mkOption {
        type = types.attrsOf (types.attrsOf types.anything);
        default = {};
        description = ''
          MCP servers lowered into `settings.mcp.<name>`. File-backed secret
          entries (`{ file = "/run/agenix/..."; }`) are lowered to `env_files`,
          `header_files`, and `oauth.client_secret_file` so secrets never enter
          `/nix/store` (`SEC-10`).
        '';
      };

      oauthTokensFile = mkOption {
        type = types.nullOr types.str;
        default = null;
        description = "Optional runtime path to `mcp_oauth_tokens.json` (`agent.mcp_oauth_tokens_file`).";
      };
    };

    googleWorkspace = {
      enable = mkEnableOption "Google Workspace MCP server (`google-workspace`) on the server";

      package = mkOption {
        type = types.nullOr types.package;
        default = pkgs.google-workspace-mcp or null;
        defaultText = literalExpression "pkgs.google-workspace-mcp or null";
        description = "The `google-workspace-mcp` package providing `workspace-mcp`.";
      };

      tools = mkOption {
        type = types.listOf types.str;
        default = ["gmail" "calendar" "contacts" "drive" "tasks"];
        description = "Google Workspace services registered on startup (`--tools`).";
      };

      toolTier = mkOption {
        type = types.enum ["core" "extended" "complete"];
        default = "complete";
        description = "Progressive tool tier (`--tool-tier`) exposed by `google-workspace-mcp`.";
      };

      disabledTools = mkOption {
        type = types.listOf types.str;
        default = [];
        description = "Optional subtractive list of tool names to disable via `--disabled-tools`.";
      };

      permissions = mkOption {
        type = types.listOf types.str;
        default = [];
        description = "Optional granular `service:level` specs passed via `--permissions`.";
      };

      singleUser = mkOption {
        type = types.bool;
        default = true;
        description = "Run in single-user mode (`--single-user`).";
      };

      port = mkOption {
        type = types.port;
        default = 18765;
        description = "Loopback port used by `google-workspace-mcp` (`WORKSPACE_MCP_PORT`).";
      };

      credentialsDir = mkOption {
        type = types.str;
        default = "${cfg.stateDir}/google-workspace-mcp/credentials";
        defaultText = literalExpression ''"''${config.services.hey-computer.stateDir}/google-workspace-mcp/credentials"'';
        description = "Private `0700` directory storing OAuth credentials outside `/nix/store`.";
      };

      clientSecretFile = mkOption {
        type = types.str;
        default = "${cfg.stateDir}/google-workspace-mcp/client_secret.json";
        defaultText = literalExpression ''"''${config.services.hey-computer.stateDir}/google-workspace-mcp/client_secret.json"'';
        description = "Runtime path to the Google OAuth Desktop client JSON file.";
      };

      accounts = mkOption {
        type = types.listOf types.str;
        default = [];
        example = ["alice@example.com"];
        description = "Google account emails expected to be used with `google-workspace`.";
      };
    };

    settings = mkOption {
      type = types.submodule {freeformType = tomlFormat.type;};
      default = {};
      description = ''
        Freeform `config.toml` merged with generated `[server]`, `[messenger]`,
        `[coding.sandbox]`, `[instructions]`, and `[mcp]` defaults. Validated
        at build time via `hey-computer --config <file> debug config`.
        Never put inline secrets here (`SEC-10`).
      '';
    };

    server = {
      apiListen = mkOption {
        type = types.str;
        default = "127.0.0.1:8443";
        description = "Loopback address for the mandatory-mTLS API listener (`server.api_listen`).";
      };

      dashboardListen = mkOption {
        type = types.str;
        default = "127.0.0.1:8444";
        description = "Loopback address for the Passkey-gated web dashboard listener (`server.dashboard_listen`).";
      };

      trustProxyMtlsHeaders = mkOption {
        type = types.bool;
        default = true;
        description = "Trust `X-SSL-Client-Verify` / `X-SSL-Client-Cert` from loopback Nginx (`server.trust_proxy_mtls_headers`).";
      };

      rpId = mkOption {
        type = types.str;
        default =
          if cfg.nginx.enable && cfg.nginx.dashboardDomain != ""
          then cfg.nginx.dashboardDomain
          else "";
        defaultText = literalExpression ''if config.services.hey-computer.nginx.enable then config.services.hey-computer.nginx.dashboardDomain else ""'';
        description = "WebAuthn Relying Party ID (`server.rp_id`, e.g. `hc.example.com`).";
      };

      rpOrigin = mkOption {
        type = types.str;
        default =
          if cfg.server.rpId != ""
          then "https://${cfg.server.rpId}"
          else "";
        defaultText = literalExpression ''if config.services.hey-computer.server.rpId != "" then "https://''${config.services.hey-computer.server.rpId}" else ""'';
        description = "WebAuthn Relying Party origin URL (`server.rp_origin`, e.g. `https://hc.example.com`).";
      };

      rpName = mkOption {
        type = types.str;
        default = "Hey Computer";
        description = "WebAuthn Relying Party display name (`server.rp_name`).";
      };

      pkiDir = mkOption {
        type = types.str;
        default = "${cfg.stateDir}/pki";
        defaultText = literalExpression ''"''${config.services.hey-computer.stateDir}/pki"'';
        description = "Private `0700` directory storing `ca.key` (`0600`) and `ca.crt` (`0644`).";
      };

      publicCaCertPath = mkOption {
        type = types.str;
        default = "/var/lib/hey-computer-ca/ca.crt";
        description = "World-readable exported public CA certificate path (`0644`, never `ca.key`) consumed by Nginx `ssl_client_certificate`.";
      };
    };

    headlessKeyring = {
      enable = mkEnableOption "boot-unlocked headless `gnome-keyring-daemon` for human OAuth `agy acp` (SEC-8)";

      passwordFile = mkOption {
        type = types.nullOr types.str;
        default = null;
        example = "/run/agenix/hc-keyring-password";
        description = "Root-owned secret path loaded via systemd `LoadCredential=keyring_pw:<path>` to unlock `gnome-keyring-daemon` at boot.";
      };
    };

    messengerBridge = {
      enable = mkEnableOption "server-side strictly read-only WhatsApp & Signal messenger bridge (`SEC-9`)";

      package = mkOption {
        type = types.package;
        default = self.packages.${system}.messenger-bridge;
        defaultText = literalExpression "hey-computer.packages.\${system}.messenger-bridge";
        description = "The `hey-computer-messenger-bridge` package.";
      };

      stateDir = mkOption {
        type = types.str;
        default = "/var/lib/hey-computer/bridge";
        description = "Private `0700` directory holding linked-device bridge state.";
      };

      socketPath = mkOption {
        type = types.str;
        default = "${cfg.runtimeDir}/bridge.sock";
        defaultText = literalExpression ''"''${config.services.hey-computer.runtimeDir}/bridge.sock"'';
        description = "Unix domain socket path exposed by `hey-computer-messenger-bridge`.";
      };

      settings = mkOption {
        type = types.submodule {freeformType = tomlFormat.type;};
        default = {};
        description = "Bridge TOML settings (`read_only = true` is strictly enforced via assertion and forced override — `SEC-9`).";
      };

      extraBindReadOnlyPaths = mkOption {
        type = types.listOf types.str;
        default = [];
        example = ["/run/agenix/hc-whatsapp-allowlist" "/run/agenix/hc-signal-account"];
        description = "Additional read-only secret/allowlist files exposed to `hey-computer-messenger-bridge.service`.";
      };
    };

    obsidianSync = {
      enable = mkEnableOption "continuous bidirectional Obsidian vault sync (`ob sync --continuous`)";

      package = mkOption {
        type = types.nullOr types.package;
        default = pkgs.obsidian-headless or null;
        defaultText = literalExpression "pkgs.obsidian-headless or null";
        description = "Package providing the `ob` CLI (`obsidian-headless`).";
      };

      vaultDir = mkOption {
        type = types.nullOr types.str;
        default = cfg.vaultDir;
        defaultText = literalExpression "config.services.hey-computer.vaultDir";
        description = "Obsidian vault directory synced continuously by `ob sync --continuous`.";
      };

      stateDir = mkOption {
        type = types.str;
        default = "/var/lib/hey-computer/obsidian";
        description = "Private `0700` directory holding `obsidian-headless` XDG config/data outside `stateDir`.";
      };
    };

    sandboxRunner = {
      enable = mkEnableOption "unprivileged `hc-sandbox-runner` daemon and dedicated cgroups v2 slice (`SEC-7`)";

      user = mkOption {
        type = types.str;
        default = "hc-sandbox";
        description = "Dedicated unprivileged system user running coding sandboxes.";
      };

      group = mkOption {
        type = types.str;
        default = "hc-sandbox";
        description = "Primary group of `sandboxRunner.user`.";
      };

      stateRoot = mkOption {
        type = types.str;
        default = "/var/lib/hc-sandboxes";
        description = "Dedicated `0700` root directory for sandbox git mirrors, worktrees, and ephemeral secrets (must not overlap `/var/lib/hey-computer`).";
      };

      socketPath = mkOption {
        type = types.str;
        default = "/run/hc-sandbox-runner/runner.sock";
        description = "Typed control Unix socket (`0660`) exposed by `hc-sandbox-runner`.";
      };

      sliceName = mkOption {
        type = types.str;
        default = "hc-sandbox";
        description = "Systemd cgroups v2 slice name enforcing coding sandbox resource limits.";
      };

      memoryHigh = mkOption {
        type = types.str;
        default = "3G";
        description = "Soft memory throttle (`MemoryHigh`) for the coding sandbox slice.";
      };

      memoryMax = mkOption {
        type = types.str;
        default = "4.5G";
        description = "Hard memory ceiling (`MemoryMax`) for the coding sandbox slice.";
      };

      cpuQuota = mkOption {
        type = types.str;
        default = "150%";
        description = "CPU quota (`CPUQuota`) for the coding sandbox slice.";
      };

      tasksMax = mkOption {
        type = types.ints.positive;
        default = 512;
        description = "Maximum tasks/PIDs (`TasksMax`) for the coding sandbox slice.";
      };
    };

    nginx = {
      enable = mkEnableOption "dual-surface TLS 1.3 Nginx reverse proxy (`apiDomain` mTLS + `dashboardDomain` Passkeys)";

      apiDomain = mkOption {
        type = types.str;
        default = "";
        example = "api.hc.example.com";
        description = "Public hostname for the mandatory-mTLS API surface (`SEC-1`).";
      };

      dashboardDomain = mkOption {
        type = types.str;
        default = "";
        example = "hc.example.com";
        description = "Public hostname for the Passkey-gated web dashboard (`SEC-2`).";
      };

      enableACME = mkOption {
        type = types.bool;
        default = true;
        description = "Request Let's Encrypt certificates via NixOS ACME for both domains.";
      };

      rateLimitPerMin = mkOption {
        type = types.ints.positive;
        default = 20;
        description = "Per-IP requests/minute rate limit applied to `/api/v1/auth/` and `/api/v1/enroll`.";
      };

      extraApiConfig = mkOption {
        type = types.lines;
        default = "";
        description = "Extra Nginx server-block directives appended to `virtualHosts.<apiDomain>`.";
      };

      extraDashboardConfig = mkOption {
        type = types.lines;
        default = "";
        description = "Extra Nginx server-block directives appended to `virtualHosts.<dashboardDomain>`.";
      };
    };

    android = {
      enable = mkEnableOption "the Android app on the dashboard domain: signing it on this host, its download page `/pair`, the updates that installed apps fetch by themselves, and the App Link that opens the dashboard's QR code in the app";

      apk = mkOption {
        type = types.path;
        example = literalExpression ''"''${hey-computer-android}/hey-computer-release-unsigned.apk"'';
        description = "The unsigned APK, a file in the Nix store. It is signed again whenever this path changes, and enrolled phones then install it.";
      };

      certFingerprints = mkOption {
        type = types.listOf types.str;
        default = [];
        description = ''
          SHA-256 fingerprints of the signing certificate, with or without colons (public; `android-keystore-init` prints it).
          They go into `/.well-known/assetlinks.json`, and an APK signed with any other key is not published.
        '';
      };

      keystoreFile = mkOption {
        type = types.str;
        example = "/run/agenix/hc-android-keystore";
        description = ''
          Runtime path to the PKCS#12 keystore with the key `heycomputer-dev`, loaded with systemd's `LoadCredential`.
          Must belong to root with mode `0400`: whoever can read it can sign updates of the app.
        '';
      };

      keystorePasswordFile = mkOption {
        type = types.str;
        example = "/run/agenix/hc-android-keystore-password";
        description = "Runtime path to the keystore's passphrase, loaded and to be protected like `keystoreFile`.";
      };
    };
  };

  config = mkIf cfg.enable {
    assertions = [
      {
        assertion = !cfg.googleWorkspace.enable || cfg.googleWorkspace.package != null;
        message = "services.hey-computer.googleWorkspace.enable requires services.hey-computer.googleWorkspace.package to be non-null.";
      }
      {
        assertion = !cfg.headlessKeyring.enable || (cfg.headlessKeyring.passwordFile != null && cfg.headlessKeyring.passwordFile != "");
        message = "services.hey-computer.headlessKeyring.enable requires services.hey-computer.headlessKeyring.passwordFile to be set.";
      }
      {
        assertion = !cfg.messengerBridge.enable || ((cfg.messengerBridge.settings.read_only or true) == true);
        message = "services.hey-computer.messengerBridge.settings.read_only must remain true (SEC-9).";
      }
      {
        assertion = !cfg.messengerBridge.enable || !(pathsOverlap cfg.messengerBridge.stateDir cfg.stateDir);
        message = "services.hey-computer.messengerBridge.stateDir must not overlap services.hey-computer.stateDir.";
      }
      {
        assertion = !cfg.messengerBridge.enable || !(pathsOverlap cfg.messengerBridge.stateDir cfg.server.pkiDir);
        message = "services.hey-computer.messengerBridge.stateDir must not overlap services.hey-computer.server.pkiDir.";
      }
      {
        assertion = !cfg.obsidianSync.enable || cfg.obsidianSync.package != null;
        message = "services.hey-computer.obsidianSync.enable requires services.hey-computer.obsidianSync.package to be non-null.";
      }
      {
        assertion = !cfg.obsidianSync.enable || (cfg.obsidianSync.vaultDir != null && cfg.obsidianSync.vaultDir != "");
        message = "services.hey-computer.obsidianSync.enable requires services.hey-computer.obsidianSync.vaultDir (or vaultDir) to be set.";
      }
      {
        assertion = !cfg.obsidianSync.enable || !(pathsOverlap cfg.obsidianSync.stateDir cfg.stateDir);
        message = "services.hey-computer.obsidianSync.stateDir must not overlap services.hey-computer.stateDir.";
      }
      {
        assertion = !cfg.obsidianSync.enable || !(pathsOverlap cfg.obsidianSync.stateDir cfg.server.pkiDir);
        message = "services.hey-computer.obsidianSync.stateDir must not overlap services.hey-computer.server.pkiDir.";
      }
      {
        assertion = !cfg.obsidianSync.enable || cfg.obsidianSync.vaultDir == null || !(pathsOverlap cfg.obsidianSync.vaultDir cfg.stateDir);
        message = "services.hey-computer.obsidianSync.vaultDir must not overlap services.hey-computer.stateDir.";
      }
      {
        assertion = !cfg.obsidianSync.enable || cfg.obsidianSync.vaultDir == null || !(pathsOverlap cfg.obsidianSync.vaultDir cfg.server.pkiDir);
        message = "services.hey-computer.obsidianSync.vaultDir must not overlap services.hey-computer.server.pkiDir.";
      }
      {
        assertion = !cfg.nginx.enable || (cfg.nginx.apiDomain != "" && cfg.nginx.dashboardDomain != "");
        message = "services.hey-computer.nginx.enable requires both apiDomain and dashboardDomain to be non-empty.";
      }
      {
        assertion = !cfg.nginx.enable || (cfg.nginx.apiDomain != cfg.nginx.dashboardDomain);
        message = "services.hey-computer.nginx.apiDomain and dashboardDomain must be distinct hostnames (zero shared auth surface — SEC-1 / SEC-2).";
      }
      {
        assertion = !cfg.sandboxRunner.enable || cfg.sandboxRunner.user != cfg.user;
        message = "services.hey-computer.sandboxRunner.user must be distinct from services.hey-computer.user (SEC-7).";
      }
      {
        assertion =
          !cfg.sandboxRunner.enable
          || (
            !(pathsOverlap cfg.sandboxRunner.stateRoot "/var/lib/hey-computer")
            && !(pathsOverlap cfg.sandboxRunner.stateRoot cfg.stateDir)
            && !(pathsOverlap cfg.sandboxRunner.stateRoot cfg.server.pkiDir)
            && (!cfg.messengerBridge.enable || !(pathsOverlap cfg.sandboxRunner.stateRoot cfg.messengerBridge.stateDir))
            && (!cfg.obsidianSync.enable || !(pathsOverlap cfg.sandboxRunner.stateRoot cfg.obsidianSync.stateDir))
            && (effectiveVaultDir == null || !(pathsOverlap cfg.sandboxRunner.stateRoot effectiveVaultDir))
          );
        message = "services.hey-computer.sandboxRunner.stateRoot must not overlap server state, PKI, bridge, obsidian, or vault directories (SEC-7).";
      }
      {
        assertion = cfg.server.dashboardListen == "" || (cfg.server.rpId != "" && cfg.server.rpOrigin != "");
        message = "services.hey-computer.server.rpId and rpOrigin must be set when dashboardListen is enabled.";
      }
      {
        assertion = !cfg.android.enable || cfg.nginx.enable;
        message = "services.hey-computer.android.enable requires services.hey-computer.nginx.enable.";
      }
      {
        assertion = !cfg.android.enable || cfg.nginx.apiDomain == "api.${cfg.nginx.dashboardDomain}";
        message = "services.hey-computer.android.enable requires nginx.apiDomain to be \"api.\" + nginx.dashboardDomain: the app derives it from the QR code.";
      }
      {
        assertion =
          !cfg.android.enable
          || (apkFingerprints != [] && lib.all (fp: builtins.match "[0-9a-f]{64}" fp != null) apkFingerprints);
        message = "services.hey-computer.android.certFingerprints must hold at least one SHA-256 fingerprint, and only such (64 hex digits, with or without colons).";
      }
      {
        assertion =
          !cfg.android.enable
          || lib.all (p: lib.hasPrefix "/" p && !(lib.hasPrefix builtins.storeDir p)) [cfg.android.keystoreFile cfg.android.keystorePasswordFile];
        message = "services.hey-computer.android.keystoreFile and keystorePasswordFile must be absolute runtime paths outside the Nix store, which everyone can read.";
      }
    ];

    users.groups =
      {
        ${cfg.group} = {};
      }
      // lib.optionalAttrs cfg.sandboxRunner.enable {
        ${cfg.sandboxRunner.group} = {};
      }
      // lib.optionalAttrs cfg.android.enable {
        ${apkUser} = {};
      };

    users.users =
      {
        ${cfg.user} = {
          isSystemUser = true;
          group = cfg.group;
          home = "/var/lib/hey-computer";
          createHome = true;
          linger = mkIf cfg.headlessKeyring.enable true;
        };
      }
      // lib.optionalAttrs cfg.sandboxRunner.enable {
        ${cfg.sandboxRunner.user} = {
          isSystemUser = true;
          group = cfg.sandboxRunner.group;
          home = cfg.sandboxRunner.stateRoot;
          createHome = true;
        };
      }
      // lib.optionalAttrs cfg.android.enable {
        ${apkUser} = {
          isSystemUser = true;
          group = apkUser;
        };
      };

    services.dbus.enable = mkIf cfg.headlessKeyring.enable (mkDefault true);

    services.hey-computer.mcp.servers.google-workspace = mkIf (cfg.googleWorkspace.enable && cfg.googleWorkspace.package != null) {
      command = mkDefault (lib.getExe cfg.googleWorkspace.package);
      args = mkDefault (
        ["--transport" "stdio"]
        ++ lib.optional cfg.googleWorkspace.singleUser "--single-user"
        ++ ["--tool-tier" cfg.googleWorkspace.toolTier]
        ++ (
          if cfg.googleWorkspace.permissions != []
          then ["--permissions"] ++ cfg.googleWorkspace.permissions
          else lib.optionals (cfg.googleWorkspace.tools != []) (["--tools"] ++ cfg.googleWorkspace.tools)
        )
        ++ lib.optionals (cfg.googleWorkspace.disabledTools != []) (
          ["--disabled-tools"] ++ cfg.googleWorkspace.disabledTools
        )
      );
      enabled = mkDefault true;
      env = {
        WORKSPACE_MCP_CREDENTIALS_DIR = mkDefault cfg.googleWorkspace.credentialsDir;
        GOOGLE_CLIENT_SECRET_PATH = mkDefault cfg.googleWorkspace.clientSecretFile;
        WORKSPACE_MCP_PORT = mkDefault (toString cfg.googleWorkspace.port);
        WORKSPACE_MCP_RESOLVED_PORT = mkDefault "1";
      };
    };

    services.hey-computer.settings = {
      state_dir = mkDefault cfg.stateDir;
      agent = {
        wait_for_keyring = mkDefault cfg.headlessKeyring.enable;
        mcp_oauth_tokens_file = mkIf (cfg.mcp.oauthTokensFile != null) (mkDefault cfg.mcp.oauthTokensFile);
      };
      mcp = mkIf (translatedMcpServers != {}) (lib.mapAttrs (_: mkDefault) translatedMcpServers);
      instructions = {
        vault = mkIf (effectiveVaultDir != null) (mkDefault effectiveVaultDir);
        memory_file = mkIf (cfg.memory.file != null) (mkDefault cfg.memory.file);
        memory_files = mkIf (cfg.memory.extraFiles != []) (mkDefault cfg.memory.extraFiles);
        skills = mkIf (skillDirs != []) (mkDefault skillDirs);
      };
      server = {
        enabled = mkDefault true;
        api_listen = mkDefault cfg.server.apiListen;
        dashboard_listen = mkDefault cfg.server.dashboardListen;
        trust_proxy_mtls_headers = mkDefault cfg.server.trustProxyMtlsHeaders;
        pki_dir = mkDefault cfg.server.pkiDir;
        rp_id = mkIf (cfg.server.rpId != "") (mkDefault cfg.server.rpId);
        rp_origin = mkIf (cfg.server.rpOrigin != "") (mkDefault cfg.server.rpOrigin);
        rp_name = mkDefault cfg.server.rpName;
        integrations = {
          bridge_socket = mkIf cfg.messengerBridge.enable (mkDefault cfg.messengerBridge.socketPath);
          obsidian_vault_dir = mkIf (effectiveVaultDir != null) (mkDefault effectiveVaultDir);
        };
      };
      messenger = mkIf cfg.messengerBridge.enable {
        enabled = mkDefault true;
        socket = mkDefault cfg.messengerBridge.socketPath;
      };
      coding = mkIf cfg.sandboxRunner.enable {
        sandbox = {
          enabled = mkDefault true;
          backend = mkDefault "runner_socket";
          runner_socket = mkDefault cfg.sandboxRunner.socketPath;
          caller_socket = mkDefault "${cfg.runtimeDir}/caller.sock";
          state_root = mkDefault cfg.sandboxRunner.stateRoot;
          uid_name = mkDefault cfg.sandboxRunner.user;
          bwrap_bin = mkDefault (lib.getExe pkgs.bubblewrap);
          memory_high = mkDefault cfg.sandboxRunner.memoryHigh;
          memory_max = mkDefault cfg.sandboxRunner.memoryMax;
          cpu_quota_percent = mkDefault (parseCpuQuotaPercent cfg.sandboxRunner.cpuQuota);
          tasks_max = mkDefault cfg.sandboxRunner.tasksMax;
        };
      };
    };

    environment.etc."hey-computer/bridge.toml" = mkIf cfg.messengerBridge.enable {
      source = bridgeConfigFile;
      mode = "0444";
    };

    systemd.tmpfiles.rules = lib.unique (
      [
        "d /var/lib/hey-computer 0700 ${cfg.user} ${cfg.group} -"
        "d ${cfg.stateDir} 0700 ${cfg.user} ${cfg.group} -"
        "d ${cfg.server.pkiDir} 0700 ${cfg.user} ${cfg.group} -"
        "d ${cfg.runtimeDir} 0750 ${cfg.user} ${cfg.group} -"
      ]
      ++ lib.optional cfg.nginx.enable "d ${publicCaDir} 0755 ${cfg.user} ${cfg.group} -"
      ++ lib.optional cfg.messengerBridge.enable "d ${cfg.messengerBridge.stateDir} 0700 ${cfg.user} ${cfg.group} -"
      ++ lib.optionals cfg.googleWorkspace.enable [
        "d ${builtins.dirOf cfg.googleWorkspace.credentialsDir} 0700 ${cfg.user} ${cfg.group} -"
        "d ${cfg.googleWorkspace.credentialsDir} 0700 ${cfg.user} ${cfg.group} -"
      ]
      ++ lib.optional cfg.obsidianSync.enable "d ${cfg.obsidianSync.stateDir} 0700 ${cfg.user} ${cfg.group} -"
      ++ lib.optional (cfg.obsidianSync.enable && cfg.obsidianSync.vaultDir != null) "d ${cfg.obsidianSync.vaultDir} 0700 ${cfg.user} ${cfg.group} -"
      ++ lib.optional cfg.sandboxRunner.enable "d ${cfg.sandboxRunner.stateRoot} 0700 ${cfg.sandboxRunner.user} ${cfg.sandboxRunner.group} -"
    );

    systemd.slices = mkIf cfg.sandboxRunner.enable {
      ${cfg.sandboxRunner.sliceName} = {
        description = "hey-computer coding sandbox slice (SEC-7)";
        sliceConfig = {
          MemoryHigh = cfg.sandboxRunner.memoryHigh;
          MemoryMax = cfg.sandboxRunner.memoryMax;
          CPUQuota = cfg.sandboxRunner.cpuQuota;
          TasksMax = cfg.sandboxRunner.tasksMax;
        };
      };
    };

    systemd.services = {
      hey-computer-init-pki = mkIf cfg.nginx.enable {
        description = "Initialize hey-computer private CA and export public CA cert for Nginx";
        before = ["nginx.service" "hey-computer.service"];
        requiredBy = ["nginx.service"];
        wantedBy = ["multi-user.target"];
        onFailure = cfg.onFailureUnits;
        serviceConfig = {
          Type = "oneshot";
          RemainAfterExit = true;
          User = cfg.user;
          Group = cfg.group;
          UMask = "0077";
          NoNewPrivileges = true;
          PrivateTmp = true;
          ProtectSystem = "strict";
          ReadWritePaths = lib.unique [cfg.stateDir cfg.server.pkiDir publicCaDir];
          ExecStart = "${lib.getExe cfg.package} --config ${configFile} server init-pki --export-ca ${cfg.server.publicCaCertPath}";
        };
      };

      hey-computer-keyring = mkIf cfg.headlessKeyring.enable {
        description = "hey-computer boot-unlocked headless GNOME Keyring (OAuth lane)";
        after =
          ["dbus.service" "systemd-logind.service"]
          ++ lib.optional (userUid != null) "user@${toString userUid}.service";
        wants =
          ["dbus.service"]
          ++ lib.optional (userUid != null) "user@${toString userUid}.service";
        before = ["hey-computer.service"];
        wantedBy = ["multi-user.target"];
        onFailure = cfg.onFailureUnits;
        serviceConfig =
          {
            User = cfg.user;
            Group = cfg.group;
            LoadCredential = "keyring_pw:${cfg.headlessKeyring.passwordFile}";
            ExecStart = "${keyringUnlockScript}";
            Restart = "always";
            RestartSec = 2;
            UMask = "0077";
            NoNewPrivileges = true;
            PrivateTmp = true;
            ProtectSystem = "strict";
            ReadWritePaths = lib.unique ["/var/lib/hey-computer" cfg.stateDir userRuntimeReadWritePath];
          }
          // lib.optionalAttrs (userDbusEnv != []) {
            Environment = userDbusEnv;
          };
      };

      hey-computer = {
        description = "hey-computer centralized assistant server";
        after =
          ["network-online.target"]
          ++ lib.optional cfg.nginx.enable "hey-computer-init-pki.service"
          ++ lib.optional cfg.headlessKeyring.enable "hey-computer-keyring.service"
          ++ lib.optional cfg.messengerBridge.enable "hey-computer-messenger-bridge.service"
          ++ lib.optional cfg.sandboxRunner.enable "hc-sandbox-runner.service";
        wants =
          ["network-online.target"]
          ++ lib.optional cfg.nginx.enable "hey-computer-init-pki.service"
          ++ lib.optional cfg.headlessKeyring.enable "hey-computer-keyring.service"
          ++ lib.optional cfg.messengerBridge.enable "hey-computer-messenger-bridge.service"
          ++ lib.optional cfg.sandboxRunner.enable "hc-sandbox-runner.service";
        wantedBy = ["multi-user.target"];
        onFailure = cfg.onFailureUnits;
        path = servicePath;
        restartTriggers = [configFile];
        environment =
          {
            HEY_COMPUTER_SOCKET = "${cfg.runtimeDir}/hey-computer.sock";
            HEY_COMPUTER_STATE_DIR = cfg.stateDir;
          }
          // lib.optionalAttrs cfg.messengerBridge.enable {
            HEY_COMPUTER_BRIDGE_SOCKET = cfg.messengerBridge.socketPath;
            HEY_COMPUTER_BRIDGE_CONFIG = "/etc/hey-computer/bridge.toml";
          }
          // cfg.extraServiceEnv;
        serviceConfig =
          {
            User = cfg.user;
            Group = cfg.group;
            ExecStart = mainDaemonExecStart;
            Restart = "on-failure";
            RestartSec = 3;
            UMask = "0077";
            NoNewPrivileges = true;
            PrivateTmp = true;
            ProtectSystem = "strict";
            ReadWritePaths = lib.unique (
              ["/var/lib/hey-computer" cfg.stateDir cfg.server.pkiDir cfg.runtimeDir]
              ++ lib.optional cfg.headlessKeyring.enable userRuntimeReadWritePath
              ++ lib.optional (effectiveVaultDir != null) effectiveVaultDir
              ++ lib.optional cfg.sandboxRunner.enable (builtins.dirOf cfg.sandboxRunner.socketPath)
            );
          }
          // lib.optionalAttrs (cfg.runtimeDir == "/run/hey-computer") {
            RuntimeDirectory = "hey-computer";
            RuntimeDirectoryMode = "0750";
            RuntimeDirectoryPreserve = "yes";
          }
          // lib.optionalAttrs (cfg.headlessKeyring.enable && userDbusEnv != []) {
            Environment = userDbusEnv;
          }
          // lib.optionalAttrs (cfg.environmentFiles != []) {
            EnvironmentFile = cfg.environmentFiles;
          };
      };

      hey-computer-messenger-bridge = mkIf cfg.messengerBridge.enable {
        description = "hey-computer strictly read-only messenger bridge (WhatsApp & Signal — SEC-9)";
        after = ["network-online.target"];
        wants = ["network-online.target"];
        wantedBy = ["multi-user.target"];
        onFailure = cfg.onFailureUnits;
        restartTriggers = [bridgeConfigFile];
        serviceConfig =
          {
            User = cfg.user;
            Group = cfg.group;
            ExecStart = "${lib.getExe cfg.messengerBridge.package} --config ${bridgeConfigFile} --socket ${cfg.messengerBridge.socketPath} daemon";
            Restart = "on-failure";
            RestartSec = 5;
            UMask = "0077";
            NoNewPrivileges = true;
            PrivateTmp = true;
            ProtectSystem = "strict";
            ProtectHome = "tmpfs";
            InaccessiblePaths = lib.unique (
              [cfg.stateDir]
              ++ lib.optional (!(lib.hasPrefix "${stripTrailingSlashes cfg.stateDir}/" (stripTrailingSlashes cfg.server.pkiDir))) cfg.server.pkiDir
            );
            ReadWritePaths = [cfg.messengerBridge.stateDir cfg.runtimeDir];
          }
          // lib.optionalAttrs (cfg.runtimeDir == "/run/hey-computer") {
            RuntimeDirectory = "hey-computer";
            RuntimeDirectoryMode = "0750";
            RuntimeDirectoryPreserve = "yes";
          }
          // lib.optionalAttrs (cfg.messengerBridge.extraBindReadOnlyPaths != []) {
            ReadOnlyPaths = map (p: "-${p}") cfg.messengerBridge.extraBindReadOnlyPaths;
          };
      };

      hey-computer-obsidian-sync = mkIf cfg.obsidianSync.enable {
        description = "hey-computer headless Obsidian vault sync";
        after = ["network-online.target"];
        wants = ["network-online.target"];
        wantedBy = ["multi-user.target"];
        onFailure = cfg.onFailureUnits;
        environment = {
          XDG_CONFIG_HOME = "${cfg.obsidianSync.stateDir}/config";
          XDG_DATA_HOME = "${cfg.obsidianSync.stateDir}/data";
        };
        serviceConfig = {
          User = cfg.user;
          Group = cfg.group;
          WorkingDirectory = cfg.obsidianSync.vaultDir;
          ExecStart = "${lib.getExe' cfg.obsidianSync.package "ob"} sync --continuous";
          Restart = "on-failure";
          RestartSec = 10;
          UMask = "0077";
          NoNewPrivileges = true;
          PrivateTmp = true;
          ProtectSystem = "strict";
          ProtectHome = "tmpfs";
          InaccessiblePaths = lib.unique (
            [cfg.stateDir]
            ++ lib.optional (!(lib.hasPrefix "${stripTrailingSlashes cfg.stateDir}/" (stripTrailingSlashes cfg.server.pkiDir))) cfg.server.pkiDir
          );
          ReadWritePaths = [cfg.obsidianSync.vaultDir cfg.obsidianSync.stateDir];
        };
      };

      hc-sandbox-runner = mkIf cfg.sandboxRunner.enable {
        description = "hey-computer unprivileged coding-sandbox runner (SEC-7)";
        after = ["network-online.target"];
        wantedBy = ["multi-user.target"];
        onFailure = cfg.onFailureUnits;
        path = servicePath;
        restartTriggers = [configFile];
        serviceConfig = {
          User = cfg.sandboxRunner.user;
          Group = cfg.group;
          Delegate = true;
          Slice = "${cfg.sandboxRunner.sliceName}.slice";
          RuntimeDirectory = "hc-sandbox-runner";
          RuntimeDirectoryMode = "0750";
          ExecStart = "${lib.getExe' cfg.package "hc-sandbox-runner"} --socket ${cfg.sandboxRunner.socketPath} --state-root ${cfg.sandboxRunner.stateRoot} --config ${configFile}";
          Restart = "on-failure";
          RestartSec = 3;
          UMask = "0077";
          NoNewPrivileges = true;
          PrivateTmp = true;
          ProtectSystem = "strict";
          ProtectHome = true;
          InaccessiblePaths = lib.unique (
            ["/var/lib/hey-computer" cfg.stateDir cfg.server.pkiDir "-/run/agenix" "-/run/agenix.d" "-/run/secrets"]
            ++ lib.optional cfg.messengerBridge.enable cfg.messengerBridge.stateDir
            ++ lib.optional (effectiveVaultDir != null) "-${effectiveVaultDir}"
            ++ lib.optional cfg.obsidianSync.enable cfg.obsidianSync.stateDir
          );
          ReadWritePaths = [cfg.sandboxRunner.stateRoot];
        };
      };

      # Nothing depends on this unit: when it fails, the last published APK
      # stays and nginx and the daemon run on.
      #
      # The daemon runs commands for an agent, so it must neither read the key
      # nor replace the APK. File ownership ensures that: the key files belong
      # to root, systemd hands copies to this unit's own user, and only that
      # user can write to the directory nginx serves from.
      hey-computer-apk-sign = mkIf cfg.android.enable {
        description = "Sign and publish the hey-computer Android app";
        wantedBy = ["multi-user.target"];
        onFailure = cfg.onFailureUnits;
        path = [pkgs.apksigner];
        # Below MemoryMax, so that a large APK ends in a Java error in the log
        # and not in a kill.
        environment.JAVA_OPTS = "-Xmx256m";
        serviceConfig = {
          Type = "oneshot";
          RemainAfterExit = true;
          User = apkUser;
          Group = apkUser;
          LoadCredential = [
            "keystore:${cfg.android.keystoreFile}"
            "keystore-password:${cfg.android.keystorePasswordFile}"
          ];
          StateDirectory = builtins.baseNameOf apkDir;
          StateDirectoryMode = "0755";
          ExecStart = apkSignScript;
          TimeoutStartSec = 300;
          MemoryMax = "512M";
          Nice = 10;
          UMask = "0022";
          InaccessiblePaths = lib.unique ["/var/lib/hey-computer" cfg.stateDir cfg.server.pkiDir];
          NoNewPrivileges = true;
          CapabilityBoundingSet = "";
          PrivateNetwork = true;
          RestrictAddressFamilies = "none";
          PrivateTmp = true;
          PrivateDevices = true;
          ProtectSystem = "strict";
          ProtectHome = true;
          ProtectProc = "invisible";
          ProtectClock = true;
          ProtectHostname = true;
          ProtectControlGroups = true;
          ProtectKernelLogs = true;
          ProtectKernelModules = true;
          ProtectKernelTunables = true;
          RestrictNamespaces = true;
          RestrictRealtime = true;
          RestrictSUIDSGID = true;
          LockPersonality = true;
          # No MemoryDenyWriteExecute: the JVM compiles at run time.
          SystemCallArchitectures = "native";
          SystemCallFilter = "@system-service";
        };
      };
    };

    services.nginx = mkIf cfg.nginx.enable {
      enable = mkDefault true;
      recommendedTlsSettings = mkDefault true;
      sslProtocols = mkDefault "TLSv1.3";
      appendHttpConfig =
        ''
          limit_req_zone $binary_remote_addr zone=hc_auth:10m rate=${toString cfg.nginx.rateLimitPerMin}r/m;
        ''
        + lib.optionalString cfg.android.enable ''
          limit_req_zone $binary_remote_addr zone=hc_apk:1m rate=6r/m;
        '';

      virtualHosts = lib.optionalAttrs (cfg.nginx.apiDomain != "" && cfg.nginx.dashboardDomain != "" && cfg.nginx.apiDomain != cfg.nginx.dashboardDomain) {
        ${cfg.nginx.apiDomain} = {
          enableACME = cfg.nginx.enableACME;
          forceSSL = true;
          extraConfig = ''
            ssl_protocols TLSv1.3;
            ssl_client_certificate ${cfg.server.publicCaCertPath};
            ssl_verify_client on;
            ssl_verify_depth 1;
            client_max_body_size 25m;
            add_header Strict-Transport-Security "max-age=63072000; includeSubDomains" always;
            ${cfg.nginx.extraApiConfig}
          '';
          locations = {
            "= /v1/rpc" = {
              proxyPass = apiUpstream;
              extraConfig = ''
                proxy_read_timeout 3600s;
                ${apiProxyHeaders}
              '';
            };
            "= /v1/rpc/ndjson" = {
              proxyPass = apiUpstream;
              extraConfig = ''
                proxy_buffering off;
                proxy_cache off;
                proxy_http_version 1.1;
                proxy_set_header Connection "";
                proxy_read_timeout 3600s;
                ${apiProxyHeaders}
              '';
            };
            "= /v1/ws" = {
              proxyPass = apiUpstream;
              proxyWebsockets = true;
              extraConfig = ''
                proxy_read_timeout 3600s;
                proxy_send_timeout 3600s;
                ${apiProxyHeaders}
              '';
            };
            "/v1/coding/" = {
              proxyPass = apiUpstream;
              proxyWebsockets = true;
              extraConfig = ''
                proxy_read_timeout 3600s;
                proxy_send_timeout 3600s;
                ${apiProxyHeaders}
              '';
            };
            "/" = {
              proxyPass = apiUpstream;
              extraConfig = apiProxyHeaders;
            };
          };
        };

        ${cfg.nginx.dashboardDomain} = {
          enableACME = cfg.nginx.enableACME;
          forceSSL = true;
          extraConfig = ''
            ssl_protocols TLSv1.3;
            client_max_body_size 25m;
            add_header Strict-Transport-Security "max-age=63072000; includeSubDomains" always;
            ${cfg.nginx.extraDashboardConfig}
          '';
          locations = {
            "/api/v1/auth/" = {
              proxyPass = dashboardUpstream;
              extraConfig = ''
                limit_req zone=hc_auth burst=10 nodelay;
                ${dashboardProxyHeaders}
              '';
            };
            "/api/v1/enroll" = {
              proxyPass = dashboardUpstream;
              extraConfig = ''
                limit_req zone=hc_auth burst=10 nodelay;
                ${dashboardProxyHeaders}
              '';
            };
            "~ ^/api/v1/integrations/(whatsapp|signal)/pair/stream$" = {
              proxyPass = dashboardUpstream;
              extraConfig = ''
                proxy_buffering off;
                proxy_cache off;
                proxy_http_version 1.1;
                proxy_set_header Connection "";
                proxy_read_timeout 3600s;
                ${dashboardProxyHeaders}
              '';
            };
            "/" = {
              proxyPass = dashboardUpstream;
              extraConfig = dashboardProxyHeaders;
            };
            "= /pair" = mkIf cfg.android.enable {
              alias = ./pair.html;
              extraConfig = ''
                types { }
                default_type "text/html; charset=utf-8";
                ${staticHeaders}
                add_header Content-Security-Policy "default-src 'none'; style-src 'sha256-${pairPageStyleHash}'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'" always;
              '';
            };
            "= /pair/hey-computer.apk" = mkIf cfg.android.enable {
              alias = "${apkDir}/hey-computer.apk";
              extraConfig = ''
                types { }
                default_type application/vnd.android.package-archive;
                limit_req zone=hc_apk burst=5 nodelay;
                limit_req_status 429;
                ${staticHeaders}
                add_header Content-Disposition 'attachment; filename="hey-computer.apk"';
              '';
            };
            "= /pair/hey-computer.apk.sha256" = mkIf cfg.android.enable {
              alias = "${apkDir}/hey-computer.apk.sha256";
              extraConfig = ''
                types { }
                default_type text/plain;
                ${staticHeaders}
              '';
            };
            "= /.well-known/assetlinks.json" = mkIf cfg.android.enable {
              alias = assetlinksFile;
              extraConfig = ''
                types { }
                default_type application/json;
                ${staticHeaders}
              '';
            };
          };
        };
      };
    };
  };
}
