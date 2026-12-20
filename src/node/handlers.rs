//! Host-node capability trait, system implementation, URL validation, and
//! metadata-only local audit logging.

use std::future::Future;
use std::pin::Pin;
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use tokio::io::AsyncWriteExt;
use tokio::process::Command;
use url::Url;

use crate::coding::{CodingCli, DiscoveredCodingSession, TakeoverWindowTarget, discovery, jump};
use crate::config::{ClientConfig, CodingConfig, Config, Context as ContextConfig, NodeConfig};
use crate::context;
use crate::node::coding::{NodeCodingPool, discover_node_sessions_blocking};
use crate::node::{exec, presence};
use crate::policy::Policy;
use crate::protocol::{
    NodeErrorCode, NodeExecAuth, NodePresence, NodePresentation, NodeRpc, NodeRpcResult, PushEvent,
};

pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

const MAX_URL_BYTES: usize = 4096;
const PLATFORM_CMD_TIMEOUT: Duration = Duration::from_secs(5);

/// Validate that a URL passed to `NodeRpc::OpenUrl` uses strictly `http://` or
/// `https://`, contains no control characters, and includes a host.
pub fn validate_open_url(raw: &str) -> Result<Url, String> {
    if raw.is_empty() || raw.len() > MAX_URL_BYTES {
        return Err("url must be 1..=4096 bytes".to_string());
    }
    if raw.chars().any(char::is_control) {
        return Err("url must not contain control characters".to_string());
    }
    let parsed = Url::parse(raw).map_err(|e| format!("invalid url: {e}"))?;
    match parsed.scheme() {
        "http" | "https" => {}
        other => return Err(format!("disallowed url scheme `{other}`")),
    }
    // Reject empty authority forms like `https:///path` before `url::Url`
    // normalizes them into `https://path/`.
    let after_scheme = raw
        .split_once("://")
        .map(|(_, rest)| rest)
        .ok_or_else(|| "url must use scheme://host".to_string())?;
    let authority = after_scheme
        .split(['/', '?', '#'])
        .next()
        .unwrap_or_default();
    if authority.is_empty() || parsed.host_str().is_none_or(str::is_empty) {
        return Err("url must include a host".to_string());
    }
    Ok(parsed)
}

/// Platform abstraction for host-node capabilities (allows deterministic
/// offline mocks in integration tests).
pub trait NodePlatform: Send + Sync {
    fn collect_presence<'a>(
        &'a self,
        cfg: &'a NodeConfig,
        client_cfg: &'a ClientConfig,
    ) -> BoxFuture<'a, NodePresence>;

    fn gather_context<'a>(
        &'a self,
        include_browser: bool,
        cfg: &'a ContextConfig,
    ) -> BoxFuture<'a, Option<String>>;

    fn present<'a>(&'a self, item: NodePresentation) -> BoxFuture<'a, Result<(), String>>;

    fn dismiss_notification<'a>(
        &'a self,
        conversation_id: u64,
        turn_id: Option<u64>,
        reason: String,
    ) -> BoxFuture<'a, Result<(), String>>;

    fn clipboard_copy<'a>(&'a self, text: String) -> BoxFuture<'a, Result<(), String>>;

    fn open_url<'a>(&'a self, url: Url) -> BoxFuture<'a, Result<(), String>>;

    fn open_viewer<'a>(
        &'a self,
        turn_id: Option<u64>,
        markdown: String,
        focus_composer: bool,
    ) -> BoxFuture<'a, Result<(), String>>;

    #[allow(clippy::too_many_arguments)]
    fn exec<'a>(
        &'a self,
        command: String,
        cwd: Option<String>,
        timeout_secs: Option<u64>,
        auth: NodeExecAuth,
        cfg: &'a NodeConfig,
        policy: &'a Policy,
        device_id: &'a str,
    ) -> BoxFuture<'a, NodeRpcResult> {
        Box::pin(async move {
            exec::execute_node_command(
                &command,
                cwd.as_deref(),
                timeout_secs,
                &auth,
                cfg,
                policy,
                device_id,
            )
            .await
        })
    }

    fn on_push_event<'a>(&'a self, event: PushEvent) -> BoxFuture<'a, ()> {
        Box::pin(async move {
            match event {
                PushEvent::Present { item, .. } => {
                    let _ = self.present(item).await;
                }
                PushEvent::Dismiss {
                    conversation_id,
                    turn_id,
                    reason,
                } => {
                    let _ = self
                        .dismiss_notification(conversation_id, turn_id, reason)
                        .await;
                }
                PushEvent::DraftDismiss { .. } | PushEvent::NotifyAck { .. } => {}
            }
        })
    }

    /// Open a local interactive takeover window (tmux + Ghostty/Hyprland) on this host node.
    fn coding_open_takeover<'a>(
        &'a self,
        session_id: &'a str,
        cli: CodingCli,
        conv_id: &'a str,
        cwd: &'a str,
        coding_cfg: &'a CodingConfig,
    ) -> BoxFuture<'a, Result<TakeoverWindowTarget, String>> {
        let session_id = session_id.to_string();
        let conv_id = conv_id.to_string();
        let cwd = cwd.to_string();
        let coding_cfg = coding_cfg.clone();
        Box::pin(async move {
            tokio::task::spawn_blocking(move || {
                jump::open_takeover_window(&session_id, cli, &conv_id, &cwd, &coding_cfg)
            })
            .await
            .map_err(|e| format!("takeover task panicked: {e}"))?
            .map_err(|e| format!("{e:#}"))
        })
    }

    /// Cleanly close an interactive coding CLI inside a tmux pane during handback.
    fn coding_close_takeover_pane<'a>(
        &'a self,
        pane_id: &'a str,
        cli: CodingCli,
    ) -> BoxFuture<'a, Result<(), String>> {
        let pane_id = pane_id.to_string();
        Box::pin(async move {
            tokio::task::spawn_blocking(move || jump::close_interactive_pane_cli(&pane_id, cli))
                .await
                .map_err(|e| format!("pane close task panicked: {e}"))?
                .map_err(|e| format!("{e:#}"))
        })
    }

    /// Extract a short summary of user turns during interactive takeover.
    fn coding_takeover_tail_summary<'a>(
        &'a self,
        cli: CodingCli,
        conv_id: &'a str,
        handed_off_at_ms: Option<i64>,
    ) -> BoxFuture<'a, Option<String>> {
        let conv_id = conv_id.to_string();
        Box::pin(async move {
            tokio::task::spawn_blocking(move || {
                discovery::extract_takeover_tail_summary(cli, &conv_id, handed_off_at_ms)
            })
            .await
            .ok()
            .flatten()
        })
    }

    /// Discover native CLI coding sessions on this host node (no local `history.db`).
    fn coding_discover<'a>(
        &'a self,
        limit: usize,
        query: Option<String>,
    ) -> BoxFuture<'a, Result<Vec<DiscoveredCodingSession>, String>> {
        Box::pin(async move {
            tokio::task::spawn_blocking(move || {
                discover_node_sessions_blocking(limit, query.as_deref())
            })
            .await
            .map_err(|e| format!("coding discovery task panicked: {e}"))?
            .map_err(|e| format!("{e:#}"))
        })
    }
}

/// Dispatch one server-issued [`NodeRpc`] against `platform` (without a coding pool).
pub async fn dispatch_node_rpc(
    platform: &dyn NodePlatform,
    rpc: NodeRpc,
    config: &Config,
    policy: &Policy,
    device_id: &str,
) -> NodeRpcResult {
    dispatch_node_rpc_with_coding(platform, None, rpc, config, policy, device_id).await
}

/// Dispatch one server-issued [`NodeRpc`] against `platform` and an optional
/// [`NodeCodingPool`], enforcing configured capability flags, `SEC-4`/`SEC-5`,
/// URL validation, and metadata-only audit logs.
pub async fn dispatch_node_rpc_with_coding(
    platform: &dyn NodePlatform,
    coding: Option<&Arc<NodeCodingPool>>,
    rpc: NodeRpc,
    config: &Config,
    policy: &Policy,
    device_id: &str,
) -> NodeRpcResult {
    let caps = &config.node.capabilities;
    match rpc {
        NodeRpc::GatherContext { include_browser } => {
            if !caps.gather_context {
                return unsupported("gather_context");
            }
            let ambient_context = platform
                .gather_context(include_browser, &config.context)
                .await;
            NodeRpcResult::Context { ambient_context }
        }
        NodeRpc::Present { item } => {
            if !caps.present {
                return unsupported("present");
            }
            let kind = item.kind;
            let speak = item.speak;
            let res = platform.present(item).await;
            tracing::info!(
                target: "hey_computer::audit",
                event_type = "node.present",
                device_id = %device_id,
                kind = ?kind,
                speak = speak,
                outcome = if res.is_ok() { "ok" } else { "error" },
                "node present audit"
            );
            ok_or_failed(res)
        }
        NodeRpc::DismissNotification {
            conversation_id,
            turn_id,
            reason,
        } => {
            if !caps.dismiss {
                return unsupported("dismiss");
            }
            let res = platform
                .dismiss_notification(conversation_id, turn_id, reason)
                .await;
            tracing::info!(
                target: "hey_computer::audit",
                event_type = "node.dismiss",
                device_id = %device_id,
                conversation_id = conversation_id,
                turn_id = ?turn_id,
                outcome = if res.is_ok() { "ok" } else { "error" },
                "node dismiss audit"
            );
            ok_or_failed(res)
        }
        NodeRpc::ClipboardCopy { text } => {
            if !caps.clipboard_copy {
                return unsupported("clipboard_copy");
            }
            let bytes = text.len();
            let res = platform.clipboard_copy(text).await;
            tracing::info!(
                target: "hey_computer::audit",
                event_type = "node.clipboard_copy",
                device_id = %device_id,
                bytes = bytes,
                outcome = if res.is_ok() { "ok" } else { "error" },
                "node clipboard_copy audit"
            );
            ok_or_failed(res)
        }
        NodeRpc::OpenUrl { url } => {
            if !caps.open_url {
                return unsupported("open_url");
            }
            let parsed = match validate_open_url(&url) {
                Ok(u) => u,
                Err(message) => {
                    tracing::info!(
                        target: "hey_computer::audit",
                        event_type = "node.open_url",
                        device_id = %device_id,
                        outcome = "denied_invalid_url",
                        "node open_url audit"
                    );
                    return NodeRpcResult::Error {
                        code: NodeErrorCode::InvalidArgument,
                        message,
                    };
                }
            };
            let scheme = parsed.scheme().to_string();
            let host = parsed.host_str().unwrap_or_default().to_string();
            let res = platform.open_url(parsed).await;
            tracing::info!(
                target: "hey_computer::audit",
                event_type = "node.open_url",
                device_id = %device_id,
                scheme = %scheme,
                host = %host,
                outcome = if res.is_ok() { "ok" } else { "error" },
                "node open_url audit"
            );
            ok_or_failed(res)
        }
        NodeRpc::OpenViewer {
            turn_id,
            markdown,
            focus_composer,
        } => {
            if !caps.open_viewer {
                return unsupported("open_viewer");
            }
            let bytes = markdown.len();
            let res = platform
                .open_viewer(turn_id, markdown, focus_composer)
                .await;
            tracing::info!(
                target: "hey_computer::audit",
                event_type = "node.open_viewer",
                device_id = %device_id,
                turn_id = ?turn_id,
                bytes = bytes,
                focus_composer = focus_composer,
                outcome = if res.is_ok() { "ok" } else { "error" },
                "node open_viewer audit"
            );
            ok_or_failed(res)
        }
        NodeRpc::Exec {
            command,
            cwd,
            timeout_secs,
            auth,
        } => {
            platform
                .exec(
                    command,
                    cwd,
                    timeout_secs,
                    auth,
                    &config.node,
                    policy,
                    device_id,
                )
                .await
        }
        NodeRpc::CodingStart {
            session_id,
            cli,
            cwd,
            prompt,
            project_slug,
            title,
            model,
            resume_conv_id,
            auth,
        } => {
            if !caps.coding {
                return unsupported("coding");
            }
            let Some(pool) = coding else {
                return unsupported("coding");
            };
            pool.start(
                session_id,
                cli,
                cwd,
                prompt,
                project_slug,
                title,
                model,
                resume_conv_id,
                auth,
                device_id,
            )
            .await
        }
        NodeRpc::CodingSend {
            session_id,
            prompt,
            auth,
        } => {
            if !caps.coding {
                return unsupported("coding");
            }
            let Some(pool) = coding else {
                return unsupported("coding");
            };
            pool.send(session_id, prompt, auth, device_id).await
        }
        NodeRpc::CodingAnswer {
            session_id,
            action,
            answers,
            text,
            auth,
        } => {
            if !caps.coding {
                return unsupported("coding");
            }
            let Some(pool) = coding else {
                return unsupported("coding");
            };
            pool.answer(session_id, action, answers, text, auth, device_id)
                .await
        }
        NodeRpc::CodingTakeover {
            session_id,
            conv_id,
            cli,
            cwd,
            auth,
        } => {
            if !caps.coding {
                return unsupported("coding");
            }
            let Some(pool) = coding else {
                return unsupported("coding");
            };
            pool.takeover(platform, session_id, conv_id, cli, cwd, auth, device_id)
                .await
        }
        NodeRpc::CodingHandback {
            session_id,
            conv_id,
            cli,
            cwd,
            tmux_pane,
            model,
            followup_prompt,
            handed_off_at_ms,
            auth,
        } => {
            if !caps.coding {
                return unsupported("coding");
            }
            let Some(pool) = coding else {
                return unsupported("coding");
            };
            pool.handback(
                platform,
                session_id,
                conv_id,
                cli,
                cwd,
                tmux_pane,
                model,
                followup_prompt,
                handed_off_at_ms,
                auth,
                device_id,
            )
            .await
        }
        NodeRpc::CodingStop { session_id, auth } => {
            if !caps.coding {
                return unsupported("coding");
            }
            let Some(pool) = coding else {
                return unsupported("coding");
            };
            pool.stop(session_id, auth, device_id).await
        }
        NodeRpc::CodingOutput {
            session_id,
            tail,
            auth,
        } => {
            if !caps.coding {
                return unsupported("coding");
            }
            let Some(pool) = coding else {
                return unsupported("coding");
            };
            pool.output(session_id, tail, auth, device_id)
        }
        NodeRpc::CodingDiscover { limit, query } => {
            if !caps.coding {
                return unsupported("coding");
            }
            let Some(pool) = coding else {
                return unsupported("coding");
            };
            pool.discover(platform, limit, query, device_id).await
        }
        NodeRpc::CodingCheckRepo { path, repo_slug } => {
            if !caps.coding {
                return unsupported("coding");
            }
            let Some(pool) = coding else {
                return unsupported("coding");
            };
            pool.check_repo(path, repo_slug)
        }
    }
}

fn unsupported(cap: &str) -> NodeRpcResult {
    NodeRpcResult::Error {
        code: NodeErrorCode::UnsupportedCapability,
        message: format!("capability `{cap}` is disabled on this host node"),
    }
}

fn ok_or_failed(res: Result<(), String>) -> NodeRpcResult {
    match res {
        Ok(()) => NodeRpcResult::Ok,
        Err(message) => NodeRpcResult::Error {
            code: NodeErrorCode::Failed,
            message,
        },
    }
}

/// Default workstation platform implementation using standard desktop tools.
pub struct SystemNodePlatform;

impl NodePlatform for SystemNodePlatform {
    fn collect_presence<'a>(
        &'a self,
        cfg: &'a NodeConfig,
        client_cfg: &'a ClientConfig,
    ) -> BoxFuture<'a, NodePresence> {
        Box::pin(presence::collect_presence(cfg, client_cfg))
    }

    fn gather_context<'a>(
        &'a self,
        include_browser: bool,
        cfg: &'a ContextConfig,
    ) -> BoxFuture<'a, Option<String>> {
        let mut effective = cfg.clone();
        if !include_browser {
            effective.browser = false;
        }
        Box::pin(async move { context::gather(&effective).await })
    }

    fn present<'a>(&'a self, item: NodePresentation) -> BoxFuture<'a, Result<(), String>> {
        Box::pin(async move {
            let urgency = match item.urgency {
                crate::protocol::NodeUrgency::Low => "low",
                crate::protocol::NodeUrgency::Normal => "normal",
            };
            let mut child = Command::new("notify-send")
                .arg("-u")
                .arg(urgency)
                .arg("--")
                .arg(&item.title)
                .arg(&item.body)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .kill_on_drop(true)
                .spawn()
                .map_err(|e| format!("notify-send failed to spawn: {e}"))?;
            let status = tokio::time::timeout(PLATFORM_CMD_TIMEOUT, child.wait())
                .await
                .map_err(|_| "notify-send timed out after 5s".to_string())?
                .map_err(|e| format!("notify-send failed: {e}"))?;
            if status.success() {
                Ok(())
            } else {
                Err(format!("notify-send exited with {status}"))
            }
        })
    }

    fn dismiss_notification<'a>(
        &'a self,
        _conversation_id: u64,
        _turn_id: Option<u64>,
        _reason: String,
    ) -> BoxFuture<'a, Result<(), String>> {
        Box::pin(async { Ok(()) })
    }

    fn clipboard_copy<'a>(&'a self, text: String) -> BoxFuture<'a, Result<(), String>> {
        Box::pin(async move {
            let mut child = Command::new("wl-copy")
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .kill_on_drop(true)
                .spawn()
                .map_err(|e| format!("wl-copy failed to spawn: {e}"))?;
            let run = async {
                if let Some(mut stdin) = child.stdin.take() {
                    stdin
                        .write_all(text.as_bytes())
                        .await
                        .map_err(|e| format!("writing to wl-copy failed: {e}"))?;
                }
                child
                    .wait()
                    .await
                    .map_err(|e| format!("wl-copy wait failed: {e}"))
            };
            let status = tokio::time::timeout(PLATFORM_CMD_TIMEOUT, run)
                .await
                .map_err(|_| "wl-copy timed out after 5s".to_string())??;
            if status.success() {
                Ok(())
            } else {
                Err(format!("wl-copy exited with {status}"))
            }
        })
    }

    fn open_url<'a>(&'a self, url: Url) -> BoxFuture<'a, Result<(), String>> {
        Box::pin(async move {
            Command::new("xdg-open")
                .arg(url.as_str())
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .map_err(|e| format!("xdg-open failed to spawn: {e}"))?;
            Ok(())
        })
    }

    fn open_viewer<'a>(
        &'a self,
        turn_id: Option<u64>,
        markdown: String,
        focus_composer: bool,
    ) -> BoxFuture<'a, Result<(), String>> {
        Box::pin(async move {
            let viewer_bin = std::env::current_exe()
                .ok()
                .and_then(|p| p.parent().map(|dir| dir.join("hey-computer-viewer")))
                .filter(|p| p.exists())
                .unwrap_or_else(|| std::path::PathBuf::from("hey-computer-viewer"));
            let mut cmd = Command::new(viewer_bin);
            if let Some(id) = turn_id {
                cmd.arg("--turn-id").arg(id.to_string());
            }
            if focus_composer {
                cmd.arg("--focus-composer");
            }
            let mut child = cmd
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .map_err(|e| format!("hey-computer-viewer failed to spawn: {e}"))?;
            if let Some(mut stdin) = child.stdin.take() {
                let _ = stdin.write_all(markdown.as_bytes()).await;
            }
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn open_url_allows_only_http_and_https_without_control_chars() {
        assert!(validate_open_url("https://example.com/docs?q=1").is_ok());
        assert!(validate_open_url("http://localhost:8080/health").is_ok());

        for bad in [
            "",
            "file:///etc/passwd",
            "javascript:alert(1)",
            "data:text/html,<script>",
            "ftp://example.com/file",
            "https://example.com/\nheader",
            "https:///missing-host",
            "not-a-url",
        ] {
            assert!(
                validate_open_url(bad).is_err(),
                "{bad:?} should be rejected"
            );
        }
    }
}
