# programs.hey-computer.overlay: the service `hey-computer-overlay`, where you ask Computer on Linux
# (`src/overlay/`).
#
# It is drawn with the library of wayland-shell and looks like a part of it, so it takes font, motion and
# theme from the options of that module. Without the module nothing here adds anything.
{
  config,
  lib,
  options,
  pkgs,
  ...
}: let
  inherit (lib) mkOption types literalExpression;

  hc = config.programs.hey-computer;
  cfg = hc.overlay;
  hasShell = options.programs ? wayland-shell;
  shell = config.programs.wayland-shell;

  settings = (pkgs.formats.json {}).generate "hey-computer-overlay.json" {
    config = "${config.xdg.configFile."hey-computer/config.toml".source}";
    program = lib.getExe hc.package;
    # The app would end with the service otherwise
    scope = ["${pkgs.systemd}/bin/systemd-run" "--user" "--scope" "--quiet" "--collect" "--"];
    inherit (cfg) hyprctl tmux ya;
  };

  program = description:
    mkOption {
      type = types.nullOr types.path;
      default = null;
      inherit description;
    };
in {
  options.programs.hey-computer.overlay = {
    enable = mkOption {
      type = types.bool;
      default = pkgs.stdenv.hostPlatform.isLinux && hasShell && shell.enable;
      defaultText = literalExpression "config.programs.wayland-shell.enable, or false without that module";
      description = ''
        Run `hey-computer-overlay` in the graphical session: hold the key of
        npu-dictate and speak, or tap it and type. `hey-computer-overlay ask`
        opens its field from a script. Needs the Home Manager module of
        wayland-shell.
      '';
    };

    hyprctl = program "`hyprctl`, to find the file manager on the screen whose files a question takes along. Without it there is no such context.";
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
  };

  config = lib.optionalAttrs hasShell {
    systemd.user.services.hey-computer-overlay = lib.mkIf (hc.enable && cfg.enable) {
      Unit = {
        Description = "Hey Computer: ask by voice or by hand";
        After = ["graphical-session.target"];
        PartOf = ["graphical-session.target"];
        ConditionEnvironment = "WAYLAND_DISPLAY";
      };
      Service = {
        ExecStart = "${hc.package}/bin/hey-computer-overlay --settings ${settings}";
        # Quoted, as systemd would end them at the first space
        Environment = map (value: builtins.toJSON (lib.replaceStrings ["%"] ["%%"] value)) (
          ["WAYLAND_SHELL_FONT=${shell.font}" "WAYLAND_SHELL_MOTION=${shell.motion}"]
          ++ lib.optional (shell.theme != null) "WAYLAND_SHELL_THEME=${shell.theme}"
        );
        # Also after a panic
        Restart = "on-failure";
      };
      Install.WantedBy = ["graphical-session.target"];
    };
  };
}
