//! `C2-3` non-root command executor for `hey-computer node` with independent
//! `SEC-4` / `SEC-5` enforcement, process-group timeout kills, bounded output
//! capture, Linux `PR_SET_NO_NEW_PRIVS`, and metadata-only local audit logs.

use std::path::PathBuf;
use std::process::Stdio;
use std::time::{Duration, Instant};

use tokio::io::{AsyncRead, AsyncReadExt};
use tokio::process::Command;

use crate::config::NodeConfig;
use crate::policy::Policy;
use crate::protocol::{Actor, NodeErrorCode, NodeExecAuth, NodeRpcResult};
use crate::server::nodes::exec_command_metadata;
use crate::store::Lane;

/// Apply `PR_SET_NO_NEW_PRIVS` on Linux so neither this process nor its
/// descendants can gain privileges via setuid binaries or file capabilities.
#[cfg(target_os = "linux")]
pub fn apply_no_new_privs() -> std::io::Result<()> {
    // SAFETY: prctl(PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) sets the calling thread's
    // no_new_privs flag without accessing any pointers.
    let rc = unsafe { libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) };
    if rc != 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(not(target_os = "linux"))]
pub fn apply_no_new_privs() -> std::io::Result<()> {
    Ok(())
}

/// Execute a shell command on this host node under strict `SEC-4` / `SEC-5`
/// defense-in-depth, emitting strictly metadata-only audit events.
pub async fn execute_node_command(
    command: &str,
    cwd: Option<&str>,
    timeout_secs: Option<u64>,
    auth: &NodeExecAuth,
    cfg: &NodeConfig,
    policy: &Policy,
    device_id: &str,
) -> NodeRpcResult {
    let (argv0, cmd_sha256) = exec_command_metadata(command);

    if !cfg.allow_exec || !cfg.capabilities.exec {
        emit_exec_audit(
            device_id,
            auth,
            "denied_disabled",
            &argv0,
            &cmd_sha256,
            None,
            0,
            0,
            0,
            false,
        );
        return NodeRpcResult::Error {
            code: NodeErrorCode::UnsupportedCapability,
            message: "exec is disabled on this host node".to_string(),
        };
    }

    // Node-side SEC-4 enforcement: never execute unless explicitly bound to an
    // interactive human Thread turn (and never accept the synthetic direct-coding
    // sentinel turn ID for arbitrary shell execution).
    if !(auth.actor == Actor::Human
        && auth.lane == Lane::Thread
        && auth.turn_id > 0
        && auth.turn_id != crate::protocol::DIRECT_HUMAN_CODING_TURN_ID)
    {
        emit_exec_audit(
            device_id,
            auth,
            "denied_unauthorized_lane",
            &argv0,
            &cmd_sha256,
            None,
            0,
            0,
            0,
            false,
        );
        return NodeRpcResult::Error {
            code: NodeErrorCode::UnauthorizedLane,
            message: "node exec requires an interactive human thread turn".to_string(),
        };
    }

    if command.trim().is_empty() {
        emit_exec_audit(
            device_id,
            auth,
            "invalid_argument",
            &argv0,
            &cmd_sha256,
            None,
            0,
            0,
            0,
            false,
        );
        return NodeRpcResult::Error {
            code: NodeErrorCode::InvalidArgument,
            message: "command must not be empty".to_string(),
        };
    }

    // Node-side SEC-5 defense-in-depth deny list (unconditionally enforces
    // MANDATORY_NODE_EXEC_DENY even when `[permissions].deny = []`).
    if let Some(word) = policy.denied_node_exec_word(command) {
        emit_exec_audit(
            device_id,
            auth,
            "denied_policy",
            &argv0,
            &cmd_sha256,
            None,
            0,
            0,
            0,
            false,
        );
        return NodeRpcResult::Error {
            code: NodeErrorCode::DeniedCommand,
            message: format!("command refused by node policy: {word}"),
        };
    }

    let cwd = cwd.map(|dir| super::expand_home(dir).unwrap_or_else(|| PathBuf::from(dir)));
    if let Some(dir) = &cwd
        && !dir.is_dir()
    {
        emit_exec_audit(
            device_id,
            auth,
            "invalid_cwd",
            &argv0,
            &cmd_sha256,
            None,
            0,
            0,
            0,
            false,
        );
        return NodeRpcResult::Error {
            code: NodeErrorCode::InvalidArgument,
            message: "working directory does not exist or is not a directory".to_string(),
        };
    }

    let max_timeout = cfg.exec_timeout_secs.max(1);
    let effective_timeout =
        Duration::from_secs(timeout_secs.unwrap_or(max_timeout).clamp(1, max_timeout));
    let max_bytes = cfg.exec_max_output_bytes.max(1);

    let mut cmd = Command::new("sh");
    cmd.arg("-c")
        .arg(command)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .process_group(0)
        .kill_on_drop(true);
    if let Some(dir) = cwd {
        cmd.current_dir(dir);
    }

    #[cfg(target_os = "linux")]
    // SAFETY: pre_exec runs in the forked child before exec; prctl with
    // PR_SET_NO_NEW_PRIVS is async-signal-safe and accesses no heap memory.
    unsafe {
        cmd.pre_exec(apply_no_new_privs);
    }

    let start = Instant::now();
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
            let duration_ms = start.elapsed().as_millis() as u64;
            emit_exec_audit(
                device_id,
                auth,
                "spawn_error",
                &argv0,
                &cmd_sha256,
                None,
                duration_ms,
                0,
                0,
                false,
            );
            return NodeRpcResult::Error {
                code: NodeErrorCode::Failed,
                message: format!("failed to spawn command: {e}"),
            };
        }
    };

    let stdout_pipe = child.stdout.take();
    let stderr_pipe = child.stderr.take();

    let mut out_task = tokio::spawn(async move {
        match stdout_pipe {
            Some(r) => read_bounded(r, max_bytes).await,
            None => (Vec::new(), false),
        }
    });
    let mut err_task = tokio::spawn(async move {
        match stderr_pipe {
            Some(r) => read_bounded(r, max_bytes).await,
            None => (Vec::new(), false),
        }
    });

    // Keep `child` owned outside the timed future so that on timeout `child`
    // has NOT been dropped or reaped before we signal its process group.
    let timed = tokio::time::timeout(effective_timeout, async {
        let (out_res, err_res) = tokio::join!(&mut out_task, &mut err_task);
        let status = child.wait().await;
        (
            out_res.unwrap_or_default(),
            err_res.unwrap_or_default(),
            status,
        )
    })
    .await;

    match timed {
        Ok(((stdout_buf, out_trunc), (stderr_buf, err_trunc), status_res)) => {
            let duration_ms = start.elapsed().as_millis() as u64;
            let truncated = out_trunc || err_trunc;
            let stdout = String::from_utf8_lossy(&stdout_buf).into_owned();
            let stderr = String::from_utf8_lossy(&stderr_buf).into_owned();
            let stdout_bytes = stdout.len();
            let stderr_bytes = stderr.len();
            match status_res {
                Ok(status) => {
                    let exit_code = status.code();
                    let outcome = if status.success() {
                        "ok"
                    } else {
                        "nonzero_exit"
                    };
                    emit_exec_audit(
                        device_id,
                        auth,
                        outcome,
                        &argv0,
                        &cmd_sha256,
                        exit_code,
                        duration_ms,
                        stdout_bytes,
                        stderr_bytes,
                        truncated,
                    );
                    NodeRpcResult::ExecOutput {
                        exit_code,
                        stdout,
                        stderr,
                        truncated,
                        duration_ms,
                    }
                }
                Err(e) => {
                    emit_exec_audit(
                        device_id,
                        auth,
                        "wait_error",
                        &argv0,
                        &cmd_sha256,
                        None,
                        duration_ms,
                        stdout_bytes,
                        stderr_bytes,
                        truncated,
                    );
                    NodeRpcResult::Error {
                        code: NodeErrorCode::Failed,
                        message: format!("failed waiting for command: {e}"),
                    }
                }
            }
        }
        Err(_) => {
            let duration_ms = start.elapsed().as_millis() as u64;
            // Kill the entire process group FIRST while `child` is still alive
            // and unreaped (preventing PID reuse), guarding against `pgid <= 1`
            // and our own process group.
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
            out_task.abort();
            err_task.abort();
            emit_exec_audit(
                device_id,
                auth,
                "timeout",
                &argv0,
                &cmd_sha256,
                None,
                duration_ms,
                0,
                0,
                false,
            );
            NodeRpcResult::Error {
                code: NodeErrorCode::Timeout,
                message: format!("command timed out after {}s", effective_timeout.as_secs()),
            }
        }
    }
}

async fn read_bounded<R: AsyncRead + Unpin>(mut reader: R, max_bytes: usize) -> (Vec<u8>, bool) {
    let mut kept = Vec::new();
    let mut truncated = false;
    let mut chunk = [0u8; 8192];
    loop {
        match reader.read(&mut chunk).await {
            Ok(0) | Err(_) => break,
            Ok(n) => {
                if kept.len() < max_bytes {
                    let room = max_bytes - kept.len();
                    let take = n.min(room);
                    kept.extend_from_slice(&chunk[..take]);
                    if take < n {
                        truncated = true;
                    }
                } else {
                    truncated = true;
                }
            }
        }
    }
    (kept, truncated)
}

fn actor_label(actor: Actor) -> &'static str {
    match actor {
        Actor::Human => "human",
        Actor::Automated => "automated",
    }
}

/// Emit a strictly metadata-only local audit log entry (`SEC-10`).
/// Never logs command arguments, full command strings, stdout, or stderr.
#[allow(clippy::too_many_arguments)]
fn emit_exec_audit(
    device_id: &str,
    auth: &NodeExecAuth,
    outcome: &str,
    argv0: &str,
    cmd_sha256: &str,
    exit_code: Option<i32>,
    duration_ms: u64,
    stdout_bytes: usize,
    stderr_bytes: usize,
    truncated: bool,
) {
    tracing::info!(
        target: "hey_computer::audit",
        event_type = "node.exec",
        device_id = %device_id,
        turn_id = auth.turn_id,
        conversation_id = auth.conversation_id,
        actor = actor_label(auth.actor),
        lane = auth.lane.as_str(),
        outcome = outcome,
        argv0 = %argv0,
        cmd_sha256 = %cmd_sha256,
        exit_code = ?exit_code,
        duration_ms = duration_ms,
        stdout_bytes = stdout_bytes,
        stderr_bytes = stderr_bytes,
        truncated = truncated,
        "node exec audit"
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn human_auth() -> NodeExecAuth {
        NodeExecAuth {
            turn_id: 42,
            conversation_id: 7,
            actor: Actor::Human,
            lane: Lane::Thread,
        }
    }

    #[tokio::test]
    async fn enforces_sec4_sec5_disabled_timeout_truncation_and_no_new_privs() {
        let cfg = NodeConfig {
            exec_timeout_secs: 2,
            exec_max_output_bytes: 4096,
            ..NodeConfig::default()
        };
        let policy = Policy::new(&["sudo".to_string()]);

        // SEC-4: Automated actor refused even with Thread lane.
        let automated = NodeExecAuth {
            actor: Actor::Automated,
            ..human_auth()
        };
        match execute_node_command("echo nope", None, None, &automated, &cfg, &policy, "dev-1")
            .await
        {
            NodeRpcResult::Error { code, .. } => assert_eq!(code, NodeErrorCode::UnauthorizedLane),
            other => panic!("expected UnauthorizedLane, got {other:?}"),
        }

        // SEC-4: Restricted lane refused even with Human actor.
        let restricted = NodeExecAuth {
            lane: Lane::Restricted,
            ..human_auth()
        };
        match execute_node_command("echo nope", None, None, &restricted, &cfg, &policy, "dev-1")
            .await
        {
            NodeRpcResult::Error { code, .. } => assert_eq!(code, NodeErrorCode::UnauthorizedLane),
            other => panic!("expected UnauthorizedLane, got {other:?}"),
        }

        // SEC-4: zero turn_id refused.
        let zero_turn = NodeExecAuth {
            turn_id: 0,
            ..human_auth()
        };
        match execute_node_command("echo nope", None, None, &zero_turn, &cfg, &policy, "dev-1")
            .await
        {
            NodeRpcResult::Error { code, .. } => assert_eq!(code, NodeErrorCode::UnauthorizedLane),
            other => panic!("expected UnauthorizedLane, got {other:?}"),
        }

        // The server's agent writes `~`, not knowing where the home is. A build
        // sandbox has none.
        if let Some(home) = dirs::home_dir().and_then(|h| h.canonicalize().ok()) {
            match execute_node_command("pwd -P", Some("~"), None, &human_auth(), &cfg, &policy, "d")
                .await
            {
                NodeRpcResult::ExecOutput { stdout, .. } => {
                    assert_eq!(PathBuf::from(stdout.trim()), home);
                }
                other => panic!("expected the home directory, got {other:?}"),
            }
        }

        // SEC-5: deny list refused.
        match execute_node_command("sudo id", None, None, &human_auth(), &cfg, &policy, "dev-1")
            .await
        {
            NodeRpcResult::Error { code, .. } => assert_eq!(code, NodeErrorCode::DeniedCommand),
            other => panic!("expected DeniedCommand, got {other:?}"),
        }

        // Disabled exec refused.
        let mut disabled = cfg.clone();
        disabled.allow_exec = false;
        match execute_node_command(
            "echo ok",
            None,
            None,
            &human_auth(),
            &disabled,
            &policy,
            "dev-1",
        )
        .await
        {
            NodeRpcResult::Error { code, .. } => {
                assert_eq!(code, NodeErrorCode::UnsupportedCapability)
            }
            other => panic!("expected UnsupportedCapability, got {other:?}"),
        }

        // Timeout enforced & process group killed.
        match execute_node_command(
            "sleep 30",
            None,
            Some(1),
            &human_auth(),
            &cfg,
            &policy,
            "dev-1",
        )
        .await
        {
            NodeRpcResult::Error { code, .. } => assert_eq!(code, NodeErrorCode::Timeout),
            other => panic!("expected Timeout, got {other:?}"),
        }

        // Output truncation enforced.
        match execute_node_command(
            "head -c 10000 /dev/zero | tr '\\0' 'a'",
            None,
            Some(5),
            &human_auth(),
            &cfg,
            &policy,
            "dev-1",
        )
        .await
        {
            NodeRpcResult::ExecOutput {
                exit_code,
                stdout,
                truncated,
                ..
            } => {
                assert_eq!(exit_code, Some(0));
                assert!(truncated);
                assert_eq!(stdout.len(), cfg.exec_max_output_bytes);
            }
            other => panic!("expected truncated ExecOutput, got {other:?}"),
        }

        // Linux PR_SET_NO_NEW_PRIVS inherited by executed child process.
        #[cfg(target_os = "linux")]
        match execute_node_command(
            "grep NoNewPrivs /proc/self/status",
            None,
            Some(5),
            &human_auth(),
            &cfg,
            &policy,
            "dev-1",
        )
        .await
        {
            NodeRpcResult::ExecOutput {
                exit_code, stdout, ..
            } => {
                assert_eq!(exit_code, Some(0));
                assert!(
                    stdout.contains("NoNewPrivs:\t1"),
                    "expected NoNewPrivs: 1, got {stdout:?}"
                );
            }
            other => panic!("expected ExecOutput, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn empty_deny_list_still_enforces_mandatory_sec5_floor_and_kills_grandchild_on_timeout() {
        let cfg = NodeConfig {
            exec_timeout_secs: 2,
            exec_max_output_bytes: 4096,
            ..NodeConfig::default()
        };
        let empty_policy = Policy::new(&[]);

        for cmd in [
            "sudo id",
            "! sudo id",
            "if true; then sudo id; fi",
            "while true; do sudo id; done",
            "eval \"sudo id\"",
            "nixos-rebuild switch",
            "rebuild",
        ] {
            match execute_node_command(
                cmd,
                None,
                Some(2),
                &human_auth(),
                &cfg,
                &empty_policy,
                "dev-1",
            )
            .await
            {
                NodeRpcResult::Error { code, .. } => {
                    assert_eq!(code, NodeErrorCode::DeniedCommand, "cmd: {cmd}");
                }
                other => panic!("expected DeniedCommand for `{cmd}`, got {other:?}"),
            }
        }

        // Spawn a background grandchild (`sleep 30 & wait`) and verify timeout kills
        // the grandchild process group as well as the shell.
        let pid_file = std::env::temp_dir().join(format!(
            "hc-exec-grandchild-{}-{}.pid",
            std::process::id(),
            rand::random::<u64>()
        ));
        let _ = std::fs::remove_file(&pid_file);
        let cmd = format!("sleep 30 & echo $! > {}; wait", pid_file.display());
        match execute_node_command(
            &cmd,
            None,
            Some(1),
            &human_auth(),
            &cfg,
            &empty_policy,
            "dev-1",
        )
        .await
        {
            NodeRpcResult::Error { code, .. } => assert_eq!(code, NodeErrorCode::Timeout),
            other => panic!("expected Timeout, got {other:?}"),
        }

        let grandchild_pid: i32 = std::fs::read_to_string(&pid_file)
            .expect("grandchild pid file should have been written")
            .trim()
            .parse()
            .expect("valid grandchild pid");
        let _ = std::fs::remove_file(&pid_file);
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
        assert!(
            dead,
            "grandchild pid {grandchild_pid} survived process-group timeout kill"
        );
    }
}
