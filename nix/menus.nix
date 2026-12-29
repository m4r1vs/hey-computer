# programs.hey-computer.menus: the menus of `src/menus/` in the launcher wayland-shell.
#
# The launcher's module is not an input. Without it, its options do not exist and nothing here adds
# anything, so everything about it stands behind `hasShell`.
{
  config,
  lib,
  options,
  pkgs,
  ...
}: let
  inherit (lib) mkOption types literalExpression;
  inherit (pkgs.stdenv.hostPlatform) isLinux;

  hc = config.programs.hey-computer;
  cfg = hc.menus;
  hasShell = options.programs ? wayland-shell;

  all = ["ask" "history" "projects" "schedules" "coding"];

  copy = lib.importJSON ../assets/copy.json;

  # What the window shows until the program has said something: the first page of that program, as
  # `module-check.nix` compares. With another id the shell would empty the field for the page of the
  # program, and what was typed early would be lost.
  views = let
    page = id: icon: more:
      {
        inherit id icon;
        search = "title";
        sort = "none";
        accent = "tertiary";
      }
      // more;
    list = id: icon: more:
      page id {name = icon;} ({
          inherit (copy.menus.${id}) placeholder;
          busy = true;
        }
        // more);
  in {
    ask =
      page "ask" (
        if cfg.poses ? default
        then {path = "${cfg.poses.default}";}
        else {name = "ask";}
      ) {
        inherit (copy.ask) placeholder;
        input = "text";
        hint = copy.menus.ask.commands;
      };
    history = list "history" "conversation" {};
    projects = list "projects" "folder" {columns = 2;};
    schedules = list "schedules" "clock" {
      layout = "tiles";
      columns = 3;
    };
    coding = list "coding" "code" {};
  };

  # What a caller can say to `ask`, by name: with `HEY_COMPUTER_*` it would also get
  # `HEY_COMPUTER_AGENT_TURN`, with which asking is refused, and a token. The same names are in
  # `VARIABLES` of `src/menus/tools.rs`.
  variables = {
    ask = [
      "HEY_COMPUTER_REPLY_TO"
      "HEY_COMPUTER_INTERRUPT"
      "HEY_COMPUTER_PROJECT"
      "HEY_COMPUTER_ATTACH_FILE"
      "HEY_COMPUTER_ATTACH_IMAGE"
      "HEY_COMPUTER_PROMPT_PREFIX"
      "HEY_COMPUTER_CONTEXT"
      "HEY_COMPUTER_POSE"
      "HEY_COMPUTER_DEFAULT_PROMPT"
      "HEY_COMPUTER_DEFAULT_LABEL"
      "HEY_COMPUTER_DEFAULT_HINT"
      "HEY_COMPUTER_SOCKET"
    ];
  };

  settings = (pkgs.formats.json {}).generate "hey-computer-menus.json" (
    {
      config = "${config.xdg.configFile."hey-computer/config.toml".source}";
      program = lib.getExe hc.package;
      # A program that a menu starts would end with the launcher's service otherwise
      scope = ["${pkgs.systemd}/bin/systemd-run" "--user" "--scope" "--quiet" "--collect" "--"];
      inherit (cfg) poses schedules wake hyprctl tmux ya open vault;
    }
    // cfg.extraSettings
  );

  program = description:
    mkOption {
      type = types.nullOr types.path;
      default = null;
      inherit description;
    };
in {
  options.programs.hey-computer.menus = {
    enable = mkOption {
      type = types.bool;
      default = isLinux && hasShell && config.programs.wayland-shell.enable;
      defaultText = literalExpression "config.programs.wayland-shell.enable, or false without that module";
      description = ''
        Register the menus of Hey Computer (asking, conversations, projects, schedules and coding
        sessions) in `programs.wayland-shell.menus`. Does nothing without the Home Manager module
        of wayland-shell. Linux only.
      '';
    };

    names = mkOption {
      type = types.listOf (types.enum all);
      default = all;
      description = "Which menus are registered.";
    };

    poses = mkOption {
      type = types.attrsOf types.path;
      default = {};
      example = literalExpression ''{sleepy = ./sleepy.png;}'';
      description = ''
        Pictures in the field of `ask`, drawn as they are, by the name that a caller gives in
        `HEY_COMPUTER_POSE`. The menu itself uses `default`, `with-notebook` (about a project or a
        file), `with-microphone` (a reply), `sending`, `sleepy` (offline) and `with-shield`
        (locked). Without a picture there is an icon.
      '';
    };

    schedules = mkOption {
      type = types.attrsOf (types.submodule {
        options = {
          title = mkOption {
            type = types.nullOr types.str;
            default = null;
            description = "Title instead of the one made from the name.";
          };
          icon = mkOption {
            type = types.nullOr types.str;
            default = null;
            description = "Name of an icon of wayland-shell.";
          };
        };
      });
      default = {};
      example = {water-plants.title = "Water the Plants";};
      description = "How schedules are called and drawn, by their name.";
    };

    wake = mkOption {
      type = types.listOf types.str;
      default = [];
      description = "Command that runs after a menu changed something, such as a signal for a status bar.";
    };

    hyprctl = program "`hyprctl`, to find the file manager on the screen whose files `ask` takes along. Without it there is no such context.";
    tmux = program "`tmux`, to find a file manager inside of it. Without it, only those that run in a window of their own are found.";

    ya = mkOption {
      type = types.nullOr types.path;
      default =
        if config.programs.yazi.enable
        then lib.getExe' config.programs.yazi.package "ya"
        else null;
      defaultText = literalExpression "that of programs.yazi, if it is enabled";
      description = "`ya` of the file manager yazi, which says what is selected in it.";
    };

    open = mkOption {
      type = types.nullOr types.path;
      default =
        if isLinux
        then lib.getExe' pkgs.xdg-utils "xdg-open"
        else null;
      defaultText = literalExpression ''lib.getExe' pkgs.xdg-utils "xdg-open"'';
      description = "Opens a link, such as one to a note in Obsidian.";
    };

    vault = mkOption {
      type = types.nullOr types.str;
      default = hc.vault;
      defaultText = literalExpression "config.programs.hey-computer.vault";
      description = ''
        The Obsidian vault that the notes of projects are opened in; its last part is the name of
        the vault. On a host node, where `vault` is not set, this says it.
      '';
    };

    extraSettings = mkOption {
      type = types.attrs;
      default = {};
      description = "More keys for the settings file of the menus (`src/menus/settings.rs`). They replace those from the options above.";
    };
  };

  config = lib.optionalAttrs hasShell {
    programs.wayland-shell.menus = lib.mkIf (hc.enable && cfg.enable) (
      lib.genAttrs cfg.names (name: {
        run = ["${hc.package}/bin/hey-computer-menus" name "--settings" "${settings}"];
        env = variables.${name} or ["HEY_COMPUTER_SOCKET"];
        view = views.${name};
      })
    );
  };
}
