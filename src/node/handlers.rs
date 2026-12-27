//! Host-node capability trait, system implementation, URL validation, and
//! metadata-only local audit logging.

use std::collections::BTreeMap;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::process::Stdio;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use tokio::io::AsyncWriteExt;
use tokio::process::Command;
use url::Url;

use crate::card_tools::{Failure, Job, Tools};
use crate::coding::{CodingCli, DiscoveredCodingSession, TakeoverWindowTarget, discovery, jump};
use crate::config::{
    ClientConfig, CodingConfig, Config, Context as ContextConfig, NodeCapabilitiesConfig,
    NodeConfig, Present as PresentConfig, Speak as SpeakConfig,
};
use crate::context;
use crate::node::agent::NodeAgentPool;
use crate::node::coding::{NodeCodingPool, discover_node_sessions_blocking};
use crate::node::{exec, files, presence};
use crate::notify::linux::{Display, Timing};
use crate::notify::{actions, compose, macos};
use crate::policy::Policy;
use crate::present;
use crate::protocol::{
    NodeErrorCode, NodeExecAuth, NodePresence, NodePresentation, NodeRpc, NodeRpcResult, PushEvent,
};

pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

const MAX_URL_BYTES: usize = 4096;
const PLATFORM_CMD_TIMEOUT: Duration = Duration::from_secs(5);
const SPEAK_CMD_TIMEOUT: Duration = Duration::from_secs(60);
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
const MACOS_VIEWER_VERIFY_GRACE: Duration = Duration::from_millis(150);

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

    /// What a control of a card does with a program of this machine.
    fn card_job<'a>(&'a self, job: Job, tools: Tools) -> BoxFuture<'a, Result<(), Failure>> {
        Box::pin(async move {
            tokio::task::spawn_blocking(move || job.run(&tools))
                .await
                .unwrap_or_else(|_| Err(Failure::Said("it broke off".to_string())))
        })
    }

    fn open_viewer<'a>(
        &'a self,
        turn_id: Option<u64>,
        markdown: String,
        focus_composer: bool,
    ) -> BoxFuture<'a, Result<(), String>>;

    /// Typed RPC wrapper around [`Self::open_viewer`] allowing platforms to
    /// distinguish [`NodeErrorCode::UnsupportedCapability`] from runtime failures.
    fn open_viewer_rpc<'a>(
        &'a self,
        turn_id: Option<u64>,
        markdown: String,
        focus_composer: bool,
    ) -> BoxFuture<'a, NodeRpcResult> {
        Box::pin(
            async move { ok_or_failed(self.open_viewer(turn_id, markdown, focus_composer).await) },
        )
    }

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

    fn on_push_event<'a>(
        &'a self,
        event: PushEvent,
        caps: &'a NodeCapabilitiesConfig,
    ) -> BoxFuture<'a, ()> {
        Box::pin(async move {
            match event {
                PushEvent::Present { mut item, .. } => {
                    if !caps.present {
                        return;
                    }
                    item.speak &= caps.tts;
                    let _ = self.present(item).await;
                }
                PushEvent::Dismiss {
                    conversation_id,
                    turn_id,
                    reason,
                } => {
                    if !caps.dismiss {
                        return;
                    }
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

/// [`dispatch_node_rpc_with_pools`] without the node's own agent.
pub async fn dispatch_node_rpc_with_coding(
    platform: &dyn NodePlatform,
    coding: Option<&Arc<NodeCodingPool>>,
    rpc: NodeRpc,
    config: &Config,
    policy: &Policy,
    device_id: &str,
) -> NodeRpcResult {
    dispatch_node_rpc_with_pools(platform, coding, None, rpc, config, policy, device_id).await
}

/// Dispatch one server-issued [`NodeRpc`] against `platform` and the optional
/// pools, enforcing configured capability flags, `SEC-4`/`SEC-5`, URL
/// validation, and metadata-only audit logs.
pub async fn dispatch_node_rpc_with_pools(
    platform: &dyn NodePlatform,
    coding: Option<&Arc<NodeCodingPool>>,
    agent: Option<&Arc<NodeAgentPool>>,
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
        NodeRpc::Present { mut item } => {
            if !caps.present {
                return unsupported("present");
            }
            item.speak &= caps.tts;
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
        NodeRpc::PlayAlbum { album_id } => {
            if !caps.play_album {
                return unsupported("play_album");
            }
            let job = Job::PlayAlbum(album_id);
            card_job(platform, job, config, "node.play_album", device_id).await
        }
        NodeRpc::SetLights { change } => {
            if !caps.lights {
                return unsupported("lights");
            }
            let job = Job::SetLights(change);
            card_job(platform, job, config, "node.set_lights", device_id).await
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
                .open_viewer_rpc(turn_id, markdown, focus_composer)
                .await;
            tracing::info!(
                target: "hey_computer::audit",
                event_type = "node.open_viewer",
                device_id = %device_id,
                turn_id = ?turn_id,
                bytes = bytes,
                focus_composer = focus_composer,
                outcome = if matches!(res, NodeRpcResult::Ok) { "ok" } else { "error" },
                "node open_viewer audit"
            );
            res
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
        NodeRpc::ReadFile { path, auth } => {
            files::read_node_file(path, &auth, &config.node, device_id).await
        }
        NodeRpc::WriteFile {
            path,
            data_base64,
            overwrite,
            create_dirs,
            mode,
            auth,
        } => {
            let req = files::WriteRequest {
                path,
                data_base64,
                overwrite,
                create_dirs,
                mode,
            };
            files::write_node_file(req, &auth, &config.node, device_id).await
        }
        NodeRpc::AgentStart {
            task_id,
            conversation_id,
            prompt,
            cwd,
            profile,
            new_session,
            auth,
        } => match agent {
            Some(pool) => {
                pool.start(
                    task_id,
                    conversation_id,
                    prompt,
                    cwd,
                    profile,
                    new_session,
                    &auth,
                    device_id,
                )
                .await
            }
            None => unsupported("agent"),
        },
        NodeRpc::AgentCancel { task_id, auth } => match agent {
            Some(pool) => pool.cancel(&task_id, &auth, device_id),
            None => unsupported("agent"),
        },
        NodeRpc::AgentStatus { task_id, auth } => match agent {
            Some(pool) => pool.status(&task_id, &auth, device_id),
            None => unsupported("agent"),
        },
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
        NodeRpc::PhoneClock { .. } => unsupported("phone_clock"),
        NodeRpc::PhoneDevice { .. } => unsupported("phone_device"),
        NodeRpc::PhoneNotifications { .. } => unsupported("phone_notifications"),
        NodeRpc::PhoneUi { .. } => unsupported("phone_ui"),
    }
}

/// Checks the job as if anybody had sent it, and does it.
async fn card_job(
    platform: &dyn NodePlatform,
    job: Job,
    config: &Config,
    event_type: &'static str,
    device_id: &str,
) -> NodeRpcResult {
    let (outcome, result) = match job.check() {
        Err(message) => (
            "invalid_argument",
            NodeRpcResult::Error {
                code: NodeErrorCode::InvalidArgument,
                message,
            },
        ),
        Ok(()) => match platform.card_job(job, config.card_tools.clone()).await {
            Ok(()) => ("ok", NodeRpcResult::Ok),
            Err(failure) => ("error", failure.into_result()),
        },
    };
    tracing::info!(
        target: "hey_computer::audit",
        event_type,
        device_id = %device_id,
        outcome,
        "node card control audit"
    );
    result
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

/// Sanitize `body` using `present`'s speech pipeline and pipe it to the
/// configured TTS command (`argv`, `{lang}` replaced without shell
/// interpolation) with a bounded wall-clock timeout.
pub(crate) async fn run_speak_command(
    argv: &[String],
    body: &str,
    pronunciations: &BTreeMap<String, String>,
    timeout: Duration,
) -> Result<(), String> {
    let sentences = present::prepare_document_for_speech(body);
    if sentences.is_empty() {
        return Ok(());
    }
    let lang = present::detect_document_lang(&sentences);
    let Some((raw_prog, raw_args)) = argv.split_first() else {
        return Ok(());
    };
    let program = raw_prog.replace("{lang}", lang);
    if program.trim().is_empty() {
        return Ok(());
    }
    let args: Vec<String> = raw_args.iter().map(|a| a.replace("{lang}", lang)).collect();

    let mut spoken_lines = Vec::with_capacity(sentences.len());
    for sentence in &sentences {
        let normalized = present::normalize_for_speech(sentence, lang, pronunciations);
        let trimmed = normalized.trim();
        if !trimmed.is_empty() {
            spoken_lines.push(trimmed.to_string());
        }
    }
    if spoken_lines.is_empty() {
        return Ok(());
    }
    let mut payload = spoken_lines.join("\n");
    payload.push('\n');

    let mut child = Command::new(&program)
        .args(&args)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0)
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| format!("speak command `{program}` failed to spawn: {e}"))?;

    let mut stdin = child.stdin.take();
    let timed = tokio::time::timeout(timeout, async {
        if let Some(mut pipe) = stdin.take() {
            pipe.write_all(payload.as_bytes())
                .await
                .map_err(|e| format!("writing to speak command stdin failed: {e}"))?;
            let _ = pipe.shutdown().await;
        }
        child
            .wait()
            .await
            .map_err(|e| format!("speak command wait failed: {e}"))
    })
    .await;

    let status = match timed {
        Ok(res) => res?,
        Err(_) => {
            drop(stdin);
            if let Some(pid) = child.id()
                && let Ok(pgid) = i32::try_from(pid)
                && pgid > 1
                && pgid != unsafe { libc::getpgrp() }
            {
                // SAFETY: `process_group(0)` placed the child into its own
                // process group equal to its PID; `child` is still unreaped,
                // `pgid > 1`, and `pgid != getpgrp()`.
                unsafe {
                    libc::kill(-pgid, libc::SIGKILL);
                }
            }
            let _ = child.wait().await;
            return Err(format!(
                "speak command timed out after {}s",
                timeout.as_secs()
            ));
        }
    };
    if status.success() {
        Ok(())
    } else {
        Err(format!("speak command exited with {status}"))
    }
}

const MAX_VIEWER_TEMP_FILES: usize = 32;

/// Atomically write `markdown` to a private (`0600`), symlink-safe file
/// (`viewer-<ts>-<rand>.md`) inside `dir` for `hey-computer-viewer [FILE]`.
pub(crate) fn write_viewer_markdown_file(dir: &Path, markdown: &str) -> Result<PathBuf, String> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;

    let dir_meta = std::fs::symlink_metadata(dir)
        .map_err(|e| format!("stat viewer runtime dir {}: {e}", dir.display()))?;
    if !dir_meta.file_type().is_dir() {
        return Err(format!(
            "viewer runtime dir {} is not a directory",
            dir.display()
        ));
    }

    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or_default();

    for _ in 0..32 {
        let nonce: u64 = rand::random();
        let tmp_path = dir.join(format!(".viewer-{ts}-{nonce:016x}.tmp"));
        let final_path = dir.join(format!("viewer-{ts}-{nonce:016x}.md"));

        let mut file = match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW)
            .open(&tmp_path)
        {
            Ok(f) => f,
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => {
                return Err(format!(
                    "creating temporary viewer file {}: {e}",
                    tmp_path.display()
                ));
            }
        };

        if let Err(e) = file
            .write_all(markdown.as_bytes())
            .and_then(|_| file.flush())
        {
            drop(file);
            let _ = std::fs::remove_file(&tmp_path);
            return Err(format!(
                "writing temporary viewer file {}: {e}",
                tmp_path.display()
            ));
        }
        drop(file);

        match std::fs::hard_link(&tmp_path, &final_path) {
            Ok(()) => {
                let _ = std::fs::remove_file(&tmp_path);
                prune_viewer_markdown_files(dir, &final_path, MAX_VIEWER_TEMP_FILES);
                return Ok(final_path);
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                let _ = std::fs::remove_file(&tmp_path);
                continue;
            }
            Err(e) => {
                let _ = std::fs::remove_file(&tmp_path);
                return Err(format!("linking viewer file {}: {e}", final_path.display()));
            }
        }
    }

    Err("failed to allocate unique viewer markdown file".to_string())
}

fn prune_viewer_markdown_files(dir: &Path, keep_path: &Path, max_files: usize) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut files: Vec<PathBuf> = entries
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| {
            p != keep_path
                && p.file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.starts_with("viewer-") && n.ends_with(".md"))
        })
        .collect();
    let keep_others = max_files.saturating_sub(1);
    if files.len() <= keep_others {
        return;
    }
    files.sort();
    let remove_count = files.len() - keep_others;
    for old in &files[..remove_count] {
        let _ = std::fs::remove_file(old);
    }
}

async fn spawn_linux_viewer(
    viewer_bin: &Path,
    turn_id: Option<u64>,
    markdown: &str,
    focus_composer: bool,
    runtime_dir_override: Option<&Path>,
    systemd_run: Option<&Path>,
) -> Result<Option<PathBuf>, String> {
    let mut viewer_args: Vec<String> = Vec::new();
    if let Some(id) = turn_id {
        viewer_args.push("--turn-id".to_string());
        viewer_args.push(id.to_string());
    }
    if focus_composer {
        viewer_args.push("--focus-composer".to_string());
    }

    let written_file = if turn_id.is_none() && !markdown.is_empty() {
        let rt_dir = match runtime_dir_override {
            Some(dir) => dir.to_path_buf(),
            None => crate::ipc::runtime_dir()
                .map_err(|e| format!("resolving runtime dir for viewer: {e:#}"))?,
        };
        let md_file = write_viewer_markdown_file(&rt_dir, markdown)?;
        viewer_args.push(md_file.to_string_lossy().into_owned());
        Some(md_file)
    } else {
        None
    };

    let mut child = if let Some(sd_run) = systemd_run {
        let mut cmd = Command::new(sd_run);
        cmd.args(["--user", "--scope", "--quiet", "--collect", "--"])
            .arg(viewer_bin)
            .args(&viewer_args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .process_group(0);
        match cmd.spawn() {
            Ok(c) => c,
            Err(e) => {
                tracing::debug!(
                    "systemd-run scope wrap failed ({e}); falling back to direct viewer spawn"
                );
                Command::new(viewer_bin)
                    .args(&viewer_args)
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .process_group(0)
                    .spawn()
                    .map_err(|e2| format!("hey-computer-viewer failed to spawn: {e2}"))?
            }
        }
    } else {
        Command::new(viewer_bin)
            .args(&viewer_args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .process_group(0)
            .spawn()
            .map_err(|e| format!("hey-computer-viewer failed to spawn: {e}"))?
    };

    // Reap detached viewer child cleanly without blocking the RPC response.
    tokio::spawn(async move {
        let _ = child.wait().await;
    });

    Ok(written_file)
}

fn find_systemd_run() -> Option<PathBuf> {
    let has_user_bus = std::env::var_os("DBUS_SESSION_BUS_ADDRESS").is_some_and(|v| !v.is_empty())
        || std::env::var_os("XDG_RUNTIME_DIR")
            .is_some_and(|dir| Path::new(&dir).join("bus").exists());
    if !has_user_bus {
        return None;
    }
    if let Some(path_var) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path_var) {
            let cand = dir.join("systemd-run");
            if cand.is_file() {
                return Some(cand);
            }
        }
    }
    for fixed in [
        "/run/current-system/sw/bin/systemd-run",
        "/usr/bin/systemd-run",
    ] {
        let p = Path::new(fixed);
        if p.is_file() {
            return Some(p.to_path_buf());
        }
    }
    None
}

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn resolve_macos_native_viewer_cmd(
    configured_viewer: &[String],
    detected_viewer_bin: Option<PathBuf>,
) -> Option<Vec<String>> {
    if let Some(prog) = configured_viewer.first()
        && crate::distill::find_executable(Path::new(prog)).is_some()
    {
        return Some(configured_viewer.to_vec());
    }
    detected_viewer_bin.map(|p| vec![p.to_string_lossy().into_owned()])
}

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn build_macos_viewer_argv(
    cmd: &[String],
    turn_id: Option<u64>,
    md_file: Option<&Path>,
    focus_composer: bool,
) -> (String, Vec<String>) {
    let id_str = turn_id.map(|id| id.to_string()).unwrap_or_default();
    let file_str = md_file
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_default();
    let had_id_placeholder = cmd.iter().any(|a| a.contains("{id}"));
    let had_file_placeholder = cmd.iter().any(|a| a.contains("{file}"));

    let program = cmd[0].replace("{file}", &file_str).replace("{id}", &id_str);
    let mut args = Vec::new();
    let tail = &cmd[1..];
    let mut i = 0;
    while i < tail.len() {
        let raw = &tail[i];
        if raw == "--turn-id"
            && tail.get(i + 1).is_some_and(|next| next.contains("{id}"))
            && id_str.is_empty()
        {
            i += 2;
            continue;
        }
        if (raw.contains("{file}") && file_str.is_empty())
            || (raw.contains("{id}") && id_str.is_empty())
        {
            i += 1;
            continue;
        }
        args.push(raw.replace("{file}", &file_str).replace("{id}", &id_str));
        i += 1;
    }

    if !had_id_placeholder && !id_str.is_empty() {
        args.push("--turn-id".to_string());
        args.push(id_str);
    }
    if focus_composer && !args.iter().any(|a| a == "--focus-composer") {
        args.push("--focus-composer".to_string());
    }
    if !had_file_placeholder && !file_str.is_empty() {
        args.push(file_str);
    }
    (program, args)
}

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
async fn spawn_macos_viewer(
    cmd: &[String],
    turn_id: Option<u64>,
    markdown: &str,
    focus_composer: bool,
    runtime_dir_override: Option<&Path>,
) -> Result<Option<PathBuf>, String> {
    if cmd.is_empty() {
        return Err("empty macOS viewer command".to_string());
    }
    let has_file_placeholder = cmd.iter().any(|a| a.contains("{file}"));
    let written_file = if (turn_id.is_none() || has_file_placeholder) && !markdown.is_empty() {
        let rt_dir = match runtime_dir_override {
            Some(dir) => dir.to_path_buf(),
            None => crate::ipc::runtime_dir()
                .map_err(|e| format!("resolving runtime dir for viewer: {e:#}"))?,
        };
        Some(write_viewer_markdown_file(&rt_dir, markdown)?)
    } else {
        None
    };

    let (program, args) =
        build_macos_viewer_argv(cmd, turn_id, written_file.as_deref(), focus_composer);
    let mut child = Command::new(&program)
        .args(&args)
        .env_remove("HEY_COMPUTER_AGENT_TURN")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0)
        .spawn()
        .map_err(|e| format!("viewer `{program}` failed to spawn: {e}"))?;

    match tokio::time::timeout(MACOS_VIEWER_VERIFY_GRACE, child.wait()).await {
        Ok(Ok(status)) if status.success() => Ok(written_file),
        Ok(Ok(status)) => Err(format!("viewer `{program}` exited with {status}")),
        Ok(Err(e)) => Err(format!("waiting for viewer `{program}`: {e}")),
        Err(_) => {
            // Still running cleanly after grace window: reap detached child in background.
            tokio::spawn(async move {
                let _ = child.wait().await;
            });
            Ok(written_file)
        }
    }
}

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
async fn open_macos_viewer_with(
    configured_viewer: &[String],
    detected_viewer_bin: Option<PathBuf>,
    turn_id: Option<u64>,
    markdown: &str,
    focus_composer: bool,
    runtime_dir_override: Option<&Path>,
) -> Result<(), (NodeErrorCode, String)> {
    let Some(cmd) = resolve_macos_native_viewer_cmd(configured_viewer, detected_viewer_bin) else {
        return Err((
            NodeErrorCode::UnsupportedCapability,
            "Hey Computer app not found (install hey-computer-viewer or set [present].viewer)"
                .to_string(),
        ));
    };
    spawn_macos_viewer(
        &cmd,
        turn_id,
        markdown,
        focus_composer,
        runtime_dir_override,
    )
    .await
    .map(|_| ())
    .map_err(|msg| (NodeErrorCode::Failed, msg))
}

/// Default workstation platform implementation using standard desktop tools.
#[derive(Debug, Clone)]
pub struct SystemNodePlatform {
    speak_cmd: Vec<String>,
    speak_config: Option<SpeakConfig>,
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    present_viewer_cmd: Vec<String>,
    /// How this machine shows notifications, copies and replies.
    present_config: PresentConfig,
    allow_present: bool,
    allow_tts: bool,
    allow_open_viewer: bool,
    viewer_bin_override: Option<PathBuf>,
    use_systemd_run: bool,
    /// Started with the first notification, because it needs a running runtime.
    display: Arc<OnceLock<Display>>,
    tts_lock: Arc<tokio::sync::Mutex<()>>,
}

impl Default for SystemNodePlatform {
    fn default() -> Self {
        Self::new(Vec::new())
    }
}

impl SystemNodePlatform {
    /// Create a system node platform with an optional TTS command vector.
    pub fn new(speak_cmd: Vec<String>) -> Self {
        Self {
            speak_cmd,
            speak_config: None,
            present_viewer_cmd: Vec::new(),
            present_config: PresentConfig::default(),
            allow_present: true,
            allow_tts: true,
            allow_open_viewer: true,
            viewer_bin_override: None,
            use_systemd_run: true,
            display: Arc::new(OnceLock::new()),
            tts_lock: Arc::new(tokio::sync::Mutex::new(())),
        }
    }

    /// Create a system node platform from full [`Config`], preserving EN/DE
    /// TTS command selection, pronunciations from `[present.speak]`, viewer
    /// command from `[present].viewer`, and
    /// `node.capabilities.{present,tts,open_viewer}` defense-in-depth guards.
    pub fn from_config(config: &Config) -> Self {
        let speak_cmd = if !config.present.speak.command.is_empty() {
            config.present.speak.command.clone()
        } else if !config.present.speak.command_en.is_empty() {
            config.present.speak.command_en.clone()
        } else {
            config.present.speak.command_de.clone()
        };
        let mut plat = Self::new(speak_cmd);
        plat.speak_config = Some(config.present.speak.clone());
        plat.present_viewer_cmd = config.present.viewer.clone();
        plat.allow_present = config.node.capabilities.present;
        plat.allow_tts = config.node.capabilities.tts;
        plat.allow_open_viewer = config.node.capabilities.open_viewer;
        plat.present_config = config.present.clone();
        plat
    }

    #[cfg(test)]
    fn with_test_bins(mut self, notify_bin: PathBuf, viewer_bin: PathBuf) -> Self {
        self.present_config.notifier = vec![notify_bin.to_string_lossy().into_owned()];
        self.viewer_bin_override = Some(viewer_bin);
        self.use_systemd_run = false;
        self
    }

    fn resolve_linux_viewer_bin(&self) -> PathBuf {
        if let Some(ref custom) = self.viewer_bin_override {
            return custom.clone();
        }
        std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(|dir| dir.join("hey-computer-viewer")))
            .filter(|p| p.exists())
            .unwrap_or_else(|| PathBuf::from("hey-computer-viewer"))
    }

    fn display(&self) -> &Display {
        self.display.get_or_init(|| {
            let opener = self.allow_open_viewer.then(|| self.linux_viewer_opener());
            let context = actions::Context {
                config: self.present_config.clone(),
                // The host node's own socket, which passes answers on to the server.
                socket: None,
                opener,
            };
            Display::spawn(context, Timing::default())
        })
    }

    fn linux_viewer_opener(&self) -> actions::Opener {
        let viewer = self.resolve_linux_viewer_bin();
        let use_systemd_run = self.use_systemd_run;
        Arc::new(move |open: actions::Open| {
            let viewer = viewer.clone();
            Box::pin(async move {
                let item = &open.notification.item;
                let systemd_run = use_systemd_run.then(find_systemd_run).flatten();
                let opened = spawn_linux_viewer(
                    &viewer,
                    item.turn_id,
                    item.full_text(),
                    open.focus_composer,
                    None,
                    systemd_run.as_deref(),
                );
                if let Err(e) = opened.await {
                    tracing::warn!(
                        turn_id = item.turn_id,
                        "opening the viewer from a notification failed: {e}"
                    );
                }
            })
        })
    }

    async fn present_linux(&self, item: NodePresentation) -> Result<(), String> {
        let item = compose::complete_legacy(item);
        let speech = (item.speak && self.allow_tts).then(|| item.full_text().to_string());
        self.display().show(item.into()).await?;
        if let Some(text) = speech {
            self.speak_in_background(text);
        }
        Ok(())
    }

    fn speak_in_background(&self, text: String) {
        let (argv, pronunciations) = self.resolve_speak_argv_for_body(&text);
        if argv.is_empty() {
            return;
        }
        let tts_lock = Arc::clone(&self.tts_lock);
        tokio::spawn(async move {
            let _guard = tts_lock.lock().await;
            if let Err(e) =
                run_speak_command(&argv, &text, &pronunciations, SPEAK_CMD_TIMEOUT).await
            {
                tracing::debug!("host node async TTS failed: {e}");
            }
        });
    }

    fn resolve_speak_argv_for_body(&self, body: &str) -> (Vec<String>, BTreeMap<String, String>) {
        if let Some(ref sc) = self.speak_config {
            let sentences = present::prepare_document_for_speech(body);
            let lang = present::detect_document_lang(&sentences);
            let selected = present::select_tts_command(sc, lang);
            if !selected.is_empty() {
                return (selected.to_vec(), sc.pronunciations.clone());
            }
            return (self.speak_cmd.clone(), sc.pronunciations.clone());
        }
        (self.speak_cmd.clone(), BTreeMap::new())
    }
}

impl NodePlatform for SystemNodePlatform {
    fn collect_presence<'a>(
        &'a self,
        cfg: &'a NodeConfig,
        client_cfg: &'a ClientConfig,
    ) -> BoxFuture<'a, NodePresence> {
        Box::pin(async move {
            let mut presence = presence::collect_presence(cfg, client_cfg).await;
            // Without the app nothing would show here, so let the server pick
            // another device.
            if cfg!(target_os = "macos") && presence.capabilities.present {
                presence.capabilities.present = macos::available().await;
            }
            presence
        })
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
        if !self.allow_present {
            return Box::pin(async {
                Err("capability `present` is disabled on this host node".to_string())
            });
        }

        Box::pin(async move {
            if cfg!(target_os = "macos") {
                macos::show(&item).await
            } else {
                self.present_linux(item).await
            }
        })
    }

    fn dismiss_notification<'a>(
        &'a self,
        conversation_id: u64,
        turn_id: Option<u64>,
        _reason: String,
    ) -> BoxFuture<'a, Result<(), String>> {
        Box::pin(async move {
            if cfg!(target_os = "macos") {
                macos::dismiss(conversation_id, turn_id).await;
                Ok(())
            } else {
                let dismissal = compose::dismissal(conversation_id, turn_id);
                self.display().show(dismissal).await.map(|_| ())
            }
        })
    }

    fn clipboard_copy<'a>(&'a self, text: String) -> BoxFuture<'a, Result<(), String>> {
        #[cfg(target_os = "macos")]
        {
            Box::pin(async move {
                let mut child = Command::new("/usr/bin/pbcopy")
                    .env("LANG", "en_US.UTF-8")
                    .stdin(Stdio::piped())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .kill_on_drop(true)
                    .spawn()
                    .map_err(|e| format!("pbcopy failed to spawn: {e}"))?;
                let run = async {
                    if let Some(mut stdin) = child.stdin.take() {
                        stdin
                            .write_all(text.as_bytes())
                            .await
                            .map_err(|e| format!("writing to pbcopy failed: {e}"))?;
                    }
                    child
                        .wait()
                        .await
                        .map_err(|e| format!("pbcopy wait failed: {e}"))
                };
                let status = tokio::time::timeout(PLATFORM_CMD_TIMEOUT, run)
                    .await
                    .map_err(|_| "pbcopy timed out after 5s".to_string())??;
                if status.success() {
                    Ok(())
                } else {
                    Err(format!("pbcopy exited with {status}"))
                }
            })
        }

        #[cfg(not(target_os = "macos"))]
        {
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
    }

    fn open_url<'a>(&'a self, url: Url) -> BoxFuture<'a, Result<(), String>> {
        #[cfg(target_os = "macos")]
        {
            Box::pin(async move {
                let mut child = Command::new("/usr/bin/open")
                    .arg(url.as_str())
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .kill_on_drop(true)
                    .spawn()
                    .map_err(|e| format!("open failed to spawn: {e}"))?;
                let status = tokio::time::timeout(PLATFORM_CMD_TIMEOUT, child.wait())
                    .await
                    .map_err(|_| "open timed out after 5s".to_string())?
                    .map_err(|e| format!("open failed: {e}"))?;
                if status.success() {
                    Ok(())
                } else {
                    Err(format!("open exited with {status}"))
                }
            })
        }

        #[cfg(not(target_os = "macos"))]
        {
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
    }

    fn open_viewer<'a>(
        &'a self,
        turn_id: Option<u64>,
        markdown: String,
        focus_composer: bool,
    ) -> BoxFuture<'a, Result<(), String>> {
        #[cfg(target_os = "macos")]
        {
            Box::pin(async move {
                open_macos_viewer_with(
                    &self.present_viewer_cmd,
                    crate::distill::find_viewer_binary(),
                    turn_id,
                    &markdown,
                    focus_composer,
                    None,
                )
                .await
                .map_err(|(_, msg)| msg)
            })
        }

        #[cfg(not(target_os = "macos"))]
        {
            Box::pin(async move {
                let viewer_bin = self.resolve_linux_viewer_bin();
                let sd_run = if self.use_systemd_run {
                    find_systemd_run()
                } else {
                    None
                };
                spawn_linux_viewer(
                    &viewer_bin,
                    turn_id,
                    &markdown,
                    focus_composer,
                    None,
                    sd_run.as_deref(),
                )
                .await
                .map(|_| ())
            })
        }
    }

    fn open_viewer_rpc<'a>(
        &'a self,
        turn_id: Option<u64>,
        markdown: String,
        focus_composer: bool,
    ) -> BoxFuture<'a, NodeRpcResult> {
        #[cfg(target_os = "macos")]
        {
            Box::pin(async move {
                match open_macos_viewer_with(
                    &self.present_viewer_cmd,
                    crate::distill::find_viewer_binary(),
                    turn_id,
                    &markdown,
                    focus_composer,
                    None,
                )
                .await
                {
                    Ok(()) => NodeRpcResult::Ok,
                    Err((code, message)) => NodeRpcResult::Error { code, message },
                }
            })
        }

        #[cfg(not(target_os = "macos"))]
        {
            Box::pin(async move {
                ok_or_failed(self.open_viewer(turn_id, markdown, focus_composer).await)
            })
        }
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

    #[tokio::test]
    async fn run_speak_command_pipes_sanitized_text_and_substitutes_lang() {
        let dir = std::env::temp_dir().join(format!("hc-node-speak-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let out_file = dir.join("spoken.txt");
        let lang_file = dir.join("lang.txt");

        let argv = vec![
            "sh".to_string(),
            "-c".to_string(),
            format!(
                "printf '%s' \"$1\" > \"{}\"; cat > \"{}\"",
                lang_file.display(),
                out_file.display()
            ),
            "speak-test".to_string(),
            "{lang}".to_string(),
        ];
        let mut pron = BTreeMap::new();
        pron.insert("NixOS".to_string(), "Nicks Oh Ess".to_string());
        run_speak_command(
            &argv,
            "Hello **NixOS** `world` — check [docs](https://example.com).",
            &pron,
            Duration::from_secs(5),
        )
        .await
        .unwrap();

        assert_eq!(std::fs::read_to_string(&lang_file).unwrap(), "en");
        let spoken = std::fs::read_to_string(&out_file).unwrap();
        assert!(spoken.contains("Nicks Oh Ess"), "got: {spoken:?}");
        assert!(!spoken.contains("**"), "markdown markers must be stripped");
        assert!(!spoken.contains("https://"), "raw URL must not be spoken");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn run_speak_command_timeout_kills_process_group_grandchild() {
        let dir = std::env::temp_dir().join(format!(
            "hc-node-speak-timeout-{}-{}",
            std::process::id(),
            rand::random::<u64>()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let pid_file = dir.join("grandchild.pid");

        let argv = vec![
            "sh".to_string(),
            "-c".to_string(),
            format!(
                "cat > /dev/null; sleep 30 & echo $! > \"{}\"; wait",
                pid_file.display()
            ),
        ];
        let err = run_speak_command(
            &argv,
            "Testing speak timeout process group kill.",
            &BTreeMap::new(),
            Duration::from_millis(400),
        )
        .await
        .unwrap_err();
        assert!(err.contains("timed out"), "unexpected error: {err}");

        let grandchild_pid: i32 = std::fs::read_to_string(&pid_file)
            .expect("grandchild pid should be written")
            .trim()
            .parse()
            .expect("valid pid");
        assert!(grandchild_pid > 1);

        let mut dead = false;
        for _ in 0..50 {
            let rc = unsafe { libc::kill(grandchild_pid, 0) };
            if rc != 0 && std::io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH) {
                dead = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        if !dead {
            unsafe {
                libc::kill(grandchild_pid, libc::SIGKILL);
            }
        }
        let _ = std::fs::remove_dir_all(&dir);
        assert!(
            dead,
            "speak grandchild pid {grandchild_pid} survived process-group timeout kill"
        );
    }

    #[derive(Default)]
    struct RecordingPlatform {
        presented: std::sync::Mutex<Vec<NodePresentation>>,
        jobs: std::sync::Mutex<Vec<Job>>,
    }

    impl NodePlatform for RecordingPlatform {
        fn collect_presence<'a>(
            &'a self,
            _cfg: &'a NodeConfig,
            _client_cfg: &'a ClientConfig,
        ) -> BoxFuture<'a, NodePresence> {
            Box::pin(async { NodePresence::default() })
        }

        fn gather_context<'a>(
            &'a self,
            _include_browser: bool,
            _cfg: &'a ContextConfig,
        ) -> BoxFuture<'a, Option<String>> {
            Box::pin(async { None })
        }

        fn present<'a>(&'a self, item: NodePresentation) -> BoxFuture<'a, Result<(), String>> {
            self.presented.lock().unwrap().push(item);
            Box::pin(async { Ok(()) })
        }

        fn dismiss_notification<'a>(
            &'a self,
            _conversation_id: u64,
            _turn_id: Option<u64>,
            _reason: String,
        ) -> BoxFuture<'a, Result<(), String>> {
            Box::pin(async { Ok(()) })
        }

        fn clipboard_copy<'a>(&'a self, _text: String) -> BoxFuture<'a, Result<(), String>> {
            Box::pin(async { Ok(()) })
        }

        fn open_url<'a>(&'a self, _url: Url) -> BoxFuture<'a, Result<(), String>> {
            Box::pin(async { Ok(()) })
        }

        fn card_job<'a>(&'a self, job: Job, _: Tools) -> BoxFuture<'a, Result<(), Failure>> {
            self.jobs.lock().unwrap().push(job);
            Box::pin(async { Err(Failure::TimedOut) })
        }

        fn open_viewer<'a>(
            &'a self,
            _turn_id: Option<u64>,
            _markdown: String,
            _focus_composer: bool,
        ) -> BoxFuture<'a, Result<(), String>> {
            Box::pin(async { Ok(()) })
        }
    }

    fn sample_spoken_item() -> NodePresentation {
        NodePresentation {
            title: "Done".to_string(),
            body: "All checks passed & ready <ok>.".to_string(),
            urgency: crate::protocol::NodeUrgency::Normal,
            conversation_id: Some(1),
            turn_id: Some(2),
            kind: crate::protocol::NodePresentationKind::Completion,
            speak: true,
            ..Default::default()
        }
    }

    #[tokio::test]
    async fn the_node_checks_a_job_of_a_card_itself() {
        let play = |album_id: &str| NodeRpc::PlayAlbum {
            album_id: album_id.to_string(),
        };
        let switch = |room: &str| NodeRpc::SetLights {
            change: crate::protocol::LightChange::Power {
                room: room.to_string(),
                on: true,
            },
        };
        const ID: &str = "4aawyAB9vmqN3uQ7FjRGTy";
        let mut on = Config::default();
        on.node.allow_exec = false;
        let mut off = Config::default();
        off.node.capabilities.play_album = false;
        off.node.capabilities.lights = false;
        for (config, rpc, code, jobs) in [
            (&on, play(ID), NodeErrorCode::Timeout, 1),
            (&on, switch("Study"), NodeErrorCode::Timeout, 1),
            (
                &on,
                play("--play-current"),
                NodeErrorCode::InvalidArgument,
                0,
            ),
            (&on, switch("--all"), NodeErrorCode::InvalidArgument, 0),
            (&off, play(ID), NodeErrorCode::UnsupportedCapability, 0),
            (
                &off,
                switch("Study"),
                NodeErrorCode::UnsupportedCapability,
                0,
            ),
        ] {
            let rec = RecordingPlatform::default();
            let said = format!("{rpc:?}");
            let answer = dispatch_node_rpc(&rec, rpc, config, &Policy::new(&[]), "dev-1").await;
            let NodeRpcResult::Error { code: got, .. } = answer else {
                panic!("{said}: {answer:?}");
            };
            assert_eq!(
                (got, rec.jobs.lock().unwrap().len()),
                (code, jobs),
                "{said}"
            );
        }
    }

    #[tokio::test]
    async fn capabilities_enforce_tts_and_present_on_both_rpc_and_push_paths() {
        let policy = Policy::new(&[]);

        // 1. tts = false suppresses item.speak on NodeRpc::Present AND PushEvent::Present.
        let mut cfg_no_tts = Config::default();
        cfg_no_tts.node.capabilities.present = true;
        cfg_no_tts.node.capabilities.tts = false;

        let rec = RecordingPlatform::default();
        let rpc_res = dispatch_node_rpc(
            &rec,
            NodeRpc::Present {
                item: sample_spoken_item(),
            },
            &cfg_no_tts,
            &policy,
            "dev-1",
        )
        .await;
        assert!(matches!(rpc_res, NodeRpcResult::Ok));

        rec.on_push_event(
            PushEvent::Present {
                event_id: "ev-no-tts".to_string(),
                conversation_id: Some(1),
                turn_id: Some(2),
                item: sample_spoken_item(),
            },
            &cfg_no_tts.node.capabilities,
        )
        .await;

        let seen = rec.presented.lock().unwrap().clone();
        assert_eq!(seen.len(), 2);
        assert!(
            !seen[0].speak,
            "tts = false must mask speak on NodeRpc::Present"
        );
        assert!(
            !seen[1].speak,
            "tts = false must mask speak on PushEvent::Present"
        );

        // 2. present = false suppresses PushEvent::Present and rejects NodeRpc::Present.
        let mut cfg_no_present = Config::default();
        cfg_no_present.node.capabilities.present = false;
        cfg_no_present.node.capabilities.tts = true;

        let rec2 = RecordingPlatform::default();
        let rpc_denied = dispatch_node_rpc(
            &rec2,
            NodeRpc::Present {
                item: sample_spoken_item(),
            },
            &cfg_no_present,
            &policy,
            "dev-1",
        )
        .await;
        assert!(matches!(
            rpc_denied,
            NodeRpcResult::Error {
                code: NodeErrorCode::UnsupportedCapability,
                ..
            }
        ));

        rec2.on_push_event(
            PushEvent::Present {
                event_id: "ev-no-present".to_string(),
                conversation_id: Some(1),
                turn_id: Some(2),
                item: sample_spoken_item(),
            },
            &cfg_no_present.node.capabilities,
        )
        .await;
        assert!(
            rec2.presented.lock().unwrap().is_empty(),
            "present = false must suppress PushEvent::Present"
        );

        // 3. Defense-in-depth inside SystemNodePlatform::present().
        let sys_no_present = SystemNodePlatform::from_config(&cfg_no_present);
        let err = sys_no_present
            .present(sample_spoken_item())
            .await
            .unwrap_err();
        assert!(err.contains("disabled"), "got: {err}");

        let sys_no_tts = SystemNodePlatform::from_config(&cfg_no_tts);
        assert!(sys_no_tts.allow_present);
        assert!(!sys_no_tts.allow_tts);

        // 4. tts = true preserves item.speak on both paths.
        let cfg_all = Config::default();
        let rec3 = RecordingPlatform::default();
        assert!(matches!(
            dispatch_node_rpc(
                &rec3,
                NodeRpc::Present {
                    item: sample_spoken_item(),
                },
                &cfg_all,
                &policy,
                "dev-1",
            )
            .await,
            NodeRpcResult::Ok
        ));
        rec3.on_push_event(
            PushEvent::Present {
                event_id: "ev-all".to_string(),
                conversation_id: Some(1),
                turn_id: Some(2),
                item: sample_spoken_item(),
            },
            &cfg_all.node.capabilities,
        )
        .await;
        let seen3 = rec3.presented.lock().unwrap().clone();
        assert_eq!(seen3.len(), 2);
        assert!(seen3[0].speak);
        assert!(seen3[1].speak);
    }

    #[cfg(not(target_os = "macos"))]
    #[tokio::test]
    async fn linux_open_viewer_handles_large_markdown_without_pipe_deadlock() {
        use std::os::unix::fs::PermissionsExt;

        let dir = std::env::temp_dir().join(format!(
            "hc-node-viewer-test-{}-{}",
            std::process::id(),
            rand::random::<u64>()
        ));
        let rt_dir = dir.join("runtime");
        std::fs::create_dir_all(&rt_dir).unwrap();
        std::fs::set_permissions(&rt_dir, std::fs::Permissions::from_mode(0o700)).unwrap();

        let args_log = dir.join("viewer-args.txt");
        let mock_viewer = dir.join("mock-viewer");
        // Deliberately NEVER reads stdin — would deadlock if stdin were piped > 64 KiB.
        // The log appears complete: the shell writes one argument at a time.
        std::fs::write(
            &mock_viewer,
            format!(
                "#!/bin/sh\nprintf '%s\\n' \"$@\" > \"{0}.tmp\"\nmv \"{0}.tmp\" \"{0}\"\n",
                args_log.display()
            ),
        )
        .unwrap();
        std::fs::set_permissions(&mock_viewer, std::fs::Permissions::from_mode(0o700)).unwrap();

        // > 128 KiB payload (well above Linux 64 KiB pipe buffer).
        let big_markdown = "# Large Report\n\n".to_string() + &"0123456789abcdef\n".repeat(12_000);
        assert!(big_markdown.len() > 128 * 1024);

        let written = tokio::time::timeout(
            Duration::from_secs(5),
            spawn_linux_viewer(&mock_viewer, None, &big_markdown, true, Some(&rt_dir), None),
        )
        .await
        .expect("open_viewer must not deadlock on > 128 KiB markdown")
        .expect("spawn_linux_viewer should succeed")
        .expect("turn_id=None with non-empty markdown must write a markdown file");

        assert_eq!(written.parent(), Some(rt_dir.as_path()));
        let meta = std::fs::symlink_metadata(&written).unwrap();
        assert!(meta.file_type().is_file());
        assert_eq!(meta.permissions().mode() & 0o777, 0o600);
        assert_eq!(std::fs::read_to_string(&written).unwrap(), big_markdown);

        // Wait briefly for mock viewer to flush its argv log.
        let mut recorded = String::new();
        for _ in 0..50 {
            if let Ok(s) = std::fs::read_to_string(&args_log)
                && !s.is_empty()
            {
                recorded = s;
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let lines: Vec<&str> = recorded.lines().collect();
        assert_eq!(lines, vec!["--focus-composer", written.to_str().unwrap()]);

        // With turn_id present, no temp markdown file is created.
        let no_file = spawn_linux_viewer(
            &mock_viewer,
            Some(99),
            &big_markdown,
            false,
            Some(&rt_dir),
            None,
        )
        .await
        .unwrap();
        assert!(no_file.is_none());

        // Symlinked runtime directory is rejected cleanly.
        let link_dir = dir.join("symlink-rt");
        std::os::unix::fs::symlink(&rt_dir, &link_dir).unwrap();
        assert!(write_viewer_markdown_file(&link_dir, "hello").is_err());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn linux_present_short_completion_passes_title_only_raw_summary_and_click_opens_viewer() {
        use std::os::unix::fs::PermissionsExt;

        let dir = std::env::temp_dir().join(format!(
            "hc-node-notify-click-{}-{}",
            std::process::id(),
            rand::random::<u64>()
        ));
        std::fs::create_dir_all(&dir).unwrap();

        let notify_args_log = dir.join("notify-args.txt");
        let viewer_args_log = dir.join("viewer-args.txt");
        let mock_notify = dir.join("mock-notify-send");
        let mock_viewer = dir.join("mock-viewer");

        // Record each argv entry as `ARG:<value>` so positional arg count is unambiguous.
        // Emit notification ID `42` immediately, pause briefly, then emit click action `default`.
        std::fs::write(
            &mock_notify,
            format!(
                r#"#!/bin/sh
: > "{}"
for a in "$@"; do
    printf 'ARG:%s\n' "$a" >> "{}"
done
printf '42\n'
sleep 0.15
printf 'default\n'
"#,
                notify_args_log.display(),
                notify_args_log.display(),
            ),
        )
        .unwrap();
        std::fs::set_permissions(&mock_notify, std::fs::Permissions::from_mode(0o700)).unwrap();

        std::fs::write(
            &mock_viewer,
            format!(
                "#!/bin/sh\nprintf '%s\\n' \"$@\" > \"{}\"\n",
                viewer_args_log.display()
            ),
        )
        .unwrap();
        std::fs::set_permissions(&mock_viewer, std::fs::Permissions::from_mode(0o700)).unwrap();

        let platform = SystemNodePlatform::default().with_test_bins(mock_notify, mock_viewer);
        let item = NodePresentation {
            title: String::new(),
            body: "Check <b> & done".to_string(),
            urgency: crate::protocol::NodeUrgency::Normal,
            conversation_id: Some(9),
            turn_id: Some(77),
            kind: crate::protocol::NodePresentationKind::Completion,
            speak: false,
            ..Default::default()
        };

        let started = std::time::Instant::now();
        platform.present_linux(item).await.unwrap();
        assert!(
            started.elapsed() < Duration::from_secs(1),
            "present() must return promptly after reading notif_id without blocking on click"
        );

        let recorded_notify = std::fs::read_to_string(&notify_args_log).unwrap();
        let argv_lines: Vec<&str> = recorded_notify.lines().collect();
        // Short completion passes ONLY 1 positional arg after `--`, with raw unescaped summary.
        assert_eq!(
            argv_lines,
            vec![
                "ARG:--app-name=Hey Computer",
                "ARG:--urgency=normal",
                "ARG:--print-id",
                "ARG:--action=reply=Reply",
                "ARG:--action=copy=Copy",
                "ARG:--action=default=Open",
                "ARG:--action=open=Open",
                "ARG:--",
                "ARG:Check <b> & done",
                "ARG:",
            ]
        );
        assert!(
            !recorded_notify.contains("Answer ready"),
            "titleless completion must never include Answer ready"
        );

        // Clicking (`default`) asynchronously launches viewer with `--turn-id 77`.
        let mut recorded_viewer = String::new();
        for _ in 0..80 {
            if let Ok(s) = std::fs::read_to_string(&viewer_args_log)
                && !s.is_empty()
            {
                recorded_viewer = s;
                break;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        let viewer_lines: Vec<&str> = recorded_viewer.lines().collect();
        assert_eq!(viewer_lines, vec!["--turn-id", "77"]);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn linux_present_long_completion_clicks_to_open_and_speaks_full_unsummarized_body() {
        use std::os::unix::fs::PermissionsExt;

        let dir = std::env::temp_dir().join(format!(
            "hc-node-notify-long-{}-{}",
            std::process::id(),
            rand::random::<u64>()
        ));
        std::fs::create_dir_all(&dir).unwrap();

        let notify_args_log = dir.join("notify-args.txt");
        let viewer_args_log = dir.join("viewer-args.txt");
        let spoken_log = dir.join("spoken.txt");
        let mock_notify = dir.join("mock-notify-send");
        let mock_viewer = dir.join("mock-viewer");

        std::fs::write(
            &mock_notify,
            format!(
                r#"#!/bin/sh
: > "{}"
for a in "$@"; do
    printf 'ARG:%s\n' "$a" >> "{}"
done
printf '88\n'
sleep 0.15
printf 'default\n'
"#,
                notify_args_log.display(),
                notify_args_log.display(),
            ),
        )
        .unwrap();
        std::fs::set_permissions(&mock_notify, std::fs::Permissions::from_mode(0o700)).unwrap();

        std::fs::write(
            &mock_viewer,
            format!(
                "#!/bin/sh\nprintf '%s\\n' \"$@\" > \"{}\"\n",
                viewer_args_log.display()
            ),
        )
        .unwrap();
        std::fs::set_permissions(&mock_viewer, std::fs::Permissions::from_mode(0o700)).unwrap();

        let speak_cmd = vec![
            "sh".to_string(),
            "-c".to_string(),
            format!("cat > \"{}\"", spoken_log.display()),
        ];
        let platform = SystemNodePlatform::new(speak_cmd).with_test_bins(mock_notify, mock_viewer);

        let full_body = "Finished auditing every workspace dependency and rebuilding the release artifacts across all target profiles. \
All unit tests, integration tests, and static lint checks succeeded without regressions, and the final deployment manifest is ready for review. \
Trailing verification sentinel phrase omega ninety nine confirmed.";
        assert!(full_body.chars().count() > 250);
        assert!(full_body.split_whitespace().count() >= 40);

        let item = NodePresentation {
            title: String::new(),
            body: full_body.to_string(),
            urgency: crate::protocol::NodeUrgency::Normal,
            conversation_id: Some(12),
            turn_id: Some(404),
            kind: crate::protocol::NodePresentationKind::Completion,
            speak: true,
            ..Default::default()
        };

        platform.present_linux(item).await.unwrap();

        let recorded_notify = std::fs::read_to_string(&notify_args_log).unwrap();
        let argv_lines: Vec<&str> = recorded_notify.lines().collect();
        let [.., title, body] = argv_lines[..] else {
            panic!("no title and body in {argv_lines:?}");
        };
        assert!(title.starts_with("ARG:Finished auditing every workspace") && title.ends_with('…'));
        assert_eq!(body, "ARG:");

        // Clicking `default` still launches viewer with `--turn-id 404`.
        let mut recorded_viewer = String::new();
        for _ in 0..80 {
            if let Ok(s) = std::fs::read_to_string(&viewer_args_log)
                && !s.is_empty()
            {
                recorded_viewer = s;
                break;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        assert_eq!(
            recorded_viewer.lines().collect::<Vec<_>>(),
            vec!["--turn-id", "404"]
        );

        // Local TTS must still receive the FULL unsummarized `item.body`.
        let mut recorded_spoken = String::new();
        for _ in 0..80 {
            if let Ok(s) = std::fs::read_to_string(&spoken_log)
                && s.contains("omega ninety nine")
            {
                recorded_spoken = s;
                break;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        assert!(
            recorded_spoken.contains("Finished auditing every workspace dependency"),
            "expected opening prose in TTS output, got: {recorded_spoken:?}"
        );
        assert!(
            recorded_spoken
                .contains("Trailing verification sentinel phrase omega ninety nine confirmed"),
            "expected trailing unsummarized prose in TTS output, got: {recorded_spoken:?}"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn linux_present_replaces_id_and_dismiss_aborts_hanging_waiter() {
        use std::os::unix::fs::PermissionsExt;

        let dir = std::env::temp_dir().join(format!(
            "hc-node-notify-dismiss-{}-{}",
            std::process::id(),
            rand::random::<u64>()
        ));
        std::fs::create_dir_all(&dir).unwrap();

        let waiter_pid_file = dir.join("waiter.pid");
        let grandchild_pid_file = dir.join("grandchild.pid");
        let calls_log = dir.join("calls.log");
        let dismiss_args_log = dir.join("dismiss-args.txt");
        let mock_notify = dir.join("mock-notify-send");
        let mock_viewer = dir.join("mock-viewer");

        // Distinguish dismissal calls (`--expire-time=1000`) from normal action waiters.
        std::fs::write(
            &mock_notify,
            format!(
                r#"#!/bin/sh
is_dismiss=0
for a in "$@"; do
    if [ "$a" = "--expire-time=1000" ]; then
        is_dismiss=1
    fi
done
if [ "$is_dismiss" = "1" ]; then
    : > "{dismiss_log}"
    for a in "$@"; do
        printf 'ARG:%s\n' "$a" >> "{dismiss_log}"
    done
    exit 0
fi
printf 'CALL:%s\n' "$*" >> "{calls_log}"
echo "$$" > "{waiter_pid}"
sleep 30 &
echo "$!" > "{grandchild_pid}"
printf '108\n'
wait
"#,
                dismiss_log = dismiss_args_log.display(),
                calls_log = calls_log.display(),
                waiter_pid = waiter_pid_file.display(),
                grandchild_pid = grandchild_pid_file.display(),
            ),
        )
        .unwrap();
        std::fs::set_permissions(&mock_notify, std::fs::Permissions::from_mode(0o700)).unwrap();

        std::fs::write(&mock_viewer, "#!/bin/sh\nexit 0\n").unwrap();
        std::fs::set_permissions(&mock_viewer, std::fs::Permissions::from_mode(0o700)).unwrap();

        let platform = SystemNodePlatform::default().with_test_bins(mock_notify, mock_viewer);
        let item1 = NodePresentation {
            title: "Question".to_string(),
            body: "First?".to_string(),
            urgency: crate::protocol::NodeUrgency::Normal,
            conversation_id: Some(55),
            turn_id: Some(901),
            kind: crate::protocol::NodePresentationKind::Question,
            speak: false,
            ..Default::default()
        };

        // 1. First present returns promptly while waiter stays alive.
        let t0 = std::time::Instant::now();
        platform.present_linux(item1).await.unwrap();
        assert!(t0.elapsed() < Duration::from_secs(1));

        let first_grandchild_pid: i32 = std::fs::read_to_string(&grandchild_pid_file)
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        assert!(first_grandchild_pid > 1);

        // 2. Second present on the same conversation_id replaces ID 108 and kills first waiter.
        let item2 = NodePresentation {
            title: String::new(),
            body: "Second?".to_string(),
            urgency: crate::protocol::NodeUrgency::Normal,
            conversation_id: Some(55),
            turn_id: Some(901),
            kind: crate::protocol::NodePresentationKind::Question,
            speak: false,
            ..Default::default()
        };
        platform.present_linux(item2).await.unwrap();

        let mut first_dead = false;
        for _ in 0..50 {
            let rc = unsafe { libc::kill(first_grandchild_pid, 0) };
            if rc != 0 && std::io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH) {
                first_dead = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert!(
            first_dead,
            "replacement present() must kill previous conversation waiter process group"
        );

        let calls = std::fs::read_to_string(&calls_log).unwrap();
        let call_lines: Vec<&str> = calls.lines().collect();
        assert_eq!(call_lines.len(), 2);
        assert!(!call_lines[0].contains("--replace-id="));
        assert!(call_lines[1].contains("--replace-id=108"));

        let second_waiter_pid: i32 = std::fs::read_to_string(&waiter_pid_file)
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        let second_grandchild_pid: i32 = std::fs::read_to_string(&grandchild_pid_file)
            .unwrap()
            .trim()
            .parse()
            .unwrap();

        // 3. dismiss_notification aborts/kills the hanging waiter and dismisses ID 108.
        platform
            .display()
            .show(compose::dismissal(55, Some(901)))
            .await
            .unwrap();

        for (label, pid) in [
            ("waiter", second_waiter_pid),
            ("grandchild", second_grandchild_pid),
        ] {
            let mut dead = false;
            for _ in 0..50 {
                let rc = unsafe { libc::kill(pid, 0) };
                if rc != 0 && std::io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH) {
                    dead = true;
                    break;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
            if !dead {
                unsafe {
                    libc::kill(pid, libc::SIGKILL);
                }
            }
            assert!(
                dead,
                "dismiss_notification must kill hanging {label} pid {pid}"
            );
        }

        let dismiss_args = std::fs::read_to_string(&dismiss_args_log).unwrap();
        let dismiss_lines: Vec<&str> = dismiss_args.lines().collect();
        assert_eq!(
            dismiss_lines,
            vec![
                "ARG:--app-name=Hey Computer",
                "ARG:--urgency=low",
                "ARG:--print-id",
                "ARG:--expire-time=1000",
                "ARG:--replace-id=108",
                "ARG:--",
                "ARG:Done",
                "ARG:",
            ]
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn macos_open_viewer_prefers_native_viewer_and_refuses_without_one() {
        use std::os::unix::fs::PermissionsExt;

        let dir = std::env::temp_dir().join(format!("hc-mac-v-{:08x}", rand::random::<u32>()));
        std::fs::create_dir_all(&dir).unwrap();
        let rt_dir = dir.join("rt");
        std::fs::create_dir_all(&rt_dir).unwrap();
        std::fs::set_permissions(&rt_dir, std::fs::Permissions::from_mode(0o700)).unwrap();

        let args_log_cfg = dir.join("cfg-args.txt");
        let cfg_viewer = dir.join("cfg-viewer");
        std::fs::write(
            &cfg_viewer,
            format!(
                "#!/bin/sh\nprintf '%s\\n' \"$@\" > \"{}\"\n",
                args_log_cfg.display()
            ),
        )
        .unwrap();
        std::fs::set_permissions(&cfg_viewer, std::fs::Permissions::from_mode(0o700)).unwrap();

        let args_log_det = dir.join("det-args.txt");
        let det_viewer = dir.join("hey-computer-viewer");
        std::fs::write(
            &det_viewer,
            format!(
                "#!/bin/sh\nprintf '%s\\n' \"$@\" > \"{}\"\n",
                args_log_det.display()
            ),
        )
        .unwrap();
        std::fs::set_permissions(&det_viewer, std::fs::Permissions::from_mode(0o700)).unwrap();

        // 1. Configured `present.viewer` takes precedence over the detected binary,
        //    and writes private 0600 temp `.md` file when `turn_id` is None.
        open_macos_viewer_with(
            &[cfg_viewer.to_string_lossy().into_owned()],
            Some(det_viewer.clone()),
            None,
            "# Ad-hoc note\n\nBody text.",
            true,
            Some(&rt_dir),
        )
        .await
        .expect("configured native viewer should succeed");

        let logged = std::fs::read_to_string(&args_log_cfg).unwrap();
        let lines: Vec<&str> = logged.lines().collect();
        assert_eq!(lines.len(), 2, "unexpected args: {lines:?}");
        assert_eq!(lines[0], "--focus-composer");
        let md_path = PathBuf::from(lines[1]);
        assert_eq!(md_path.parent(), Some(rt_dir.as_path()));
        let meta = std::fs::symlink_metadata(&md_path).unwrap();
        assert_eq!(meta.permissions().mode() & 0o777, 0o600);
        assert_eq!(
            std::fs::read_to_string(&md_path).unwrap(),
            "# Ad-hoc note\n\nBody text."
        );

        // 2. Empty `present.viewer` uses auto-detected `hey-computer-viewer` with `--turn-id`.
        open_macos_viewer_with(
            &[],
            Some(det_viewer.clone()),
            Some(42),
            "ignored because turn_id present",
            false,
            Some(&rt_dir),
        )
        .await
        .expect("detected native viewer should succeed");
        let det_lines: Vec<String> = std::fs::read_to_string(&args_log_det)
            .unwrap()
            .lines()
            .map(str::to_string)
            .collect();
        assert_eq!(det_lines, vec!["--turn-id", "42"]);

        // 3. No native viewer -> UnsupportedCapability; there is no browser fallback.
        let err = open_macos_viewer_with(&[], None, Some(77), "", false, Some(&rt_dir))
            .await
            .unwrap_err();
        assert_eq!(err.0, NodeErrorCode::UnsupportedCapability);

        // 4. Symlinked runtime directory is rejected by `write_viewer_markdown_file`.
        let link_dir = dir.join("symlink-rt");
        std::os::unix::fs::symlink(&rt_dir, &link_dir).unwrap();
        assert!(write_viewer_markdown_file(&link_dir, "hello").is_err());

        let _ = std::fs::remove_dir_all(&dir);
    }
}
