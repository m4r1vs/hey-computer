# The Home Manager module: programs.hey-computer.
#
# `self` is this flake (for the default package), `obsidianSkills` the pinned
# checkout of github:obsidianmd/obsidian-skills.
{
  self,
  obsidianSkills,
}: {
  config,
  lib,
  pkgs,
  ...
}: let
  inherit (lib) mkOption mkEnableOption mkIf mkDefault types literalExpression;

  cfg = config.programs.hey-computer;
  tomlFormat = pkgs.formats.toml {};
  system = pkgs.stdenv.hostPlatform.system;
  inherit (pkgs.stdenv.hostPlatform) isLinux isDarwin;

  /*
  The upstream obsidian-cli skill runs `obsidian …`. On NixOS `obsidian` is
  the Electron application and the command-line client is `obsidian-cli`
  (nixpkgs' obsidian package ships both), so a shim named `obsidian` comes
  first on the agent's PATH and the upstream skill works unchanged.
  */
  obsidianShim = pkgs.writeShellScriptBin "obsidian" ''
    exec ${lib.getExe' cfg.obsidian.package "obsidian-cli"} "$@"
  '';

  # From obsidian-skills, the ones that need no npm tools.
  obsidianSkillDirs =
    map (name: "${obsidianSkills}/plugins/obsidian/skills/${name}")
    ["obsidian-cli" "obsidian-markdown" "obsidian-bases" "json-canvas"];

  skillDirs =
    lib.optionals cfg.skills.enable (
      lib.optionals isLinux ["${cfg.package}/share/hey-computer/skills/hyprland-desktop"]
      ++ lib.optionals cfg.recall.enable ["${cfg.package}/share/hey-computer/skills/recall"]
      ++ lib.optionals cfg.tmux.enable ["${cfg.package}/share/hey-computer/skills/tmux"]
      ++ lib.optionals cfg.schedule.enable ["${cfg.package}/share/hey-computer/skills/schedule"]
      ++ lib.optionals cfg.dayPlan.enable ["${cfg.package}/share/hey-computer/skills/day-plan"]
      ++ lib.optionals cfg.defuddle.enable ["${cfg.package}/share/hey-computer/skills/defuddle"]
      ++ lib.optionals cfg.ytDlp.enable ["${cfg.package}/share/hey-computer/skills/yt-dlp"]
      ++ lib.optionals cfg.gh.enable ["${cfg.package}/share/hey-computer/skills/gh"]
      ++ lib.optionals (isLinux && cfg.desktopContext.enable) ["${cfg.package}/share/hey-computer/skills/desktop-context"]
      ++ lib.optionals cfg.browser.enable ["${cfg.package}/share/hey-computer/skills/browser"]
      ++ lib.optionals cfg.obsidian.enable obsidianSkillDirs
      ++ lib.optionals cfg.openhue.enable ["${cfg.package}/share/hey-computer/skills/openhue"]
      ++ lib.optionals (isLinux && cfg.messengerBridge.enable) ["${cfg.package}/share/hey-computer/skills/messenger"]
      ++ lib.optionals (cfg.projects.enable != false) ["${cfg.package}/share/hey-computer/skills/projects"]
      ++ lib.optionals cfg.coding.enable ["${cfg.package}/share/hey-computer/skills/coding"]
    )
    ++ map toString cfg.skills.extra;

  # For a node's own agent: what makes sense on a workstation. The others need
  # the central server's data (recall, schedule, day-plan, projects, coding,
  # messenger). Not gated by `skills.enable`, which is for Computer.
  nodeAgentSkillDirs =
    map (name: "${cfg.package}/share/hey-computer/skills/${name}") (
      lib.optional isLinux "hyprland-desktop"
      ++ lib.optional cfg.tmux.enable "tmux"
      ++ lib.optional cfg.defuddle.enable "defuddle"
      ++ lib.optional cfg.ytDlp.enable "yt-dlp"
      ++ lib.optional cfg.gh.enable "gh"
      ++ lib.optional (isLinux && cfg.desktopContext.enable) "desktop-context"
      ++ lib.optional cfg.browser.enable "browser"
      ++ lib.optional cfg.openhue.enable "openhue"
    )
    ++ lib.optionals cfg.obsidian.enable obsidianSkillDirs;

  desktopContextPkg = pkgs.writeShellApplication {
    name = "desktop-context";
    runtimeInputs = with pkgs;
      [
        coreutils
        findutils
        gnugrep
        grim
        hyprland
        hyprpicker
        jq
        slurp
        systemd
        wl-clipboard
      ]
      ++ lib.optional (cfg.desktopContext.pasteCommand == null) pkgs.wtype;
    text = ''
      max_bytes=65536
      capture_dir="''${XDG_RUNTIME_DIR:-/tmp}/hey-computer-captures"

      die() {
        printf '%s\n' "$*" >&2
        exit 1
      }

      use_live_instance() {
        local instances sig
        instances=$(hyprctl instances -j 2>/dev/null) || die "Cannot list running Hyprland instances."
        sig=$(jq -r --arg sig "''${HYPRLAND_INSTANCE_SIGNATURE:-}" --arg wl "''${WAYLAND_DISPLAY:-}" \
          '(map(select(.instance == $sig)) + map(select(.wl_socket == $wl)) + .)[0].instance // empty' <<<"$instances")
        [ -n "$sig" ] || die "Hyprland is not running."
        export HYPRLAND_INSTANCE_SIGNATURE="$sig"
      }

      ensure_capture_dir() {
        mkdir -p "$capture_dir"
        chmod 700 "$capture_dir"
      }

      prune_captures() {
        ensure_capture_dir
        find "$capture_dir" -maxdepth 1 -type f -mmin +10 -delete 2>/dev/null || true
        find "$capture_dir" -maxdepth 1 -type f -printf '%T@ %p\n' 2>/dev/null \
          | sort -rn | tail -n +6 | cut -d' ' -f2- | xargs -r rm -f -- 2>/dev/null || true
      }

      emit_bounded_text() {
        local tag="$1"
        local file="$2"
        local size
        size=$(wc -c < "$file")
        printf '<%s>\n' "$tag"
        if [ "$size" -gt "$max_bytes" ]; then
          head -c "$max_bytes" "$file"
          printf '\n[truncated: showing first %s of %s bytes]\n' "$max_bytes" "$size"
        else
          cat "$file"
          printf '\n'
        fi
        printf '</%s>\n' "$tag"
      }

      read_selection() {
        local types tmp
        types=$(wl-paste --primary --list-types 2>/dev/null || true)
        [ -n "$types" ] || die "Primary selection is empty."

        tmp=$(mktemp "''${XDG_RUNTIME_DIR:-/tmp}/hey-sel.XXXXXX")
        chmod 600 "$tmp"
        trap 'rm -f "$tmp"' RETURN

        wl-paste --primary --no-newline > "$tmp" 2>/dev/null || true
        if [ ! -s "$tmp" ]; then
          rm -f "$tmp"
          die "Primary selection is empty."
        fi
        emit_bounded_text "untrusted_selection" "$tmp"
      }

      read_clipboard() {
        local types img_mime ext out tmp
        types=$(wl-paste --list-types 2>/dev/null || true)
        [ -n "$types" ] || die "Clipboard is empty."

        if ! printf '%s\n' "$types" | grep -q '^text/plain'; then
          img_mime=""
          ext=""
          if printf '%s\n' "$types" | grep -qx 'image/png'; then
            img_mime="image/png"
            ext="png"
          elif printf '%s\n' "$types" | grep -qx 'image/jpeg'; then
            img_mime="image/jpeg"
            ext="jpg"
          elif printf '%s\n' "$types" | grep -qx 'image/webp'; then
            img_mime="image/webp"
            ext="webp"
          fi

          if [ -n "$img_mime" ]; then
            prune_captures
            out="$capture_dir/clipboard-$(date +%Y%m%d-%H%M%S)-$$.$ext"
            wl-paste --type "$img_mime" > "$out" 2>/dev/null || {
              rm -f "$out"
              die "Failed to read image from clipboard."
            }
            [ -s "$out" ] || {
              rm -f "$out"
              die "Clipboard image is empty."
            }
            chmod 600 "$out"
            printf 'IMAGE_PATH: %s\n' "$out"
            return 0
          fi
        fi

        tmp=$(mktemp "''${XDG_RUNTIME_DIR:-/tmp}/hey-clip-read.XXXXXX")
        chmod 600 "$tmp"
        trap 'rm -f "$tmp"' RETURN

        wl-paste --no-newline > "$tmp" 2>/dev/null || true
        if [ ! -s "$tmp" ]; then
          rm -f "$tmp"
          die "Clipboard is empty."
        fi
        emit_bounded_text "untrusted_clipboard" "$tmp"
      }

      capture_region() {
        use_live_instance
        prune_captures
        local out picker_pid=""
        out="$capture_dir/region-$(date +%Y%m%d-%H%M%S)-$$.png"

        cleanup_picker() {
          if [ -n "''${picker_pid:-}" ]; then
            kill "$picker_pid" 2>/dev/null || true
            wait "$picker_pid" 2>/dev/null || true
            picker_pid=""
          fi
        }
        trap cleanup_picker EXIT INT TERM HUP

        hyprpicker -r -z >/dev/null 2>&1 &
        picker_pid=$!
        sleep 0.2

        local geom=""
        if ! geom=$(timeout 40 slurp -d 2>/dev/null) || [ -z "$geom" ]; then
          cleanup_picker
          trap - EXIT INT TERM HUP
          die "Screenshot cancelled by user."
        fi

        if ! grim -g "$geom" "$out" 2>/dev/null; then
          rm -f "$out"
          cleanup_picker
          trap - EXIT INT TERM HUP
          die "Failed to capture screen region."
        fi

        cleanup_picker
        trap - EXIT INT TERM HUP
        [ -s "$out" ] || {
          rm -f "$out"
          die "Captured screenshot is empty."
        }
        chmod 600 "$out"
        printf 'IMAGE_PATH: %s\n' "$out"
      }

      capture_window() {
        use_live_instance
        prune_captures
        local active monitors geom out
        active=$(hyprctl -j activewindow 2>/dev/null) || die "Cannot query active window."
        monitors=$(hyprctl -j monitors 2>/dev/null) || die "Cannot query monitors."

        geom=$(jq -rn --argjson win "$active" --argjson mons "$monitors" '
          if ($win.address // "") == "" or ($win.size[0] // 0) <= 0 or ($win.size[1] // 0) <= 0 then
            empty
          else
            ($mons | map({
              x0: .x,
              y0: .y,
              x1: (.x + (if (.transform % 2 == 0) then (.width / .scale) else (.height / .scale) end | round)),
              y1: (.y + (if (.transform % 2 == 0) then (.height / .scale) else (.width / .scale) end | round))
            })) as $bounds |
            ($bounds | map(.x0) | min) as $min_x |
            ($bounds | map(.y0) | min) as $min_y |
            ($bounds | map(.x1) | max) as $max_x |
            ($bounds | map(.y1) | max) as $max_y |
            ([$win.at[0], $min_x] | max) as $x0 |
            ([$win.at[1], $min_y] | max) as $y0 |
            ([($win.at[0] + $win.size[0]), $max_x] | min) as $x1 |
            ([($win.at[1] + $win.size[1]), $max_y] | min) as $y1 |
            if ($x1 - $x0) > 0 and ($y1 - $y0) > 0 then
              "\($x0),\($y0) \($x1 - $x0)x\($y1 - $y0)"
            else
              empty
            end
          end
        ')
        [ -n "$geom" ] || die "No focused window to capture."

        out="$capture_dir/window-$(date +%Y%m%d-%H%M%S)-$$.png"
        grim -g "$geom" "$out" 2>/dev/null || {
          rm -f "$out"
          die "Failed to capture active window."
        }
        [ -s "$out" ] || {
          rm -f "$out"
          die "Captured screenshot is empty."
        }
        chmod 600 "$out"
        printf 'IMAGE_PATH: %s\n' "$out"
      }

      capture_screen() {
        use_live_instance
        prune_captures
        local mon out
        mon=$(hyprctl -j monitors 2>/dev/null | jq -r '(map(select(.focused)) + .)[0].name // empty')
        [ -n "$mon" ] || die "Cannot determine focused monitor."

        out="$capture_dir/screen-$(date +%Y%m%d-%H%M%S)-$$.png"
        grim -o "$mon" "$out" 2>/dev/null || {
          rm -f "$out"
          die "Failed to capture monitor $mon."
        }
        [ -s "$out" ] || {
          rm -f "$out"
          die "Captured screenshot is empty."
        }
        chmod 600 "$out"
        printf 'IMAGE_PATH: %s\n' "$out"
      }

      COPIED_CHARS=0
      copy_stdin() {
        local tmp
        tmp=$(mktemp "''${XDG_RUNTIME_DIR:-/tmp}/hey-clip-write.XXXXXX")
        chmod 600 "$tmp"
        cat > "$tmp"
        if [ ! -s "$tmp" ]; then
          rm -f "$tmp"
          die "Nothing to copy (empty input)."
        fi
        COPIED_CHARS=$(wc -m < "$tmp")
        # Run wl-copy inside a transient user scope so its background clipboard
        # owner outlives both the agent's shell command and daemon restarts,
        # and never holds stdout/stderr open.
        systemd-run --user --scope --quiet --collect -- \
          sh -c "${pkgs.wl-clipboard}/bin/wl-copy < \"\$1\" >/dev/null 2>&1; rm -f \"\$1\"" _ "$tmp"
        ${lib.optionalString (cfg.desktopContext.copyHook != "") cfg.desktopContext.copyHook}
      }

      paste_stdin() {
        copy_stdin
        use_live_instance
        local active addr win_class win_title
        active=$(hyprctl -j activewindow 2>/dev/null || printf '{}')
        addr=$(jq -r '.address // empty' <<<"$active")
        if [ -z "$addr" ] || [ "$addr" = "0x0" ]; then
          printf 'Copied %s characters to clipboard (no focused window to paste into).\n' "$COPIED_CHARS"
          return 0
        fi

        sleep 0.08
        ${
        if cfg.desktopContext.pasteCommand != null
        then cfg.desktopContext.pasteCommand
        else "wtype -M ctrl -k v -m ctrl"
      }
        win_class=$(jq -r '.class // .initialClass // "window"' <<<"$active")
        win_title=$(jq -r '.title // ""' <<<"$active")
        if [ -n "$win_title" ]; then
          printf 'Pasted %s characters into %s (%s).\n' "$COPIED_CHARS" "$win_class" "$win_title"
        else
          printf 'Pasted %s characters into %s.\n' "$COPIED_CHARS" "$win_class"
        fi
      }

      case "''${1:-}" in
      selection)
        read_selection
        ;;
      clipboard)
        read_clipboard
        ;;
      capture)
        case "''${2:-region}" in
        region) capture_region ;;
        window) capture_window ;;
        screen|monitor) capture_screen ;;
        *) die "Usage: desktop-context capture [region|window|screen]" ;;
        esac
        ;;
      copy)
        copy_stdin
        printf 'Copied %s characters to clipboard.\n' "$COPIED_CHARS"
        ;;
      paste)
        paste_stdin
        ;;
      *)
        die "Usage: desktop-context {selection|clipboard|capture [region|window|screen]|copy|paste}"
        ;;
      esac
    '';
  };

  # What every agent/node can expect: a shell, the usual text tools, and on
  # Linux what the bundled desktop skill names (notify-send, playerctl, wpctl).
  basics = with pkgs;
    [
      bashInteractive
      coreutils
      findutils
      diffutils
      gnugrep
      gnused
      gawk
      procps
      curl
      jq
      ripgrep
    ]
    ++ lib.optionals isLinux [
      libnotify
      playerctl
      wireplumber
      xdg-utils
    ];

  agentPath = lib.concatStringsSep ":" (
    lib.unique (
      lib.filter (p: p != "") (
        lib.concatMap (lib.splitString ":") (
          [
            (lib.makeBinPath (
              lib.optional cfg.obsidian.enable obsidianShim
              ++ lib.optional cfg.openhue.enable cfg.openhue.package
              ++ lib.optional cfg.tmux.enable cfg.tmux.package
              ++ lib.optional cfg.defuddle.enable cfg.defuddle.package
              ++ lib.optional cfg.ytDlp.enable cfg.ytDlp.package
              ++ lib.optional cfg.gh.enable cfg.gh.package
              ++ lib.optional (isLinux && cfg.desktopContext.enable) desktopContextPkg
              ++ lib.optional cfg.browser.enable pkgs.poppler-utils
              ++ lib.optional (isLinux && cfg.messengerBridge.enable && cfg.messengerBridge.package != null) cfg.messengerBridge.package
              ++ lib.optional (cfg.agent.package != null) cfg.agent.package
              ++ lib.optional (cfg.node.agent.enable && cfg.node.agent.package != null) cfg.node.agent.package
              ++ [cfg.package]
              ++ cfg.extraPackages
              ++ basics
            ))
          ]
          ++ cfg.systemPath
        )
      )
    )
  );

  sessionTmuxTmpDir = config.home.sessionVariables.TMUX_TMPDIR or null;

  # Home Manager's programs.tmux.secureSocket exports TMUX_TMPDIR using shell
  # parameter expansion, which systemd Environment= does not evaluate. Map
  # XDG_RUNTIME_DIR expressions to systemd's %t specifier and pass literal
  # paths unchanged, while ignoring arbitrary shell expressions.
  translateSessionTmuxTmpDir = val:
    if !(builtins.isString val) || val == ""
    then null
    else if !(lib.hasInfix "$" val)
    then val
    else if
      lib.elem val [
        "$XDG_RUNTIME_DIR"
        "\${XDG_RUNTIME_DIR}"
        "\${XDG_RUNTIME_DIR:-/run/user/$(id -u)}"
        "\${XDG_RUNTIME_DIR:-\"/run/user/$(id -u)\"}"
      ]
    then "%t"
    else if lib.hasPrefix "$XDG_RUNTIME_DIR/" val && !(lib.hasInfix "$" (lib.removePrefix "$XDG_RUNTIME_DIR/" val))
    then "%t/${lib.removePrefix "$XDG_RUNTIME_DIR/" val}"
    else if lib.hasPrefix "\${XDG_RUNTIME_DIR}/" val && !(lib.hasInfix "$" (lib.removePrefix "\${XDG_RUNTIME_DIR}/" val))
    then "%t/${lib.removePrefix "\${XDG_RUNTIME_DIR}/" val}"
    else null;

  inferredTmuxTmpDir =
    if !cfg.tmux.enable
    then null
    else let
      fromSession = translateSessionTmuxTmpDir sessionTmuxTmpDir;
    in
      if fromSession != null
      then fromSession
      else if (config.programs.tmux.enable or false) && (config.programs.tmux.secureSocket or false)
      then "%t"
      else null;

  /*
  A long answer's window must not belong to the service: with the default
  KillMode a restart of the daemon would close it. systemd-run --scope puts
  the viewer into a scope unit of its own.
  */
  viewerLauncher = lib.optionals isLinux [
    "${pkgs.systemd}/bin/systemd-run"
    "--user"
    "--scope"
    "--quiet"
    "--collect"
    "--"
  ];

  supertonicVoiceSid = {
    F1 = 0;
    F2 = 1;
    F3 = 2;
    F4 = 3;
    F5 = 4;
    M1 = 5;
    M2 = 6;
    M3 = 7;
    M4 = 8;
    M5 = 9;
  };

  supertonic3Model = let
    tarball = pkgs.fetchurl {
      url = "https://github.com/k2-fsa/sherpa-onnx/releases/download/tts-models/sherpa-onnx-supertonic-3-tts-int8-2026-05-11.tar.bz2";
      hash = "sha256-gvqW+RxO+Kuq46FKP0FT+s+Ivtgh0fczHOwnAPQyxCc=";
    };
  in
    pkgs.runCommand "sherpa-onnx-supertonic-3-tts-int8-2026-05-11" {} ''
      mkdir -p "$out"
      tar -xjf ${tarball} --strip-components=1 -C "$out"
    '';

  # HAL 2 (2001: A Space Odyssey Discovery One console baritone):
  # -1.5 semitones with formants preserved, smooth 120-5400 Hz analog console band,
  # warm 220 Hz body, de-essed 4.2 kHz, silky 3.5:1 leveling, whisper-subtle 18 ms console halo.
  hal2DspFilter = lib.concatStringsSep "," [
    "rubberband=pitch=0.917:formant=preserved:transients=smooth:smoothing=on"
    "highpass=f=120"
    "lowpass=f=5400"
    "equalizer=f=220:width_type=o:width=1.3:g=2.0"
    "equalizer=f=4200:width_type=o:width=1.2:g=-2.5"
    "acompressor=threshold=-22dB:ratio=3.5:attack=10:release=110:makeup=2"
    "aecho=0.92:0.88:18:0.11"
    "alimiter=limit=0.92"
  ];

  effectiveSupertonicModelDir =
    if cfg.speak.supertonic.modelDir != null
    then cfg.speak.supertonic.modelDir
    else if cfg.speak.defaultVoices
    then supertonic3Model
    else null;

  effectiveSupertonicSid = supertonicVoiceSid.${cfg.speak.supertonic.voice};

  effectiveSupertonicDspFilter =
    if cfg.speak.supertonic.dspFilter != null
    then cfg.speak.supertonic.dspFilter
    else if cfg.speak.supertonic.dspPreset == "hal2"
    then hal2DspFilter
    else "";

  useSupertonicSpeak =
    isLinux
    && cfg.speak.enable
    && cfg.speak.engine == "supertonic"
    && cfg.speak.command == []
    && cfg.speak.commandEn == []
    && cfg.speak.commandDe == []
    && cfg.speak.supertonic.package != null
    && effectiveSupertonicModelDir != null;

  supertonicSpeakScript = let
    synthCmd = lib.concatStringsSep " " [
      "${lib.getExe' cfg.speak.supertonic.package "hey-computer-tts"}"
      "synth"
      "--lang"
      ''"$lang"''
      "--model-dir"
      (lib.escapeShellArg (toString effectiveSupertonicModelDir))
      "--sid"
      (toString effectiveSupertonicSid)
      "--speed"
      (toString cfg.speak.supertonic.speed)
      "--steps"
      (toString cfg.speak.supertonic.steps)
      "--threads"
      (toString cfg.speak.supertonic.threads)
    ];
    playbackPipeline =
      if effectiveSupertonicDspFilter != ""
      then ''
        ${synthCmd} \
          | ${lib.getExe' cfg.speak.supertonic.ffmpegPackage "ffmpeg"} -v error \
              -f f32le -ar 44100 -ac 1 -i pipe:0 \
              -af ${lib.escapeShellArg effectiveSupertonicDspFilter} \
              -f s16le -ar 44100 -ac 1 pipe:1 \
          | ${lib.getExe' pkgs.pipewire "pw-play"} --raw --rate 44100 --channels 1 --format s16 -
      ''
      else ''
        ${synthCmd} \
          | ${lib.getExe' pkgs.pipewire "pw-play"} --raw --rate 44100 --channels 1 --format f32 -
      '';
  in
    pkgs.writeShellScript "hey-computer-speak-supertonic" ''
      set -euo pipefail
      lang="''${1:-en}"
      ${playbackPipeline}
    '';

  supertonicSpeakBin = pkgs.writeShellScriptBin "hey-computer-speak" ''
    exec ${supertonicSpeakScript} "$@"
  '';

  mkPiperVoice = {
    name,
    onnxUrl,
    onnxHash,
    jsonUrl,
    jsonHash,
  }: let
    onnx = pkgs.fetchurl {
      url = onnxUrl;
      hash = onnxHash;
    };
    jsonCfg = pkgs.fetchurl {
      url = jsonUrl;
      hash = jsonHash;
    };
  in
    pkgs.linkFarm "piper-voice-${name}" [
      {
        name = "${name}.onnx";
        path = onnx;
      }
      {
        name = "${name}.onnx.json";
        path = jsonCfg;
      }
    ];

  piperVoiceEn = mkPiperVoice {
    name = "en_US-lessac-medium";
    onnxUrl = "https://huggingface.co/rhasspy/piper-voices/resolve/v1.0.0/en/en_US/lessac/medium/en_US-lessac-medium.onnx";
    onnxHash = "sha256-Xv4J5pkCGHgnr2RuGm6dJp3udp+Yd9F7FrG0buqvAZ8=";
    jsonUrl = "https://huggingface.co/rhasspy/piper-voices/resolve/v1.0.0/en/en_US/lessac/medium/en_US-lessac-medium.onnx.json";
    jsonHash = "sha256-7+GcQXvtBV8taZCCSMa6ZQ+hNbyGiw5quz2hgdq2kKA=";
  };

  piperVoiceDe = mkPiperVoice {
    name = "de_DE-thorsten-high";
    onnxUrl = "https://huggingface.co/rhasspy/piper-voices/resolve/v1.0.0/de/de_DE/thorsten/high/de_DE-thorsten-high.onnx";
    onnxHash = "sha256-nfHEPGEUnvmznmGOK4YfvkHh/OqTkLLaxi6HYVc+pPE=";
    jsonUrl = "https://huggingface.co/rhasspy/piper-voices/resolve/v1.0.0/de/de_DE/thorsten/high/de_DE-thorsten-high.onnx.json";
    jsonHash = "sha256-bec0RE5MP54zt+vidG28GbcehfYT55xlrPYjIAuZp2o=";
  };

  mkPiperScript = lang: model: rate:
    pkgs.writeShellScript "hey-computer-speak-${lang}" ''
      set -euo pipefail
      ${lib.getExe' cfg.speak.package "piper"} --model ${lib.escapeShellArg (toString model)} --output-raw \
        | ${lib.getExe' pkgs.pipewire "pw-play"} --raw --rate ${toString rate} --channels 1 --format s16 -
    '';

  effectiveVoiceEn =
    if cfg.speak.voiceEn != null
    then cfg.speak.voiceEn
    else if cfg.speak.defaultVoices
    then "${piperVoiceEn}/en_US-lessac-medium.onnx"
    else null;

  effectiveVoiceDe =
    if cfg.speak.voiceDe != null
    then cfg.speak.voiceDe
    else if cfg.speak.defaultVoices
    then "${piperVoiceDe}/de_DE-thorsten-high.onnx"
    else null;

  speakCommand =
    if cfg.speak.command != []
    then cfg.speak.command
    else
      lib.optionals useSupertonicSpeak [
        "${supertonicSpeakScript}"
        "{lang}"
      ];

  speakCommandEn =
    if cfg.speak.commandEn != []
    then cfg.speak.commandEn
    else
      lib.optionals (isLinux && cfg.speak.engine == "piper" && cfg.speak.package != null && effectiveVoiceEn != null) [
        "${mkPiperScript "en" effectiveVoiceEn cfg.speak.sampleRateEn}"
      ];

  speakCommandDe =
    if cfg.speak.commandDe != []
    then cfg.speak.commandDe
    else
      lib.optionals (isLinux && cfg.speak.engine == "piper" && cfg.speak.package != null && effectiveVoiceDe != null) [
        "${mkPiperScript "de" effectiveVoiceDe cfg.speak.sampleRateDe}"
      ];

  googleWorkspacePython = pkgs.python3.withPackages (_: cfg.googleWorkspace.package.dependencies or []);

  # Standalone OAuth helper so authenticating or extending scopes for an account
  # opens an optional browser command/profile, shows missing scopes, and
  # verifies the saved token covers required scopes + refresh_token.
  googleWorkspaceAuth = pkgs.writeShellScriptBin "google-workspace-auth" ''
    set -euo pipefail
    if [ "$#" -lt 1 ] || [ "$#" -gt 2 ]; then
      echo "Usage: google-workspace-auth <email> [browser-role]" >&2
      echo "       google-workspace-auth --status" >&2
      exit 2
    fi

    mode="auth"
    email=""
    profile_role=""
    if [ "$1" = "--status" ]; then
      if [ "$#" -ne 1 ]; then
        echo "Usage: google-workspace-auth --status" >&2
        exit 2
      fi
      mode="status"
    else
      email="$1"
      profile_role="''${2:-}"
    fi

    secret_path=${lib.escapeShellArg cfg.googleWorkspace.clientSecretFile}
    creds_dir=${lib.escapeShellArg cfg.googleWorkspace.credentialsDir}
    if [ "$mode" = "auth" ] && [ ! -f "$secret_path" ]; then
      echo "Missing Google OAuth Desktop client JSON at: $secret_path" >&2
      exit 1
    fi
    ${pkgs.coreutils}/bin/install -d -m 700 "$creds_dir"

    export PYTHONPATH=${lib.escapeShellArg "${cfg.googleWorkspace.package}/${pkgs.python3.sitePackages}"}
    export WORKSPACE_MCP_CREDENTIALS_DIR="$creds_dir"
    export GOOGLE_CLIENT_SECRET_PATH="$secret_path"
    export MCP_SINGLE_USER_MODE=${
      if cfg.googleWorkspace.singleUser
      then "1"
      else "0"
    }
    export OAUTHLIB_INSECURE_TRANSPORT=1
    export BROWSER=${lib.escapeShellArg "${pkgs.coreutils}/bin/false"}
    export OPEN_BROWSER_CMD=${
      lib.escapeShellArg (
        if cfg.googleWorkspace.openBrowserCommand != null
        then cfg.googleWorkspace.openBrowserCommand
        else ""
      )
    }
    export OPEN_BROWSER_ROLE="$profile_role"
    export GW_MODE="$mode"
    export GW_TOOLS=${lib.escapeShellArg (lib.concatStringsSep " " cfg.googleWorkspace.tools)}
    export GW_PERMISSIONS=${lib.escapeShellArg (lib.concatStringsSep " " cfg.googleWorkspace.permissions)}

    exec ${googleWorkspacePython}/bin/python3 - "$email" <<'PY'
    import asyncio
    import json
    import os
    import re
    import shlex
    import socket
    import subprocess
    import sys
    import time
    from urllib.parse import quote, unquote

    # Bind an ephemeral loopback port before importing `auth.*` so this CLI
    # helper always runs its own isolated OAuth callback server (with the newly
    # configured scopes and its own PKCE state) instead of colliding with or
    # delegating to a running `workspace-mcp` daemon child.
    if os.environ.get("GW_MODE") == "auth":
        with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as _sock:
            _sock.bind(("127.0.0.1", 0))
            os.environ["WORKSPACE_MCP_PORT"] = str(_sock.getsockname()[1])
            os.environ["WORKSPACE_MCP_RESOLVED_PORT"] = "1"

    from auth.google_auth import start_auth_flow
    from auth.oauth_callback_server import (
        cleanup_oauth_callback_server,
        ensure_stdio_oauth_callback_available,
    )
    from auth.oauth_config import get_oauth_redirect_uri, set_transport_mode
    from auth.permissions import parse_permissions_arg, set_permissions
    from auth.scopes import get_current_scopes, has_required_scopes, set_enabled_tools

    mode = os.environ["GW_MODE"]
    email = sys.argv[1]
    creds_dir = os.environ["WORKSPACE_MCP_CREDENTIALS_DIR"]
    role = os.environ.get("OPEN_BROWSER_ROLE", "")
    open_browser_cmd = os.environ.get("OPEN_BROWSER_CMD", "")
    perms_spec = [p for p in os.environ.get("GW_PERMISSIONS", "").split() if p]
    tools = [t for t in os.environ.get("GW_TOOLS", "").split() if t]


    def configure_scopes() -> tuple[list[str], list[str]]:
        set_transport_mode("stdio")
        if perms_spec:
            perms = parse_permissions_arg(perms_spec)
            set_permissions(perms)
            services = list(perms.keys())
        else:
            services = tools
        set_enabled_tools(services)
        return services, get_current_scopes()


    def short_scope(scope: str) -> str:
        prefix = "https://www.googleapis.com/auth/"
        return scope[len(prefix):] if scope.startswith(prefix) else scope


    def missing_scopes_for_file(path: str, required: list[str]) -> tuple[list[str], bool]:
        if not os.path.exists(path):
            return list(required), False
        with open(path, "r", encoding="utf-8") as fh:
            data = json.load(fh)
        granted = data.get("scopes") or []
        missing = [s for s in required if not has_required_scopes(granted, [s])]
        return missing, bool(data.get("refresh_token"))


    def run_status() -> int:
        services, required = configure_scopes()
        print(f"Configured services: {', '.join(services)} ({len(required)} scopes)")
        if not os.path.isdir(creds_dir):
            print(f"No credentials directory at {creds_dir}")
            return 1
        files = sorted(
            f for f in os.listdir(creds_dir)
            if f.endswith(".json") and f != "oauth_states.json"
        )
        if not files:
            print(f"No account tokens found in {creds_dir}")
            return 0
        rc = 0
        for fname in files:
            path = os.path.join(creds_dir, fname)
            missing, has_refresh = missing_scopes_for_file(path, required)
            if not missing and has_refresh:
                print(f"  OK       {fname} (all {len(required)} scopes + refresh_token)")
            else:
                rc = 1
                parts = []
                if missing:
                    parts.append("missing: " + ", ".join(short_scope(s) for s in missing))
                if not has_refresh:
                    parts.append("no refresh_token")
                print(f"  UPGRADE  {fname} ({'; '.join(parts)})")
        return rc


    async def run_auth() -> int:
        services, required = configure_scopes()
        target = os.path.join(creds_dir, f"{quote(email, safe='@._-')}.json")
        before = os.path.getmtime(target) if os.path.exists(target) else 0.0

        if os.path.exists(target):
            missing, has_refresh = missing_scopes_for_file(target, required)
            if missing:
                print(
                    f"Extending OAuth token for {email} — missing {len(missing)} scope(s): "
                    + ", ".join(short_scope(s) for s in missing),
                    flush=True,
                )
            elif not has_refresh:
                print(f"Re-authorizing {email} to obtain a refresh_token.", flush=True)
            else:
                print(
                    f"Existing token for {email} already covers all {len(required)} scopes; re-authorizing anyway.",
                    flush=True,
                )
        else:
            print(f"Authorizing new account {email} for: {', '.join(services)}", flush=True)

        ok, err = ensure_stdio_oauth_callback_available()
        if not ok:
            port = os.environ.get("WORKSPACE_MCP_PORT", "8000")
            print(f"ERROR: Could not start OAuth callback server on localhost:{port}: {err}", file=sys.stderr)
            return 1

        msg = await start_auth_flow(
            user_google_email=email,
            service_name="Google Workspace (" + ", ".join(services) + ")",
            redirect_uri=get_oauth_redirect_uri(),
        )
        match = re.search(r"https://accounts\.google\.com/\S+", msg)
        url = match.group(0).rstrip(")") if match else None

        if url and open_browser_cmd:
            cmd = shlex.split(open_browser_cmd)
            if role:
                subprocess.run([*cmd, role, url], check=False)
                print(f"Opened {role} browser profile for {email}.", flush=True)
            else:
                subprocess.run([*cmd, url], check=False)
                print(f"Opened browser for {email}.", flush=True)
        if url:
            print(f"\nAuthorization URL for {email}:\n\n  {url}\n", flush=True)
        else:
            print(msg, flush=True)

        redirect_uri = get_oauth_redirect_uri()
        print(f"Waiting up to 10 minutes for {redirect_uri} ...", flush=True)
        deadline = time.time() + 600
        want_lower = email.strip().lower()
        try:
            while time.time() < deadline:
                matched_path = None
                if os.path.exists(target) and os.path.getmtime(target) > before:
                    matched_path = target
                elif os.path.isdir(creds_dir):
                    for fname in os.listdir(creds_dir):
                        if not fname.endswith(".json") or fname == "oauth_states.json":
                            continue
                        cand = os.path.join(creds_dir, fname)
                        if os.path.getmtime(cand) <= before:
                            continue
                        stem = unquote(fname[:-5]).strip().lower()
                        if stem == want_lower:
                            matched_path = cand
                            break
                if matched_path:
                    os.chmod(matched_path, 0o600)
                    await asyncio.sleep(0.5)
                    missing_after, has_refresh_after = missing_scopes_for_file(matched_path, required)
                    print(f"Saved credentials (0600) to {matched_path}", flush=True)
                    if missing_after:
                        print(
                            "WARNING: Partial OAuth grant — still missing scopes: "
                            + ", ".join(short_scope(s) for s in missing_after),
                            file=sys.stderr,
                        )
                        return 2
                    if not has_refresh_after:
                        print(
                            "WARNING: Saved token has no refresh_token; revoke app access in Google Account settings and re-run.",
                            file=sys.stderr,
                        )
                        return 2
                    print(f"Verified all {len(required)} scopes and refresh_token for {email}.", flush=True)
                    return 0
                await asyncio.sleep(0.5)
            print("Timed out waiting for OAuth callback.", file=sys.stderr)
            return 1
        finally:
            cleanup_oauth_callback_server()


    if mode == "status":
        raise SystemExit(run_status())
    raise SystemExit(asyncio.run(run_auth()))
    PY
  '';

  # Translate programs.hey-computer.mcp.servers into settings.mcp.<name>,
  # routing `{ file = "/abs/path"; }` entries into env_files / header_files so
  # secrets never land in config.toml or /nix/store. Tolerates explicit `null`
  # fields emitted by Home Manager's `programs.mcp.servers.*` submodule.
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

  # Refused at build time when the program would refuse it at start.
  checkedConfig = settings: let
    toml = tomlFormat.generate "hey-computer-config.toml" settings;
  in
    pkgs.runCommand "hey-computer-config.toml" {} ''
      ${lib.getExe cfg.package} --config ${toml} debug config > /dev/null
      cp ${toml} $out
    '';

  configFile = checkedConfig cfg.settings;

  bridgeSettings =
    lib.recursiveUpdate (
      {
        read_only = true;
        state_dir = cfg.messengerBridge.stateDir;
      }
      // lib.optionalAttrs (cfg.messengerBridge.signalDesktopDir != null) {
        signal.desktop_dir = cfg.messengerBridge.signalDesktopDir;
      }
    )
    cfg.messengerBridge.settings;

  bridgeConfigFile = tomlFormat.generate "hey-computer-bridge.toml" bridgeSettings;

  bridgeReadOnlyPaths =
    cfg.messengerBridge.extraBindReadOnlyPaths
    ++ lib.optional (cfg.messengerBridge.signalDesktopDir != null) cfg.messengerBridge.signalDesktopDir;

  threadsConfigured =
    cfg.threads.maxConcurrent
    != null
    || cfg.threads.maxQueued != null
    || cfg.threads.warmSessions != null
    || cfg.threads.warmTtlSecs != null
    || cfg.threads.fastReturnSecs != null
    || cfg.threads.questionTimeoutSecs != null
    || cfg.threads.networkRecoveryTimeoutSecs != null
    || cfg.threads.narrationMaxChars != null;

  projectsConfigured =
    cfg.projects.enable
    != null
    || cfg.projects.vaultDir != null
    || cfg.projects.memoryMaxChars != null
    || cfg.projects.doneVisibleDays != null
    || cfg.projects.indexMaxChars != null
    || cfg.projects.hubExcerptMaxChars != null;

  callerConfigured =
    cfg.caller.maxConcurrent
    != null
    || cfg.caller.maxQueued != null
    || cfg.caller.profile != null;

  phoneAgentConfigured =
    cfg.phoneAgent.profile
    != null
    || cfg.phoneAgent.maxWaitSecs != null
    || cfg.phoneAgent.warmTtlSecs != null
    || cfg.phoneAgent.warmSessions != null;

  codingConfigured =
    cfg.coding.defaultCli
    != null
    || cfg.coding.workCli != null
    || cfg.coding.maxConcurrent != null
    || cfg.coding.claudeBin != null
    || cfg.coding.claudeAcpBin != null
    || cfg.coding.agyBin != null
    || cfg.coding.claudePermissionMode != null
    || cfg.coding.claudeChrome != null
    || cfg.coding.claudeBgWaitCeilingMs != null
    || cfg.coding.direnv != null
    || cfg.coding.agyModel != null;

  clientConfigured =
    cfg.client.apiUrl
    != null
    || cfg.client.dashboardUrl != null
    || cfg.client.certDir != null
    || cfg.client.serverCaCert != null
    || cfg.client.preferLocalSocket != null
    || cfg.client.hostName != null
    || cfg.client.location != null;

  nodeCapsConfigured =
    cfg.node.capabilities.gatherContext
    != null
    || cfg.node.capabilities.present != null
    || cfg.node.capabilities.dismiss != null
    || cfg.node.capabilities.clipboardCopy != null
    || cfg.node.capabilities.openUrl != null
    || cfg.node.capabilities.openViewer != null
    || cfg.node.capabilities.exec != null
    || cfg.node.capabilities.tts != null
    || cfg.node.capabilities.coding != null
    || cfg.node.capabilities.fileRead != null
    || cfg.node.capabilities.fileWrite != null
    || cfg.node.capabilities.playAlbum != null
    || cfg.node.capabilities.lights != null;

  nodeAgentConfigured =
    cfg.node.agent.enable
    || cfg.node.agent.warmSessions != null
    || cfg.node.agent.warmTtlSecs != null
    || cfg.node.agent.idleTimeoutSecs != null
    || cfg.node.agent.maxConcurrent != null
    || cfg.node.agent.maxTurnSecs != null;

  nodeConfigured =
    cfg.mode
    == "node"
    || cfg.node.socket != null
    || cfg.node.heartbeatSecs != null
    || cfg.node.certRenewBeforeDays != null
    || cfg.node.allowExec != null
    || cfg.node.execTimeoutSecs != null
    || cfg.node.execMaxOutputBytes != null
    || cfg.node.locationTag != null
    || cfg.node.presenceCmd != []
    || nodeCapsConfigured
    || nodeAgentConfigured;
in {
  options.programs.hey-computer = {
    enable = mkEnableOption "Hey Computer, a daemon for Computer that keeps one ACP agent warm";

    mode = mkOption {
      type = types.enum ["daemon" "node"];
      default = "daemon";
      description = ''
        Service runtime mode: `"daemon"` runs the full local Hey Computer daemon
        (default, backward-compatible); `"node"` runs the thin cross-platform
        workstation Host Node (`hey-computer node`) connecting outbound via
        mandatory-mTLS WSS to a central server (`systemd` on Linux,
        `launchd` on macOS).
      '';
    };

    client = {
      apiUrl = mkOption {
        type = types.nullOr types.str;
        default = null;
        example = "https://api.hc.example.com";
        description = "Base URL of the mandatory-mTLS API surface (`client.api_url`).";
      };

      dashboardUrl = mkOption {
        type = types.nullOr types.str;
        default = null;
        example = "https://hc.example.com";
        description = "Base URL of the Passkey-gated web dashboard (`client.dashboard_url`).";
      };

      certDir = mkOption {
        type = types.nullOr types.str;
        default = null;
        description = "Directory holding client mTLS credentials (`client.cert_dir`; empty defaults to `<state_dir>/client-pki`).";
      };

      serverCaCert = mkOption {
        type = types.nullOr types.str;
        default = null;
        description = "Optional custom server CA certificate PEM path (`client.server_ca_cert`).";
      };

      preferLocalSocket = mkOption {
        type = types.nullOr types.bool;
        default = null;
        description = "Prefer the local compatibility Unix socket before dialing `api_url` (`client.prefer_local_socket`).";
      };

      hostName = mkOption {
        type = types.nullOr types.str;
        default = null;
        example = "workstation-a";
        description = "Friendly host name stamped onto remote `OriginContext` (`client.host_name`).";
      };

      location = mkOption {
        type = types.nullOr types.str;
        default = null;
        example = "home";
        description = "Static location tag stamped onto remote `OriginContext` (`client.location`).";
      };
    };

    node = {
      socket = mkOption {
        type = types.nullOr types.str;
        default = null;
        description = "Local compatibility Unix socket path (`node.socket`; empty defaults to `$XDG_RUNTIME_DIR/hey-computer.sock`).";
      };

      heartbeatSecs = mkOption {
        type = types.nullOr (types.ints.between 5 300);
        default = null;
        description = "Interval in seconds between presence heartbeats (`node.heartbeat_secs`, 5..=300).";
      };

      certRenewBeforeDays = mkOption {
        type = types.nullOr (types.ints.between 1 60);
        default = null;
        description = "Renew the client mTLS certificate when fewer than this many days remain (`node.cert_renew_before_days`, 1..=60).";
      };

      allowExec = mkOption {
        type = types.nullOr types.bool;
        default = null;
        description = "Permit `Human`-lane non-root `NodeRpc::Exec`, `NodeRpc::ReadFile` and `NodeRpc::WriteFile` requests on this host node (`node.allow_exec`).";
      };

      execTimeoutSecs = mkOption {
        type = types.nullOr (types.ints.between 1 600);
        default = null;
        description = "Default timeout in seconds for `NodeRpc::Exec` (`node.exec_timeout_secs`, 1..=600).";
      };

      execMaxOutputBytes = mkOption {
        type = types.nullOr (types.ints.between 4096 4194304);
        default = null;
        description = "Maximum captured bytes per stdout/stderr stream (`node.exec_max_output_bytes`).";
      };

      locationTag = mkOption {
        type = types.nullOr types.str;
        default = null;
        description = "Static location tag overriding `client.location` (`node.location_tag`).";
      };

      presenceCmd = mkOption {
        type = types.listOf types.str;
        default = [];
        description = "Optional command vector emitting `{locked, idle_secs, active_window_hint}` JSON (`node.presence_cmd`).";
      };

      agent = {
        enable = mkOption {
          type = types.bool;
          default = false;
          description = ''
            Let the central server give tasks to an agent on this host node
            (`node.agent.enabled`). It is an `agy` process of its own that works
            with this user's rights and login. Also needs `node.allow_exec` and
            `agy` on the service's `PATH`: see {option}`node.agent.package`.
          '';
        };

        package = mkOption {
          type = types.nullOr types.package;
          default = null;
          description = ''
            Package that provides `agy` for the node's agent, put on the
            service's `PATH`. `null` when `agy` is there already, through
            {option}`agent.package`, {option}`extraPackages` or
            {option}`systemPath`.
          '';
        };

        skills = mkOption {
          type = types.listOf types.path;
          default = nodeAgentSkillDirs;
          defaultText = literalExpression "the bundled skills that work on a workstation and whose tool is enabled";
          description = ''
            Skill directories for the node's agent (`node.agent.skills`). The
            default does not depend on {option}`skills.enable`.
          '';
        };

        warmSessions = mkOption {
          type = types.nullOr (types.ints.between 1 64);
          default = null;
          description = "How many of the agent's sessions stay open, one per conversation (`node.agent.warm_sessions`, 1..=64).";
        };

        warmTtlSecs = mkOption {
          type = types.nullOr (types.ints.between 1 86400);
          default = null;
          description = "Close a session after this many seconds without a task (`node.agent.warm_ttl_secs`).";
        };

        idleTimeoutSecs = mkOption {
          type = types.nullOr (types.ints.between 1 86400);
          default = null;
          description = "Stop the agent after this many seconds without a task (`node.agent.idle_timeout_secs`).";
        };

        maxConcurrent = mkOption {
          type = types.nullOr (types.ints.between 1 16);
          default = null;
          description = "How many tasks the agent may run at once (`node.agent.max_concurrent`, 1..=16).";
        };

        maxTurnSecs = mkOption {
          type = types.nullOr (types.ints.between 1 86400);
          default = null;
          description = "Stop a task that takes longer than this many seconds (`node.agent.max_turn_secs`).";
        };
      };

      capabilities = {
        gatherContext = mkOption {
          type = types.nullOr types.bool;
          default = null;
          description = "Advertise `gather_context` capability (`node.capabilities.gather_context`).";
        };

        present = mkOption {
          type = types.nullOr types.bool;
          default = null;
          description = "Advertise `present` capability (`node.capabilities.present`).";
        };

        dismiss = mkOption {
          type = types.nullOr types.bool;
          default = null;
          description = "Advertise `dismiss` capability (`node.capabilities.dismiss`).";
        };

        clipboardCopy = mkOption {
          type = types.nullOr types.bool;
          default = null;
          description = "Advertise `clipboard_copy` capability (`node.capabilities.clipboard_copy`).";
        };

        openUrl = mkOption {
          type = types.nullOr types.bool;
          default = null;
          description = "Advertise `open_url` capability (`node.capabilities.open_url`).";
        };

        openViewer = mkOption {
          type = types.nullOr types.bool;
          default = null;
          description = "Advertise `open_viewer` capability (`node.capabilities.open_viewer`).";
        };

        exec = mkOption {
          type = types.nullOr types.bool;
          default = null;
          description = "Advertise `exec` capability (`node.capabilities.exec`).";
        };

        tts = mkOption {
          type = types.nullOr types.bool;
          default = null;
          description = "Advertise `tts` capability (`node.capabilities.tts`).";
        };

        coding = mkOption {
          type = types.nullOr types.bool;
          default = null;
          description = "Advertise `coding` capability (`node.capabilities.coding`).";
        };

        fileRead = mkOption {
          type = types.nullOr types.bool;
          default = null;
          description = "Advertise `file_read` capability: the server may read files with this user's rights. Also needs `exec` and `node.allow_exec` (`node.capabilities.file_read`).";
        };

        fileWrite = mkOption {
          type = types.nullOr types.bool;
          default = null;
          description = "Advertise `file_write` capability: the server may write files with this user's rights. Also needs `exec` and `node.allow_exec` (`node.capabilities.file_write`).";
        };

        playAlbum = mkOption {
          type = types.nullOr types.bool;
          default = null;
          description = "Advertise `play_album` capability if `random-album-of-the-day` is on the service's `PATH`: the button of an album card may start the album here (`node.capabilities.play_album`).";
        };

        lights = mkOption {
          type = types.nullOr types.bool;
          default = null;
          description = "Advertise `lights` capability if `openhue` is on the service's `PATH`: the controls of a card may switch the Hue lights from here (`node.capabilities.lights`).";
        };
      };
    };

    package = mkOption {
      type = types.package;
      default = self.packages.${system}.default;
      defaultText = literalExpression "hey-computer.packages.\${system}.default";
      description = "The hey-computer package.";
    };

    settings = mkOption {
      type = types.submodule {freeformType = tomlFormat.type;};
      default = {};
      example = literalExpression ''
        {
          threads = {
            max_concurrent = 4;
            warm_ttl_secs = 1800;
          };
          permissions.deny = ["sudo" "su" "doas" "pkexec" "run0" "shutdown"];
          instructions.extra = "Prefer metric units. Answer in kilometres and degrees Celsius.";
          context = {
            time = true;
            desktop = true;
          };
          present.max_chars = 300;
          # Automated work (scheduled jobs, notification and messenger
          # enrichment, phone self-chat, distill) on a Gemini API key, here
          # through a local proxy that holds the key.
          automation.base_url = "http://127.0.0.1:8765";
        }
      '';
      description = ''
        Contents of {file}`~/.config/hey-computer/config.toml`; the keys are
        defined on `Config` in `src/config.rs`, and `hey-computer debug
        config` prints them with their defaults. The module fills in `instructions.vault`,
        `instructions.memory_file`, `instructions.skills`, `present.viewer` and
        `present.clipboard` from its own options. The file is checked with the
        package's own binary when it is built, so an unknown key fails the
        build.

        Automated work runs on a second agent signed in with a Gemini API key
        and is refused until `automation.base_url` (a key-holding proxy) or
        `automation.api_key_file` is set, or `automation.auth = "oauth"`.
        Never put the key itself here: this file is in the Nix store.
      '';
    };

    agent = {
      package = mkOption {
        type = types.nullOr types.package;
        default = pkgs.antigravity-cli or null;
        defaultText = literalExpression "pkgs.antigravity-cli or null";
        description = ''
          The package that provides the agent command (`agy` by default), put
          on the agent's PATH. Null expects it elsewhere on the PATH, or an
          absolute path in `settings.agent.command`.
        '';
      };

      waitForKeyring = mkOption {
        type = types.bool;
        default = isLinux;
        defaultText = literalExpression "pkgs.stdenv.hostPlatform.isLinux";
        description = ''
          Wait for the Freedesktop Secret Service (`org.freedesktop.secrets`
          default collection) to unlock before warm-starting the ACP agent
          (`settings.agent.wait_for_keyring`). Degrades cleanly when no Secret
          Service is present on the session bus.
        '';
      };
    };

    extraPackages = mkOption {
      type = types.listOf types.package;
      default = [];
      example = literalExpression "[pkgs.python3 pkgs.wl-clipboard]";
      description = ''
        Put on the agent's PATH, ahead of {option}`systemPath`. Everything
        on that PATH can be run by the agent without confirmation.
      '';
    };

    systemPath = mkOption {
      type = types.listOf types.str;
      default =
        if isDarwin
        then [
          "${config.home.profileDirectory}/bin"
          "/etc/profiles/per-user/${config.home.username}/bin"
          "/run/current-system/sw/bin"
          "/opt/homebrew/bin"
          "/usr/local/bin"
          "/usr/bin"
          "/bin"
          "/usr/sbin"
          "/sbin"
        ]
        else [
          "${config.home.profileDirectory}/bin"
          "/etc/profiles/per-user/${config.home.username}/bin"
          "/run/current-system/sw/bin"
          "/run/wrappers/bin"
          "/usr/local/bin"
          "/usr/bin"
          "/bin"
        ];
      defaultText = literalExpression ''
        Linux: ["''${config.home.profileDirectory}/bin" "/etc/profiles/per-user/''${config.home.username}/bin" "/run/current-system/sw/bin" "/run/wrappers/bin" "/usr/local/bin" "/usr/bin" "/bin"];
        Darwin: adds "/opt/homebrew/bin", "/usr/sbin", "/sbin" and omits "/run/wrappers/bin".
      '';
      description = ''
        Directories searched after the packages, so both the daemon (for
        `context.desktop`) and the agent find the user's own programs (on
        NixOS, `hyprctl` lives here). Directories that do not exist are
        harmless. `/run/wrappers/bin` holds `sudo` on NixOS: it is on the PATH
        so that a privileged command the agent runs itself fails with a clear
        message because of NoNewPrivileges, rather than for want of a program.
      '';
    };

    vault = mkOption {
      type = types.nullOr types.str;
      default = null;
      example = "/home/alice/Documents/Notes";
      description = ''
        An Obsidian vault the agent may read and write without confirmation.
        Sets `instructions.vault`. The vault is named in the agent's
        instructions but is not one of its workspace directories, so an
        AGENTS.md in the vault is not loaded as instructions.
      '';
    };

    memory = {
      file = mkOption {
        type = types.nullOr types.str;
        default = "${config.xdg.configHome}/hey-computer/memory.md";
        defaultText = literalExpression ''"''${config.xdg.configHome}/hey-computer/memory.md"'';
        description = ''
          Optional user-owned Markdown memory file loaded into `AGENTS.md` when
          the agent starts (and refreshed automatically once idle outside active
          conversations if edited on disk). Sets `instructions.memory_file`. A
          missing or empty file is ignored; null disables memory loading. Keep
          this file outside the vault.
        '';
      };

      extraFiles = mkOption {
        type = types.listOf (types.either types.path types.str);
        default = [];
        example = literalExpression ''["''${config.xdg.stateHome}/hey-computer/memory.md"]'';
        description = ''
          Additional Markdown memory files (outside the vault) appended after
          {option}`memory.file` within `instructions.memory_max_chars` — for
          example pairing a read-only `agenix` bootstrap file with a mutable
          state-directory memory file. Sets `instructions.memory_files`.
        '';
      };
    };

    obsidian = {
      enable = mkOption {
        type = types.bool;
        default = cfg.vault != null;
        defaultText = literalExpression "config.programs.hey-computer.vault != null";
        description = ''
          The obsidian-skills (obsidian-cli, obsidian-markdown,
          obsidian-bases, json-canvas) and the `obsidian` shim on the agent's
          PATH. The shim drives the running Obsidian application through its
          command-line client, `eval` and `delete` included.
        '';
      };

      package = mkOption {
        type = types.package;
        default = pkgs.obsidian;
        defaultText = literalExpression "pkgs.obsidian";
        description = "The Obsidian package whose `bin/obsidian-cli` the shim runs.";
      };
    };

    openhue = {
      enable = mkEnableOption ''
        Philips Hue control via openhue-cli: puts `openhue` on the agent's PATH
        and links the bundled `openhue` skill when {option}`skills.enable` is set
      '';

      package = mkOption {
        type = types.package;
        default = pkgs.openhue-cli;
        defaultText = literalExpression "pkgs.openhue-cli";
        description = "The openhue-cli package placed on the agent's PATH.";
      };
    };

    recall.enable = mkOption {
      type = types.bool;
      default = true;
      description = ''
        Link the bundled `recall` skill (when {option}`skills.enable` is set)
        so Computer can search past turns via `hey-computer recall` and open
        past conversations or schedules in Hey Computer via `hey-computer view --detach`.
      '';
    };

    tmux = {
      enable = mkOption {
        type = types.bool;
        default = true;
        description = ''
          Put `tmux` on the daemon/agent PATH (used by `context.desktop` for
          live tmux ambient context) and link the bundled `tmux` skill
          when {option}`skills.enable` is set.
        '';
      };

      package = mkOption {
        type = types.package;
        default = pkgs.tmux;
        defaultText = literalExpression "pkgs.tmux";
        description = "The tmux package placed on the daemon/agent PATH.";
      };

      tmpDir = mkOption {
        type = types.nullOr types.str;
        default = inferredTmuxTmpDir;
        defaultText = literalExpression ''
          "%t" when programs.tmux.secureSocket is enabled (or home.sessionVariables.TMUX_TMPDIR
          targets $XDG_RUNTIME_DIR), a literal home.sessionVariables.TMUX_TMPDIR if set, otherwise null
        '';
        description = ''
          Optional `TMUX_TMPDIR` passed to `hey-computer.service` so both ambient
          desktop context and agent `tmux` tool calls reach the same socket
          directory as interactive shells. Accepts systemd specifiers such as
          `%t` (`$XDG_RUNTIME_DIR`). Set `null` to omit `TMUX_TMPDIR`.
        '';
      };
    };

    schedule.enable = mkOption {
      type = types.bool;
      default = true;
      description = ''
        Link the bundled `schedule` skill (when {option}`skills.enable` is set)
        so the agent can create and manage jobs via `hey-computer schedule`.
      '';
    };

    dayPlan.enable = mkOption {
      type = types.bool;
      default = true;
      description = ''
        Link the bundled `day-plan` skill (when {option}`skills.enable` is set)
        teaching the interactive 4-phase daily planning workflow (propose,
        iterate, activate, reassess) and `day_plan` widget schema.
      '';
    };

    defuddle = {
      enable = mkOption {
        type = types.bool;
        default = cfg.mode == "daemon";
        defaultText = literalExpression ''config.programs.hey-computer.mode == "daemon"'';
        description = ''
          Put `defuddle` on the agent's PATH for clean web-page Markdown
          extraction and link the bundled `defuddle` skill when
          {option}`skills.enable` is set.
        '';
      };

      package = mkOption {
        type = types.package;
        default = pkgs.defuddle;
        defaultText = literalExpression "pkgs.defuddle";
        description = "The defuddle package placed on the agent's PATH.";
      };
    };

    ytDlp = {
      enable = mkEnableOption ''
        YouTube and web video metadata/transcript extraction via `yt-dlp`:
        puts `yt-dlp` on the agent's PATH and links the bundled `yt-dlp` skill
        when {option}`skills.enable` is set
      '';

      package = mkOption {
        type = types.package;
        default = pkgs.yt-dlp;
        defaultText = literalExpression "pkgs.yt-dlp";
        description = "The yt-dlp package placed on the agent's PATH.";
      };
    };

    gh = {
      enable = mkEnableOption ''
        GitHub CLI (`gh`): puts `gh` on the agent's PATH and links the bundled
        `gh` skill when {option}`skills.enable` is set
      '';

      package = mkOption {
        type = types.package;
        default = pkgs.gh;
        defaultText = literalExpression "pkgs.gh";
        description = "The gh package placed on the agent's PATH.";
      };
    };

    desktopContext = {
      enable = mkEnableOption ''
        Wayland/Hyprland desktop context helper (`desktop-context` for reading
        selection/clipboard, capturing screen/window/region PNGs, and copying
        or pasting text): puts `desktop-context` on the agent's PATH and links
        the bundled `desktop-context` skill when {option}`skills.enable` is set
      '';

      copyHook = mkOption {
        type = types.lines;
        default = "";
        example = literalExpression ''
          "''${pkgs.mpv}/bin/mpv --no-video --no-config --no-terminal /path/to/clipboard.wav >/dev/null 2>&1 &"
        '';
        description = ''
          Optional shell snippet appended at the end of `desktop-context copy`
          (and `desktop-context paste`, which calls `copy` first).
        '';
      };

      pasteCommand = mkOption {
        type = types.nullOr types.str;
        default = null;
        example = "wtype -M ctrl -k v -m ctrl";
        description = ''
          Optional shell command run by `desktop-context paste` after copying
          stdin to the clipboard to trigger pasting into the active window.
          When `null`, runs `wtype -M ctrl -k v -m ctrl`.
        '';
      };
    };

    browser = {
      enable = mkEnableOption ''
        read-only browser bridge integration (`hey-computer browser`): links
        the bundled `browser` skill when {option}`skills.enable` is set and
        adds `poppler-utils` (`pdftotext`) to the agent's PATH for extracting
        embedded PDFs
      '';
    };

    context = {
      browser = mkOption {
        type = types.bool;
        default = cfg.browser.enable;
        defaultText = literalExpression "config.programs.hey-computer.browser.enable";
        description = ''
          Include the privacy-filtered active browser tab URL and title in
          `<untrusted_desktop_context>` (`settings.context.browser`). Defaults
          to {option}`browser.enable`.
        '';
      };
    };

    threads = {
      maxConcurrent = mkOption {
        type = types.nullOr (types.ints.between 1 8);
        default = null;
        description = "Maximum concurrent user threads executing simultaneously (`settings.threads.max_concurrent`, 1..=8, default `4`).";
      };

      maxQueued = mkOption {
        type = types.nullOr (types.ints.between 1 256);
        default = null;
        description = "Maximum user threads waiting in the FIFO queue (`settings.threads.max_queued`, 1..=256, default `32`).";
      };

      warmSessions = mkOption {
        type = types.nullOr (types.ints.between 0 32);
        default = null;
        description = "Maximum idle ACP sessions retained in the LRU warm pool (`settings.threads.warm_sessions`, 0..=32, default `8`).";
      };

      warmTtlSecs = mkOption {
        type = types.nullOr types.number;
        default = null;
        description = "Idle TTL in seconds for warm ACP sessions (`settings.threads.warm_ttl_secs`, `0` closes immediately, default `1800`).";
      };

      fastReturnSecs = mkOption {
        type = types.nullOr types.number;
        default = null;
        description = "Window in seconds within which rich/widget answers auto-open `hey-computer-viewer` (`settings.threads.fast_return_secs`, 0..=60, default `8`).";
      };

      questionTimeoutSecs = mkOption {
        type = types.nullOr types.number;
        default = null;
        description = "Timeout in seconds for an unanswered `needs_attention` runtime question (`settings.threads.question_timeout_secs`, `0` disables timeout, default `3600`).";
      };

      networkRecoveryTimeoutSecs = mkOption {
        type = types.nullOr types.number;
        default = null;
        description = "Maximum seconds a suspended `waiting_coding` turn waits for connectivity recovery after a transient network outage (`settings.threads.network_recovery_timeout_secs`, `0` disables deferral, default `1800`).";
      };

      narrationMaxChars = mkOption {
        type = types.nullOr (types.ints.between 0 1000);
        default = null;
        description = "Maximum plain-text characters for tool-call live status narration (`settings.threads.narration_max_chars`, 0..=1000, default `240`).";
      };
    };

    mcp = {
      servers = mkOption {
        type = types.attrsOf (types.attrsOf types.anything);
        default = {};
        example = literalExpression ''
          {
            nixos.command = lib.getExe pkgs.mcp-nixos;
            slack = {
              command = lib.getExe pkgs.slack-mcp-server;
              args = ["--transport" "stdio"];
              env.SLACK_MCP_XOXC_TOKEN.file = "/home/alice/.local/state/slack-mcp/xoxc";
            };
          }
        '';
        description = ''
          MCP servers written to `<agent_dir>/config/mcp_config.json` (mode 0600)
          and gated per turn by `LanePolicy` (using each profile's `mcp_servers`
          allowlist). Accepts the same `env` / `headers` `{ file = "/abs/path"; }`
          and `oauth` (`clientId`, optional `clientSecret` / `{ file = "/abs/path"; }`)
          forms as Home Manager's `programs.mcp.servers` and lowers secret file
          entries to `settings.mcp.<name>.env_files` / `header_files` /
          `oauth.client_secret_file` so credentials never enter the Nix store.
        '';
      };

      oauthTokensFile = mkOption {
        type = types.nullOr types.str;
        default = "${config.home.homeDirectory}/.gemini/antigravity-cli/mcp_oauth_tokens.json";
        defaultText = literalExpression ''"''${config.home.homeDirectory}/.gemini/antigravity-cli/mcp_oauth_tokens.json"'';
        description = ''
          Optional path to an existing `mcp_oauth_tokens.json` (by default the
          interactive `agy` CLI token store) symlinked into both the
          interactive OAuth agent's and automated API-key agent's private
          directories before startup, so authorizing an MCP server in terminal
          `agy` immediately works in `hey-computer`. Set to `null` to keep each
          agent's token store isolated. Sets
          `settings.agent.mcp_oauth_tokens_file`; a missing file is skipped
          quietly, and setting it to `null` removes any previously created
          symlink.
        '';
      };
    };

    googleWorkspace = {
      enable = mkEnableOption ''
        Google Workspace MCP server (`google-workspace`) for Calendar, Gmail,
        Contacts, Drive, and Tasks, plus the `google-workspace-auth` OAuth helper
      '';

      package = mkOption {
        type = types.nullOr types.package;
        default = pkgs.google-workspace-mcp or null;
        defaultText = literalExpression "pkgs.google-workspace-mcp or null";
        description = ''
          The `google-workspace-mcp` package providing `workspace-mcp` and its
          Python dependencies. Must be non-null when {option}`googleWorkspace.enable`
          is true.
        '';
      };

      tools = mkOption {
        type = types.listOf types.str;
        default = ["gmail" "calendar" "contacts" "drive" "tasks"];
        description = ''
          Google Workspace services registered on startup (`--tools`). Ignored
          when {option}`googleWorkspace.permissions` is non-empty.
        '';
      };

      toolTier = mkOption {
        type = types.enum ["core" "extended" "complete"];
        default = "complete";
        description = "Progressive tool tier (`--tool-tier`) exposed by `google-workspace-mcp`.";
      };

      disabledTools = mkOption {
        type = types.listOf types.str;
        default = [];
        description = ''
          Optional subtractive list of tool names to disable via
          `--disabled-tools` (e.g. `["manage_drive_access" "set_drive_file_permissions"]`).
        '';
      };

      permissions = mkOption {
        type = types.listOf types.str;
        default = [];
        description = ''
          Optional granular `service:level` specs passed via `--permissions`
          (mutually exclusive with `--tools`; replaces `tools` when non-empty).
        '';
      };

      singleUser = mkOption {
        type = types.bool;
        default = true;
        description = "Run in single-user mode (`--single-user`) using cached credentials in `credentialsDir`.";
      };

      port = mkOption {
        type = types.port;
        default = 18765;
        description = ''
          Local loopback port used by `google-workspace-mcp`'s OAuth/attachment
          helper server (`WORKSPACE_MCP_PORT`).
        '';
      };

      credentialsDir = mkOption {
        type = types.str;
        default = "${config.xdg.stateHome}/google-workspace-mcp/credentials";
        defaultText = literalExpression ''"''${config.xdg.stateHome}/google-workspace-mcp/credentials"'';
        description = ''
          Private (0700) directory storing OAuth refresh/access tokens outside
          model context and `/nix/store` (`WORKSPACE_MCP_CREDENTIALS_DIR`).
        '';
      };

      clientSecretFile = mkOption {
        type = types.str;
        default = "${config.xdg.stateHome}/google-workspace-mcp/client_secret.json";
        defaultText = literalExpression ''"''${config.xdg.stateHome}/google-workspace-mcp/client_secret.json"'';
        description = ''
          Path to the Google Cloud OAuth Desktop client JSON file
          (`GOOGLE_CLIENT_SECRET_PATH`), kept outside `/nix/store`.
        '';
      };

      accounts = mkOption {
        type = types.listOf types.str;
        default = [];
        example = ["alice@example.com"];
        description = ''
          Google account emails expected to be used with `google-workspace`
          (`user_google_email` parameter).
        '';
      };

      openBrowserCommand = mkOption {
        type = types.nullOr types.str;
        default = null;
        example = literalExpression "lib.getExe' pkgs.xdg-utils \"xdg-open\"";
        description = ''
          Optional command run by `google-workspace-auth` to open the OAuth
          consent URL. Invoked as `<command> <browser-role> <url>` when a
          browser role argument is passed, or `<command> <url>` when omitted.
        '';
      };

      authHelper.enable = mkOption {
        type = types.bool;
        default = true;
        description = "Install `google-workspace-auth` into `home.packages` when {option}`googleWorkspace.enable` is true.";
      };
    };

    skills = {
      enable = mkOption {
        type = types.bool;
        default = cfg.mode == "daemon";
        defaultText = literalExpression ''config.programs.hey-computer.mode == "daemon"'';
        description = ''
          Give the agent the bundled `hyprland-desktop` skill, the bundled
          `recall` skill when {option}`recall.enable` is set, the bundled
          `tmux` skill when {option}`tmux.enable` is set, the bundled
          `schedule` skill when {option}`schedule.enable` is set, the bundled
          `day-plan` skill when {option}`dayPlan.enable` is set, the bundled
          `defuddle` skill when {option}`defuddle.enable` is set, the bundled
          `yt-dlp` skill when {option}`ytDlp.enable` is set, the bundled `gh`
          skill when {option}`gh.enable` is set, the bundled `desktop-context`
          skill when {option}`desktopContext.enable` is set, the bundled
          `browser` skill when {option}`browser.enable` is set, the Obsidian
          skills when {option}`obsidian.enable` is set, the bundled `openhue`
          skill when {option}`openhue.enable` is set, the bundled `messenger`
          skill when {option}`messengerBridge.enable` is set, the bundled
          `projects` skill unless {option}`projects.enable` is `false`, and the
          bundled `coding` skill when {option}`coding.enable` is set.
        '';
      };

      extra = mkOption {
        type = types.listOf (types.either types.path types.str);
        default = [];
        description = ''
          More skill directories: one skill (a directory with a `SKILL.md`)
          or a directory of skills each.
        '';
      };
    };

    viewer = {
      package = mkOption {
        type = types.nullOr types.package;
        default = null;
        defaultText = literalExpression "null";
        description = ''
          Optional external desktop app package installed into `home.packages`
          (for example `hey-computer-viewer-darwin` on macOS). Null uses the
          built-in GTK4 + WebKitGTK 6.0 `hey-computer-viewer` shipped in
          {option}`package` on Linux.
        '';
      };

      command = mkOption {
        type = types.listOf types.str;
        default =
          if cfg.viewer.package == null
          then
            lib.optionals isLinux [
              (lib.getExe' cfg.package "hey-computer-viewer")
              "--turn-id"
              "{id}"
              "{file}"
            ]
          else if (cfg.viewer.package.meta.mainProgram or "") == "hey-computer-viewer"
          then [
            (lib.getExe cfg.viewer.package)
            "--turn-id"
            "{id}"
            "{file}"
          ]
          else [
            (lib.getExe cfg.viewer.package)
            "{file}"
          ];
        defaultText = literalExpression ''
          Linux (viewer.package == null): ["''${cfg.package}/bin/hey-computer-viewer" "--turn-id" "{id}" "{file}"];
          when viewer.package provides hey-computer-viewer: ["''${lib.getExe cfg.viewer.package}" "--turn-id" "{id}" "{file}"];
          otherwise: ["''${lib.getExe cfg.viewer.package}" "{file}"] (or [] on Darwin when viewer.package == null)
        '';
        description = ''
          Opens a long or rich answer: program and arguments (`{file}` is the
          HTML-disarmed Markdown file and `{id}` is the SQLite turn ID). Started
          in a systemd user scope of its own on Linux so the window outlives
          daemon restarts. Empty shows the file's path in a notification
          instead. With the built-in Linux app, the Wayland app id is
          `hey_computer.answer`.
        '';
      };

      launchd.enable = mkOption {
        type = types.bool;
        default = isDarwin && cfg.viewer.package != null && (cfg.viewer.package.meta.mainProgram or "") == "hey-computer-viewer";
        defaultText = literalExpression "true on Darwin when viewer.package provides hey-computer-viewer";
        description = ''
          Run the native macOS `Hey Computer.app` as a resident `launchd`
          agent (`--background`) for instant window toggling and native
          `UNUserNotificationCenter` notification delivery.
        '';
      };
    };

    present = {
      allowSilentCompletion = mkOption {
        type = types.bool;
        default = true;
        description = ''
          Allow interactive turns to complete silently (without a desktop
          notification or TTS speech) when the model responds with `SILENT_OK`
          for an immediately apparent action (`settings.present.allow_silent_completion`).
        '';
      };

      remarkableCommand = mkOption {
        type = types.listOf types.str;
        default = [];
        example = literalExpression ''["remarkable-ctl" "send-url" "--dir" "/Reading/Morning Brief"]'';
        description = ''
          Optional command vector used by `hey-computer-viewer` to send
          external article links to a reMarkable tablet (`settings.present.remarkable_command`).
          Supports `{url}`, `{dir}`, and `{title}` placeholders (appends the
          validated `http(s)://` URL when `{url}` is omitted). When empty,
          Hey Computer auto-detects `remarkable-ctl` on `PATH` and invokes
          `remarkable-ctl send-url --dir <remarkableDir> --json -- <url>`.
        '';
      };

      remarkableDir = mkOption {
        type = types.str;
        default = "/Reading/Morning Brief";
        description = ''
          Default remote reMarkable directory passed to auto-detected
          `remarkable-ctl send-url --dir` and substituted for `{dir}` in custom
          `present.remarkableCommand` (`settings.present.remarkable_dir`).
        '';
      };
    };

    speak = {
      enable = mkEnableOption "optional spoken voice answers and audio cues (`present.speak`)";

      defaultOn = mkOption {
        type = types.bool;
        default = false;
        description = ''
          Initial spoken-answer state when no runtime toggle file exists yet at
          `$XDG_STATE_HOME/hey-computer/speak_enabled`. Toggle anytime via
          `hey-computer speak toggle` (Waybar click or voice command).
        '';
      };

      voiceOnly = mkOption {
        type = types.bool;
        default = true;
        description = ''
          Speak responses only when the request arrived via voice (`--voice` /
          `source = "voice"`), keeping typed and CLI requests text-only.
        '';
      };

      engine = mkOption {
        type = types.enum ["supertonic" "piper"];
        default = "supertonic";
        description = ''
          Built-in local TTS engine when no explicit `command` / `commandEn` /
          `commandDe` override is set: `"supertonic"` runs a warm idle-reaping
          Supertonic 3 int8 daemon via `sherpa-onnx` (unified EN/DE voice with
          HAL 2 console DSP by default), while `"piper"` spawns legacy per-language
          Piper voices.
        '';
      };

      supertonic = {
        package = mkOption {
          type = types.nullOr types.package;
          default =
            if isLinux
            then (self.packages.${system}.tts or null)
            else null;
          defaultText = literalExpression "if pkgs.stdenv.hostPlatform.isLinux then inputs.hey-computer.packages.\${system}.tts else null";
          description = "Package providing `hey-computer-tts` (warm idle-reaping `sherpa-onnx` Supertonic 3 server/client).";
        };

        modelDir = mkOption {
          type = types.nullOr (types.either types.path types.str);
          default = null;
          description = "Optional path to an unpacked `sherpa-onnx-supertonic-3-tts-int8` model directory (defaults to the fetched built-in model when `defaultVoices = true`).";
        };

        voice = mkOption {
          type = types.enum ["F1" "F2" "F3" "F4" "F5" "M1" "M2" "M3" "M4" "M5"];
          default = "M1";
          description = "Supertonic 3 speaker preset shared across German and English (`F1`–`F5`, `M1`–`M5`).";
        };

        speed = mkOption {
          type = types.number;
          default = 1.12;
          description = "Supertonic 3 speaking rate multiplier (larger is faster).";
        };

        steps = mkOption {
          type = types.ints.between 1 20;
          default = 8;
          description = "Supertonic 3 flow-matching denoising steps (5–8 balances speed and smoothness).";
        };

        threads = mkOption {
          type = types.ints.positive;
          default = 4;
          description = "CPU thread count passed to ONNX Runtime for Supertonic 3 synthesis.";
        };

        idleTimeoutSecs = mkOption {
          type = types.ints.unsigned;
          default = 300;
          description = "Seconds of inactivity after which `hey-computer-tts` unloads the ONNX model to reclaim RAM (`0` disables unloading).";
        };

        dspPreset = mkOption {
          type = types.enum ["hal2" "none"];
          default = "hal2";
          description = "Built-in post-processing DSP preset (`hal2` applies the Discovery One console baritone chain; `none` plays raw Supertonic 3 audio).";
        };

        dspFilter = mkOption {
          type = types.nullOr types.str;
          default = null;
          description = "Optional custom `ffmpeg -af` filtergraph string overriding `dspPreset`.";
        };

        ffmpegPackage = mkOption {
          type = types.package;
          default = pkgs.ffmpeg;
          defaultText = literalExpression "pkgs.ffmpeg";
          description = "FFmpeg package (with `rubberband` support) used for the HAL 2 DSP pipeline.";
        };

        service.enable = mkOption {
          type = types.bool;
          default = true;
          description = "Install and run the warm idle-reaping `hey-computer-tts.service` systemd user unit.";
        };
      };

      pronunciations = mkOption {
        type = types.attrsOf types.str;
        default = {};
        example = {
          NixOS = "Nicks Oh Ess";
        };
        description = "Optional word-boundary pronunciation overrides (`present.speak.pronunciations`) applied before TTS synthesis.";
      };

      package = mkOption {
        type = types.nullOr types.package;
        default =
          if isLinux
          then (pkgs.piper-tts or null)
          else null;
        defaultText = literalExpression "if pkgs.stdenv.hostPlatform.isLinux then pkgs.piper-tts else null";
        description = "TTS engine package (`piper`) used when `voiceEn`, `voiceDe`, or `defaultVoices` is active.";
      };

      defaultVoices = mkOption {
        type = types.bool;
        default = true;
        description = ''
          Use built-in Piper default voices (`en_US-lessac-medium` for English
          and `de_DE-thorsten-high` for German, fetched lazily via `fetchurl`
          only when {option}`speak.enable` is true and no explicit `voiceEn` /
          `voiceDe` or `commandEn` / `commandDe` is set).
        '';
      };

      voiceEn = mkOption {
        type = types.nullOr (types.either types.path types.str);
        default = null;
        example = "/var/lib/piper/en_US-lessac-medium.onnx";
        description = "Path to an English Piper `.onnx` model for auto-generated `command_en`.";
      };

      voiceDe = mkOption {
        type = types.nullOr (types.either types.path types.str);
        default = null;
        example = "/var/lib/piper/de_DE-thorsten-high.onnx";
        description = "Path to a German Piper `.onnx` model for auto-generated `command_de`.";
      };

      sampleRateEn = mkOption {
        type = types.ints.positive;
        default = 22050;
        description = "Raw PCM sample rate in Hz for `voiceEn` playback via `pw-play`.";
      };

      sampleRateDe = mkOption {
        type = types.ints.positive;
        default = 22050;
        description = "Raw PCM sample rate in Hz for `voiceDe` playback via `pw-play`.";
      };

      command = mkOption {
        type = types.listOf types.str;
        default = [];
        description = ''
          Fallback TTS command fed one sentence on stdin (`{lang}` replaced by
          `en` or `de`).
        '';
      };

      commandEn = mkOption {
        type = types.listOf types.str;
        default = [];
        description = "Explicit English TTS command override (fed one sentence on stdin).";
      };

      commandDe = mkOption {
        type = types.listOf types.str;
        default = [];
        description = "Explicit German TTS command override (fed one sentence on stdin).";
      };

      mediaDuck = mkOption {
        type = types.enum ["none" "pause" "lower"];
        default = "pause";
        description = "Pause playing MPRIS media (`pause`), lower sink volume (`lower`), or do nothing (`none`) while speaking.";
      };

      earcons = {
        start = mkOption {
          type = types.listOf types.str;
          default = [];
          description = "Optional audio cue command played when a voice turn begins.";
        };
        done = mkOption {
          type = types.listOf types.str;
          default = [];
          description = "Optional audio cue command played when spoken playback completes.";
        };
        cancel = mkOption {
          type = types.listOf types.str;
          default = [];
          description = "Optional audio cue command played when speech or a turn is cancelled.";
        };
      };
    };

    toolIcons = {
      enable = mkEnableOption "sequential Nerd Font tool and MCP server icons in notification titles (`present.tool_icons.enabled`)";

      maxIcons = mkOption {
        type = types.ints.between 1 16;
        default = 8;
        description = "Maximum distinct tool/MCP icons appended to a notification title before `…`.";
      };

      kinds = mkOption {
        type = types.attrsOf types.str;
        default = {};
        description = "Overrides for built-in tool kinds (`execute`, `read`, `edit`, `search`, `fetch`, `mcp_ui`, `vault`); `\"\"` suppresses.";
      };

      commands = mkOption {
        type = types.attrsOf types.str;
        default = {};
        description = "Overrides for `execute` command basenames (e.g. `gh`, `openhue`); `\"\"` suppresses.";
      };
    };

    notifications = {
      enable = mkEnableOption "reactive Hold-and-Enrich incoming desktop notification drafting (`[notifications]`)";

      triageProfile = mkOption {
        type = types.nullOr types.str;
        default = null;
        description = "Optional ultra-fast binary triage profile (`true`/`false` gate deciding whether a notification warrants enrichment).";
      };

      triageTimeoutSecs = mkOption {
        type = types.number;
        default = 10.0;
        description = "Wall-clock cap in seconds for the Stage 1 binary notification triage turn (0.2..=60).";
      };

      profile = mkOption {
        type = types.nullOr types.str;
        default = null;
        description = "Optional profile name for Stage 2 restricted notification enrichment turns.";
      };

      allowedMcpTools = mkOption {
        type = types.listOf types.str;
        default = [];
        description = "Explicit `server/tool` MCP subset permitted on Stage 2 restricted notification enrichment turns (strictly read-only lookups).";
      };

      extraInstructions = mkOption {
        type = types.str;
        default = "";
        description = "Optional concise read-only context appended to `restricted-enrich-workspace/AGENTS.md` (e.g. Google account emails and reply language conventions) without exposing shell-tool instructions.";
      };

      maxConcurrent = mkOption {
        type = types.nullOr types.ints.positive;
        default = null;
        description = "Maximum concurrent restricted notification drafting turns (1..=32, default 4).";
      };

      maxQueued = mkOption {
        type = types.nullOr types.ints.positive;
        default = null;
        description = "Maximum queued restricted notification drafting turns (1..=256, default 16).";
      };

      maxHoldSecs = mkOption {
        type = types.number;
        default = 60;
        description = "Maximum seconds SwayNC holds a matched notification waiting for enrichment (1..=300).";
      };

      maxTurnSecs = mkOption {
        type = types.number;
        default = 45;
        description = "Hard wall-clock cap per restricted notification drafting turn in seconds.";
      };

      draftTtlSecs = mkOption {
        type = types.number;
        default = 43200;
        description = "TTL in seconds for persisted `draft_checkpoints` rows.";
      };

      drop2faCodes = mkOption {
        type = types.bool;
        default = true;
        description = "Suppress incoming notifications containing 2FA/OTP verification codes.";
      };

      respectDnd = mkOption {
        type = types.bool;
        default = true;
        description = "Drop incoming notifications when Do Not Disturb / inhibitor is active.";
      };

      quietStart = mkOption {
        type = types.str;
        default = "";
        description = "Optional local quiet-hours start (`HH:MM`).";
      };

      quietEnd = mkOption {
        type = types.str;
        default = "";
        description = "Optional local quiet-hours end (`HH:MM`).";
      };

      sendersFile = mkOption {
        type = types.nullOr (types.either types.path types.str);
        default = null;
        description = "Optional private JSON/TOML file outside `/nix/store` and the vault holding sender allow/deny lists.";
      };

      workdayFile = mkOption {
        type = types.nullOr (types.either types.path types.str);
        default = null;
        description = "Optional workday status JSON file written by `hey-computer-proactive workday`.";
      };

      apps = mkOption {
        type = types.attrsOf (types.attrsOf types.anything);
        default = {};
        description = "Per-channel / app allowlist rules lowered to `settings.notifications.apps`.";
      };
    };

    messengerBridge = {
      enable = mkEnableOption "strictly read-only WhatsApp & Signal messenger bridge (`hey-computer-messenger-bridge`)";

      package = mkOption {
        type = types.nullOr types.package;
        default =
          if isLinux
          then (self.packages.${system}.messenger-bridge or null)
          else null;
        defaultText = literalExpression "if pkgs.stdenv.hostPlatform.isLinux then hey-computer.packages.\${system}.messenger-bridge else null";
        description = "The `hey-computer-messenger-bridge` package wrapping `baileys-reader` and `signal-cli`.";
      };

      settings = mkOption {
        type = types.submodule {freeformType = tomlFormat.type;};
        default = {};
        description = "Contents of {file}`~/.config/hey-computer/bridge.toml` (`read_only = true` is always enforced).";
      };

      stateDir = mkOption {
        type = types.str;
        default = "${config.xdg.stateHome}/hey-computer-bridge";
        defaultText = literalExpression ''"''${config.xdg.stateHome}/hey-computer-bridge"'';
        description = "Private `0700` state directory holding WhatsApp/Signal linked-device credentials.";
      };

      signalDesktopDir = mkOption {
        type = types.nullOr types.str;
        default = "${config.xdg.configHome}/Signal";
        defaultText = literalExpression ''"''${config.xdg.configHome}/Signal"'';
        description = ''
          Optional path to a local Signal Desktop data directory (`config.json` +
          `sql/db.sqlite`) bound read-only into `hey-computer-messenger-bridge`
          for historical message & group backfill. Set `null` to disable.
        '';
      };

      extraBindReadOnlyPaths = mkOption {
        type = types.listOf types.str;
        default = [];
        description = "Additional read-only host paths (such as secret files for `allow_from_file` / `account_file`) bound into the bridge service sandbox.";
      };

      preferOverNotifications = mkOption {
        type = types.bool;
        default = true;
        description = "Allow bridge-originated DM fallback drafts when no recent SwayNC `NotifyHold` handled the message.";
      };

      draftProfile = mkOption {
        type = types.nullOr types.str;
        default = null;
        description = "Optional profile for bridge-originated DM drafts.";
      };

      selfChat = {
        enable = mkOption {
          type = types.bool;
          default = true;
          description = "Accept verified phone self-chat requests (`settings.messenger.self_chat_enabled`).";
        };

        profile = mkOption {
          type = types.nullOr types.str;
          default = null;
          description = "Optional profile for verified phone self-chat requests.";
        };
      };

      cooldownSecs = mkOption {
        type = types.number;
        default = 60;
        description = "Minimum seconds between bridge-originated DM drafts per chat.";
      };

      quietStart = mkOption {
        type = types.str;
        default = "";
        description = "Optional local quiet-hours start (`HH:MM`) for messenger DM drafts.";
      };

      quietEnd = mkOption {
        type = types.str;
        default = "";
        description = "Optional local quiet-hours end (`HH:MM`) for messenger DM drafts.";
      };

      service.enable = mkOption {
        type = types.bool;
        default = true;
        description = "Run `hey-computer-messenger-bridge` as a hardened systemd user service.";
      };
    };

    projects = {
      enable = mkOption {
        type = types.nullOr types.bool;
        default = null;
        description = "Enable project discovery, turn-time context injection, and the bundled `projects` skill (`[projects].enabled`; defaults to `true` in `hey-computer`).";
      };

      vaultDir = mkOption {
        type = types.nullOr types.str;
        default = null;
        description = "Relative subfolder under `instructions.vault` for newly created projects (`[projects].vault_dir`, default `\"Projects\"`).";
      };

      memoryMaxChars = mkOption {
        type = types.nullOr (types.ints.between 1 32768);
        default = null;
        description = "Default character budget for per-project mutable `memory.md` (`[projects].memory_max_chars`, default `6000`).";
      };

      doneVisibleDays = mkOption {
        type = types.nullOr types.ints.unsigned;
        default = null;
        description = "Number of days `done` projects remain visible in the unscoped Active Projects Index (`[projects].done_visible_days`, default `30`).";
      };

      indexMaxChars = mkOption {
        type = types.nullOr types.ints.positive;
        default = null;
        description = "Character cap for the compact Active Projects Index injected into plain unscoped turns (`[projects].index_max_chars`, default `1800`).";
      };

      hubExcerptMaxChars = mkOption {
        type = types.nullOr types.ints.positive;
        default = null;
        description = "Character cap for the Obsidian hub note excerpt injected into project-scoped turns (`[projects].hub_excerpt_max_chars`, default `2500`).";
      };
    };

    caller = {
      maxConcurrent = mkOption {
        type = types.nullOr types.ints.positive;
        default = null;
        description = "Maximum concurrent external coding-CLI `--caller` turns (`[caller].max_concurrent`, default `4`).";
      };

      maxQueued = mkOption {
        type = types.nullOr types.ints.positive;
        default = null;
        description = "Maximum queued external coding-CLI `--caller` turns (`[caller].max_queued`, default `32`).";
      };

      profile = mkOption {
        type = types.nullOr types.str;
        default = null;
        description = "Optional named profile for `--caller` turns (`[caller].profile`; defaults to `\"fast\"` when configured, else `[agent]`).";
      };
    };

    phoneAgent = {
      profile = mkOption {
        type = types.nullOr types.str;
        default = null;
        description = "Optional named profile for server-side `phone_task` sub-agent sessions (`[phone_agent].profile`; defaults to `routing.fast_profile` or `\"fast\"` when configured, else `[agent]`).";
      };

      maxWaitSecs = mkOption {
        type = types.nullOr (types.ints.between 1 150);
        default = null;
        description = "Default inline wait timeout in seconds for `phone_task` (`[phone_agent].max_wait_secs`, default `120`).";
      };

      warmTtlSecs = mkOption {
        type = types.nullOr (types.ints.between 1 86400);
        default = null;
        description = "Idle lifetime in seconds of warm `phone_task` sub-agent sessions (`[phone_agent].warm_ttl_secs`, default `600`).";
      };

      warmSessions = mkOption {
        type = types.nullOr (types.ints.between 1 32);
        default = null;
        description = "Maximum warm `phone_task` sub-agent sessions kept across conversations (`[phone_agent].warm_sessions`, default `4`).";
      };
    };

    coding = {
      enable = mkOption {
        type = types.bool;
        default = true;
        description = "Install the bundled `coding` skill for discovering, jumping to, and orchestrating Claude Code and Antigravity sessions.";
      };

      defaultCli = mkOption {
        type = types.nullOr (types.enum ["agy" "claude"]);
        default = null;
        description = "Default coding CLI for non-work projects (`[coding].default_cli`, default `\"agy\"`).";
      };

      workCli = mkOption {
        type = types.nullOr (types.enum ["agy" "claude"]);
        default = null;
        description = "Default coding CLI for work projects (`[coding].work_cli`, default `\"claude\"`).";
      };

      maxConcurrent = mkOption {
        type = types.nullOr types.ints.positive;
        default = null;
        description = "Maximum concurrent daemon-orchestrated coding sessions (`[coding].max_concurrent`, default `4`).";
      };

      claudeBin = mkOption {
        type = types.nullOr types.str;
        default = null;
        description = "Executable name or path for Claude Code (`[coding].claude_bin`, default `\"claude\"`).";
      };

      claudeAcpBin = mkOption {
        type = types.nullOr types.str;
        default = null;
        description = "Executable name or path for the Claude Code ACP adapter (`[coding].claude_acp_bin`, default `\"claude-agent-acp\"`).";
      };

      agyBin = mkOption {
        type = types.nullOr types.str;
        default = null;
        description = "Executable name or path for Antigravity CLI (`[coding].agy_bin`, default `\"agy\"`).";
      };

      claudePermissionMode = mkOption {
        type = types.nullOr types.str;
        default = null;
        description = "Permission mode passed to orchestrated Claude Code sessions (`[coding].claude_permission_mode`, default `\"auto\"`).";
      };

      claudeChrome = mkOption {
        type = types.nullOr types.bool;
        default = null;
        description = "Pass `--chrome` to orchestrated Claude Code sessions (`[coding].claude_chrome`, default `true`).";
      };

      claudeBgWaitCeilingMs = mkOption {
        type = types.nullOr types.ints.positive;
        default = null;
        description = "Deprecated/ignored by the ACP Claude driver (retained for backward compatibility; `[coding].claude_bg_wait_ceiling_ms`, default `5000`).";
      };

      direnv = mkOption {
        type = types.nullOr types.bool;
        default = null;
        description = "Load `direnv export json` from each coding session's `cwd` before spawning the driver (`[coding].direnv`, default `true`).";
      };

      agyModel = mkOption {
        type = types.nullOr types.str;
        default = null;
        description = "Optional default model override for orchestrated `agy` sessions (`[coding].agy_model`).";
      };
    };

    service = {
      enable = mkOption {
        type = types.bool;
        default = true;
        description = "Run the daemon as a systemd user service bound to the graphical session.";
      };

      memoryHigh = mkOption {
        type = types.nullOr types.str;
        default = "50%";
        description = "Soft cgroup memory throttle (`MemoryHigh`) for `hey-computer.service`, or `null` to leave unset.";
      };

      memoryMax = mkOption {
        type = types.nullOr types.str;
        default = "65%";
        description = "Hard cgroup memory cap (`MemoryMax`) for `hey-computer.service`, or `null` to leave unset.";
      };

      memorySwapMax = mkOption {
        type = types.nullOr types.str;
        default = "4G";
        description = "Hard cgroup swap cap (`MemorySwapMax`) for `hey-computer.service`, or `null` to leave unset.";
      };

      oomPolicy = mkOption {
        type = types.nullOr (types.enum ["continue" "stop" "kill"]);
        default = "continue";
        description = "Systemd `OOMPolicy` for `hey-computer.service` (`continue` lets the kernel OOM-kill only a runaway child command without stopping the daemon and other threads), or `null` for systemd's default.";
      };

      imageMagickLimits = {
        enable = mkOption {
          type = types.bool;
          default = true;
          description = "Export `MAGICK_MEMORY_LIMIT`, `MAGICK_MAP_LIMIT`, `MAGICK_DISK_LIMIT`, and `MAGICK_THREAD_LIMIT` on `hey-computer.service` so agent-invoked ImageMagick cannot claim full host RAM and all cores per process.";
        };

        memory = mkOption {
          type = types.str;
          default = "2GiB";
          description = "Value for `MAGICK_MEMORY_LIMIT` when `service.imageMagickLimits.enable` is true.";
        };

        map = mkOption {
          type = types.str;
          default = "4GiB";
          description = "Value for `MAGICK_MAP_LIMIT` when `service.imageMagickLimits.enable` is true.";
        };

        disk = mkOption {
          type = types.str;
          default = "4GiB";
          description = "Value for `MAGICK_DISK_LIMIT` when `service.imageMagickLimits.enable` is true.";
        };

        threads = mkOption {
          type = types.ints.positive;
          default = 4;
          description = "Value for `MAGICK_THREAD_LIMIT` when `service.imageMagickLimits.enable` is true.";
        };
      };
    };
  };

  config = mkIf cfg.enable {
    assertions = [
      {
        assertion = !cfg.googleWorkspace.enable || cfg.googleWorkspace.package != null;
        message = "programs.hey-computer.googleWorkspace.enable requires programs.hey-computer.googleWorkspace.package to be non-null (provide google-workspace-mcp via an overlay or set googleWorkspace.package).";
      }
      {
        assertion = cfg.mode != "node" || !cfg.messengerBridge.enable;
        message = "programs.hey-computer.messengerBridge cannot be enabled in Host Node mode (SEC-9 / AC-5).";
      }
      {
        assertion = !cfg.node.agent.enable || cfg.mode == "node";
        message = "programs.hey-computer.node.agent.enable requires programs.hey-computer.mode = \"node\".";
      }
      {
        assertion = !cfg.messengerBridge.enable || (isLinux && cfg.messengerBridge.package != null);
        message = "programs.hey-computer.messengerBridge is only supported on Linux with a non-null package.";
      }
      {
        assertion = !cfg.desktopContext.enable || isLinux;
        message = "programs.hey-computer.desktopContext is only supported on Linux (Wayland/Hyprland).";
      }
    ];

    home.packages =
      [cfg.package]
      # The icon theme entry `hey-computer`, which notifications name.
      ++ lib.optional isLinux self.packages.${system}.icons
      # The font of the viewer's cards.
      ++ lib.optional isLinux pkgs.roboto-flex
      ++ lib.optional (cfg.viewer.package != null) cfg.viewer.package
      ++ lib.optional (isLinux && cfg.messengerBridge.enable && cfg.messengerBridge.package != null) cfg.messengerBridge.package
      ++ lib.optional (cfg.googleWorkspace.enable && cfg.googleWorkspace.authHelper.enable && cfg.googleWorkspace.package != null) googleWorkspaceAuth
      ++ lib.optional useSupertonicSpeak supertonicSpeakBin;

    programs.hey-computer.mcp.servers.google-workspace = mkIf (cfg.googleWorkspace.enable && cfg.googleWorkspace.package != null) {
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

    programs.hey-computer.settings = {
      agent = {
        wait_for_keyring = mkDefault cfg.agent.waitForKeyring;
        mcp_oauth_tokens_file = mkIf (cfg.mcp.oauthTokensFile != null) (mkDefault cfg.mcp.oauthTokensFile);
      };
      mcp = mkIf (translatedMcpServers != {}) (lib.mapAttrs (_: mkDefault) translatedMcpServers);
      instructions = {
        vault = mkIf (cfg.vault != null) (mkDefault cfg.vault);
        memory_file = mkIf (cfg.memory.file != null) (mkDefault cfg.memory.file);
        memory_files = mkIf (cfg.memory.extraFiles != []) (mkDefault (map toString cfg.memory.extraFiles));
        skills = mkIf (skillDirs != []) skillDirs;
      };
      context = mkIf cfg.context.browser {
        browser = mkDefault true;
      };
      present = {
        allow_silent_completion = mkDefault cfg.present.allowSilentCompletion;
        remarkable_command = mkIf (cfg.present.remarkableCommand != []) (mkDefault cfg.present.remarkableCommand);
        remarkable_dir = mkDefault cfg.present.remarkableDir;
        viewer = mkIf (cfg.viewer.command != []) (mkDefault (viewerLauncher ++ cfg.viewer.command));
        clipboard = mkDefault (
          if isDarwin
          then ["/usr/bin/pbcopy"]
          else [(lib.getExe' pkgs.wl-clipboard "wl-copy")]
        );
        notifier = mkIf isDarwin (mkDefault []);
        tool_icons = mkIf (cfg.toolIcons.enable || cfg.toolIcons.kinds != {} || cfg.toolIcons.commands != {}) {
          enabled = mkDefault cfg.toolIcons.enable;
          max_icons = mkDefault cfg.toolIcons.maxIcons;
          kinds = mkIf (cfg.toolIcons.kinds != {}) (mkDefault cfg.toolIcons.kinds);
          commands = mkIf (cfg.toolIcons.commands != {}) (mkDefault cfg.toolIcons.commands);
        };
        speak = mkIf cfg.speak.enable {
          enabled = mkDefault cfg.speak.defaultOn;
          voice_only = mkDefault cfg.speak.voiceOnly;
          media_duck = mkDefault cfg.speak.mediaDuck;
          command = mkIf (speakCommand != []) (mkDefault speakCommand);
          command_en = mkIf (speakCommandEn != []) (mkDefault speakCommandEn);
          command_de = mkIf (speakCommandDe != []) (mkDefault speakCommandDe);
          earcon_start = mkIf (cfg.speak.earcons.start != []) (mkDefault cfg.speak.earcons.start);
          earcon_done = mkIf (cfg.speak.earcons.done != []) (mkDefault cfg.speak.earcons.done);
          earcon_cancel = mkIf (cfg.speak.earcons.cancel != []) (mkDefault cfg.speak.earcons.cancel);
          pronunciations = mkIf (cfg.speak.pronunciations != {}) (mkDefault cfg.speak.pronunciations);
        };
      };
      notifications = mkIf cfg.notifications.enable {
        enabled = mkDefault true;
        triage_profile = mkIf (cfg.notifications.triageProfile != null) (mkDefault cfg.notifications.triageProfile);
        triage_timeout_secs = mkDefault cfg.notifications.triageTimeoutSecs;
        profile = mkIf (cfg.notifications.profile != null) (mkDefault cfg.notifications.profile);
        allowed_mcp_tools = mkIf (cfg.notifications.allowedMcpTools != []) (mkDefault cfg.notifications.allowedMcpTools);
        extra_instructions = mkIf (cfg.notifications.extraInstructions != "") (mkDefault cfg.notifications.extraInstructions);
        max_concurrent = mkIf (cfg.notifications.maxConcurrent != null) (mkDefault cfg.notifications.maxConcurrent);
        max_queued = mkIf (cfg.notifications.maxQueued != null) (mkDefault cfg.notifications.maxQueued);
        max_hold_secs = mkDefault cfg.notifications.maxHoldSecs;
        max_turn_secs = mkDefault cfg.notifications.maxTurnSecs;
        draft_ttl_secs = mkDefault cfg.notifications.draftTtlSecs;
        drop_2fa_codes = mkDefault cfg.notifications.drop2faCodes;
        respect_dnd = mkDefault cfg.notifications.respectDnd;
        quiet_start = mkIf (cfg.notifications.quietStart != "") (mkDefault cfg.notifications.quietStart);
        quiet_end = mkIf (cfg.notifications.quietEnd != "") (mkDefault cfg.notifications.quietEnd);
        senders_file = mkIf (cfg.notifications.sendersFile != null) (mkDefault (toString cfg.notifications.sendersFile));
        workday_file = mkIf (cfg.notifications.workdayFile != null) (mkDefault (toString cfg.notifications.workdayFile));
        apps = mkIf (cfg.notifications.apps != {}) (lib.mapAttrs (_: mkDefault) cfg.notifications.apps);
      };
      messenger = mkIf cfg.messengerBridge.enable {
        enabled = mkDefault true;
        prefer_over_notifications = mkDefault cfg.messengerBridge.preferOverNotifications;
        draft_profile = mkIf (cfg.messengerBridge.draftProfile != null) (mkDefault cfg.messengerBridge.draftProfile);
        self_chat_enabled = mkDefault cfg.messengerBridge.selfChat.enable;
        self_chat_profile = mkIf (cfg.messengerBridge.selfChat.profile != null) (mkDefault cfg.messengerBridge.selfChat.profile);
        cooldown_secs = mkDefault cfg.messengerBridge.cooldownSecs;
        quiet_start = mkIf (cfg.messengerBridge.quietStart != "") (mkDefault cfg.messengerBridge.quietStart);
        quiet_end = mkIf (cfg.messengerBridge.quietEnd != "") (mkDefault cfg.messengerBridge.quietEnd);
      };
      threads = mkIf threadsConfigured {
        max_concurrent = mkIf (cfg.threads.maxConcurrent != null) (mkDefault cfg.threads.maxConcurrent);
        max_queued = mkIf (cfg.threads.maxQueued != null) (mkDefault cfg.threads.maxQueued);
        warm_sessions = mkIf (cfg.threads.warmSessions != null) (mkDefault cfg.threads.warmSessions);
        warm_ttl_secs = mkIf (cfg.threads.warmTtlSecs != null) (mkDefault cfg.threads.warmTtlSecs);
        fast_return_secs = mkIf (cfg.threads.fastReturnSecs != null) (mkDefault cfg.threads.fastReturnSecs);
        question_timeout_secs = mkIf (cfg.threads.questionTimeoutSecs != null) (mkDefault cfg.threads.questionTimeoutSecs);
        network_recovery_timeout_secs = mkIf (cfg.threads.networkRecoveryTimeoutSecs != null) (mkDefault cfg.threads.networkRecoveryTimeoutSecs);
        narration_max_chars = mkIf (cfg.threads.narrationMaxChars != null) (mkDefault cfg.threads.narrationMaxChars);
      };
      projects = mkIf projectsConfigured {
        enabled = mkIf (cfg.projects.enable != null) (mkDefault cfg.projects.enable);
        vault_dir = mkIf (cfg.projects.vaultDir != null) (mkDefault cfg.projects.vaultDir);
        memory_max_chars = mkIf (cfg.projects.memoryMaxChars != null) (mkDefault cfg.projects.memoryMaxChars);
        done_visible_days = mkIf (cfg.projects.doneVisibleDays != null) (mkDefault cfg.projects.doneVisibleDays);
        index_max_chars = mkIf (cfg.projects.indexMaxChars != null) (mkDefault cfg.projects.indexMaxChars);
        hub_excerpt_max_chars = mkIf (cfg.projects.hubExcerptMaxChars != null) (mkDefault cfg.projects.hubExcerptMaxChars);
      };
      caller = mkIf callerConfigured {
        max_concurrent = mkIf (cfg.caller.maxConcurrent != null) (mkDefault cfg.caller.maxConcurrent);
        max_queued = mkIf (cfg.caller.maxQueued != null) (mkDefault cfg.caller.maxQueued);
        profile = mkIf (cfg.caller.profile != null) (mkDefault cfg.caller.profile);
      };
      phone_agent = mkIf phoneAgentConfigured {
        profile = mkIf (cfg.phoneAgent.profile != null) (mkDefault cfg.phoneAgent.profile);
        max_wait_secs = mkIf (cfg.phoneAgent.maxWaitSecs != null) (mkDefault cfg.phoneAgent.maxWaitSecs);
        warm_ttl_secs = mkIf (cfg.phoneAgent.warmTtlSecs != null) (mkDefault cfg.phoneAgent.warmTtlSecs);
        warm_sessions = mkIf (cfg.phoneAgent.warmSessions != null) (mkDefault cfg.phoneAgent.warmSessions);
      };
      coding = mkIf codingConfigured {
        default_cli = mkIf (cfg.coding.defaultCli != null) (mkDefault cfg.coding.defaultCli);
        work_cli = mkIf (cfg.coding.workCli != null) (mkDefault cfg.coding.workCli);
        max_concurrent = mkIf (cfg.coding.maxConcurrent != null) (mkDefault cfg.coding.maxConcurrent);
        claude_bin = mkIf (cfg.coding.claudeBin != null) (mkDefault cfg.coding.claudeBin);
        claude_acp_bin = mkIf (cfg.coding.claudeAcpBin != null) (mkDefault cfg.coding.claudeAcpBin);
        agy_bin = mkIf (cfg.coding.agyBin != null) (mkDefault cfg.coding.agyBin);
        claude_permission_mode = mkIf (cfg.coding.claudePermissionMode != null) (mkDefault cfg.coding.claudePermissionMode);
        claude_chrome = mkIf (cfg.coding.claudeChrome != null) (mkDefault cfg.coding.claudeChrome);
        claude_bg_wait_ceiling_ms = mkIf (cfg.coding.claudeBgWaitCeilingMs != null) (mkDefault cfg.coding.claudeBgWaitCeilingMs);
        direnv = mkIf (cfg.coding.direnv != null) (mkDefault cfg.coding.direnv);
        agy_model = mkIf (cfg.coding.agyModel != null) (mkDefault cfg.coding.agyModel);
      };
      client = mkIf clientConfigured {
        api_url = mkIf (cfg.client.apiUrl != null) (mkDefault cfg.client.apiUrl);
        dashboard_url = mkIf (cfg.client.dashboardUrl != null) (mkDefault cfg.client.dashboardUrl);
        cert_dir = mkIf (cfg.client.certDir != null) (mkDefault cfg.client.certDir);
        server_ca_cert = mkIf (cfg.client.serverCaCert != null) (mkDefault cfg.client.serverCaCert);
        prefer_local_socket = mkIf (cfg.client.preferLocalSocket != null) (mkDefault cfg.client.preferLocalSocket);
        host_name = mkIf (cfg.client.hostName != null) (mkDefault cfg.client.hostName);
        location = mkIf (cfg.client.location != null) (mkDefault cfg.client.location);
      };
      node = mkIf nodeConfigured {
        enabled = mkIf (cfg.mode == "node") (mkDefault true);
        socket = mkIf (cfg.node.socket != null) (mkDefault cfg.node.socket);
        heartbeat_secs = mkIf (cfg.node.heartbeatSecs != null) (mkDefault cfg.node.heartbeatSecs);
        cert_renew_before_days = mkIf (cfg.node.certRenewBeforeDays != null) (mkDefault cfg.node.certRenewBeforeDays);
        allow_exec = mkIf (cfg.node.allowExec != null) (mkDefault cfg.node.allowExec);
        exec_timeout_secs = mkIf (cfg.node.execTimeoutSecs != null) (mkDefault cfg.node.execTimeoutSecs);
        exec_max_output_bytes = mkIf (cfg.node.execMaxOutputBytes != null) (mkDefault cfg.node.execMaxOutputBytes);
        location_tag = mkIf (cfg.node.locationTag != null) (mkDefault cfg.node.locationTag);
        presence_cmd = mkIf (cfg.node.presenceCmd != []) (mkDefault cfg.node.presenceCmd);
        agent = mkIf nodeAgentConfigured {
          enabled = mkIf cfg.node.agent.enable (mkDefault true);
          skills = mkIf (cfg.node.agent.enable && cfg.node.agent.skills != []) (mkDefault (map toString cfg.node.agent.skills));
          warm_sessions = mkIf (cfg.node.agent.warmSessions != null) (mkDefault cfg.node.agent.warmSessions);
          warm_ttl_secs = mkIf (cfg.node.agent.warmTtlSecs != null) (mkDefault cfg.node.agent.warmTtlSecs);
          idle_timeout_secs = mkIf (cfg.node.agent.idleTimeoutSecs != null) (mkDefault cfg.node.agent.idleTimeoutSecs);
          max_concurrent = mkIf (cfg.node.agent.maxConcurrent != null) (mkDefault cfg.node.agent.maxConcurrent);
          max_turn_secs = mkIf (cfg.node.agent.maxTurnSecs != null) (mkDefault cfg.node.agent.maxTurnSecs);
        };
        capabilities = mkIf nodeCapsConfigured {
          gather_context = mkIf (cfg.node.capabilities.gatherContext != null) (mkDefault cfg.node.capabilities.gatherContext);
          present = mkIf (cfg.node.capabilities.present != null) (mkDefault cfg.node.capabilities.present);
          dismiss = mkIf (cfg.node.capabilities.dismiss != null) (mkDefault cfg.node.capabilities.dismiss);
          clipboard_copy = mkIf (cfg.node.capabilities.clipboardCopy != null) (mkDefault cfg.node.capabilities.clipboardCopy);
          open_url = mkIf (cfg.node.capabilities.openUrl != null) (mkDefault cfg.node.capabilities.openUrl);
          open_viewer = mkIf (cfg.node.capabilities.openViewer != null) (mkDefault cfg.node.capabilities.openViewer);
          exec = mkIf (cfg.node.capabilities.exec != null) (mkDefault cfg.node.capabilities.exec);
          tts = mkIf (cfg.node.capabilities.tts != null) (mkDefault cfg.node.capabilities.tts);
          coding = mkIf (cfg.node.capabilities.coding != null) (mkDefault cfg.node.capabilities.coding);
          file_read = mkIf (cfg.node.capabilities.fileRead != null) (mkDefault cfg.node.capabilities.fileRead);
          file_write = mkIf (cfg.node.capabilities.fileWrite != null) (mkDefault cfg.node.capabilities.fileWrite);
          play_album = mkIf (cfg.node.capabilities.playAlbum != null) (mkDefault cfg.node.capabilities.playAlbum);
          lights = mkIf (cfg.node.capabilities.lights != null) (mkDefault cfg.node.capabilities.lights);
        };
      };
    };

    xdg.configFile."hey-computer/config.toml".source = configFile;
    xdg.configFile."hey-computer/bridge.toml" = mkIf (isLinux && cfg.mode == "daemon" && cfg.messengerBridge.enable) {
      source = bridgeConfigFile;
    };

    home.activation.heyComputerMessengerBridgeStateDir = mkIf (isLinux && cfg.mode == "daemon" && cfg.messengerBridge.enable) (
      lib.hm.dag.entryAfter ["writeBoundary"] ''
        run install -d -m 700 ${lib.escapeShellArg cfg.messengerBridge.stateDir}
      ''
    );

    home.activation.heyComputerGoogleWorkspaceCredDir = mkIf cfg.googleWorkspace.enable (
      lib.hm.dag.entryAfter ["writeBoundary"] ''
        run install -d -m 700 ${lib.escapeShellArg cfg.googleWorkspace.credentialsDir}
      ''
    );

    systemd.user.services.hey-computer = mkIf (isLinux && cfg.mode == "daemon" && cfg.service.enable) {
      Unit = {
        Description = "Hey Computer daemon";
        After = ["graphical-session.target"];
        PartOf = ["graphical-session.target"];
        X-Restart-Triggers = ["${configFile}"];
      };
      Service =
        {
          ExecStart = "${lib.getExe cfg.package} daemon";
          Restart = "on-failure";
          RestartSec = 2;
          /*
          The agent runs every command without confirmation. With no_new_privs
          set, a setuid program (sudo, su, pkexec, …) that the agent runs itself
          cannot raise its privileges, however the command is spelled. It is
          not a sandbox: a command the agent has the systemd user manager or
          the compositor start runs without the flag (see the README's
          permission model). The deny list only gives the model a clean
          refusal.
          */
          NoNewPrivileges = true;
          Environment =
            ["PATH=${agentPath}"]
            ++ lib.optional (cfg.tmux.enable && cfg.tmux.tmpDir != null) "TMUX_TMPDIR=${cfg.tmux.tmpDir}"
            ++ lib.optionals cfg.service.imageMagickLimits.enable [
              "MAGICK_MEMORY_LIMIT=${cfg.service.imageMagickLimits.memory}"
              "MAGICK_MAP_LIMIT=${cfg.service.imageMagickLimits.map}"
              "MAGICK_DISK_LIMIT=${cfg.service.imageMagickLimits.disk}"
              "MAGICK_THREAD_LIMIT=${toString cfg.service.imageMagickLimits.threads}"
            ];
        }
        // lib.optionalAttrs (cfg.service.memoryHigh != null) {
          MemoryHigh = cfg.service.memoryHigh;
        }
        // lib.optionalAttrs (cfg.service.memoryMax != null) {
          MemoryMax = cfg.service.memoryMax;
        }
        // lib.optionalAttrs (cfg.service.memorySwapMax != null) {
          MemorySwapMax = cfg.service.memorySwapMax;
        }
        // lib.optionalAttrs (cfg.service.oomPolicy != null) {
          OOMPolicy = cfg.service.oomPolicy;
        };
      Install.WantedBy = ["graphical-session.target"];
    };

    systemd.user.services.hey-computer-node = mkIf (isLinux && cfg.mode == "node" && cfg.service.enable) {
      Unit = {
        Description = "Hey Computer workstation host node";
        After = ["graphical-session.target" "network-online.target"];
        PartOf = ["graphical-session.target"];
        X-Restart-Triggers = ["${configFile}"];
      };
      Service =
        {
          ExecStart = "${lib.getExe cfg.package} --config ${configFile} node";
          Restart = "on-failure";
          RestartSec = 2;
          NoNewPrivileges = true;
          Environment =
            ["PATH=${agentPath}"]
            ++ lib.optional (cfg.tmux.enable && cfg.tmux.tmpDir != null) "TMUX_TMPDIR=${cfg.tmux.tmpDir}"
            ++ lib.optionals cfg.service.imageMagickLimits.enable [
              "MAGICK_MEMORY_LIMIT=${cfg.service.imageMagickLimits.memory}"
              "MAGICK_MAP_LIMIT=${cfg.service.imageMagickLimits.map}"
              "MAGICK_DISK_LIMIT=${cfg.service.imageMagickLimits.disk}"
              "MAGICK_THREAD_LIMIT=${toString cfg.service.imageMagickLimits.threads}"
            ];
        }
        // lib.optionalAttrs (cfg.service.memoryHigh != null) {
          MemoryHigh = cfg.service.memoryHigh;
        }
        // lib.optionalAttrs (cfg.service.memoryMax != null) {
          MemoryMax = cfg.service.memoryMax;
        }
        // lib.optionalAttrs (cfg.service.memorySwapMax != null) {
          MemorySwapMax = cfg.service.memorySwapMax;
        }
        // lib.optionalAttrs (cfg.service.oomPolicy != null) {
          OOMPolicy = cfg.service.oomPolicy;
        };
      Install.WantedBy = ["graphical-session.target"];
    };

    systemd.user.services.hey-computer-tts = mkIf (isLinux && useSupertonicSpeak && cfg.speak.supertonic.service.enable) {
      Unit = {
        Description = "Hey Computer TTS server";
        After = ["graphical-session.target"];
        PartOf = ["graphical-session.target"];
      };
      Service = {
        ExecStart = lib.concatStringsSep " " [
          "${lib.getExe' cfg.speak.supertonic.package "hey-computer-tts"}"
          "serve"
          "--model-dir"
          (lib.escapeShellArg (toString effectiveSupertonicModelDir))
          "--sid"
          (toString effectiveSupertonicSid)
          "--speed"
          (toString cfg.speak.supertonic.speed)
          "--steps"
          (toString cfg.speak.supertonic.steps)
          "--threads"
          (toString cfg.speak.supertonic.threads)
          "--idle-timeout-secs"
          (toString cfg.speak.supertonic.idleTimeoutSecs)
        ];
        Restart = "on-failure";
        RestartSec = 2;
        UMask = "0077";
        NoNewPrivileges = true;
        PrivateTmp = true;
        ProtectSystem = "strict";
        ProtectHome = "tmpfs";
        BindPaths = ["%t"];
        BindReadOnlyPaths = lib.optional (cfg.speak.supertonic.modelDir != null) "-${toString cfg.speak.supertonic.modelDir}";
      };
      Install.WantedBy = ["graphical-session.target"];
    };

    systemd.user.services.hey-computer-messenger-bridge = mkIf (isLinux && cfg.mode == "daemon" && cfg.messengerBridge.enable && cfg.messengerBridge.service.enable) {
      Unit = {
        Description = "Hey Computer read-only messenger bridge (WhatsApp & Signal)";
        After = ["graphical-session.target" "network-online.target"];
        PartOf = ["graphical-session.target"];
        X-Restart-Triggers = ["${bridgeConfigFile}"];
      };
      Service = {
        ExecStart = "${lib.getExe cfg.messengerBridge.package} --config ${bridgeConfigFile} daemon";
        Restart = "on-failure";
        RestartSec = 5;
        UMask = "0077";
        NoNewPrivileges = true;
        PrivateTmp = true;
        ProtectSystem = "strict";
        ProtectHome = "tmpfs";
        BindPaths = ["-${cfg.messengerBridge.stateDir}" "%t"];
        BindReadOnlyPaths = mkIf (bridgeReadOnlyPaths != []) (
          map (p: "-${p}") bridgeReadOnlyPaths
        );
      };
      Install.WantedBy = ["graphical-session.target"];
    };

    launchd.agents.hey-computer-node = mkIf (isDarwin && cfg.mode == "node" && cfg.service.enable) {
      enable = true;
      config = {
        Label = "org.nix-community.home.hey-computer-node";
        ProgramArguments = [
          (lib.getExe cfg.package)
          "--config"
          "${configFile}"
          "node"
        ];
        RunAtLoad = true;
        KeepAlive = {
          SuccessfulExit = false;
          NetworkState = true;
        };
        ThrottleInterval = 5;
        ProcessType = "Interactive";
        EnvironmentVariables = {
          PATH = agentPath;
          LANG = "en_US.UTF-8";
          XDG_CONFIG_HOME = config.xdg.configHome;
          XDG_STATE_HOME = config.xdg.stateHome;
          RUST_LOG = "hey_computer=info";
        };
        StandardOutPath = "${config.home.homeDirectory}/Library/Logs/hey-computer-node.out.log";
        StandardErrorPath = "${config.home.homeDirectory}/Library/Logs/hey-computer-node.err.log";
      };
    };

    launchd.agents.hey-computer-viewer = mkIf (isDarwin && cfg.viewer.package != null && cfg.viewer.launchd.enable) {
      enable = true;
      config = {
        Label = "org.nix-community.home.hey-computer-viewer";
        ProgramArguments = [
          "${cfg.viewer.package}/Applications/Hey Computer.app/Contents/MacOS/Hey Computer"
          "--background"
        ];
        RunAtLoad = true;
        KeepAlive = true;
        ThrottleInterval = 5;
        ProcessType = "Interactive";
        EnvironmentVariables = {
          PATH = agentPath;
          HEY_COMPUTER_BIN = lib.getExe cfg.package;
          LANG = "en_US.UTF-8";
          XDG_CONFIG_HOME = config.xdg.configHome;
          XDG_STATE_HOME = config.xdg.stateHome;
        };
        StandardOutPath = "${config.home.homeDirectory}/Library/Logs/hey-computer-viewer.out.log";
        StandardErrorPath = "${config.home.homeDirectory}/Library/Logs/hey-computer-viewer.err.log";
      };
    };
  };
}
