# programs.hey-computer.menus: the conversations (`src/menus/`) as a menu of the launcher wayland-shell.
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

  copy = lib.importJSON ../assets/copy.json;

  # What the window shows until the program has said something: the first page of that program, as
  # `module-check.nix` compares. With another id the shell would empty the field for the page of the
  # program, and what was typed early would be lost.
  view = {
    id = "history";
    icon.name = "conversation";
    search = "title";
    sort = "none";
    accent = "tertiary";
    inherit (copy.menus.history) placeholder;
    busy = true;
  };

  settings = (pkgs.formats.json {}).generate "hey-computer-menus.json" (
    {
      config = "${config.xdg.configFile."hey-computer/config.toml".source}";
      program = lib.getExe hc.package;
      # A program that the menu starts would end with the launcher's service otherwise
      scope = ["${pkgs.systemd}/bin/systemd-run" "--user" "--scope" "--quiet" "--collect" "--"];
      inherit (cfg) wake;
    }
    // cfg.extraSettings
  );
in {
  options.programs.hey-computer.menus = {
    enable = mkOption {
      type = types.bool;
      default = isLinux && hasShell && config.programs.wayland-shell.enable;
      defaultText = literalExpression "config.programs.wayland-shell.enable, or false without that module";
      description = ''
        Register the conversations of Hey Computer in
        `programs.wayland-shell.menus.history`. Does nothing without the Home Manager module of
        wayland-shell. Linux only.
      '';
    };

    wake = mkOption {
      type = types.listOf types.str;
      default = [];
      description = "Command that runs after the menu changed something, such as a signal for a status bar.";
    };

    extraSettings = mkOption {
      type = types.attrs;
      default = {};
      description = "More keys for the settings file of the menu (`src/menus/settings.rs`). They replace those from the options above.";
    };
  };

  config = lib.optionalAttrs hasShell {
    programs.wayland-shell.menus = lib.mkIf (hc.enable && cfg.enable) {
      history = {
        run = ["${hc.package}/bin/hey-computer-menus" "--settings" "${settings}"];
        env = ["HEY_COMPUTER_SOCKET"];
        inherit view;
      };
    };
  };
}
