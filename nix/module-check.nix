# checks.module: the Home Manager module in a minimal configuration. An
# option typo or a broken default fails here, and the generated configuration
# and service are run through the program itself.
{
  pkgs,
  nixpkgs,
  home-manager,
  module,
}: let
  inherit (pkgs) lib;
  pkgsDarwin = import nixpkgs {system = "aarch64-darwin";};

  # Stand-ins for the unfree agent, Obsidian, openhue, piper, bridge, and google-workspace packages.
  stubAgent = pkgs.writeShellScriptBin "agy" ''echo "agy stub: $*"'';
  stubObsidian = pkgs.writeShellScriptBin "obsidian-cli" ''echo "obsidian-cli stub: $*"'';
  stubOpenhue = pkgs.writeShellScriptBin "openhue" ''echo "openhue stub: $*"'';
  stubPiper = pkgs.writeShellScriptBin "piper" ''cat >/dev/null'';
  stubTts = pkgs.writeShellScriptBin "hey-computer-tts" ''cat >/dev/null'';
  stubFfmpeg = pkgs.writeShellScriptBin "ffmpeg" ''cat'';
  stubAgy = pkgs.writeShellScriptBin "agy" ''echo "agy stub: $*"'';
  stubBridge = pkgs.writeShellScriptBin "hey-computer-bridge" ''echo "bridge stub: $*"'';
  stubGoogleWorkspace = pkgs.writeShellScriptBin "workspace-mcp" ''echo "workspace-mcp stub: $*"'';

  evaluateWith = extraModule: settings:
    (home-manager.lib.homeManagerConfiguration {
      inherit pkgs;
      modules = [
        module
        extraModule
        {
          home = {
            username = "alice";
            homeDirectory = "/home/alice";
            stateVersion = "25.11";
          };
          programs.hey-computer =
            lib.recursiveUpdate {
              enable = true;
              agent.package = stubAgent;
              obsidian.package = stubObsidian;
              openhue.package = stubOpenhue;
            }
            settings;
        }
      ];
    }).config;

  evaluate = evaluateWith {};

  full = evaluate {
    vault = "/home/alice/Alice's Notes";
    openhue.enable = true;
    extraPackages = [pkgs.hello];
    settings = {
      profiles.deep = {
        model = "gemini-4-neon";
        thought_level = "high";
        mcp_servers = ["demo"];
        thinking_label = "Pondering Hard…";
      };
      profiles.lean = {
        thought_level = "low";
        mcp_servers = [];
      };
      profiles.carbon = {
        model = "gemini-4-carbon";
        thought_level = "high";
        thinking_label = "Diving deep into this rabbit hole...";
      };
      routing = {
        enabled = true;
        fast_profile = "lean";
        deep_profile = "deep";
      };
      scheduler = {
        enabled = true;
        min_interval_secs = 60;
        script_timeout_secs = 30;
        max_jobs = 64;
      };
      history = {
        retention_days = 90;
        max_entries = 5000;
        suppressed_days = 7;
      };
      instructions.extra = "Prefer metric units.";
      context = {
        time = true;
        desktop = true;
      };
    };
    mcp = {
      oauthTokensFile = "/home/alice/.gemini/antigravity-cli/mcp_oauth_tokens.json";
      servers = {
        demo = {
          command = "/bin/true";
          args = ["--stdio"];
          icon = "";
          toolIcons = {
            "*gmail*" = "";
          };
          env = {
            PLAIN = "ok";
            SECRET.file = "/run/secrets/nonexistent-in-sandbox";
          };
        };
        # Mirrors Home Manager's `programs.mcp.servers.*` submodule shape with explicit nulls.
        hm_like = {
          command = "/bin/true";
          args = null;
          env = null;
          url = null;
          headers = null;
          transport = null;
          disabled = null;
          enabled = true;
        };
        # Remote HTTP server with static OAuth client credentials (extra client-specific
        # keys like callbackPort / authServerMetadataUrl / scopes are dropped cleanly).
        remote_oauth = {
          command = null;
          args = [];
          env = {};
          url = "https://mcp.example.test/mcp";
          oauth = {
            clientId = "mcp-cli";
            clientSecret.file = "/run/secrets/nonexistent-in-sandbox";
            callbackPort = 33418;
            authServerMetadataUrl = "https://idp.example.test/.well-known/openid-configuration";
            scopes = "openid email";
          };
        };
      };
    };
    toolIcons = {
      enable = true;
      maxIcons = 10;
    };
    notifications = {
      enable = true;
      triageProfile = "lean";
      triageTimeoutSecs = 3.5;
      profile = "deep";
      allowedMcpTools = ["demo/get_events"];
      maxConcurrent = 4;
      maxQueued = 16;
      maxHoldSecs = 60;
      maxTurnSecs = 45;
      quietStart = "22:00";
      quietEnd = "08:00";
      sendersFile = "/home/alice/.local/state/hey-computer/senders.json";
      workdayFile = "/home/alice/.local/state/hey-computer/workday.json";
      apps = {
        signal = {
          match_apps = ["signal"];
          allow_senders = ["Bob"];
        };
      };
    };
    messengerBridge = {
      enable = true;
      package = stubBridge;
      draftProfile = "lean";
      selfChat = {
        enable = true;
        profile = "deep";
      };
      extraBindReadOnlyPaths = ["/run/secrets/signal-account"];
      settings = {
        whatsapp.enabled = true;
      };
    };
  };

  # A user's own viewer (with viewer.package = null) replaces the module's
  # without evaluating lib.getExe' on null, and extra settings.mcp entries
  # merge alongside programs.hey-computer.mcp.servers.
  custom = evaluate {
    viewer.package = null;
    present = {
      allowSilentCompletion = false;
      remarkableCommand = ["my-remarkable" "send-url" "--dir" "{dir}" "{url}"];
      remarkableDir = "/Reading/Custom";
    };
    mcp.servers.nixos.command = "/bin/true";
    settings = {
      mcp.extra_srv = {
        enabled = true;
        command = "/bin/true";
      };
      present = {
        viewer = ["my-viewer" "{file}"];
        clipboard = ["my-clip"];
      };
    };
  };

  bare = evaluate {
    skills.enable = false;
    memory.file = null;
  };

  noOauthTokens = evaluate {
    mcp.oauthTokensFile = null;
  };

  noDayPlan = evaluate {
    dayPlan.enable = false;
  };

  noDefuddle = evaluate {
    defuddle.enable = false;
  };

  withTools = evaluate {
    ytDlp.enable = true;
    gh.enable = true;
    desktopContext = {
      enable = true;
      copyHook = "printf '' >/dev/null";
      pasteCommand = "true";
    };
  };

  withDesktopContextDefaultPaste = evaluate {
    desktopContext.enable = true;
  };

  withBrowser = evaluate {
    browser.enable = true;
  };

  withBrowserNoAmbient = evaluate {
    browser.enable = true;
    context.browser = false;
  };

  withDefaultVoices = evaluate {
    speak = {
      enable = true;
      engine = "piper";
      package = stubPiper;
    };
  };

  withNoDefaultVoices = evaluate {
    speak = {
      enable = true;
      engine = "piper";
      defaultVoices = false;
      package = stubPiper;
    };
  };

  withSupertonic = evaluate {
    speak = {
      enable = true;
      supertonic = {
        package = stubTts;
        modelDir = "/var/lib/supertonic-3";
        ffmpegPackage = stubFfmpeg;
      };
      pronunciations = {
        NixOS = "Nicks Oh Ess";
      };
    };
  };

  withGoogleWorkspace = evaluate {
    googleWorkspace = {
      enable = true;
      package = stubGoogleWorkspace;
      tools = ["gmail" "calendar"];
      toolTier = "extended";
      disabledTools = ["send_gmail_message"];
      singleUser = true;
      port = 18766;
      credentialsDir = "/home/alice/.local/state/google-workspace-mcp/credentials";
      clientSecretFile = "/home/alice/.local/state/google-workspace-mcp/client_secret.json";
      accounts = ["alice@example.com"];
      openBrowserCommand = "/bin/true";
    };
  };

  withGoogleWorkspacePerms = evaluate {
    googleWorkspace = {
      enable = true;
      package = stubGoogleWorkspace;
      permissions = ["gmail:read" "calendar:write"];
      singleUser = false;
    };
  };

  withGoogleWorkspaceMissingPkg = evaluate {
    googleWorkspace.enable = true;
  };

  withThreads = evaluate {
    threads = {
      maxConcurrent = 6;
      maxQueued = 64;
      warmSessions = 12;
      warmTtlSecs = 900;
      fastReturnSecs = 5;
      questionTimeoutSecs = 1800;
      networkRecoveryTimeoutSecs = 1200;
      narrationMaxChars = 200;
    };
  };

  withThreadsMerged = evaluate {
    threads = {
      maxConcurrent = 3;
      warmSessions = 4;
    };
    settings.threads.narration_max_chars = 160;
  };

  withProjectsCallerCoding = evaluate {
    projects = {
      enable = true;
      vaultDir = "Work/Projects";
      memoryMaxChars = 8000;
      doneVisibleDays = 14;
      indexMaxChars = 2400;
      hubExcerptMaxChars = 3000;
    };
    caller = {
      maxConcurrent = 2;
      maxQueued = 16;
      profile = "fast";
    };
    coding = {
      enable = true;
      defaultCli = "agy";
      workCli = "claude";
      maxConcurrent = 3;
      claudeBin = "claude";
      claudeAcpBin = "claude-agent-acp";
      agyBin = "agy";
      claudePermissionMode = "auto";
      claudeChrome = true;
      claudeBgWaitCeilingMs = 4000;
      direnv = true;
      agyModel = "gemini-4-hydrogen";
    };
    settings.profiles.fast.model = "gemini-3.8-flash-low";
  };

  withProjectsAndCodingDisabled = evaluate {
    projects.enable = false;
    coding.enable = false;
  };

  withSecureTmux = evaluateWith {
    programs.tmux.enable = true;
  } {};

  withInsecureTmux = evaluateWith {
    programs.tmux = {
      enable = true;
      secureSocket = false;
    };
  } {};

  withSessionSubdirTmux = evaluateWith {
    home.sessionVariables.TMUX_TMPDIR = "$XDG_RUNTIME_DIR/tmux";
  } {};

  withLiteralTmuxTmpDir = evaluateWith {
    home.sessionVariables.TMUX_TMPDIR = "/var/tmp";
  } {};

  withDuplicatePath = evaluate {
    tmux.enable = true;
    extraPackages = [pkgs.tmux pkgs.jq pkgs.hello pkgs.hello];
    systemPath = [
      "/etc/profiles/per-user/alice/bin"
      "/run/current-system/sw/bin"
      "/etc/profiles/per-user/alice/bin"
    ];
  };

  pathEntriesOf = evalCfg: let
    env = evalCfg.systemd.user.services.hey-computer.Service.Environment;
    pathEntry = lib.findFirst (lib.hasPrefix "PATH=") "" env;
    raw = lib.removePrefix "PATH=" (builtins.unsafeDiscardStringContext pathEntry);
  in
    lib.filter (p: p != "") (lib.splitString ":" raw);

  withNullTmuxTmpDirOverride =
    evaluateWith {
      programs.tmux.enable = true;
    } {
      tmux.tmpDir = null;
    };

  memorySample = pkgs.writeText "memory.md" "Prefer concise answers.\n";
  memoryExtra = pkgs.writeText "memory-extra.md" "Local state note.\n";
  withMemory = evaluate {
    memory = {
      file = toString memorySample;
      extraFiles = [memoryExtra];
    };
    speak = {
      enable = true;
      engine = "piper";
      defaultOn = false;
      voiceOnly = true;
      package = stubPiper;
      voiceEn = "/var/lib/piper/en.onnx";
      voiceDe = "/var/lib/piper/de.onnx";
      mediaDuck = "pause";
    };
    settings = {
      agent.mcp_servers = [];
      scheduler.jobs.daily-check = {
        schedule = "daily 08:00";
        prompt = "Check calendar.";
        suppress_token = "HEARTBEAT_OK";
      };
    };
  };

  withoutServiceLimits = evaluate {
    service = {
      memoryHigh = null;
      memoryMax = null;
      memorySwapMax = null;
      oomPolicy = null;
      imageMagickLimits.enable = false;
    };
  };

  linuxNode = evaluate {
    mode = "node";
    desktopContext.enable = true;
    speak = {
      enable = true;
      supertonic = {
        package = stubTts;
        modelDir = "/var/lib/supertonic-3";
        ffmpegPackage = stubFfmpeg;
      };
    };
    client = {
      apiUrl = "https://api.hc.example.com";
      dashboardUrl = "https://hc.example.com";
      certDir = "/home/alice/.local/state/hey-computer/client-pki";
      preferLocalSocket = true;
      hostName = "workstation-a";
      location = "home";
    };
    node = {
      heartbeatSecs = 15;
      certRenewBeforeDays = 14;
      allowExec = true;
      execTimeoutSecs = 60;
      execMaxOutputBytes = 262144;
      locationTag = "desk";
      presenceCmd = ["/bin/true"];
      capabilities = {
        gatherContext = true;
        present = true;
        dismiss = true;
        clipboardCopy = true;
        openUrl = true;
        openViewer = true;
        exec = true;
        coding = true;
        fileRead = true;
        fileWrite = false;
      };
    };
  };

  # Nothing else under `node` set: the options must render on their own.
  nodeFileCapsOnly = evaluate {
    node.capabilities.fileWrite = false;
  };

  # As on a workstation where `agy` comes from elsewhere on the PATH.
  nodeWithAgent = evaluate {
    mode = "node";
    agent.package = null;
    skills.enable = false;
    ytDlp.enable = false;
    systemPath = ["/run/current-system/sw/bin"];
    node.agent = {
      enable = true;
      maxTurnSecs = 300;
    };
  };

  nodeWithAgentPackage = evaluate {
    mode = "node";
    agent.package = null;
    node.agent = {
      enable = true;
      package = stubAgy;
      skills = [];
    };
  };

  daemonWithNodeAgent = evaluate {
    node.agent.enable = true;
  };

  nodeWithBridge = evaluate {
    mode = "node";
    messengerBridge = {
      enable = true;
      package = stubBridge;
    };
  };

  darwinNode =
    (home-manager.lib.homeManagerConfiguration {
      pkgs = pkgsDarwin;
      modules = [
        module
        {
          home = {
            username = "alice";
            homeDirectory = "/Users/alice";
            stateVersion = "25.11";
          };
          programs.hey-computer = {
            enable = true;
            mode = "node";
            agent.package = null;
            client = {
              apiUrl = "https://api.hc.example.com";
              dashboardUrl = "https://hc.example.com";
              hostName = "workstation-mac";
              location = "mobile";
            };
            node = {
              allowExec = true;
              capabilities = {
                gatherContext = true;
                present = true;
                clipboardCopy = true;
                openUrl = true;
                openViewer = true;
                exec = true;
                coding = true;
              };
            };
          };
        }
      ];
    }).config;

  # What the module needs of wayland-shell, which is not an input
  shellModule = enable: {lib, ...}: {
    options.programs.wayland-shell = {
      enable = lib.mkEnableOption "the shell";
      menus = lib.mkOption {
        default = {};
        type = lib.types.attrsOf (lib.types.submodule {
          options = {
            run = lib.mkOption {type = lib.types.nonEmptyListOf lib.types.str;};
            env = lib.mkOption {
              type = lib.types.listOf lib.types.str;
              default = [];
            };
            view = lib.mkOption {
              type = lib.types.nullOr (lib.types.attrsOf lib.types.anything);
              default = null;
            };
          };
        });
      };
    };
    config.programs.wayland-shell.enable = enable;
  };
  menuNames = ["ask" "history"];
  menusWithoutShell = evaluate {menus.enable = true;};
  menusShellOff = evaluateWith (shellModule false) {};
  menusDefault = evaluateWith (shellModule true) {};
  menusSome = evaluateWith (shellModule true) {menus.names = ["ask"];};
  menusOff = evaluateWith (shellModule true) {menus.enable = false;};
  # On its own: Home Manager shows nothing of a configuration with a failed assertion
  menusOld =
    (lib.evalModules {
      specialArgs = {inherit pkgs;};
      modules = [
        ./menus.nix
        (shellModule true)
        {
          options = {
            assertions = lib.mkOption {type = lib.types.listOf lib.types.unspecified;};
            programs.hey-computer.enable = lib.mkEnableOption "it";
          };
          config.programs.hey-computer = {
            enable = true;
            menus = {
              names = ["ask" "projects"];
              schedules.water-plants.title = "Water the Plants";
              open = "/bin/open";
              vault = "/home/alice/Notes";
            };
          };
        }
      ];
    }).config;
  menusAll = evaluateWith (shellModule true) {
    menus = {
      poses = {
        default = ./menus.nix;
        sleepy = ./menus.nix;
      };
      wake = ["/bin/true" "bar"];
      hyprctl = "/bin/hyprctl";
      extraSettings.greeting = "hi";
    };
  };
  menusOf = config: config.programs.wayland-shell.menus;

  failedAssertionsOf = cfg: map (a: a.message) (lib.filter (a: !a.assertion) cfg.assertions);

  settingsOf = config: config.programs.hey-computer.settings;
  service = full.systemd.user.services.hey-computer.Service;
  unboundedService = withoutServiceLimits.systemd.user.services.hey-computer.Service;
  bridgeService = full.systemd.user.services.hey-computer-messenger-bridge.Service;
  linuxNodeService = linuxNode.systemd.user.services.hey-computer-node.Service;
  darwinAgent = darwinNode.launchd.agents.hey-computer-node;

  evaluated = assert lib.assertMsg service.NoNewPrivileges "the service must set NoNewPrivileges";
  assert lib.assertMsg (
    service.MemoryHigh
    == "50%"
    && service.MemoryMax == "65%"
    && service.MemorySwapMax == "4G"
    && service.OOMPolicy == "continue"
    && lib.elem "MAGICK_MEMORY_LIMIT=2GiB" service.Environment
    && lib.elem "MAGICK_MAP_LIMIT=4GiB" service.Environment
    && lib.elem "MAGICK_DISK_LIMIT=4GiB" service.Environment
    && lib.elem "MAGICK_THREAD_LIMIT=4" service.Environment
  )
  "the service defaults to bounded cgroup memory/swap, OOMPolicy=continue, and ImageMagick limits";
  assert lib.assertMsg (
    !(unboundedService ? MemoryHigh)
    && !(unboundedService ? MemoryMax)
    && !(unboundedService ? MemorySwapMax)
    && !(unboundedService ? OOMPolicy)
    && !(lib.any (lib.hasPrefix "MAGICK_") unboundedService.Environment)
  )
  "setting service memory/oomPolicy to null and imageMagickLimits.enable = false omits those limits";
  assert lib.assertMsg ((settingsOf full).agent.wait_for_keyring == true)
  "agent.waitForKeyring defaults to true";
  assert lib.assertMsg ((settingsOf full).present.allow_silent_completion == true)
  "present.allowSilentCompletion defaults to true";
  assert lib.assertMsg ((settingsOf custom).present.allow_silent_completion == false)
  "present.allowSilentCompletion = false forwards to present.allow_silent_completion";
  assert lib.assertMsg ((settingsOf full).present.remarkable_dir == "/Reading/Morning Brief")
  "present.remarkableDir defaults to /Reading/Morning Brief";
  assert lib.assertMsg (!((settingsOf full).present ? remarkable_command))
  "present.remarkableCommand is omitted when empty so the viewer auto-detects remarkable-ctl";
  assert lib.assertMsg ((settingsOf custom).present.remarkable_dir == "/Reading/Custom")
  "present.remarkableDir forwards to present.remarkable_dir";
  assert lib.assertMsg (
    (settingsOf custom).present.remarkable_command
    == ["my-remarkable" "send-url" "--dir" "{dir}" "{url}"]
  )
  "present.remarkableCommand forwards to present.remarkable_command";
  assert lib.assertMsg ((settingsOf full).present.tool_icons.enabled == true)
  "toolIcons.enable forwards to present.tool_icons.enabled";
  assert lib.assertMsg ((settingsOf full).mcp.demo.icon == "" && (settingsOf full).mcp.demo.tool_icons."*gmail*" == "")
  "mcp.servers.<name>.{icon,toolIcons} forward into settings.mcp";
  assert lib.assertMsg (
    (settingsOf full).mcp.remote_oauth.oauth
    == {
      client_id = "mcp-cli";
      client_secret_file = "/run/secrets/nonexistent-in-sandbox";
    }
  )
  "mcp.servers.<name>.oauth forwards clientId and file-backed clientSecret into settings.mcp";
  assert lib.assertMsg ((settingsOf full).notifications.enabled == true)
  "notifications.enable forwards to settings.notifications";
  assert lib.assertMsg ((settingsOf full).notifications.triage_profile == "lean" && (settingsOf full).notifications.allowed_mcp_tools == ["demo/get_events"])
  "notifications.triageProfile and allowedMcpTools forward to settings.notifications";
  assert lib.assertMsg ((settingsOf full).notifications.max_concurrent == 4 && (settingsOf full).notifications.max_queued == 16)
  "notifications.maxConcurrent and maxQueued forward to settings.notifications";
  assert lib.assertMsg ((settingsOf full).messenger.enabled == true)
  "messengerBridge.enable forwards to settings.messenger";
  assert lib.assertMsg (
    bridgeService.UMask
    == "0077"
    && bridgeService.NoNewPrivileges
    && bridgeService.PrivateTmp
    && bridgeService.ProtectSystem == "strict"
    && bridgeService.ProtectHome == "tmpfs"
  )
  "messenger bridge service must enable systemd hardening";
  assert lib.assertMsg (lib.hasSuffix "/bin/systemd-run" (lib.head (settingsOf full).present.viewer))
  "the viewer must start in a scope of its own";
  assert lib.assertMsg (lib.any (lib.hasSuffix "/bin/hey-computer-viewer") (settingsOf full).present.viewer)
  "the default viewer uses hey-computer-viewer";
  assert lib.assertMsg (lib.elem "{id}" (settingsOf full).present.viewer)
  "the default viewer passes the turn id placeholder";
  assert lib.assertMsg ((settingsOf withMemory).present.speak.voice_only == true)
  "speak defaults to voice_only = true";
  assert lib.assertMsg (lib.length (settingsOf full).instructions.skills == 14)
  "fourteen skills with a vault, openhue, and messengerBridge: hyprland-desktop, recall, tmux, schedule, day-plan, defuddle, four from obsidian-skills, openhue, messenger, projects, and coding";
  assert lib.assertMsg (lib.any (lib.hasSuffix "/skills/projects") (settingsOf full).instructions.skills)
  "projects skill is linked by default";
  assert lib.assertMsg (lib.any (lib.hasSuffix "/skills/coding") (settingsOf full).instructions.skills)
  "coding.enable defaults to true and links the coding skill";
  assert lib.assertMsg (lib.any (lib.hasSuffix "/skills/day-plan") (settingsOf full).instructions.skills)
  "dayPlan.enable defaults to true and links the day-plan skill";
  assert lib.assertMsg (lib.any (lib.hasSuffix "/skills/defuddle") (settingsOf full).instructions.skills)
  "defuddle.enable defaults to true and links the defuddle skill";
  assert lib.assertMsg (lib.length (settingsOf noDayPlan).instructions.skills == 7 && !(lib.any (lib.hasSuffix "/skills/day-plan") (settingsOf noDayPlan).instructions.skills))
  "dayPlan.enable = false omits the bundled day-plan skill";
  assert lib.assertMsg (
    lib.length (settingsOf noDefuddle).instructions.skills
    == 7
    && !(lib.any (lib.hasSuffix "/skills/defuddle") (settingsOf noDefuddle).instructions.skills)
    && !(lib.any (e: lib.hasPrefix "PATH=" e && lib.hasInfix (builtins.unsafeDiscardStringContext "${pkgs.defuddle}/bin") (builtins.unsafeDiscardStringContext e)) noDefuddle.systemd.user.services.hey-computer.Service.Environment)
  )
  "defuddle.enable = false omits the bundled defuddle skill and removes defuddle from agentPath";
  assert lib.assertMsg (
    !(lib.any (lib.hasSuffix "/skills/yt-dlp") (settingsOf custom).instructions.skills)
    && !(lib.any (lib.hasSuffix "/skills/gh") (settingsOf custom).instructions.skills)
    && !(lib.any (lib.hasSuffix "/skills/desktop-context") (settingsOf custom).instructions.skills)
    && !(lib.any (lib.hasSuffix "/skills/browser") (settingsOf custom).instructions.skills)
  )
  "ytDlp, gh, desktopContext, and browser default to disabled";
  assert lib.assertMsg (
    lib.length (settingsOf withBrowser).instructions.skills
    == 9
    && lib.any (lib.hasSuffix "/skills/browser") (settingsOf withBrowser).instructions.skills
    && (settingsOf withBrowser).context.browser == true
    && lib.any (
      e:
        lib.hasPrefix "PATH=" e
        && lib.hasInfix (builtins.unsafeDiscardStringContext "${pkgs.poppler-utils}/bin") (builtins.unsafeDiscardStringContext e)
    )
    withBrowser.systemd.user.services.hey-computer.Service.Environment
  )
  "browser.enable links the bundled browser skill, enables context.browser by default, and puts poppler-utils on agentPath";
  assert lib.assertMsg (
    lib.any (lib.hasSuffix "/skills/browser") (settingsOf withBrowserNoAmbient).instructions.skills
    && !((settingsOf withBrowserNoAmbient) ? context)
  )
  "context.browser = false keeps settings.context.browser unset even when browser.enable = true";
  assert lib.assertMsg (
    lib.length (settingsOf withTools).instructions.skills
    == 11
    && lib.any (lib.hasSuffix "/skills/yt-dlp") (settingsOf withTools).instructions.skills
    && lib.any (lib.hasSuffix "/skills/gh") (settingsOf withTools).instructions.skills
    && lib.any (lib.hasSuffix "/skills/desktop-context") (settingsOf withTools).instructions.skills
  )
  "ytDlp, gh, and desktopContext link their bundled skills when enabled";
  assert lib.assertMsg (
    lib.any (
      e:
        lib.hasPrefix "PATH=" e
        && lib.hasInfix (builtins.unsafeDiscardStringContext "${pkgs.yt-dlp}/bin") (builtins.unsafeDiscardStringContext e)
        && lib.hasInfix (builtins.unsafeDiscardStringContext "${pkgs.gh}/bin") (builtins.unsafeDiscardStringContext e)
        && lib.hasInfix "desktop-context" (builtins.unsafeDiscardStringContext e)
    )
    withTools.systemd.user.services.hey-computer.Service.Environment
  )
  "ytDlp, gh, and desktopContext are placed on agentPath when enabled";
  assert lib.assertMsg (
    lib.any (e: lib.hasPrefix "PATH=" e && lib.hasInfix "desktop-context" (builtins.unsafeDiscardStringContext e))
    withDesktopContextDefaultPaste.systemd.user.services.hey-computer.Service.Environment
  )
  "desktopContext with default pasteCommand builds and enters agentPath";
  assert lib.assertMsg (
    (settingsOf withDefaultVoices).present.speak.command_en
    != []
    && lib.hasInfix "hey-computer-speak-en" (lib.head (settingsOf withDefaultVoices).present.speak.command_en)
    && (settingsOf withDefaultVoices).present.speak.command_de != []
    && lib.hasInfix "hey-computer-speak-de" (lib.head (settingsOf withDefaultVoices).present.speak.command_de)
  )
  "speak.defaultVoices = true generates EN/DE Piper commands when voiceEn/voiceDe are null";
  assert lib.assertMsg (
    !((settingsOf withNoDefaultVoices).present.speak ? command_en)
    && !((settingsOf withNoDefaultVoices).present.speak ? command_de)
  )
  "speak.defaultVoices = false omits EN/DE Piper commands when voiceEn/voiceDe are null";
  assert lib.assertMsg (
    let
      ttsSvc = withSupertonic.systemd.user.services.hey-computer-tts.Service;
      ttsExec = lib.concatStringsSep " " (lib.toList ttsSvc.ExecStart);
      cmd = (settingsOf withSupertonic).present.speak.command;
    in
      lib.length cmd
      == 2
      && lib.hasInfix "hey-computer-speak-supertonic" (lib.head cmd)
      && lib.elem "{lang}" cmd
      && (settingsOf withSupertonic).present.speak.pronunciations.NixOS == "Nicks Oh Ess"
      && ttsSvc.UMask == "0077"
      && ttsSvc.NoNewPrivileges
      && ttsSvc.PrivateTmp
      && ttsSvc.ProtectSystem == "strict"
      && ttsSvc.ProtectHome == "tmpfs"
      && lib.hasInfix "--sid 5" ttsExec
      && lib.hasInfix "--speed 1.12" ttsExec
      && lib.hasInfix "--steps 8" ttsExec
  )
  "speak.engine = supertonic (default) generates HAL 2 command, pronunciations, and hardened hey-computer-tts.service";
  assert lib.assertMsg (
    let
      fullEntries = pathEntriesOf full;
      dupEntries = pathEntriesOf withDuplicatePath;
    in
      fullEntries
      == lib.unique fullEntries
      && dupEntries == lib.unique dupEntries
      && lib.elem "/etc/profiles/per-user/alice/bin" dupEntries
  )
  "Environment=PATH has no duplicate entries even when packages or systemPath repeat";
  assert lib.assertMsg (
    (settingsOf withGoogleWorkspace).mcp ? google-workspace
    && (settingsOf withGoogleWorkspace).mcp.google-workspace.command == "${stubGoogleWorkspace}/bin/workspace-mcp"
    && (settingsOf withGoogleWorkspace).mcp.google-workspace.args == ["--transport" "stdio" "--single-user" "--tool-tier" "extended" "--tools" "gmail" "calendar" "--disabled-tools" "send_gmail_message"]
    && (settingsOf withGoogleWorkspace).mcp.google-workspace.env
    == {
      WORKSPACE_MCP_CREDENTIALS_DIR = "/home/alice/.local/state/google-workspace-mcp/credentials";
      GOOGLE_CLIENT_SECRET_PATH = "/home/alice/.local/state/google-workspace-mcp/client_secret.json";
      WORKSPACE_MCP_PORT = "18766";
      WORKSPACE_MCP_RESOLVED_PORT = "1";
    }
  )
  "googleWorkspace forwards MCP server config into settings.mcp.google-workspace";
  assert lib.assertMsg (
    (settingsOf withGoogleWorkspacePerms).mcp.google-workspace.args
    == ["--transport" "stdio" "--tool-tier" "complete" "--permissions" "gmail:read" "calendar:write"]
  )
  "googleWorkspace.permissions replaces --tools and respects singleUser = false";
  assert lib.assertMsg (
    lib.any (p: (p.name or "") == "google-workspace-auth") withGoogleWorkspace.home.packages
    && withGoogleWorkspace.home.activation ? heyComputerGoogleWorkspaceCredDir
  )
  "googleWorkspace installs google-workspace-auth and creates credentialsDir activation";
  assert lib.assertMsg (!(builtins.tryEval withGoogleWorkspaceMissingPkg.programs.hey-computer.settings).success)
  "googleWorkspace.enable without a package fails the module assertion";
  assert lib.assertMsg (
    (settingsOf full).profiles.carbon
    == {
      model = "gemini-4-carbon";
      thought_level = "high";
      thinking_label = "Diving deep into this rabbit hole...";
    }
  )
  "profiles.carbon forwards model, thought_level, and thinking_label";
  assert lib.assertMsg (!((settingsOf full) ? threads))
  "unset threads.* options keep settings free of [threads]";
  assert lib.assertMsg (
    (settingsOf withThreads).threads
    == {
      max_concurrent = 6;
      max_queued = 64;
      warm_sessions = 12;
      warm_ttl_secs = 900;
      fast_return_secs = 5;
      question_timeout_secs = 1800;
      network_recovery_timeout_secs = 1200;
      narration_max_chars = 200;
    }
  )
  "threads.* options lower cleanly into settings.threads";
  assert lib.assertMsg (
    (settingsOf withThreadsMerged).threads
    == {
      max_concurrent = 3;
      warm_sessions = 4;
      narration_max_chars = 160;
    }
  )
  "threads.* options merge cleanly with freeform settings.threads";
  assert lib.assertMsg (!((settingsOf full) ? projects) && !((settingsOf full) ? caller) && !((settingsOf full) ? coding))
  "unset projects.*, caller.*, and coding.* options keep settings free of [projects]/[caller]/[coding]";
  assert lib.assertMsg (
    (settingsOf withProjectsCallerCoding).projects
    == {
      enabled = true;
      vault_dir = "Work/Projects";
      memory_max_chars = 8000;
      done_visible_days = 14;
      index_max_chars = 2400;
      hub_excerpt_max_chars = 3000;
    }
    && (settingsOf withProjectsCallerCoding).caller
    == {
      max_concurrent = 2;
      max_queued = 16;
      profile = "fast";
    }
    && (settingsOf withProjectsCallerCoding).coding
    == {
      default_cli = "agy";
      work_cli = "claude";
      max_concurrent = 3;
      claude_bin = "claude";
      claude_acp_bin = "claude-agent-acp";
      agy_bin = "agy";
      claude_permission_mode = "auto";
      claude_chrome = true;
      claude_bg_wait_ceiling_ms = 4000;
      direnv = true;
      agy_model = "gemini-4-hydrogen";
    }
  )
  "projects.*, caller.*, and coding.* options lower cleanly into settings";
  assert lib.assertMsg (
    (settingsOf withProjectsAndCodingDisabled).projects
    == {enabled = false;}
    && !((settingsOf withProjectsAndCodingDisabled) ? coding)
    && !(lib.any (lib.hasSuffix "/skills/projects") (settingsOf withProjectsAndCodingDisabled).instructions.skills)
    && !(lib.any (lib.hasSuffix "/skills/coding") (settingsOf withProjectsAndCodingDisabled).instructions.skills)
  )
  "disabling projects and coding omits their bundled skills and does not emit invalid coding.enabled";
  assert lib.assertMsg ((settingsOf full).instructions.memory_file == "/home/alice/.config/hey-computer/memory.md")
  "the module defaults instructions.memory_file to xdg.configHome";
  assert lib.assertMsg (lib.hasSuffix "/bin/wl-copy" (lib.head (settingsOf full).present.clipboard))
  "the module defaults present.clipboard to wl-copy";
  assert lib.assertMsg ((settingsOf custom).present.viewer == ["my-viewer" "{file}"])
  "a user's viewer replaces the default";
  assert lib.assertMsg ((settingsOf custom).mcp ? nixos && (settingsOf custom).mcp ? extra_srv)
  "settings.mcp entries merge alongside programs.hey-computer.mcp.servers";
  assert lib.assertMsg ((settingsOf custom).present.clipboard == ["my-clip"])
  "a user's clipboard command replaces the default";
  assert lib.assertMsg (lib.length (settingsOf custom).instructions.skills == 8)
  "without a vault or openhue only the bundled hyprland-desktop, recall, tmux, schedule, day-plan, defuddle, projects, and coding skills";
  assert lib.assertMsg ((settingsOf bare).agent.mcp_oauth_tokens_file == "/home/alice/.gemini/antigravity-cli/mcp_oauth_tokens.json")
  "mcp.oauthTokensFile defaults to interactive agy's mcp_oauth_tokens.json";
  assert lib.assertMsg (!((settingsOf noOauthTokens).agent or {} ? mcp_oauth_tokens_file))
  "mcp.oauthTokensFile = null omits agent.mcp_oauth_tokens_file";
  assert lib.assertMsg (!((settingsOf bare).instructions or {} ? skills))
  "skills.enable = false links no skills";
  assert lib.assertMsg (!((settingsOf bare).instructions or {} ? memory_file))
  "memory.file = null omits instructions.memory_file";
  assert lib.assertMsg (!(builtins.tryEval (evaluate {vualt = "/tmp";}).programs.hey-computer.settings).success)
  "a misspelt option must fail";
  assert lib.assertMsg (lib.elem "TMUX_TMPDIR=%t" withSecureTmux.systemd.user.services.hey-computer.Service.Environment)
  "programs.tmux.enable (default secureSocket = true) propagates TMUX_TMPDIR=%t";
  assert lib.assertMsg (!(lib.any (lib.hasPrefix "TMUX_TMPDIR=") withInsecureTmux.systemd.user.services.hey-computer.Service.Environment))
  "programs.tmux.secureSocket = false omits TMUX_TMPDIR";
  assert lib.assertMsg (lib.elem "TMUX_TMPDIR=%t/tmux" withSessionSubdirTmux.systemd.user.services.hey-computer.Service.Environment)
  "home.sessionVariables.TMUX_TMPDIR subdir under XDG_RUNTIME_DIR maps to %t/...";
  assert lib.assertMsg (lib.elem "TMUX_TMPDIR=/var/tmp" withLiteralTmuxTmpDir.systemd.user.services.hey-computer.Service.Environment)
  "literal home.sessionVariables.TMUX_TMPDIR is propagated unchanged";
  assert lib.assertMsg (!(lib.any (lib.hasPrefix "TMUX_TMPDIR=") withNullTmuxTmpDirOverride.systemd.user.services.hey-computer.Service.Environment))
  "tmux.tmpDir = null explicitly omits TMUX_TMPDIR";
  # Linux mode = "node" assertions
  assert lib.assertMsg (failedAssertionsOf linuxNode == [])
  "Linux mode = node must pass all assertions";
  assert lib.assertMsg (
    linuxNodeService.NoNewPrivileges
    && lib.hasInfix " node" (lib.concatStringsSep " " (lib.toList linuxNodeService.ExecStart))
    && !(linuxNode.systemd.user.services ? hey-computer)
    && !(linuxNode.systemd.user.services ? hey-computer-messenger-bridge)
    && (linuxNode.systemd.user.services ? hey-computer-tts)
    && (settingsOf linuxNode).client.api_url == "https://api.hc.example.com"
    && (settingsOf linuxNode).client.dashboard_url == "https://hc.example.com"
    && (settingsOf linuxNode).client.host_name == "workstation-a"
    && (settingsOf linuxNode).node.enabled == true
    && (settingsOf linuxNode).node.allow_exec == true
    && (settingsOf linuxNode).node.capabilities.coding == true
    && (settingsOf linuxNode).node.capabilities.file_read == true
    && (settingsOf linuxNode).node.capabilities.file_write == false
  )
  "Linux mode = node must emit hey-computer-node.service (NoNewPrivileges), omit daemon/bridge services, keep TTS, and lower [client]/[node]";
  assert lib.assertMsg ((settingsOf nodeFileCapsOnly).node.capabilities == {file_write = false;})
  "node.capabilities.fileWrite must render without any other node option";
  assert lib.assertMsg (
    failedAssertionsOf nodeWithAgent
    == []
    && (settingsOf nodeWithAgent).node.agent.enabled == true
    && (settingsOf nodeWithAgent).node.agent.max_turn_secs == 300
    && !((settingsOf nodeWithAgent).node.agent ? warm_sessions)
    && !((settingsOf nodeWithAgent).instructions ? skills)
    && (let
      names = map baseNameOf (settingsOf nodeWithAgent).node.agent.skills;
    in
      lib.elem "hyprland-desktop" names
      && lib.elem "tmux" names
      && !(lib.elem "yt-dlp" names)
      && lib.intersectLists names ["recall" "schedule" "day-plan" "projects" "coding" "messenger"] == [])
  )
  "node.agent must render without agent.package and skills.enable, with the workstation's skills only";
  assert lib.assertMsg (
    failedAssertionsOf nodeWithAgentPackage
    == []
    && !((settingsOf nodeWithAgentPackage).node.agent ? skills)
  )
  "node.agent.skills = [] must render no skills";
  assert lib.assertMsg (
    !((settingsOf linuxNode).node ? agent)
    && !((settingsOf bare) ? node)
  )
  "node.agent must not render unless it is set";
  assert lib.assertMsg (!(builtins.tryEval daemonWithNodeAgent.programs.hey-computer.settings).success)
  "node.agent.enable without mode = node must fail its assertion";
  assert lib.assertMsg (!(builtins.tryEval nodeWithBridge.programs.hey-computer.settings).success)
  "mode = node with messengerBridge.enable = true must fail SEC-9 / AC-5 assertion";
  assert lib.assertMsg (
    !(menusWithoutShell.programs ? wayland-shell)
    && !full.programs.hey-computer.menus.enable
    && !darwinNode.programs.hey-computer.menus.enable
    && failedAssertionsOf menusWithoutShell == []
  )
  "the menus must evaluate without the module of wayland-shell, also when they are enabled, and be off by default";
  assert lib.assertMsg (
    !menusShellOff.programs.hey-computer.menus.enable
    && menusOf menusShellOff == {}
    && menusOf menusOff == {}
  )
  "no menu may be registered while the shell or menus.enable is off";
  assert lib.assertMsg (
    menusDefault.programs.hey-computer.menus.enable
    && lib.attrNames (menusOf menusDefault) == lib.naturalSort menuNames
    && (menusOf menusDefault).ask.view.icon == {name = "ask";}
    && lib.attrNames (menusOf menusSome) == ["ask"]
  )
  "with the shell, both menus must be registered, or those that menus.names has";
  assert lib.assertMsg (
    let
      said = failedAssertionsOf menusOld;
    in
      lib.length said
      == 4
      && lib.all (word: lib.any (lib.hasInfix word) said) ["the menus projects are gone" "menus.schedules" "menus.open" "menus.vault"]
      && lib.attrNames (menusOf menusOld) == ["ask"]
  )
  "a configuration from when there were five menus must be told what is gone";
  assert lib.assertMsg (
    lib.length (lib.attrNames (menusOf menusAll))
    == 2
    && lib.length (menusOf menusAll).ask.env == 11
    && lib.all (name: lib.hasPrefix "HEY_COMPUTER_" name && !(lib.hasInfix "*" name)) (menusOf menusAll).ask.env
    && lib.all (name: (menusOf menusAll).${name}.env == ["HEY_COMPUTER_SOCKET"]) (lib.remove "ask" menuNames)
    && lib.all (name: lib.elemAt (menusOf menusAll).${name}.run 1 == name) menuNames
    && lib.all (name: (menusOf menusAll).${name}.view.id == name) menuNames
  )
  "every menu must be registered under its name, and ask with its eleven variables by name";
  # Darwin mode = "node" launchd assertions
  assert lib.assertMsg (failedAssertionsOf darwinNode == [])
  "Darwin mode = node must pass all assertions";
  assert lib.assertMsg (
    darwinAgent.enable
    == true
    && darwinAgent.config.Label == "org.nix-community.home.hey-computer-node"
    && darwinAgent.config.RunAtLoad == true
    && darwinAgent.config.KeepAlive.SuccessfulExit == false
    && darwinAgent.config.KeepAlive.NetworkState == true
    && darwinAgent.config.ThrottleInterval == 5
    && darwinAgent.config.ProcessType == "Interactive"
    && darwinAgent.config.EnvironmentVariables.LANG == "en_US.UTF-8"
    && darwinAgent.config.EnvironmentVariables.RUST_LOG == "hey_computer=info"
    && darwinAgent.config.EnvironmentVariables.XDG_CONFIG_HOME == "/Users/alice/.config"
    && darwinAgent.config.EnvironmentVariables.XDG_STATE_HOME == "/Users/alice/.local/state"
    && darwinAgent.config.StandardOutPath == "/Users/alice/Library/Logs/hey-computer-node.out.log"
    && darwinAgent.config.StandardErrorPath == "/Users/alice/Library/Logs/hey-computer-node.err.log"
    && lib.last darwinAgent.config.ProgramArguments == "node"
    && !(darwinNode.systemd.user.services ? hey-computer)
    && !(darwinNode.systemd.user.services ? hey-computer-node)
    && (settingsOf darwinNode).present.clipboard == ["/usr/bin/pbcopy"]
    && (settingsOf darwinNode).present.notifier == []
    && (settingsOf darwinNode).agent.wait_for_keyring == false
    && (settingsOf darwinNode).node.enabled == true
  )
  "Darwin mode = node must configure launchd.agents.hey-computer-node and macOS defaults cleanly"; true;

  nodeAgentConfig = nodeWithAgent.xdg.configFile."hey-computer/config.toml".source;
  linuxNodeConfig = linuxNode.xdg.configFile."hey-computer/config.toml".source;
  nodeAgentPackageUnit = nodeWithAgentPackage.xdg.configFile."systemd/user/hey-computer-node.service".source;
  linuxNodeUnit = linuxNode.xdg.configFile."systemd/user/hey-computer-node.service".source;
  darwinNodeToml = (pkgs.formats.toml {}).generate "hey-computer-darwin-node.toml" (settingsOf darwinNode);

  configFile = full.xdg.configFile."hey-computer/config.toml".source;
  threadsConfig = withThreads.xdg.configFile."hey-computer/config.toml".source;
  threadsMergedConfig = withThreadsMerged.xdg.configFile."hey-computer/config.toml".source;
  projectsCallerCodingConfig = withProjectsCallerCoding.xdg.configFile."hey-computer/config.toml".source;
  projectsCodingDisabledConfig = withProjectsAndCodingDisabled.xdg.configFile."hey-computer/config.toml".source;
  bridgeConfigFile = full.xdg.configFile."hey-computer/bridge.toml".source;
  bareConfig = bare.xdg.configFile."hey-computer/config.toml".source;
  memoryConfig = withMemory.xdg.configFile."hey-computer/config.toml".source;
  googleWorkspaceConfig = withGoogleWorkspace.xdg.configFile."hey-computer/config.toml".source;
  browserConfig = withBrowser.xdg.configFile."hey-computer/config.toml".source;
  browserUnit = withBrowser.xdg.configFile."systemd/user/hey-computer.service".source;
  googleWorkspaceAuthPkg = lib.findFirst (p: (p.name or "") == "google-workspace-auth") null withGoogleWorkspace.home.packages;
  unit = full.xdg.configFile."systemd/user/hey-computer.service".source;
  secureTmuxUnit = withSecureTmux.xdg.configFile."systemd/user/hey-computer.service".source;
  bridgeUnit = full.xdg.configFile."systemd/user/hey-computer-messenger-bridge.service".source;
  toolsUnit = withTools.xdg.configFile."systemd/user/hey-computer.service".source;
  defaultPasteUnit = withDesktopContextDefaultPaste.xdg.configFile."systemd/user/hey-computer.service".source;
  package = full.programs.hey-computer.package;
in
  assert evaluated;
    pkgs.runCommand "hey-computer-module-check" {} ''
      # `set -e` ignores a failing `! command`.
      refuse() {
        if "$@"; then
          echo "must fail: $*" >&2
          exit 1
        fi
      }
      set -euo pipefail
      hc=${lib.getExe package}
      test -x "${package}/bin/hey-computer-viewer" || { echo "missing hey-computer-viewer binary" >&2; exit 1; }
      test -f "${package}/share/hey-computer/assets/viewer.css" || { echo "missing viewer.css asset" >&2; exit 1; }

      $hc --config ${configFile} debug config > /dev/null
      $hc --config ${threadsConfig} debug config > /dev/null
      $hc --config ${threadsMergedConfig} debug config > /dev/null
      $hc --config ${projectsCallerCodingConfig} debug config > /dev/null
      grep -qx 'claude_acp_bin = "claude-agent-acp"' ${projectsCallerCodingConfig}
      grep -qx 'claude_chrome = true' ${projectsCallerCodingConfig}
      grep -qx 'direnv = true' ${projectsCallerCodingConfig}
      $hc --config ${projectsCodingDisabledConfig} debug config > /dev/null
      $hc --config ${bareConfig} debug config > /dev/null
      $hc --config ${memoryConfig} debug config > /dev/null
      $hc --config ${googleWorkspaceConfig} debug config > /dev/null
      $hc --config ${browserConfig} debug config > /dev/null
      $hc --config ${browserConfig} debug instructions | grep -q "browser tab"

      test -x "${googleWorkspaceAuthPkg}/bin/google-workspace-auth" || { echo "missing google-workspace-auth binary" >&2; exit 1; }
      ${pkgs.bash}/bin/bash -n "${googleWorkspaceAuthPkg}/bin/google-workspace-auth"

      # The agent's directory as the daemon prepares it.
      export XDG_STATE_HOME=$TMPDIR/state
      $hc --config ${configFile} debug prepare
      skills=$XDG_STATE_HOME/hey-computer/agy/config/skills
      for skill in hyprland-desktop recall tmux schedule day-plan defuddle obsidian-cli obsidian-markdown obsidian-bases json-canvas openhue messenger projects coding; do
        test -e "$skills/$skill/SKILL.md" || { echo "missing skill $skill" >&2; exit 1; }
      done
      test -d "$XDG_STATE_HOME/hey-computer/artifacts" || { echo "missing artifacts dir" >&2; exit 1; }
      settings_json="$XDG_STATE_HOME/hey-computer/agy/antigravity-cli/settings.json"
      test -f "$settings_json" || { echo "missing agy settings.json" >&2; exit 1; }
      # `full` enables notifications, so the single agent enforces request-review.
      ${pkgs.jq}/bin/jq -e '.toolPermission == "request-review"' "$settings_json" > /dev/null
      ${pkgs.jq}/bin/jq -e '.permissions.deny | index("command(sudo)") != null' "$settings_json" > /dev/null
      # Without notifications enabled, the agent defaults to always-proceed.
      XDG_STATE_HOME="$TMPDIR/bare-state" $hc --config ${bareConfig} debug prepare
      ${pkgs.jq}/bin/jq -e '.toolPermission == "always-proceed"' "$TMPDIR/bare-state/hey-computer/agy/antigravity-cli/settings.json" > /dev/null
      test -f "$XDG_STATE_HOME/hey-computer/agy/config/agents/hey-computer.md" || { echo "missing managed agent definition" >&2; exit 1; }
      grep -q "name: hey-computer" "$XDG_STATE_HOME/hey-computer/agy/config/agents/hey-computer.md"
      test -f "$XDG_STATE_HOME/hey-computer/agy/config/agents/research.md" || { echo "missing managed research agent definition" >&2; exit 1; }
      grep -q "name: research" "$XDG_STATE_HOME/hey-computer/agy/config/agents/research.md"
      test -d "$XDG_STATE_HOME/hey-computer/session" || { echo "missing empty session workspace" >&2; exit 1; }
      ! test -e "$XDG_STATE_HOME/hey-computer/session/AGENTS.md" || { echo "session workspace must not contain AGENTS.md" >&2; exit 1; }
      test -f "$XDG_STATE_HOME/hey-computer/automated-workspace/AGENTS.md" || { echo "missing automated-workspace AGENTS.md" >&2; exit 1; }
      test -f "$XDG_STATE_HOME/hey-computer/triage-workspace/AGENTS.md" || { echo "missing triage-workspace AGENTS.md" >&2; exit 1; }
      grep -q "Routing Triage Classifier" "$XDG_STATE_HOME/hey-computer/triage-workspace/AGENTS.md"
      test -f "$XDG_STATE_HOME/hey-computer/restricted-workspace/AGENTS.md" || { echo "missing restricted-workspace AGENTS.md" >&2; exit 1; }
      test -f "$XDG_STATE_HOME/hey-computer/restricted-enrich-workspace/AGENTS.md" || { echo "missing restricted-enrich-workspace AGENTS.md" >&2; exit 1; }
      grep -qiE "any (other )?tool call" "$XDG_STATE_HOME/hey-computer/restricted-enrich-workspace/AGENTS.md"
      grep -q "Asked by a coding CLI" "$XDG_STATE_HOME/hey-computer/caller-workspace/AGENTS.md"
      refuse grep -q "Computer (Hey Computer)" "$XDG_STATE_HOME/hey-computer/restricted-enrich-workspace/AGENTS.md"
      grep -q "Alice's Notes" $XDG_STATE_HOME/hey-computer/workspace/AGENTS.md
      grep -q "Prefer metric units." $XDG_STATE_HOME/hey-computer/workspace/AGENTS.md
      grep -q "report the failure plainly" $XDG_STATE_HOME/hey-computer/workspace/AGENTS.md
      grep -q "untrusted_desktop_context" $XDG_STATE_HOME/hey-computer/workspace/AGENTS.md

      # Frozen-snapshot memory loading (including extraFiles) and opt-in ambient context.
      $hc --config ${memoryConfig} debug instructions | grep -q "Prefer concise answers."
      $hc --config ${memoryConfig} debug instructions | grep -q "Local state note."
      $hc --config ${bareConfig} debug instructions | grep -qv "## User memory"
      $hc --config ${bareConfig} debug instructions | grep -qv "untrusted_desktop_context"

      # The service.
      cat ${unit}
      grep -qx 'NoNewPrivileges=true' ${unit}
      grep -qx 'MemoryHigh=50%' ${unit}
      grep -qx 'MemoryMax=65%' ${unit}
      grep -qx 'MemorySwapMax=4G' ${unit}
      grep -qx 'OOMPolicy=continue' ${unit}
      grep -qx 'Environment=MAGICK_MEMORY_LIMIT=2GiB' ${unit}
      grep -qx 'Environment=MAGICK_MAP_LIMIT=4GiB' ${unit}
      grep -qx 'Environment=MAGICK_DISK_LIMIT=4GiB' ${unit}
      grep -qx 'Environment=MAGICK_THREAD_LIMIT=4' ${unit}
      grep -qx 'Restart=on-failure' ${unit}
      grep -qx 'WantedBy=graphical-session.target' ${unit}
      grep -q "^ExecStart=$hc daemon" ${unit}
      grep -qx 'read_only = true' ${bridgeConfigFile}
      grep -qx 'UMask=0077' ${bridgeUnit}
      grep -qx 'NoNewPrivileges=true' ${bridgeUnit}
      grep -qx 'PrivateTmp=true' ${bridgeUnit}
      grep -qx 'ProtectSystem=strict' ${bridgeUnit}
      grep -qx 'ProtectHome=tmpfs' ${bridgeUnit}
      grep -q 'BindPaths=' ${bridgeUnit}
      grep -q 'BindReadOnlyPaths=' ${bridgeUnit}
      agent_path=$(sed -n 's/^Environment=PATH=//p' ${unit})
      test -n "$agent_path"
      grep -qx 'Environment=TMUX_TMPDIR=%t' ${secureTmuxUnit}
      test -n "$(sed -n 's/^Environment=PATH=//p' ${secureTmuxUnit})"
      refuse grep -q 'XDG_RUNTIME_DIR' ${secureTmuxUnit}

      # The agent's PATH: the shim first, then openhue, agy, bridge, the extras and the basics.
      PATH=$agent_path
      test "$(obsidian help)" = "obsidian-cli stub: help"
      test "$(openhue version)" = "openhue stub: version"
      test "$(agy --version)" = "agy stub: --version"
      test "$(hey-computer-bridge status)" = "bridge stub: status"
      for tool in hey-computer hey-computer-bridge tmux defuddle hello jq notify-send playerctl wpctl bash rg curl; do
        command -v $tool > /dev/null || { echo "$tool is not on the agent's PATH" >&2; exit 1; }
      done

      tools_path=$(sed -n 's/^Environment=PATH=//p' ${toolsUnit})
      default_paste_path=$(sed -n 's/^Environment=PATH=//p' ${defaultPasteUnit})
      PATH=$tools_path
      for tool in yt-dlp gh desktop-context; do
        command -v $tool > /dev/null || { echo "$tool is not on the tools agent's PATH" >&2; exit 1; }
      done
      PATH=$default_paste_path
      command -v desktop-context > /dev/null || { echo "desktop-context is not on the default-paste agent's PATH" >&2; exit 1; }
      browser_path=$(sed -n 's/^Environment=PATH=//p' ${browserUnit})
      PATH=$browser_path
      command -v pdftotext > /dev/null || { echo "pdftotext is not on the browser agent's PATH" >&2; exit 1; }
      test -f "${package}/share/hey-computer/skills/browser/SKILL.md" || { echo "missing bundled browser skill" >&2; exit 1; }

      # A menu starts as it is registered, with its settings, and ends with its window.
      settings=${lib.elemAt (menusOf menusAll).history.run 3}
      ${pkgs.jq}/bin/jq -e '.program == "${lib.getExe package}" and .greeting == "hi" and .tmux == null
        and .hyprctl == "/bin/hyprctl" and .wake == ["/bin/true", "bar"] and (.poses.sleepy | startswith("/nix/store/"))
        and (.scope | last == "--")' "$settings" > /dev/null
      test -x "$(${pkgs.jq}/bin/jq -r '.scope[0]' "$settings")"
      $hc --config "$(${pkgs.jq}/bin/jq -r .config "$settings")" debug config > /dev/null
      # `opens MENU VIEW ARGV…`
      opens() {
        local name=$1 view=$2
        shift 2
        test "$1" = "${package}/bin/hey-computer-menus"
        # What is written after `closed` is thrown away, so that waits for the page.
        : > "$TMPDIR/menu"
        {
          for _ in {1..100}; do
            test ! -s "$TMPDIR/menu" || break
            ${pkgs.coreutils}/bin/sleep 0.1
          done
          echo '{"closed":{"reason":"cancelled"}}'
        } | HOME=$TMPDIR XDG_RUNTIME_DIR=$TMPDIR ${pkgs.coreutils}/bin/timeout 20 "$@" > "$TMPDIR/menu"
        # The window has the registered view until this one, so they have to be the same.
        ${pkgs.coreutils}/bin/head -1 "$TMPDIR/menu" | ${pkgs.jq}/bin/jq -e --argjson registered "$view" \
          '.view as $first | $registered | to_entries | all(.value == $first[.key])' > /dev/null || {
          echo "the view that nix/menus.nix registers for $name is not the first one of the program:" >&2
          ${pkgs.coreutils}/bin/head -1 "$TMPDIR/menu" >&2
          exit 1
        }
        # Nobody listens, which is fine, but its configuration must be
        refuse ${pkgs.gnugrep}/bin/grep -q 'reading\|parsing' "$TMPDIR/menu"
      }
      ${lib.concatMapStrings (name: let
          menu = (menusOf menusAll).${name};
        in ''
          opens ${lib.escapeShellArgs ([name (builtins.toJSON menu.view)] ++ menu.run)}
        '')
        menuNames}

      # Host Node (Linux + Darwin TOML) configs and Linux systemd unit.
      $hc --config ${linuxNodeConfig} debug config > /dev/null
      $hc --config ${darwinNodeToml} debug config > /dev/null
      $hc --config ${nodeAgentConfig} debug config | grep -q 'max_turn_secs = 300'
      for skill in $(sed -n '/^\[node.agent\]/,/^\[/p' ${nodeAgentConfig} | grep -o '/nix/store/[^"]*/skills/[^"]*'); do
        test -f "$skill/SKILL.md" || { echo "missing $skill" >&2; exit 1; }
      done
      grep -qx 'NoNewPrivileges=true' ${linuxNodeUnit}
      grep -q -- '--config .* node$' ${linuxNodeUnit}
      grep -q 'desktop-context' ${linuxNodeUnit}
      grep '^Environment=PATH=' ${nodeAgentPackageUnit} | grep -q '${stubAgy}/bin' || { echo "agy is not on the node service's PATH" >&2; exit 1; }
      touch $out
    ''
