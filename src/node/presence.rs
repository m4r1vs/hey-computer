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
}

/// Collect current host presence using `cfg.presence_cmd` when configured,
/// falling back cleanly to safe defaults on missing/failing commands.
pub async fn collect_presence(cfg: &NodeConfig, client_cfg: &ClientConfig) -> NodePresence {
    let location_tag = sanitize_single_line(
        &cfg.effective_location_tag(client_cfg),
        MAX_LOCATION_TAG_CHARS,
    );
    let capabilities = cfg.capabilities.to_wire(cfg.allow_exec);

    let parsed = if !cfg.presence_cmd.is_empty() {
        run_presence_cmd(&cfg.presence_cmd).await
    } else {
        None
    };

    let (locked, idle_secs, active_window_hint) = match parsed {
        Some(out) => (
            out.locked,
            out.idle_secs,
            out.active_window_hint
                .as_deref()
                .map(|s| sanitize_single_line(s, MAX_WINDOW_HINT_CHARS))
                .filter(|s| !s.is_empty()),
        ),
        None => (false, 0, None),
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

fn sanitize_single_line(raw: &str, max_chars: usize) -> String {
    raw.chars()
        .filter(|c| !c.is_control())
        .collect::<String>()
        .trim()
        .chars()
        .take(max_chars)
        .collect()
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
    }
}
