//! External prompt editor (`Ctrl+g` -> Neovim with Hyprland window swallowing).

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use anyhow::Result;
use gtk4::gio;
use gtk4::glib;
use gtk4::prelude::*;
use serde_json::Value;

static OVERLAY_ID: AtomicU64 = AtomicU64::new(1);

/* --------------------------------------------------------------------------
 * External Prompt Editor (`Ctrl+g` -> Neovim with Hyprland Window Swallowing)
 * -------------------------------------------------------------------------- */

fn escape_regex_literal(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 8);
    for ch in s.chars() {
        match ch {
            '\\' | '.' | '+' | '*' | '?' | '(' | ')' | '|' | '[' | ']' | '{' | '}' | '^' | '$' => {
                out.push('\\');
                out.push(ch);
            }
            _ => out.push(ch),
        }
    }
    out
}

fn parse_hyprctl_enable_swallow(output: &str) -> bool {
    let trimmed = output.trim();
    if trimmed.starts_with('{')
        && let Ok(val) = serde_json::from_str::<Value>(trimmed)
    {
        if let Some(b) = val.get("bool").and_then(Value::as_bool) {
            return b;
        }
        if let Some(i) = val.get("int").and_then(Value::as_i64) {
            return i != 0;
        }
    }
    for line in trimmed.lines() {
        let l = line.trim();
        if let Some(rest) = l.strip_prefix("bool:") {
            return rest.trim().eq_ignore_ascii_case("true") || rest.trim() == "1";
        }
        if let Some(rest) = l.strip_prefix("int:") {
            return rest.trim() != "0";
        }
    }
    false
}

fn parse_hyprctl_swallow_regex(output: &str) -> Option<String> {
    let trimmed = output.trim();
    if trimmed.starts_with('{')
        && let Ok(val) = serde_json::from_str::<Value>(trimmed)
        && let Some(s) = val.get("str").and_then(Value::as_str)
    {
        let s = s.trim();
        return Some(if s == "[[EMPTY]]" {
            String::new()
        } else {
            s.to_string()
        });
    }
    for line in trimmed.lines() {
        if let Some(rest) = line.trim_start().strip_prefix("str:") {
            let val = rest.trim();
            return Some(if val == "[[EMPTY]]" {
                String::new()
            } else {
                val.to_string()
            });
        }
    }
    None
}

fn merge_hyprland_swallow_regex(prev_regex: &str, window_class: &str) -> Option<String> {
    let cls = window_class.trim();
    if cls.is_empty() {
        return None;
    }
    let escaped = escape_regex_literal(cls);
    let exact_pat = format!("^{escaped}$");
    let prev = prev_regex.trim();
    if prev.is_empty() || prev == "[[EMPTY]]" {
        return Some(exact_pat);
    }
    if prev == exact_pat || prev.contains(&exact_pat) || prev.contains(&escaped) {
        return None;
    }
    Some(format!("({prev})|{exact_pat}"))
}

pub(crate) const EXTERNAL_EDITOR_WINDOW_CLASS: &str = "hey_computer.editor";

#[derive(Debug, Clone, PartialEq, Eq)]
struct HyprlandWindowInfo {
    window_class: String,
    floating: bool,
    abs_at: Option<(i64, i64)>,
    monitor_rel_at: Option<(i64, i64)>,
    size: Option<(i64, i64)>,
    monitor_name: Option<String>,
    workspace_name: Option<String>,
}

fn find_hyprland_window_info(
    clients_json: &str,
    monitors_json: Option<&str>,
    pid: u32,
) -> Option<HyprlandWindowInfo> {
    let clients: Vec<Value> = serde_json::from_str(clients_json).ok()?;
    let monitors: Vec<Value> = monitors_json
        .and_then(|raw| serde_json::from_str(raw).ok())
        .unwrap_or_default();

    let target_pid = u64::from(pid);
    for client in clients {
        if client.get("pid").and_then(Value::as_u64) != Some(target_pid) {
            continue;
        }
        let window_class = client
            .get("class")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .or_else(|| {
                client
                    .get("initialClass")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
            })?
            .to_string();

        let floating = client
            .get("floating")
            .and_then(Value::as_bool)
            .unwrap_or(false);

        let monitor_id = client.get("monitor").and_then(Value::as_i64);
        let monitor = monitor_id.and_then(|mid| {
            monitors
                .iter()
                .find(|m| m.get("id").and_then(Value::as_i64) == Some(mid))
        });
        let monitor_name = monitor
            .and_then(|m| m.get("name").and_then(Value::as_str))
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);
        let mon_x = monitor
            .and_then(|m| m.get("x").and_then(Value::as_i64))
            .unwrap_or(0);
        let mon_y = monitor
            .and_then(|m| m.get("y").and_then(Value::as_i64))
            .unwrap_or(0);

        let abs_at = client.get("at").and_then(Value::as_array).and_then(|arr| {
            let x = arr.first()?.as_i64()?;
            let y = arr.get(1)?.as_i64()?;
            Some((x, y))
        });
        let monitor_rel_at = abs_at.map(|(x, y)| (x - mon_x, y - mon_y));
        let size = client
            .get("size")
            .and_then(Value::as_array)
            .and_then(|arr| {
                let w = arr.first()?.as_i64()?;
                let h = arr.get(1)?.as_i64()?;
                (w > 0 && h > 0).then_some((w, h))
            });
        let workspace_name = client
            .get("workspace")
            .and_then(|ws| ws.get("name"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);

        return Some(HyprlandWindowInfo {
            window_class,
            floating,
            abs_at,
            monitor_rel_at,
            size,
            monitor_name,
            workspace_name,
        });
    }
    None
}

#[cfg(test)]
fn find_hyprland_window_class(clients_json: &str, pid: u32) -> Option<String> {
    find_hyprland_window_info(clients_json, None, pid).map(|info| info.window_class)
}

fn escape_lua_string(input: &str) -> String {
    let mut out = String::with_capacity(input.len() + 8);
    for ch in input.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            _ => out.push(ch),
        }
    }
    out
}

fn hyprctl_output_is_ok(output: &std::process::Output) -> bool {
    output.status.success()
        && String::from_utf8_lossy(&output.stdout)
            .trim()
            .eq_ignore_ascii_case("ok")
}

fn set_hyprland_swallow_regex(regex: &str) -> bool {
    if let Ok(out) = std::process::Command::new("hyprctl")
        .args(["keyword", "misc:swallow_regex", regex])
        .output()
        && hyprctl_output_is_ok(&out)
    {
        return true;
    }

    let lua = format!(
        "hl.config({{ misc = {{ swallow_regex = \"{}\" }} }})",
        escape_lua_string(regex)
    );
    std::process::Command::new("hyprctl")
        .args(["eval", &lua])
        .output()
        .is_ok_and(|out| hyprctl_output_is_ok(&out))
}

fn build_hyprland_editor_overlay_lua(
    editor_class: &str,
    info: &HyprlandWindowInfo,
    viewer_pid: u32,
    owner_id: u64,
) -> Option<String> {
    let mut fields = Vec::new();
    let escaped_pat = format!("^{}$", escape_regex_literal(editor_class));
    fields.push(format!(
        "name = \"hc-editor-overlay-{owner_id}\", match = {{ initial_class = \"{}\" }}",
        escape_lua_string(&escaped_pat)
    ));
    if info.floating {
        fields.push("float = true".to_string());
        if let Some((x, y)) = info.monitor_rel_at {
            fields.push(format!("move = {{ {x}, {y} }}"));
        }
        if let Some((w, h)) = info.size {
            fields.push(format!("size = {{ {w}, {h} }}"));
        }
        if let Some(ref mon) = info.monitor_name {
            fields.push(format!("monitor = \"{}\"", escape_lua_string(mon)));
        }
    }
    if let Some(ref ws) = info.workspace_name {
        fields.push(format!("workspace = \"{}\"", escape_lua_string(ws)));
    }
    if fields.len() <= 1 {
        return None;
    }

    let cls_lua = escape_lua_string(editor_class);
    let rule_fields = fields.join(", ");
    let restore_block = if info.floating {
        let fallback_x = info
            .abs_at
            .map(|(x, _)| x.to_string())
            .unwrap_or_else(|| "nil".to_string());
        let fallback_y = info
            .abs_at
            .map(|(_, y)| y.to_string())
            .unwrap_or_else(|| "nil".to_string());
        let fallback_w = info
            .size
            .map(|(w, _)| w.to_string())
            .unwrap_or_else(|| "nil".to_string());
        let fallback_h = info
            .size
            .map(|(_, h)| h.to_string())
            .unwrap_or_else(|| "nil".to_string());
        format!(
            concat!(
                "local closed ",
                "local function cleanup_close() ",
                "  if closed and closed:is_active() then closed:remove() end ",
                "end ",
                "local function restore_viewer(tx, ty, tw, th) ",
                "  for _, vw in ipairs(hl.get_windows()) do ",
                "    if vw.pid == {viewer_pid} and vw.floating then ",
                "      if tw and th then hl.dispatch(hl.dsp.window.resize({{ window = vw, x = tw, y = th, relative = false }})) end ",
                "      if tx and ty then hl.dispatch(hl.dsp.window.move({{ window = vw, x = tx, y = ty, relative = false }})) end ",
                "      break ",
                "    end ",
                "  end ",
                "end ",
                "closed = hl.on('window.close', function(cw) ",
                "  if cw.initial_class == \"{cls_lua}\" or cw.class == \"{cls_lua}\" then ",
                "    cleanup_close() ",
                "    local tx = (cw.at and cw.at.x) or {fallback_x} ",
                "    local ty = (cw.at and cw.at.y) or {fallback_y} ",
                "    local tw = (cw.size and cw.size.x) or {fallback_w} ",
                "    local th = (cw.size and cw.size.y) or {fallback_h} ",
                "    hl.timer(function() restore_viewer(tx, ty, tw, th) end, {{ timeout = 1, type = 'oneshot' }}) ",
                "  end ",
                "end) "
            ),
            viewer_pid = viewer_pid,
            cls_lua = cls_lua,
            fallback_x = fallback_x,
            fallback_y = fallback_y,
            fallback_w = fallback_w,
            fallback_h = fallback_h,
        )
    } else {
        "local function cleanup_close() end ".to_string()
    };

    let open_place_block = if info.floating {
        let mut cmds = Vec::new();
        if let Some((w, h)) = info.size {
            cmds.push(format!(
                "hl.dispatch(hl.dsp.window.resize({{ window = w, x = {w}, y = {h}, relative = false }}))"
            ));
        }
        if let Some((ax, ay)) = info.abs_at {
            cmds.push(format!(
                "hl.dispatch(hl.dsp.window.move({{ window = w, x = {ax}, y = {ay}, relative = false }}))"
            ));
        }
        cmds.join(" ")
    } else {
        String::new()
    };

    Some(format!(
        concat!(
            "if hc_editor_overlay_cleanup then pcall(hc_editor_overlay_cleanup) end ",
            "hc_editor_overlay_owner = {owner_id} ",
            "local rule = hl.window_rule({{ {rule_fields} }}) ",
            "local opened ",
            "{restore_block}",
            "local function disable_rule() ",
            "  if opened and opened:is_active() then opened:remove() end ",
            "  if hc_editor_overlay_owner == {owner_id} then rule:set_enabled(false) end ",
            "end ",
            "local function cleanup_all() ",
            "  disable_rule() ",
            "  hl.timer(function() cleanup_close() end, {{ timeout = 1500, type = 'oneshot' }}) ",
            "  if hc_editor_overlay_owner == {owner_id} then hc_editor_overlay_cleanup = nil end ",
            "end ",
            "hc_editor_overlay_cleanup = cleanup_all ",
            "opened = hl.on('window.open', function(w) ",
            "  if w.initial_class == \"{cls_lua}\" or w.class == \"{cls_lua}\" then ",
            "    disable_rule() ",
            "    {open_place_block} ",
            "  end ",
            "end) ",
            "hl.timer(disable_rule, {{ timeout = 15000, type = 'oneshot' }})"
        ),
        owner_id = owner_id,
        rule_fields = rule_fields,
        restore_block = restore_block,
        open_place_block = open_place_block,
        cls_lua = cls_lua,
    ))
}

fn install_hyprland_editor_overlay_rule(
    editor_class: &str,
    info: &HyprlandWindowInfo,
    viewer_pid: u32,
) -> Option<u64> {
    let owner_id = OVERLAY_ID.fetch_add(1, Ordering::Relaxed);
    let lua = build_hyprland_editor_overlay_lua(editor_class, info, viewer_pid, owner_id)?;
    let ok = std::process::Command::new("hyprctl")
        .args(["eval", &lua])
        .output()
        .is_ok_and(|out| hyprctl_output_is_ok(&out));
    ok.then_some(owner_id)
}

fn clear_hyprland_editor_overlay_rule(owner_id: u64) {
    let lua = format!(
        "if hc_editor_overlay_owner == {owner_id} and hc_editor_overlay_cleanup then pcall(hc_editor_overlay_cleanup) end"
    );
    let _ = std::process::Command::new("hyprctl")
        .args(["eval", &lua])
        .output();
}

pub(crate) struct HyprlandSwallowGuard {
    previous_regex: Option<String>,
    overlay_owner: Option<u64>,
}

impl Drop for HyprlandSwallowGuard {
    fn drop(&mut self) {
        if let Some(owner_id) = self.overlay_owner {
            clear_hyprland_editor_overlay_rule(owner_id);
        }
        if let Some(ref prev) = self.previous_regex {
            let _ = set_hyprland_swallow_regex(prev);
        }
    }
}

pub(crate) enum SwallowMode {
    HyprlandNative {
        guard: Option<HyprlandSwallowGuard>,
        editor_class: String,
    },
    FallbackHideWindow {
        editor_class: String,
    },
}

pub(crate) fn prepare_hyprland_swallow(fallback_class: &str) -> SwallowMode {
    let editor_class = EXTERNAL_EDITOR_WINDOW_CLASS.to_string();
    let has_hyprland =
        std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE").is_some_and(|v| !v.is_empty());
    if !has_hyprland {
        return SwallowMode::FallbackHideWindow { editor_class };
    }

    let clients_json = std::process::Command::new("hyprctl")
        .args(["-j", "clients"])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).into_owned());
    let monitors_json = std::process::Command::new("hyprctl")
        .args(["-j", "monitors"])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).into_owned());
    let window_info = clients_json
        .as_deref()
        .and_then(|cj| find_hyprland_window_info(cj, monitors_json.as_deref(), std::process::id()));
    let window_class = window_info
        .as_ref()
        .map(|i| i.window_class.clone())
        .unwrap_or_else(|| fallback_class.to_string());

    let overlay_owner = window_info.as_ref().and_then(|info| {
        install_hyprland_editor_overlay_rule(&editor_class, info, std::process::id())
    });

    let Ok(enable_out) = std::process::Command::new("hyprctl")
        .args(["getoption", "misc:enable_swallow"])
        .output()
    else {
        if let Some(owner_id) = overlay_owner {
            clear_hyprland_editor_overlay_rule(owner_id);
        }
        return SwallowMode::FallbackHideWindow { editor_class };
    };
    if !enable_out.status.success()
        || !parse_hyprctl_enable_swallow(&String::from_utf8_lossy(&enable_out.stdout))
    {
        if let Some(owner_id) = overlay_owner {
            clear_hyprland_editor_overlay_rule(owner_id);
        }
        return SwallowMode::FallbackHideWindow { editor_class };
    }

    let prev_regex = std::process::Command::new("hyprctl")
        .args(["getoption", "misc:swallow_regex"])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .and_then(|o| parse_hyprctl_swallow_regex(&String::from_utf8_lossy(&o.stdout)))
        .unwrap_or_default();

    let previous_regex =
        if let Some(merged) = merge_hyprland_swallow_regex(&prev_regex, &window_class) {
            if !set_hyprland_swallow_regex(&merged) {
                if let Some(owner_id) = overlay_owner {
                    clear_hyprland_editor_overlay_rule(owner_id);
                }
                return SwallowMode::FallbackHideWindow { editor_class };
            }
            Some(prev_regex)
        } else {
            None
        };

    let guard =
        (previous_regex.is_some() || overlay_owner.is_some()).then_some(HyprlandSwallowGuard {
            previous_regex,
            overlay_owner,
        });

    SwallowMode::HyprlandNative {
        guard,
        editor_class,
    }
}

struct PromptTempFileGuard(PathBuf);

impl PromptTempFileGuard {
    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for PromptTempFileGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

fn create_private_prompt_tempfile(initial_text: &str) -> Result<PromptTempFileGuard> {
    use std::io::Write;
    let temp_dir = std::env::temp_dir();
    let pid = std::process::id();
    for _ in 0..32 {
        let seq = OVERLAY_ID.fetch_add(1, Ordering::Relaxed);
        let path = temp_dir.join(format!("hey-computer-prompt-{pid}-{seq}.md"));
        let mut opts = std::fs::OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        match opts.open(&path) {
            Ok(mut file) => {
                file.write_all(initial_text.as_bytes())?;
                file.flush()?;
                return Ok(PromptTempFileGuard(path));
            }
            Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(err) => return Err(err.into()),
        }
    }
    anyhow::bail!("Could not allocate unique temporary prompt file")
}

fn is_executable_file(path: &Path) -> bool {
    let Ok(meta) = std::fs::metadata(path) else {
        return false;
    };
    if !meta.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        meta.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        true
    }
}

fn find_executable_in_path(name: &str) -> Option<PathBuf> {
    let candidate = Path::new(name);
    if candidate.components().count() > 1 {
        return is_executable_file(candidate).then(|| candidate.to_path_buf());
    }
    let path_var = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path_var) {
        let full = dir.join(name);
        if is_executable_file(&full) {
            return Some(full);
        }
    }
    None
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ExternalTerminalKind {
    Ghostty,
    Kitty,
    Foot,
    Alacritty,
    Generic,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ExternalTerminalSpec {
    program: PathBuf,
    kind: ExternalTerminalKind,
}

fn classify_terminal_kind(program: &Path) -> ExternalTerminalKind {
    let name = program
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    match name.as_str() {
        "ghostty" => ExternalTerminalKind::Ghostty,
        "kitty" => ExternalTerminalKind::Kitty,
        "foot" => ExternalTerminalKind::Foot,
        "alacritty" => ExternalTerminalKind::Alacritty,
        _ => ExternalTerminalKind::Generic,
    }
}

fn resolve_external_editor() -> Result<Vec<String>> {
    if let Some(nvim) = find_executable_in_path("nvim") {
        return Ok(vec![nvim.to_string_lossy().into_owned()]);
    }
    for var in ["VISUAL", "EDITOR"] {
        if let Ok(raw) = std::env::var(var) {
            let parts: Vec<String> = raw.split_whitespace().map(ToString::to_string).collect();
            if let Some(first) = parts.first()
                && let Some(resolved) = find_executable_in_path(first)
            {
                let mut cmd = vec![resolved.to_string_lossy().into_owned()];
                cmd.extend(parts.into_iter().skip(1));
                return Ok(cmd);
            }
        }
    }
    if let Some(vi) = find_executable_in_path("vi") {
        return Ok(vec![vi.to_string_lossy().into_owned()]);
    }
    anyhow::bail!("No editor found (install nvim or set $VISUAL/$EDITOR)")
}

fn resolve_external_terminal() -> Result<ExternalTerminalSpec> {
    if let Some(ghostty) = find_executable_in_path("ghostty") {
        return Ok(ExternalTerminalSpec {
            program: ghostty,
            kind: ExternalTerminalKind::Ghostty,
        });
    }
    if let Ok(raw) = std::env::var("TERMINAL") {
        let first = raw.split_whitespace().next().unwrap_or("");
        if !first.is_empty()
            && let Some(resolved) = find_executable_in_path(first)
        {
            let kind = classify_terminal_kind(&resolved);
            return Ok(ExternalTerminalSpec {
                program: resolved,
                kind,
            });
        }
    }
    for (bin, kind) in [
        ("kitty", ExternalTerminalKind::Kitty),
        ("foot", ExternalTerminalKind::Foot),
        ("alacritty", ExternalTerminalKind::Alacritty),
    ] {
        if let Some(path) = find_executable_in_path(bin) {
            return Ok(ExternalTerminalSpec {
                program: path,
                kind,
            });
        }
    }
    anyhow::bail!("No supported terminal emulator found (ghostty, kitty, foot, alacritty)")
}

const GHOSTTY_DEFAULT_FONT_SIZE_PT: f32 = 13.0;
const GHOSTTY_EDITOR_FONT_BUMP_PT: f32 = 2.0;
const NVIM_ZEN_MODE_LUA: &str = "lua vim.schedule(function() pcall(function() require('lazy').load({ plugins = { 'zen-mode.nvim' } }) end); local ok, zm = pcall(require, 'zen-mode'); if ok then zm.open(); vim.api.nvim_create_autocmd('QuitPre', { callback = function() if not vim.bo.modified then local v_ok, view = pcall(require, 'zen-mode.view'); if v_ok and view.is_open() then view.close(); vim.cmd('silent! qa') end end end }); end end)";

fn parse_ghostty_font_size(config_text: &str) -> Option<f32> {
    let mut parsed = None;
    for raw_line in config_text.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some((key, val)) = line.split_once('=')
            && key.trim() == "font-size"
            && let Ok(size) = val.trim().parse::<f32>()
            && size.is_finite()
            && size > 0.0
        {
            parsed = Some(size);
        }
    }
    parsed
}

fn format_font_size_pt(size: f32) -> String {
    let rounded = (size * 100.0).round() / 100.0;
    if (rounded.fract()).abs() < 1e-4 {
        format!("{}", rounded as i32)
    } else {
        let s = format!("{rounded:.2}");
        s.trim_end_matches('0').trim_end_matches('.').to_string()
    }
}

fn resolve_ghostty_editor_font_size() -> f32 {
    let config_path = std::env::var_os("XDG_CONFIG_HOME")
        .filter(|v| !v.is_empty())
        .map(|v| PathBuf::from(v).join("ghostty/config"))
        .or_else(|| {
            std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config/ghostty/config"))
        });
    let base = config_path
        .and_then(|p| std::fs::read_to_string(p).ok())
        .and_then(|text| parse_ghostty_font_size(&text))
        .unwrap_or(GHOSTTY_DEFAULT_FONT_SIZE_PT);
    base + GHOSTTY_EDITOR_FONT_BUMP_PT
}

fn is_nvim_editor(editor_argv: &[String]) -> bool {
    editor_argv
        .first()
        .and_then(|p| Path::new(p).file_name())
        .and_then(|n| n.to_str())
        .is_some_and(|name| name == "nvim")
}

fn is_valid_gtk_app_id(id: &str) -> bool {
    !id.is_empty()
        && id.contains('.')
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

fn build_terminal_editor_args(
    kind: ExternalTerminalKind,
    editor_argv: &[String],
    file_path: &Path,
    window_class: Option<&str>,
    ghostty_font_size: Option<f32>,
) -> Vec<String> {
    let mut args = Vec::with_capacity(editor_argv.len() + 10);
    let clean_class = window_class.map(str::trim).filter(|c| !c.is_empty());
    match kind {
        ExternalTerminalKind::Ghostty => {
            args.push("--gtk-single-instance=false".to_string());
            if let Some(cls) = clean_class.filter(|c| is_valid_gtk_app_id(c)) {
                args.push(format!("--class={cls}"));
            }
            if let Some(size) = ghostty_font_size.filter(|s| s.is_finite() && *s > 0.0) {
                args.push(format!("--font-size={}", format_font_size_pt(size)));
            }
            args.push("--title=Edit Prompt — Neovim".to_string());
            args.push("-e".to_string());
        }
        ExternalTerminalKind::Kitty => {
            args.push("--single-instance=no".to_string());
            if let Some(cls) = clean_class {
                args.push("--class".to_string());
                args.push(cls.to_string());
            }
            args.push("--title".to_string());
            args.push("Edit Prompt — Neovim".to_string());
        }
        ExternalTerminalKind::Foot => {
            if let Some(cls) = clean_class {
                args.push(format!("--app-id={cls}"));
            }
            args.push("--title=Edit Prompt — Neovim".to_string());
        }
        ExternalTerminalKind::Alacritty => {
            if let Some(cls) = clean_class {
                args.push("--class".to_string());
                args.push(cls.to_string());
            }
            args.push("--title".to_string());
            args.push("Edit Prompt — Neovim".to_string());
            args.push("-e".to_string());
        }
        ExternalTerminalKind::Generic => {
            args.push("-e".to_string());
        }
    }
    args.extend(editor_argv.iter().cloned());
    if is_nvim_editor(editor_argv) {
        args.push("-c".to_string());
        args.push(NVIM_ZEN_MODE_LUA.to_string());
    }
    args.push(file_path.to_string_lossy().into_owned());
    args
}

pub(crate) enum ExternalEditOutcome {
    Saved(String),
    Cancelled,
    Error(String),
}

pub(crate) fn run_external_editor_blocking(
    initial_text: String,
    window_class: String,
    swallow_guard: Option<HyprlandSwallowGuard>,
) -> ExternalEditOutcome {
    // Keep guard alive until editor exits, then drop automatically to restore Hyprland regex.
    let _swallow_guard = swallow_guard;

    let temp_file = match create_private_prompt_tempfile(&initial_text) {
        Ok(f) => f,
        Err(err) => {
            return ExternalEditOutcome::Error(format!("Failed to create temp prompt file: {err}"));
        }
    };

    let editor_argv = match resolve_external_editor() {
        Ok(e) => e,
        Err(err) => return ExternalEditOutcome::Error(err.to_string()),
    };

    let terminal = match resolve_external_terminal() {
        Ok(t) => t,
        Err(err) => return ExternalEditOutcome::Error(err.to_string()),
    };

    let ghostty_font_size = matches!(terminal.kind, ExternalTerminalKind::Ghostty)
        .then(resolve_ghostty_editor_font_size);
    let args = build_terminal_editor_args(
        terminal.kind,
        &editor_argv,
        temp_file.path(),
        Some(window_class.as_str()),
        ghostty_font_size,
    );
    let status = match std::process::Command::new(&terminal.program)
        .args(&args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
    {
        Ok(s) => s,
        Err(err) => {
            return ExternalEditOutcome::Error(format!(
                "Failed to launch {}: {err}",
                terminal.program.display()
            ));
        }
    };

    if !status.success() {
        return ExternalEditOutcome::Cancelled;
    }

    match std::fs::read_to_string(temp_file.path()) {
        Ok(edited) => ExternalEditOutcome::Saved(edited),
        Err(err) => ExternalEditOutcome::Error(format!("Failed to read edited prompt: {err}")),
    }
}

pub(crate) fn launch_external_editor(
    initial_text: String,
    app_id: String,
    window: gtk4::ApplicationWindow,
    on_done: impl FnOnce(ExternalEditOutcome) + 'static,
) {
    glib::spawn_future_local(async move {
        let swallow_mode = gio::spawn_blocking(move || prepare_hyprland_swallow(&app_id))
            .await
            .unwrap_or(SwallowMode::FallbackHideWindow {
                editor_class: EXTERNAL_EDITOR_WINDOW_CLASS.to_string(),
            });

        let (swallow_guard, editor_class, hid_window) = match swallow_mode {
            SwallowMode::HyprlandNative {
                guard,
                editor_class,
            } => (guard, editor_class, false),
            SwallowMode::FallbackHideWindow { editor_class } => {
                window.set_visible(false);
                (None, editor_class, true)
            }
        };

        let outcome = gio::spawn_blocking(move || {
            run_external_editor_blocking(initial_text, editor_class, swallow_guard)
        })
        .await
        .unwrap_or_else(|_| {
            ExternalEditOutcome::Error("External editor worker failed".to_string())
        });

        if hid_window || !window.is_visible() {
            window.set_visible(true);
        }
        window.present();
        on_done(outcome);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hyprland_swallow_regex_merge_and_escape_works() {
        assert_eq!(
            super::escape_regex_literal("hey_computer.answer"),
            r"hey_computer\.answer"
        );
        assert_eq!(
            super::escape_regex_literal("a.b+c(d)[e]{f}^$"),
            r"a\.b\+c\(d\)\[e\]\{f\}\^\$"
        );

        // Merges cleanly with existing Ghostty regex.
        assert_eq!(
            super::merge_hyprland_swallow_regex(r"^ghostty\.(.+)$", "hey_computer.answer"),
            Some(r"(^ghostty\.(.+)$)|^hey_computer\.answer$".to_string())
        );

        // Handles empty or Hyprland [[EMPTY]] sentinel.
        assert_eq!(
            super::merge_hyprland_swallow_regex("", "hey_computer.answer"),
            Some(r"^hey_computer\.answer$".to_string())
        );
        assert_eq!(
            super::merge_hyprland_swallow_regex("[[EMPTY]]", "hey_computer.answer"),
            Some(r"^hey_computer\.answer$".to_string())
        );

        // Idempotent when already included.
        assert_eq!(
            super::merge_hyprland_swallow_regex(
                r"(^ghostty\.(.+)$)|^hey_computer\.answer$",
                "hey_computer.answer"
            ),
            None
        );
        assert_eq!(
            super::merge_hyprland_swallow_regex(r"^hey_computer\.answer$", "hey_computer.answer"),
            None
        );
        assert_eq!(
            super::merge_hyprland_swallow_regex(r"^ghostty\.(.+)$", ""),
            None
        );
        assert_eq!(
            super::escape_lua_string(r"(^ghostty\.(.+)$)|^hey_computer\.answer$"),
            r"(^ghostty\\.(.+)$)|^hey_computer\\.answer$"
        );
    }

    #[test]
    fn parse_hyprctl_swallow_options_handles_plain_and_json() {
        assert!(super::parse_hyprctl_enable_swallow(
            "bool: true\nset: true\n"
        ));
        assert!(!super::parse_hyprctl_enable_swallow(
            "bool: false\nset: true\n"
        ));
        assert!(super::parse_hyprctl_enable_swallow("int: 1\nset: true\n"));
        assert!(!super::parse_hyprctl_enable_swallow("int: 0\nset: false\n"));
        assert!(super::parse_hyprctl_enable_swallow(
            r#"{"option": "misc:enable_swallow", "bool": true, "set": true }"#
        ));
        assert!(super::parse_hyprctl_enable_swallow(
            r#"{"option": "misc:enable_swallow", "int": 1, "set": true }"#
        ));

        assert_eq!(
            super::parse_hyprctl_swallow_regex("str: ^ghostty\\.(.+)$\nset: true\n"),
            Some(r"^ghostty\.(.+)$".to_string())
        );
        assert_eq!(
            super::parse_hyprctl_swallow_regex("str: [[EMPTY]]\nset: false\n"),
            Some(String::new())
        );
        assert_eq!(
            super::parse_hyprctl_swallow_regex(
                r#"{"option": "misc:swallow_regex", "str": "[[EMPTY]]", "set": false}"#
            ),
            Some(String::new())
        );
    }

    #[test]
    fn find_hyprland_window_class_matches_pid() {
        let clients = r#"[
            {"pid": 1001, "class": "helium", "initialClass": "helium"},
            {"pid": 2002, "class": "hey_computer.answer", "initialClass": "hey_computer.answer", "floating": true, "at": [320, -1200], "size": [1050, 980], "monitor": 1, "workspace": {"name": "special:hey_computer"}},
            {"pid": 3003, "class": "", "initialClass": "fallback.cls"}
        ]"#;
        let monitors = r#"[
            {"id": 0, "name": "eDP-1", "x": 0, "y": 0},
            {"id": 1, "name": "DP-2", "x": 0, "y": -1440}
        ]"#;
        assert_eq!(
            super::find_hyprland_window_class(clients, 2002),
            Some("hey_computer.answer".to_string())
        );
        assert_eq!(
            super::find_hyprland_window_class(clients, 3003),
            Some("fallback.cls".to_string())
        );
        assert_eq!(super::find_hyprland_window_class(clients, 9999), None);

        let info =
            super::find_hyprland_window_info(clients, Some(monitors), 2002).expect("window info");
        assert!(info.floating);
        assert_eq!(info.monitor_rel_at, Some((320, 240)));
        assert_eq!(info.size, Some((1050, 980)));
        assert_eq!(info.monitor_name.as_deref(), Some("DP-2"));
        assert_eq!(info.workspace_name.as_deref(), Some("special:hey_computer"));

        let lua = super::build_hyprland_editor_overlay_lua(
            super::EXTERNAL_EDITOR_WINDOW_CLASS,
            &info,
            2002,
            42,
        )
        .expect("overlay lua");
        assert!(lua.contains("float = true"), "{lua}");
        assert!(lua.contains("move = { 320, 240 }"), "{lua}");
        assert!(lua.contains("size = { 1050, 980 }"), "{lua}");
        assert!(lua.contains("monitor = \"DP-2\""), "{lua}");
        assert!(
            lua.contains("workspace = \"special:hey_computer\""),
            "{lua}"
        );
        assert!(lua.contains("^hey_computer\\\\.editor$"), "{lua}");
        assert!(lua.contains("vw.pid == 2002"), "{lua}");
        assert!(lua.contains("hl.on('window.close'"), "{lua}");
        assert!(
            lua.contains(
                "hl.dsp.window.move({ window = w, x = 320, y = -1200, relative = false })"
            ),
            "{lua}"
        );
    }

    #[test]
    fn private_prompt_tempfile_creates_0600_and_cleans_up_on_drop() {
        let guard = super::create_private_prompt_tempfile("hello neovim\nline 2")
            .expect("create private prompt tempfile");
        let path = guard.path().to_path_buf();
        assert!(path.exists());
        assert_eq!(
            std::fs::read_to_string(&path).expect("read temp prompt"),
            "hello neovim\nline 2"
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600, "temp prompt file must be mode 0600");
        }
        drop(guard);
        assert!(!path.exists(), "temp prompt file must be removed on Drop");
    }

    #[test]
    fn build_terminal_editor_args_sets_ghostty_single_instance_false() {
        let editor = vec!["/usr/bin/nvim".to_string()];
        let file = Path::new("/tmp/hey-computer-prompt-1-1.md");
        let ghostty_args = super::build_terminal_editor_args(
            super::ExternalTerminalKind::Ghostty,
            &editor,
            file,
            Some("hey_computer.answer"),
            Some(12.0),
        );
        assert_eq!(
            ghostty_args,
            vec![
                "--gtk-single-instance=false",
                "--class=hey_computer.answer",
                "--font-size=12",
                "--title=Edit Prompt — Neovim",
                "-e",
                "/usr/bin/nvim",
                "-c",
                super::NVIM_ZEN_MODE_LUA,
                "/tmp/hey-computer-prompt-1-1.md",
            ]
        );
        assert_eq!(
            super::parse_ghostty_font_size("# font-size = 8\nfont-size = 10\n"),
            Some(10.0)
        );
        assert_eq!(super::format_font_size_pt(12.0), "12");
        assert_eq!(super::format_font_size_pt(12.5), "12.5");
    }
}
