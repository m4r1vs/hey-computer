//! Presence collection for `hey-computer node` heartbeats.

use std::process::Stdio;
use std::time::Duration;

use serde::Deserialize;
use tokio::io::AsyncReadExt;
use tokio::process::Command;

use crate::config::{ClientConfig, NodeConfig};
use crate::protocol::NodePresence;

const PRESENCE_CMD_TIMEOUT: Duration = Duration::from_secs(5);
const PRESENCE_MAX_OUTPUT_BYTES: usize = 64 * 1024;
const MAX_LOCATION_TAG_CHARS: usize = 64;
const MAX_WINDOW_HINT_CHARS: usize = 160;

#[derive(Debug, Default, Deserialize)]
struct PresenceCmdOutput {
    #[serde(default)]
    locked: bool,
    #[serde(default)]
    idle_secs: u64,
    #[serde(default)]
    active_window_hint: Option<String>,
    #[serde(default)]
    pub location_tag: Option<String>,
}

/// Collect current host presence using `cfg.presence_cmd` when configured,
/// falling back cleanly to safe defaults on missing/failing commands.
pub async fn collect_presence(cfg: &NodeConfig, client_cfg: &ClientConfig) -> NodePresence {
    let static_location_tag = sanitize_single_line(
        &cfg.effective_location_tag(client_cfg),
        MAX_LOCATION_TAG_CHARS,
    );
    let capabilities = cfg.capabilities.to_wire(cfg.allow_exec);

    let parsed = if !cfg.presence_cmd.is_empty() {
        run_presence_cmd(&cfg.presence_cmd).await
    } else {
        collect_platform_presence().await
    };

    let (locked, idle_secs, active_window_hint, location_tag) = match parsed {
        Some(out) => {
            let dynamic_location = out
                .location_tag
                .as_deref()
                .map(|s| sanitize_single_line(s, MAX_LOCATION_TAG_CHARS))
                .filter(|s| !s.is_empty());
            (
                out.locked,
                out.idle_secs,
                out.active_window_hint
                    .as_deref()
                    .map(|s| sanitize_single_line(s, MAX_WINDOW_HINT_CHARS))
                    .filter(|s| !s.is_empty()),
                dynamic_location.unwrap_or(static_location_tag),
            )
        }
        None => (false, 0, None, static_location_tag),
    };

    NodePresence {
        locked,
        location_tag,
        idle_secs,
        active_window_hint,
        capabilities,
    }
}

async fn run_presence_cmd(argv: &[String]) -> Option<PresenceCmdOutput> {
    let (program, args) = argv.split_first()?;
    if program.trim().is_empty() {
        return None;
    }

    let mut cmd = Command::new(program);
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);

    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
            tracing::debug!("presence_cmd failed to spawn: {e}");
            return None;
        }
    };

    let mut stdout = child.stdout.take()?;
    let read_fut = async {
        let mut buf = Vec::new();
        let mut limited = (&mut stdout).take((PRESENCE_MAX_OUTPUT_BYTES + 1) as u64);
        limited.read_to_end(&mut buf).await.ok()?;
        let status = child.wait().await.ok()?;
        if !status.success() || buf.len() > PRESENCE_MAX_OUTPUT_BYTES {
            return None;
        }
        serde_json::from_slice::<PresenceCmdOutput>(&buf).ok()
    };

    match tokio::time::timeout(PRESENCE_CMD_TIMEOUT, read_fut).await {
        Ok(res) => res,
        Err(_) => {
            let _ = child.kill().await;
            tracing::debug!("presence_cmd timed out");
            None
        }
    }
}

/// Parse `HIDIdleTime` (nanoseconds) from `ioreg -c IOHIDSystem -d 4` output
/// and convert it to whole idle seconds.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub(crate) fn parse_ioreg_hid_idle_secs(output: &str) -> Option<u64> {
    for line in output.lines() {
        let Some(pos) = line.find("HIDIdleTime") else {
            continue;
        };
        let rest = &line[pos + "HIDIdleTime".len()..];
        let Some((_, rhs)) = rest.split_once('=') else {
            continue;
        };
        let token = rhs.trim().trim_end_matches([',', ';']).trim();
        if token.is_empty() || !token.bytes().all(|b| b.is_ascii_digit()) {
            continue;
        }
        if let Ok(ns) = token.parse::<u128>() {
            return u64::try_from(ns / 1_000_000_000).ok();
        }
    }
    None
}

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
#[derive(Debug, Default, Deserialize)]
struct MacosSessionProbe {
    #[serde(default)]
    locked: bool,
    #[serde(default)]
    active_window_hint: Option<String>,
}

/// Parse JSON output `{locked, active_window_hint}` from the macOS JXA session
/// probe (`CGSessionCopyCurrentDictionary` + `NSWorkspace`).
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub(crate) fn parse_macos_session_json(raw: &[u8]) -> Option<(bool, Option<String>)> {
    let parsed: MacosSessionProbe = serde_json::from_slice(raw).ok()?;
    let hint = parsed
        .active_window_hint
        .as_deref()
        .map(|s| sanitize_single_line(s, MAX_WINDOW_HINT_CHARS))
        .filter(|s| !s.is_empty());
    Some((parsed.locked, hint))
}

#[cfg(not(target_os = "macos"))]
async fn collect_platform_presence() -> Option<PresenceCmdOutput> {
    None
}

#[cfg(target_os = "macos")]
async fn collect_platform_presence() -> Option<PresenceCmdOutput> {
    collect_macos_presence().await
}

#[cfg(target_os = "macos")]
async fn run_bounded_stdout(program: &str, args: &[&str]) -> Option<Vec<u8>> {
    let mut child = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .ok()?;
    let mut stdout = child.stdout.take()?;
    let read_fut = async {
        let mut buf = Vec::new();
        let mut limited = (&mut stdout).take((PRESENCE_MAX_OUTPUT_BYTES + 1) as u64);
        limited.read_to_end(&mut buf).await.ok()?;
        let status = child.wait().await.ok()?;
        if !status.success() || buf.len() > PRESENCE_MAX_OUTPUT_BYTES {
            return None;
        }
        Some(buf)
    };
    match tokio::time::timeout(PRESENCE_CMD_TIMEOUT, read_fut).await {
        Ok(res) => res,
        Err(_) => {
            let _ = child.kill().await;
            None
        }
    }
}

#[cfg(target_os = "macos")]
async fn collect_macos_presence() -> Option<PresenceCmdOutput> {
    // 1. HID idle time via ioreg (nanoseconds -> seconds).
    let idle_secs = run_bounded_stdout("/usr/sbin/ioreg", &["-c", "IOHIDSystem", "-d", "4"])
        .await
        .and_then(|bytes| String::from_utf8(bytes).ok())
        .and_then(|s| parse_ioreg_hid_idle_secs(&s))
        .unwrap_or(0);

    // 2. Lock state + frontmost app via JXA (`CGSessionCopyCurrentDictionary` + `NSWorkspace`).
    const JXA_SCRIPT: &str = r#"
ObjC.import('Quartz');
ObjC.import('AppKit');
var locked = false;
try {
  var dict = ObjC.deepUnwrap($.CGSessionCopyCurrentDictionary());
  if (dict && dict.CGSSessionScreenIsLocked) {
    locked = Boolean(dict.CGSSessionScreenIsLocked);
  }
} catch (e) {}
var appName = null;
try {
  var app = $.NSWorkspace.sharedWorkspace.frontmostApplication;
  if (app && !app.isNil()) {
    var name = ObjC.unwrap(app.localizedName);
    if (name) appName = String(name);
  }
} catch (e) {}
JSON.stringify({ locked: locked, active_window_hint: appName });
"#;

    let (locked, mut active_window_hint) = run_bounded_stdout(
        "/usr/bin/osascript",
        &["-l", "JavaScript", "-e", JXA_SCRIPT],
    )
    .await
    .and_then(|bytes| parse_macos_session_json(&bytes))
    .unwrap_or((false, None));

    // 3. Optional yabai enrichment for richer active window title when installed.
    if let Some(yabai_bytes) =
        run_bounded_stdout("yabai", &["-m", "query", "--windows", "--window"]).await
        && let Ok(val) = serde_json::from_slice::<serde_json::Value>(&yabai_bytes)
    {
        let app = val.get("app").and_then(|v| v.as_str()).unwrap_or("").trim();
        let title = val
            .get("title")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim();
        let combined = match (app.is_empty(), title.is_empty()) {
            (false, false) => Some(format!("{app}: {title}")),
            (false, true) => Some(app.to_string()),
            (true, false) => Some(title.to_string()),
            (true, true) => None,
        };
        if let Some(hint) = combined {
            active_window_hint = Some(hint);
        }
    }

    Some(PresenceCmdOutput {
        locked,
        idle_secs,
        active_window_hint,
        location_tag: None,
    })
}

fn sanitize_single_line(raw: &str, max_chars: usize) -> String {
    raw.chars()
        .filter(|c| !c.is_control())
        .collect::<String>()
        .trim()
        .chars()
        .take(max_chars)
        .collect::<String>()
        .trim_end()
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn collects_presence_from_cmd_and_falls_back_gracefully() {
        let client = ClientConfig {
            location: "home".to_string(),
            ..ClientConfig::default()
        };

        let mut cfg = NodeConfig {
            presence_cmd: vec![
                "sh".to_string(),
                "-c".to_string(),
                r#"printf '{"locked":true,"idle_secs":42,"active_window_hint":"editor\\nline"}'"#
                    .to_string(),
            ],
            ..NodeConfig::default()
        };

        let p = collect_presence(&cfg, &client).await;
        assert!(p.locked);
        assert_eq!(p.idle_secs, 42);
        assert_eq!(p.location_tag, "home");
        assert_eq!(p.active_window_hint.as_deref(), Some("editorline"));
        assert!(p.capabilities.exec);

        cfg.location_tag = "office".to_string();
        cfg.allow_exec = false;
        cfg.presence_cmd = vec!["sh".to_string(), "-c".to_string(), "exit 1".to_string()];
        let fallback = collect_presence(&cfg, &client).await;
        assert!(!fallback.locked);
        assert_eq!(fallback.idle_secs, 0);
        assert_eq!(fallback.location_tag, "office");
        assert!(!fallback.capabilities.exec);
        assert!(!fallback.capabilities.file_read);
        assert!(!fallback.capabilities.file_write);
    }

    #[tokio::test]
    async fn dynamic_location_tag_overrides_static_and_omitted_falls_back() {
        let client = ClientConfig {
            location: "client-default".to_string(),
            ..ClientConfig::default()
        };

        // Dynamic trimmed/sanitized location_tag overrides static cfg.location_tag.
        let mut cfg = NodeConfig {
            location_tag: "static-office".to_string(),
            presence_cmd: vec![
                "sh".to_string(),
                "-c".to_string(),
                r#"printf '{"locked":false,"idle_secs":7,"location_tag":"  travel\\nzone  "}'"#
                    .to_string(),
            ],
            ..NodeConfig::default()
        };
        let dynamic = collect_presence(&cfg, &client).await;
        assert_eq!(dynamic.location_tag, "travelzone");
        assert_eq!(dynamic.idle_secs, 7);

        // Overlong dynamic location_tag is bounded to MAX_LOCATION_TAG_CHARS.
        let long_tag = "x".repeat(MAX_LOCATION_TAG_CHARS + 32);
        cfg.presence_cmd = vec![
            "sh".to_string(),
            "-c".to_string(),
            format!(r#"printf '{{"locked":false,"idle_secs":0,"location_tag":"{long_tag}"}}'"#),
        ];
        let bounded = collect_presence(&cfg, &client).await;
        assert_eq!(bounded.location_tag.chars().count(), MAX_LOCATION_TAG_CHARS);

        // Empty / whitespace-only dynamic location_tag falls back cleanly to static.
        cfg.presence_cmd = vec![
            "sh".to_string(),
            "-c".to_string(),
            r#"printf '{"locked":false,"idle_secs":3,"location_tag":"   \\n\\t  "}'"#.to_string(),
        ];
        let blank_fallback = collect_presence(&cfg, &client).await;
        assert_eq!(blank_fallback.location_tag, "static-office");

        // Omitted location_tag falls back cleanly to static effective_location_tag.
        cfg.presence_cmd = vec![
            "sh".to_string(),
            "-c".to_string(),
            r#"printf '{"locked":true,"idle_secs":12}'"#.to_string(),
        ];
        let omitted_fallback = collect_presence(&cfg, &client).await;
        assert!(omitted_fallback.locked);
        assert_eq!(omitted_fallback.location_tag, "static-office");

        // When node.location_tag is empty too, falls back to client.location.
        cfg.location_tag.clear();
        let client_fallback = collect_presence(&cfg, &client).await;
        assert_eq!(client_fallback.location_tag, "client-default");
    }

    #[test]
    fn parses_ioreg_hid_idle_time_nanoseconds_to_seconds() {
        let sample = r#"
+-o IOHIDSystem  <class IOHIDSystem, id 0x100000382, registered, matched, active, busy 0 (0 ms), retain 15>
    {
      "HIDIdleTime" = 42987654321
      "HIDParameters" = {"HIDIdleTime"=1234567890}
    }
"#;
        assert_eq!(parse_ioreg_hid_idle_secs(sample), Some(42));
        assert_eq!(parse_ioreg_hid_idle_secs(r#"  "HIDIdleTime" = 0"#), Some(0));
        assert_eq!(
            parse_ioreg_hid_idle_secs(r#"  "HIDIdleTime" = 999999999"#),
            Some(0)
        );
        assert_eq!(
            parse_ioreg_hid_idle_secs(r#"  "HIDIdleTime" = 3600000000000,"#),
            Some(3600)
        );
        assert_eq!(
            parse_ioreg_hid_idle_secs(r#"  HIDIdleTime = 7500000000"#),
            Some(7)
        );
        assert_eq!(parse_ioreg_hid_idle_secs("no idle key here"), None);
        assert_eq!(parse_ioreg_hid_idle_secs(r#""HIDIdleTime" = -100"#), None);
        assert_eq!(parse_ioreg_hid_idle_secs(r#""HIDIdleTime" = "abc""#), None);
    }

    #[test]
    fn parses_macos_jxa_session_json() {
        assert_eq!(
            parse_macos_session_json(br#"{"locked":true,"active_window_hint":"Ghostty\nmain"}"#),
            Some((true, Some("Ghosttymain".to_string())))
        );
        assert_eq!(
            parse_macos_session_json(br#"{"locked":false,"active_window_hint":null}"#),
            Some((false, None))
        );
        assert_eq!(parse_macos_session_json(b"not-json"), None);
    }
}
