//! Pairing & credential-setup job manager for the dashboard Connections view:
//! - Headless `agy login --no-browser` start + pasted code submit
//! - Atomic `0600` Claude OAuth token persistence
//! - WhatsApp (`baileys-reader --pair-only --json-qr`) & Signal (`signal-cli link`)
//!   QR pairing with `.pairing.lock`, single-job enforcement, 120s hard timeout,
//!   process-group kill-on-cancel/drop, and live SSE streaming
//! - Tablet pairing code generation via configured `tablet_pairing_cmd`
//!
//! Security invariants:
//! - Never modifies `hey-computer-bridge.sock` (`SEC-9` read-only bridge).
//! - Never logs tokens, pasted auth codes, or tablet pairing codes (`SEC-10`).

use std::collections::HashMap;
use std::fs;
use std::os::unix::fs::FileTypeExt;
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::http::StatusCode;
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixStream;
use tokio::process::{ChildStdin, Command};
use tokio::sync::{broadcast, oneshot, watch};
use uuid::Uuid;

use crate::bridge::config::{BridgeConfig, PairingLockGuard, ensure_private_dir};
use crate::bridge::protocol::Platform;
use crate::daemon::DaemonServices;
use crate::lines::{self, Line};
use crate::protocol::DashboardEvent;
use crate::server::health::{force_kill_process_group, kill_process_group};
use crate::server::oauth::{atomic_write_0600, wipe_bytes, wipe_string};
use crate::store::{self, AuditOutcome, NewAuditEvent};

const DEFAULT_PAIRING_TIMEOUT: Duration = Duration::from_secs(120);
const AGY_URL_WAIT_TIMEOUT: Duration = Duration::from_secs(15);
const AGY_FINISH_TIMEOUT: Duration = Duration::from_secs(30);
const CANCEL_WAIT_TIMEOUT: Duration = Duration::from_secs(3);
const TABLET_CODE_TIMEOUT: Duration = Duration::from_secs(10);
const TABLET_REGISTER_TIMEOUT: Duration = Duration::from_secs(15);
const VPN_LOGIN_TIMEOUT: Duration = Duration::from_secs(15);
const MAX_SECRET_INPUT_BYTES: usize = 4096;
const MAX_SPOTIFY_CREDENTIALS_BYTES: usize = 16 * 1024;
const MAX_HELPER_LINE_BYTES: usize = 8192;
const MAX_VPN_REPLY_BYTES: usize = 8192;
const MAX_VPN_URL_BYTES: usize = 4096;

/// Structured Server-Sent Event emitted during WhatsApp/Signal QR pairing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum PairEvent {
    Started { platform: String },
    Qr { data: String },
    Paired { detail: String },
    Error { message: String },
    Cancelled,
    Timeout,
}

impl PairEvent {
    pub fn is_terminal(&self) -> bool {
        matches!(
            self,
            Self::Paired { .. } | Self::Error { .. } | Self::Cancelled | Self::Timeout
        )
    }

    pub fn event_name(&self) -> &'static str {
        match self {
            Self::Started { .. } => "started",
            Self::Qr { .. } => "qr",
            Self::Paired { .. } => "paired",
            Self::Error { .. } => "error",
            Self::Cancelled => "cancelled",
            Self::Timeout => "timeout",
        }
    }
}

struct ActiveQrJob {
    job_id: String,
    tx: broadcast::Sender<PairEvent>,
    latest_snapshot: Arc<Mutex<Option<PairEvent>>>,
    cancel_tx: Option<oneshot::Sender<()>>,
    child_pid: Arc<Mutex<Option<u32>>>,
    done_rx: watch::Receiver<bool>,
}

impl Drop for ActiveQrJob {
    fn drop(&mut self) {
        if let Some(tx) = self.cancel_tx.take() {
            let _ = tx.send(());
        }
        if let Ok(guard) = self.child_pid.lock()
            && let Some(pid) = *guard
        {
            kill_process_group(pid);
        }
    }
}

struct ActiveAgyLoginJob {
    job_id: String,
    stdin: Option<ChildStdin>,
    done_rx: Option<oneshot::Receiver<Result<(), String>>>,
    cancel_tx: Option<oneshot::Sender<()>>,
    child_pid: Arc<Mutex<Option<u32>>>,
    cleanup_done_rx: watch::Receiver<bool>,
}

impl Drop for ActiveAgyLoginJob {
    fn drop(&mut self) {
        if let Some(tx) = self.cancel_tx.take() {
            let _ = tx.send(());
        }
        if let Ok(guard) = self.child_pid.lock()
            && let Some(pid) = *guard
        {
            kill_process_group(pid);
        }
    }
}

enum AgyJobSlot {
    Empty,
    Starting {
        job_id: String,
        cancel_tx: Option<oneshot::Sender<()>>,
        cleanup_done_rx: watch::Receiver<bool>,
    },
    Active(ActiveAgyLoginJob),
}

struct AgyStartGuard {
    slot: Arc<Mutex<AgyJobSlot>>,
    job_id: String,
    cleanup_done_tx: Option<watch::Sender<bool>>,
    armed: bool,
}

impl AgyStartGuard {
    fn disarm(&mut self) -> Option<watch::Sender<bool>> {
        self.armed = false;
        self.cleanup_done_tx.take()
    }
}

impl Drop for AgyStartGuard {
    fn drop(&mut self) {
        if !self.armed {
            return;
        }
        if let Ok(mut guard) = self.slot.lock()
            && matches!(&*guard, AgyJobSlot::Starting { job_id, .. } if *job_id == self.job_id)
        {
            *guard = AgyJobSlot::Empty;
        }
        if let Some(tx) = self.cleanup_done_tx.take() {
            let _ = tx.send(true);
        }
    }
}

struct AtomicFlagGuard {
    flag: Arc<AtomicBool>,
}

impl Drop for AtomicFlagGuard {
    fn drop(&mut self) {
        self.flag.store(false, Ordering::Release);
    }
}

/// Coordinates single-active pairing and headless login subprocesses.
pub struct PairingManager {
    timeout_ms: AtomicU64,
    qr_jobs: Arc<Mutex<HashMap<Platform, ActiveQrJob>>>,
    agy_job: Arc<Mutex<AgyJobSlot>>,
    vpn_login_in_flight: Arc<AtomicBool>,
}

impl Default for PairingManager {
    fn default() -> Self {
        Self::new()
    }
}

struct ChildProcessGroupGuard {
    child: tokio::process::Child,
    pid: Arc<Mutex<Option<u32>>>,
}

impl ChildProcessGroupGuard {
    fn new(child: tokio::process::Child) -> Self {
        let pid = Arc::new(Mutex::new(child.id()));
        Self { child, pid }
    }

    fn clear_pid(&self) {
        if let Ok(mut guard) = self.pid.lock() {
            *guard = None;
        }
    }

    async fn terminate(&mut self) {
        terminate_child(&mut self.child, &self.pid).await;
    }
}

impl Drop for ChildProcessGroupGuard {
    fn drop(&mut self) {
        if let Ok(mut guard) = self.pid.lock()
            && let Some(pid) = guard.take()
        {
            kill_process_group(pid);
            force_kill_process_group(pid);
        }
    }
}

impl PairingManager {
    pub fn new() -> Self {
        Self {
            timeout_ms: AtomicU64::new(DEFAULT_PAIRING_TIMEOUT.as_millis() as u64),
            qr_jobs: Arc::new(Mutex::new(HashMap::new())),
            agy_job: Arc::new(Mutex::new(AgyJobSlot::Empty)),
            vpn_login_in_flight: Arc::new(AtomicBool::new(false)),
        }
    }

    /// Override the hard subprocess timeout (for deterministic tests).
    #[doc(hidden)]
    pub fn set_timeout(&self, timeout: Duration) {
        self.timeout_ms
            .store(timeout.as_millis().max(50) as u64, Ordering::Relaxed);
    }

    fn current_timeout(&self) -> Duration {
        Duration::from_millis(self.timeout_ms.load(Ordering::Relaxed))
    }

    /// Cancel and cleanly terminate any running pairing or login jobs,
    /// awaiting cleanup completion (bounded) so `.pairing.lock` files are
    /// removed cleanly before shutdown.
    pub async fn cancel_all(&self) {
        let mut waiters: Vec<watch::Receiver<bool>> = Vec::new();
        let mut qr_cancels = Vec::new();
        if let Ok(mut map) = self.qr_jobs.lock() {
            for job in map.values_mut() {
                if let Some(tx) = job.cancel_tx.take() {
                    qr_cancels.push(tx);
                }
                waiters.push(job.done_rx.clone());
            }
        }
        for tx in qr_cancels {
            let _ = tx.send(());
        }
        if let Ok(mut agy) = self.agy_job.lock() {
            match &mut *agy {
                AgyJobSlot::Empty => {}
                AgyJobSlot::Starting {
                    cancel_tx,
                    cleanup_done_rx,
                    ..
                } => {
                    if let Some(tx) = cancel_tx.take() {
                        let _ = tx.send(());
                    }
                    waiters.push(cleanup_done_rx.clone());
                }
                AgyJobSlot::Active(job) => {
                    if let Some(tx) = job.cancel_tx.take() {
                        let _ = tx.send(());
                    }
                    waiters.push(job.cleanup_done_rx.clone());
                }
            }
        }
        let _ = tokio::time::timeout(CANCEL_WAIT_TIMEOUT, async move {
            for mut rx in waiters {
                let _ = rx.wait_for(|&done| done).await;
            }
        })
        .await;
    }

    /// Start a WhatsApp (`baileys-reader --pair-only --json-qr`) or Signal
    /// (`signal-cli --config <dir> link -n <name>`) QR pairing job.
    pub(crate) async fn start_platform_pair(
        &self,
        svc: &DaemonServices,
        platform: Platform,
    ) -> std::result::Result<String, (StatusCode, String)> {
        let dir = resolve_platform_dir(svc, platform).map_err(|e| {
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                format!("failed to resolve pairing directory: {e:#}"),
            )
        })?;
        ensure_private_dir(&dir).map_err(|e| {
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                format!("failed to prepare private pairing directory: {e:#}"),
            )
        })?;

        let job_id = Uuid::new_v4().to_string();
        let (tx, _) = broadcast::channel::<PairEvent>(32);
        let latest_snapshot: Arc<Mutex<Option<PairEvent>>> =
            Arc::new(Mutex::new(Some(PairEvent::Started {
                platform: platform.as_str().to_string(),
            })));
        let (cancel_tx, mut cancel_rx) = oneshot::channel::<()>();
        let (done_tx, done_rx) = watch::channel(false);
        let child_pid: Arc<Mutex<Option<u32>>> = Arc::new(Mutex::new(None));

        {
            let mut map = self.qr_jobs.lock().map_err(|_| {
                (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "pairing state lock poisoned".to_string(),
                )
            })?;
            if map.contains_key(&platform) {
                return Err((
                    StatusCode::CONFLICT,
                    format!("{platform} pairing is already in progress"),
                ));
            }
            map.insert(
                platform,
                ActiveQrJob {
                    job_id: job_id.clone(),
                    tx: tx.clone(),
                    latest_snapshot: Arc::clone(&latest_snapshot),
                    cancel_tx: Some(cancel_tx),
                    child_pid: Arc::clone(&child_pid),
                    done_rx,
                },
            );
        }

        // Acquire `.pairing.lock` BEFORE spawning the pairing binary so any
        // running `hey-computer-bridge` daemon yields cleanly.
        let lock_guard = PairingLockGuard::acquire(&dir);

        let mut cmd = match platform {
            Platform::Whatsapp => {
                let mut c = Command::new(&svc.config.server.integrations.baileys_reader_bin);
                c.arg("--session")
                    .arg(&dir)
                    .arg("--pair-only")
                    .arg("--json-qr");
                c
            }
            Platform::Signal => {
                let mut c = Command::new(&svc.config.server.integrations.signal_cli_bin);
                c.arg("--config")
                    .arg(&dir)
                    .arg("link")
                    .arg("-n")
                    .arg(&svc.config.server.integrations.signal_device_name);
                c
            }
        };
        cmd.stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        // SAFETY: setpgid(0, 0) is async-signal-safe and places the child into its own process group.
        unsafe {
            cmd.pre_exec(|| {
                libc::setpgid(0, 0);
                Ok(())
            });
        }

        let mut child = match cmd.spawn() {
            Ok(c) => c,
            Err(e) => {
                drop(lock_guard);
                if let Ok(mut map) = self.qr_jobs.lock()
                    && map.get(&platform).is_some_and(|j| j.job_id == job_id)
                {
                    map.remove(&platform);
                }
                let _ = done_tx.send(true);
                return Err((
                    StatusCode::SERVICE_UNAVAILABLE,
                    format!("failed to start {platform} pairing helper: {e}"),
                ));
            }
        };

        if let Some(pid) = child.id()
            && let Ok(mut guard) = child_pid.lock()
        {
            *guard = Some(pid);
        }

        let qr_jobs = Arc::clone(&self.qr_jobs);
        let svc_c = svc.clone();
        let timeout = self.current_timeout();
        let job_id_task = job_id.clone();

        tokio::spawn(async move {
            let lock_guard = lock_guard;
            let stdout = child.stdout.take();
            let stderr = child.stderr.take();
            let (line_tx, mut line_rx) = tokio::sync::mpsc::channel::<String>(64);

            if let Some(out) = stdout {
                let ltx = line_tx.clone();
                tokio::spawn(async move {
                    let mut reader = BufReader::new(out);
                    loop {
                        match lines::read(&mut reader, MAX_HELPER_LINE_BYTES).await {
                            Ok(Line::Text(line)) => {
                                if ltx.send(line).await.is_err() {
                                    break;
                                }
                            }
                            Ok(Line::TooLong(_) | Line::NotUtf8) => continue,
                            Ok(Line::Eof) | Err(_) => break,
                        }
                    }
                });
            }
            if let Some(err) = stderr {
                let ltx = line_tx.clone();
                tokio::spawn(async move {
                    let mut reader = BufReader::new(err);
                    loop {
                        match lines::read(&mut reader, MAX_HELPER_LINE_BYTES).await {
                            Ok(Line::Text(line)) => {
                                if ltx.send(line).await.is_err() {
                                    break;
                                }
                            }
                            Ok(Line::TooLong(_) | Line::NotUtf8) => continue,
                            Ok(Line::Eof) | Err(_) => break,
                        }
                    }
                });
            }
            drop(line_tx);

            let publish = |ev: PairEvent| {
                if let Ok(mut snap) = latest_snapshot.lock() {
                    *snap = Some(ev.clone());
                }
                let _ = tx.send(ev);
            };

            let mut paired_emitted = false;
            let deadline = tokio::time::sleep(timeout);
            tokio::pin!(deadline);

            let final_event = loop {
                tokio::select! {
                    _ = &mut cancel_rx => {
                        terminate_child(&mut child, &child_pid).await;
                        break PairEvent::Cancelled;
                    }
                    _ = &mut deadline => {
                        terminate_child(&mut child, &child_pid).await;
                        break PairEvent::Timeout;
                    }
                    maybe_line = line_rx.recv() => {
                        match maybe_line {
                            Some(line) => {
                                if let Some(ev) = parse_pairing_output_line(platform, &line) {
                                    if matches!(ev, PairEvent::Paired { .. }) {
                                        paired_emitted = true;
                                    }
                                    publish(ev);
                                }
                            }
                            None => {
                                // Streams closed; await exit status and immediately clear child_pid
                                // so Drop never signals an already-reaped PID.
                                let status = child.wait().await;
                                if let Ok(mut guard) = child_pid.lock() {
                                    *guard = None;
                                }
                                break match status {
                                    Ok(st) if st.success() => PairEvent::Paired {
                                        detail: format!("{platform} linked successfully"),
                                    },
                                    Ok(_) if paired_emitted => PairEvent::Paired {
                                        detail: format!("{platform} linked successfully"),
                                    },
                                    Ok(_) => PairEvent::Error {
                                        message: format!("{platform} pairing process exited with error"),
                                    },
                                    Err(_) => PairEvent::Error {
                                        message: format!("{platform} pairing process failed"),
                                    },
                                };
                            }
                        }
                    }
                }
            };

            if matches!(final_event, PairEvent::Paired { .. }) {
                svc_c.health_cache.invalidate();
                let _ = svc_c
                    .dashboard_events_tx
                    .send(DashboardEvent::HealthChanged);
                let _ = svc_c
                    .store
                    .append_audit_event(NewAuditEvent {
                        created_at: store::unix_timestamp_ms(),
                        actor: "webauthn".to_string(),
                        device_id: None,
                        turn_id: None,
                        event_type: "pairing_complete".to_string(),
                        summary: format!("{platform} linked via dashboard"),
                        outcome: AuditOutcome::Ok,
                        meta: serde_json::json!({ "platform": platform.as_str() }),
                    })
                    .await;
            }

            if !paired_emitted || !matches!(final_event, PairEvent::Paired { .. }) {
                publish(final_event);
            }

            // Release `.pairing.lock` BEFORE freeing the `qr_jobs` slot and
            // waking any awaiting `cancel_pair` so a subsequent restart cannot
            // have its fresh `.pairing.lock` clobbered by this task.
            drop(lock_guard);
            if let Ok(mut map) = qr_jobs.lock()
                && map.get(&platform).is_some_and(|j| j.job_id == job_id_task)
            {
                map.remove(&platform);
            }
            let _ = done_tx.send(true);
        });

        Ok(job_id)
    }

    /// Subscribe to the live SSE event stream for an active WhatsApp or Signal pair job.
    pub fn subscribe_pair_stream(
        &self,
        platform: Platform,
    ) -> Option<(Option<PairEvent>, broadcast::Receiver<PairEvent>)> {
        let map = self.qr_jobs.lock().ok()?;
        let job = map.get(&platform)?;
        let snapshot = job.latest_snapshot.lock().ok().and_then(|g| g.clone());
        Some((snapshot, job.tx.subscribe()))
    }

    /// Cancel an active WhatsApp or Signal pair job, signaling termination and
    /// awaiting full cleanup (child reap + `.pairing.lock` removal + slot free)
    /// within a bounded timeout before returning.
    pub async fn cancel_pair(&self, platform: Platform) -> bool {
        let maybe_wait = {
            let Ok(mut map) = self.qr_jobs.lock() else {
                return false;
            };
            map.get_mut(&platform).map(|job| {
                let cancel_tx = job.cancel_tx.take();
                let done_rx = job.done_rx.clone();
                (cancel_tx, done_rx)
            })
        };
        let Some((cancel_tx, mut done_rx)) = maybe_wait else {
            return false;
        };
        if let Some(tx) = cancel_tx {
            let _ = tx.send(());
        }
        let _ = tokio::time::timeout(CANCEL_WAIT_TIMEOUT, done_rx.wait_for(|&done| done)).await;
        true
    }

    /// Spawn headless `agy login --no-browser` and return the authorization URL.
    ///
    /// Atomically reserves `AgyJobSlot::Starting` before spawning the subprocess
    /// (guarded by an RAII rollback guard) so concurrent calls can never spawn
    /// multiple `agy login` processes.
    pub(crate) async fn start_agy_login(
        &self,
        svc: &DaemonServices,
    ) -> std::result::Result<StartAgyLoginResponse, (StatusCode, String)> {
        let job_id = Uuid::new_v4().to_string();
        let (start_cancel_tx, mut start_cancel_rx) = oneshot::channel::<()>();
        let (cleanup_done_tx, cleanup_done_rx) = watch::channel(false);

        {
            let mut guard = self.agy_job.lock().map_err(|_| {
                (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "agy login state lock poisoned".to_string(),
                )
            })?;
            if !matches!(*guard, AgyJobSlot::Empty) {
                return Err((
                    StatusCode::CONFLICT,
                    "an agy login flow is already active".to_string(),
                ));
            }
            *guard = AgyJobSlot::Starting {
                job_id: job_id.clone(),
                cancel_tx: Some(start_cancel_tx),
                cleanup_done_rx: cleanup_done_rx.clone(),
            };
        }

        let mut start_guard = AgyStartGuard {
            slot: Arc::clone(&self.agy_job),
            job_id: job_id.clone(),
            cleanup_done_tx: Some(cleanup_done_tx),
            armed: true,
        };

        let cmd_vec = if !svc.config.server.integrations.agy_login_cmd.is_empty() {
            svc.config.server.integrations.agy_login_cmd.clone()
        } else {
            vec![
                "agy".to_string(),
                "login".to_string(),
                "--no-browser".to_string(),
            ]
        };
        let (bin, args) = cmd_vec.split_first().ok_or_else(|| {
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                "agy login command is empty".to_string(),
            )
        })?;

        let mut cmd = Command::new(bin);
        cmd.args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        if let Some(ref dbus_addr) = svc.config.server.integrations.agy_dbus_addr
            && !dbus_addr.trim().is_empty()
        {
            cmd.env("DBUS_SESSION_BUS_ADDRESS", dbus_addr.trim());
        }
        // SAFETY: setpgid(0, 0) is async-signal-safe and isolates the login helper.
        unsafe {
            cmd.pre_exec(|| {
                libc::setpgid(0, 0);
                Ok(())
            });
        }

        let mut child = cmd.spawn().map_err(|e| {
            (
                StatusCode::SERVICE_UNAVAILABLE,
                format!("failed to start agy login: {e}"),
            )
        })?;
        let child_pid: Arc<Mutex<Option<u32>>> = Arc::new(Mutex::new(child.id()));
        let stdin = child.stdin.take();
        let stdout = child.stdout.take();
        let stderr = child.stderr.take();

        let (url_tx, mut url_rx) = tokio::sync::mpsc::channel::<String>(16);
        if let Some(out) = stdout {
            let utx = url_tx.clone();
            tokio::spawn(async move {
                let mut reader = BufReader::new(out);
                loop {
                    match lines::read(&mut reader, MAX_HELPER_LINE_BYTES).await {
                        Ok(Line::Text(line)) => {
                            if let Some(url) = extract_auth_url(&line) {
                                let _ = utx.send(url).await;
                            }
                        }
                        Ok(Line::TooLong(_) | Line::NotUtf8) => continue,
                        Ok(Line::Eof) | Err(_) => break,
                    }
                }
            });
        }
        if let Some(err) = stderr {
            let utx = url_tx.clone();
            tokio::spawn(async move {
                let mut reader = BufReader::new(err);
                loop {
                    match lines::read(&mut reader, MAX_HELPER_LINE_BYTES).await {
                        Ok(Line::Text(line)) => {
                            if let Some(url) = extract_auth_url(&line) {
                                let _ = utx.send(url).await;
                            }
                        }
                        Ok(Line::TooLong(_) | Line::NotUtf8) => continue,
                        Ok(Line::Eof) | Err(_) => break,
                    }
                }
            });
        }
        drop(url_tx);

        let authorize_url = tokio::select! {
            _ = &mut start_cancel_rx => {
                terminate_child(&mut child, &child_pid).await;
                return Err((
                    StatusCode::CONFLICT,
                    "agy login was cancelled while starting".to_string(),
                ));
            }
            res = tokio::time::timeout(AGY_URL_WAIT_TIMEOUT, url_rx.recv()) => {
                res.ok().flatten()
            }
        };

        let Some(authorize_url) = authorize_url else {
            terminate_child(&mut child, &child_pid).await;
            return Err((
                StatusCode::BAD_GATEWAY,
                "agy login did not emit an authorization URL within timeout".to_string(),
            ));
        };

        let (cancel_tx, mut cancel_rx) = oneshot::channel::<()>();
        let (done_tx, done_rx) = oneshot::channel::<Result<(), String>>();

        // Atomically transition Starting -> Active while checking we weren't cancelled.
        let transition_res = {
            let mut guard = self.agy_job.lock().map_err(|_| {
                (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "agy login state lock poisoned".to_string(),
                )
            })?;
            let still_ours = matches!(
                &*guard,
                AgyJobSlot::Starting { job_id: jid, .. } if *jid == job_id
            );
            if !still_ours || start_cancel_rx.try_recv().is_ok() {
                None
            } else {
                *guard = AgyJobSlot::Active(ActiveAgyLoginJob {
                    job_id: job_id.clone(),
                    stdin,
                    done_rx: Some(done_rx),
                    cancel_tx: Some(cancel_tx),
                    child_pid: Arc::clone(&child_pid),
                    cleanup_done_rx,
                });
                Some(start_guard.disarm())
            }
        };
        let Some(cleanup_done_tx) = transition_res else {
            terminate_child(&mut child, &child_pid).await;
            return Err((
                StatusCode::CONFLICT,
                "agy login was cancelled while starting".to_string(),
            ));
        };

        let agy_job_map = Arc::clone(&self.agy_job);
        let child_pid_task = Arc::clone(&child_pid);
        let job_id_task = job_id.clone();
        let timeout = self.current_timeout();

        tokio::spawn(async move {
            let res = tokio::select! {
                _ = &mut cancel_rx => {
                    terminate_child(&mut child, &child_pid_task).await;
                    Err("agy login cancelled".to_string())
                }
                _ = tokio::time::sleep(timeout) => {
                    terminate_child(&mut child, &child_pid_task).await;
                    Err("agy login timed out".to_string())
                }
                status = child.wait() => {
                    if let Ok(mut guard) = child_pid_task.lock() {
                        *guard = None;
                    }
                    match status {
                        Ok(st) if st.success() => Ok(()),
                        Ok(st) => Err(format!("agy login exited with status {}", st.code().unwrap_or(-1))),
                        Err(_) => Err("agy login process failed".to_string()),
                    }
                }
            };
            let _ = done_tx.send(res);
            if let Ok(mut guard) = agy_job_map.lock()
                && matches!(&*guard, AgyJobSlot::Active(j) if j.job_id == job_id_task)
            {
                *guard = AgyJobSlot::Empty;
            }
            if let Some(tx) = cleanup_done_tx {
                let _ = tx.send(true);
            }
        });

        Ok(StartAgyLoginResponse {
            job_id,
            authorize_url,
        })
    }

    /// Cancel an active or starting headless `agy login` subprocess and await
    /// cleanup (bounded) so the slot is immediately reusable.
    pub async fn cancel_agy_login(&self) -> bool {
        let maybe_wait = {
            let Ok(mut guard) = self.agy_job.lock() else {
                return false;
            };
            match &mut *guard {
                AgyJobSlot::Empty => None,
                AgyJobSlot::Starting {
                    cancel_tx,
                    cleanup_done_rx,
                    ..
                } => Some((cancel_tx.take(), cleanup_done_rx.clone())),
                AgyJobSlot::Active(job) => {
                    Some((job.cancel_tx.take(), job.cleanup_done_rx.clone()))
                }
            }
        };
        let Some((cancel_tx, mut done_rx)) = maybe_wait else {
            return false;
        };
        if let Some(tx) = cancel_tx {
            let _ = tx.send(());
        }
        let _ = tokio::time::timeout(CANCEL_WAIT_TIMEOUT, done_rx.wait_for(|&done| done)).await;
        true
    }

    /// Pipe the user-pasted authorization code to the active `agy login` stdin
    /// once, wipe the code buffer, await completion, and refresh health.
    pub(crate) async fn submit_agy_code(
        &self,
        svc: &DaemonServices,
        mut code: String,
    ) -> std::result::Result<(), (StatusCode, String)> {
        let trimmed = code.trim();
        if trimmed.is_empty()
            || trimmed.len() > MAX_SECRET_INPUT_BYTES
            || trimmed.chars().any(char::is_control)
        {
            wipe_string(&mut code);
            return Err((
                StatusCode::BAD_REQUEST,
                "authorization code must be 1..=4096 printable characters".to_string(),
            ));
        }

        let (mut stdin, done_rx, mut cleanup_done_rx) = {
            let mut guard = self.agy_job.lock().map_err(|_| {
                (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "agy login state lock poisoned".to_string(),
                )
            })?;
            match &mut *guard {
                AgyJobSlot::Empty => {
                    wipe_string(&mut code);
                    return Err((
                        StatusCode::NOT_FOUND,
                        "no active agy login flow".to_string(),
                    ));
                }
                AgyJobSlot::Starting { .. } => {
                    wipe_string(&mut code);
                    return Err((
                        StatusCode::CONFLICT,
                        "agy login is still starting".to_string(),
                    ));
                }
                AgyJobSlot::Active(job) => {
                    let Some(stdin) = job.stdin.take() else {
                        wipe_string(&mut code);
                        return Err((
                            StatusCode::BAD_REQUEST,
                            "agy login code was already submitted".to_string(),
                        ));
                    };
                    let Some(done_rx) = job.done_rx.take() else {
                        wipe_string(&mut code);
                        return Err((
                            StatusCode::INTERNAL_SERVER_ERROR,
                            "agy login wait channel unavailable".to_string(),
                        ));
                    };
                    (stdin, done_rx, job.cleanup_done_rx.clone())
                }
            }
        };

        let mut payload = format!("{trimmed}\n");
        wipe_string(&mut code);
        let write_res = stdin.write_all(payload.as_bytes()).await;
        wipe_string(&mut payload);
        let _ = stdin.flush().await;
        drop(stdin);

        if write_res.is_err() {
            let _ = self.cancel_agy_login().await;
            return Err((
                StatusCode::BAD_GATEWAY,
                "failed to deliver authorization code to agy login".to_string(),
            ));
        }

        let outcome = tokio::time::timeout(AGY_FINISH_TIMEOUT, done_rx).await;
        let now_ms = store::unix_timestamp_ms();
        match outcome {
            Ok(Ok(Ok(()))) => {
                let _ = tokio::time::timeout(
                    CANCEL_WAIT_TIMEOUT,
                    cleanup_done_rx.wait_for(|&done| done),
                )
                .await;
                let _ =
                    tokio::time::timeout(Duration::from_secs(10), svc.handle.warm_oauth_agent())
                        .await;
                svc.health_cache.invalidate();
                let _ = svc.dashboard_events_tx.send(DashboardEvent::HealthChanged);
                let _ = svc
                    .store
                    .append_audit_event(NewAuditEvent {
                        created_at: now_ms,
                        actor: "webauthn".to_string(),
                        device_id: None,
                        turn_id: None,
                        event_type: "agy_login_finish".to_string(),
                        summary: "completed headless agy login".to_string(),
                        outcome: AuditOutcome::Ok,
                        meta: serde_json::json!({}),
                    })
                    .await;
                Ok(())
            }
            Ok(Ok(Err(msg))) => {
                let _ = tokio::time::timeout(
                    CANCEL_WAIT_TIMEOUT,
                    cleanup_done_rx.wait_for(|&done| done),
                )
                .await;
                let _ = svc
                    .store
                    .append_audit_event(NewAuditEvent {
                        created_at: now_ms,
                        actor: "webauthn".to_string(),
                        device_id: None,
                        turn_id: None,
                        event_type: "agy_login_finish".to_string(),
                        summary: "headless agy login failed".to_string(),
                        outcome: AuditOutcome::Error,
                        meta: serde_json::json!({}),
                    })
                    .await;
                Err((StatusCode::BAD_GATEWAY, msg))
            }
            _ => {
                let _ = self.cancel_agy_login().await;
                let _ = svc
                    .store
                    .append_audit_event(NewAuditEvent {
                        created_at: now_ms,
                        actor: "webauthn".to_string(),
                        device_id: None,
                        turn_id: None,
                        event_type: "agy_login_finish".to_string(),
                        summary: "headless agy login timed out".to_string(),
                        outcome: AuditOutcome::Error,
                        meta: serde_json::json!({}),
                    })
                    .await;
                Err((
                    StatusCode::GATEWAY_TIMEOUT,
                    "agy login did not complete within timeout".to_string(),
                ))
            }
        }
    }
}

#[derive(Debug, Serialize)]
pub struct StartAgyLoginResponse {
    pub job_id: String,
    pub authorize_url: String,
}

/// Validate and atomically persist a Claude OAuth token (`0600`) without
/// logging or echoing the secret value (`SEC-10`).
pub(crate) async fn save_claude_token(
    svc: &DaemonServices,
    mut token: String,
) -> std::result::Result<(), (StatusCode, String)> {
    let target_path = svc
        .config
        .server
        .integrations
        .claude_oauth_token_file
        .clone()
        .or_else(|| svc.config.coding.sandbox.claude_oauth_token_file.clone())
        .ok_or_else(|| {
            (
                StatusCode::SERVICE_UNAVAILABLE,
                "claude_oauth_token_file is not configured".to_string(),
            )
        })?;

    let trimmed = token.trim();
    if trimmed.is_empty()
        || trimmed.len() > MAX_SECRET_INPUT_BYTES
        || trimmed.chars().any(|c| c.is_control() || c.is_whitespace())
    {
        wipe_string(&mut token);
        return Err((
            StatusCode::BAD_REQUEST,
            "token must be 1..=4096 non-whitespace printable characters".to_string(),
        ));
    }

    let mut clean = trimmed.to_string();
    wipe_string(&mut token);

    let write_res = tokio::task::spawn_blocking(move || {
        let res = atomic_write_0600(&target_path, clean.as_bytes());
        wipe_string(&mut clean);
        res
    })
    .await;

    let now_ms = store::unix_timestamp_ms();
    match write_res {
        Ok(Ok(())) => {
            svc.health_cache.invalidate();
            let _ = svc.dashboard_events_tx.send(DashboardEvent::HealthChanged);
            let _ = svc
                .store
                .append_audit_event(NewAuditEvent {
                    created_at: now_ms,
                    actor: "webauthn".to_string(),
                    device_id: None,
                    turn_id: None,
                    event_type: "claude_token_update".to_string(),
                    summary: "updated Claude OAuth token file".to_string(),
                    outcome: AuditOutcome::Ok,
                    meta: serde_json::json!({}),
                })
                .await;
            Ok(())
        }
        _ => {
            let _ = svc
                .store
                .append_audit_event(NewAuditEvent {
                    created_at: now_ms,
                    actor: "webauthn".to_string(),
                    device_id: None,
                    turn_id: None,
                    event_type: "claude_token_update".to_string(),
                    summary: "failed to update Claude OAuth token file".to_string(),
                    outcome: AuditOutcome::Error,
                    meta: serde_json::json!({}),
                })
                .await;
            Err((
                StatusCode::INTERNAL_SERVER_ERROR,
                "failed to persist Claude OAuth token".to_string(),
            ))
        }
    }
}

/// Invoke configured `tablet_pairing_cmd` (10s timeout) and return the pairing
/// code strictly in the HTTP response body (never logged or audited).
pub(crate) async fn generate_tablet_pair_code(
    svc: &DaemonServices,
) -> std::result::Result<String, (StatusCode, String)> {
    let cmd_vec = &svc.config.server.integrations.tablet_pairing_cmd;
    let Some((bin, args)) = cmd_vec.split_first() else {
        return Err((
            StatusCode::SERVICE_UNAVAILABLE,
            "tablet_pairing_cmd is not configured".to_string(),
        ));
    };

    let mut cmd = Command::new(bin);
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    // SAFETY: setpgid(0, 0) is async-signal-safe.
    unsafe {
        cmd.pre_exec(|| {
            libc::setpgid(0, 0);
            Ok(())
        });
    }

    let mut child = cmd.spawn().map_err(|e| {
        (
            StatusCode::SERVICE_UNAVAILABLE,
            format!("failed to invoke tablet pairing command: {e}"),
        )
    })?;
    let child_pid: Arc<Mutex<Option<u32>>> = Arc::new(Mutex::new(child.id()));
    let mut stdout = child.stdout.take();

    let wait_fut = async {
        let mut buf = Vec::new();
        if let Some(ref mut out) = stdout {
            let mut limited = out.take(MAX_SECRET_INPUT_BYTES as u64);
            let _ = limited.read_to_end(&mut buf).await;
        }
        let status = child.wait().await;
        if let Ok(mut guard) = child_pid.lock() {
            *guard = None;
        }
        (status, buf)
    };

    let now_ms = store::unix_timestamp_ms();
    let (status, buf) = match tokio::time::timeout(TABLET_CODE_TIMEOUT, wait_fut).await {
        Ok(pair) => pair,
        Err(_) => {
            terminate_child(&mut child, &child_pid).await;
            let _ = svc
                .store
                .append_audit_event(NewAuditEvent {
                    created_at: now_ms,
                    actor: "webauthn".to_string(),
                    device_id: None,
                    turn_id: None,
                    event_type: "tablet_pair_code".to_string(),
                    summary: "tablet pairing command timed out".to_string(),
                    outcome: AuditOutcome::Error,
                    meta: serde_json::json!({}),
                })
                .await;
            return Err((
                StatusCode::GATEWAY_TIMEOUT,
                "tablet pairing command timed out".to_string(),
            ));
        }
    };

    match status {
        Ok(st) if st.success() => {
            let code = String::from_utf8_lossy(&buf).trim().to_string();
            if code.is_empty() {
                return Err((
                    StatusCode::BAD_GATEWAY,
                    "tablet pairing command returned an empty code".to_string(),
                ));
            }
            let _ = svc
                .store
                .append_audit_event(NewAuditEvent {
                    created_at: now_ms,
                    actor: "webauthn".to_string(),
                    device_id: None,
                    turn_id: None,
                    event_type: "tablet_pair_code".to_string(),
                    summary: "generated tablet pairing code".to_string(),
                    outcome: AuditOutcome::Ok,
                    meta: serde_json::json!({}),
                })
                .await;
            Ok(code)
        }
        _ => {
            let _ = svc
                .store
                .append_audit_event(NewAuditEvent {
                    created_at: now_ms,
                    actor: "webauthn".to_string(),
                    device_id: None,
                    turn_id: None,
                    event_type: "tablet_pair_code".to_string(),
                    summary: "tablet pairing command failed".to_string(),
                    outcome: AuditOutcome::Error,
                    meta: serde_json::json!({}),
                })
                .await;
            Err((
                StatusCode::BAD_GATEWAY,
                "tablet pairing command failed".to_string(),
            ))
        }
    }
}

fn validate_spotify_credentials_json(raw: &str) -> std::result::Result<Vec<u8>, &'static str> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > MAX_SPOTIFY_CREDENTIALS_BYTES {
        return Err("Spotify credentials JSON must be 1..=16384 bytes");
    }
    let parsed: serde_json::Value =
        serde_json::from_str(trimmed).map_err(|_| "Spotify credentials must be valid JSON")?;
    let Some(obj) = parsed.as_object() else {
        return Err("Spotify credentials must be a JSON object");
    };
    let valid_username = obj
        .get("username")
        .and_then(serde_json::Value::as_str)
        .is_some_and(|u| !u.trim().is_empty() && !u.chars().any(char::is_control));
    if !valid_username {
        return Err("Spotify credentials must include a non-empty `username` string");
    }
    let valid_auth_type = obj
        .get("auth_type")
        .and_then(serde_json::Value::as_i64)
        .is_some();
    if !valid_auth_type {
        return Err("Spotify credentials must include an integer `auth_type`");
    }
    let valid_auth_data = match obj.get("auth_data") {
        Some(serde_json::Value::String(s)) => !s.trim().is_empty(),
        Some(serde_json::Value::Array(arr)) => {
            !arr.is_empty()
                && arr
                    .iter()
                    .all(|v| v.as_u64().is_some_and(|byte| byte <= u8::MAX as u64))
        }
        _ => false,
    };
    if !valid_auth_data {
        return Err("Spotify credentials must include non-empty `auth_data`");
    }
    let serialized =
        serde_json::to_vec(&parsed).map_err(|_| "failed to serialize Spotify credentials")?;
    drop(parsed);
    Ok(serialized)
}

/// Validate librespot `credentials.json` (`<= 16 KiB`, object with `username`,
/// integer `auth_type`, non-empty `auth_data`) and atomically persist `0600`
/// (refusing symlinks) without logging or echoing secrets (`SEC-10`).
pub(crate) async fn save_spotify_credentials(
    svc: &DaemonServices,
    mut raw_json: String,
) -> std::result::Result<(), (StatusCode, String)> {
    let Some(target_path) = svc
        .config
        .server
        .integrations
        .spotify_credentials_file
        .clone()
    else {
        wipe_string(&mut raw_json);
        return Err((
            StatusCode::SERVICE_UNAVAILABLE,
            "spotify_credentials_file is not configured".to_string(),
        ));
    };

    let validated = validate_spotify_credentials_json(&raw_json);
    wipe_string(&mut raw_json);
    let mut payload = match validated {
        Ok(bytes) => bytes,
        Err(msg) => return Err((StatusCode::BAD_REQUEST, msg.to_string())),
    };

    let write_res = tokio::task::spawn_blocking(move || {
        let res = atomic_write_0600(&target_path, &payload);
        wipe_bytes(&mut payload);
        res
    })
    .await;

    let now_ms = store::unix_timestamp_ms();
    match write_res {
        Ok(Ok(())) => {
            svc.health_cache.invalidate();
            let _ = svc.dashboard_events_tx.send(DashboardEvent::HealthChanged);
            let _ = svc
                .store
                .append_audit_event(NewAuditEvent {
                    created_at: now_ms,
                    actor: "webauthn".to_string(),
                    device_id: None,
                    turn_id: None,
                    event_type: "spotify_credentials_update".to_string(),
                    summary: "updated Spotify credentials file".to_string(),
                    outcome: AuditOutcome::Ok,
                    meta: serde_json::json!({}),
                })
                .await;
            Ok(())
        }
        Ok(Err(e)) => {
            let msg = format!("{e:#}");
            let is_symlink_err = msg.contains("symlink") || msg.contains("non-regular");
            let _ = svc
                .store
                .append_audit_event(NewAuditEvent {
                    created_at: now_ms,
                    actor: "webauthn".to_string(),
                    device_id: None,
                    turn_id: None,
                    event_type: "spotify_credentials_update".to_string(),
                    summary: "failed to update Spotify credentials file".to_string(),
                    outcome: AuditOutcome::Error,
                    meta: serde_json::json!({}),
                })
                .await;
            if is_symlink_err {
                Err((
                    StatusCode::BAD_REQUEST,
                    "refusing to write Spotify credentials over symlink or non-regular target"
                        .to_string(),
                ))
            } else {
                Err((
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "failed to persist Spotify credentials".to_string(),
                ))
            }
        }
        Err(_) => {
            let _ = svc
                .store
                .append_audit_event(NewAuditEvent {
                    created_at: now_ms,
                    actor: "webauthn".to_string(),
                    device_id: None,
                    turn_id: None,
                    event_type: "spotify_credentials_update".to_string(),
                    summary: "failed to update Spotify credentials file".to_string(),
                    outcome: AuditOutcome::Error,
                    meta: serde_json::json!({}),
                })
                .await;
            Err((
                StatusCode::INTERNAL_SERVER_ERROR,
                "failed to persist Spotify credentials".to_string(),
            ))
        }
    }
}

#[derive(Debug, Serialize)]
pub struct StartVpnLoginResponse {
    pub status: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub authorize_url: Option<String>,
}

#[derive(Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
enum VpnHelperReply {
    Url {
        url: String,
    },
    AlreadyConnected,
    Error {
        #[serde(default)]
        message: String,
    },
}

fn validate_vpn_sso_https_url(raw: &str) -> std::result::Result<String, &'static str> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.len() > MAX_VPN_URL_BYTES
        || trimmed.chars().any(|c| c.is_control() || c.is_whitespace())
    {
        return Err("VPN login URL failed format validation");
    }
    let parsed = url::Url::parse(trimmed).map_err(|_| "VPN login URL is not valid")?;
    if parsed.scheme() != "https" || parsed.host().is_none() {
        return Err("VPN login URL must use https://");
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err("VPN login URL must not embed credentials");
    }
    Ok(trimmed.to_string())
}

impl PairingManager {
    /// Register a tablet companion device by piping a validated one-time code
    /// strictly to **stdin** (never argv) of `tablet_register_cmd` in its own
    /// process group with a 15s timeout and kill-on-drop.
    pub(crate) async fn register_tablet_device(
        &self,
        svc: &DaemonServices,
        mut code: String,
    ) -> std::result::Result<(), (StatusCode, String)> {
        let cmd_vec = &svc.config.server.integrations.tablet_register_cmd;
        let Some((bin, args)) = cmd_vec.split_first() else {
            wipe_string(&mut code);
            return Err((
                StatusCode::SERVICE_UNAVAILABLE,
                "tablet_register_cmd is not configured".to_string(),
            ));
        };

        let trimmed = code.trim();
        if trimmed.is_empty()
            || trimmed.len() > 64
            || !trimmed
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        {
            wipe_string(&mut code);
            return Err((
                StatusCode::BAD_REQUEST,
                "registration code must be 1..=64 ASCII alphanumeric or dash characters"
                    .to_string(),
            ));
        }

        let mut payload = format!("{trimmed}\n");
        wipe_string(&mut code);

        let mut cmd = Command::new(bin);
        cmd.args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        // SAFETY: setpgid(0, 0) is async-signal-safe and isolates the helper in its own process group.
        unsafe {
            cmd.pre_exec(|| {
                libc::setpgid(0, 0);
                Ok(())
            });
        }

        let child = match cmd.spawn() {
            Ok(c) => c,
            Err(e) => {
                wipe_string(&mut payload);
                return Err((
                    StatusCode::SERVICE_UNAVAILABLE,
                    format!("failed to invoke tablet registration command: {e}"),
                ));
            }
        };
        let mut child_guard = ChildProcessGroupGuard::new(child);

        if let Some(mut stdin) = child_guard.child.stdin.take() {
            let write_res = stdin.write_all(payload.as_bytes()).await;
            wipe_string(&mut payload);
            let _ = stdin.flush().await;
            drop(stdin);
            if write_res.is_err() {
                child_guard.terminate().await;
                return Err((
                    StatusCode::BAD_GATEWAY,
                    "failed to deliver registration code to helper".to_string(),
                ));
            }
        } else {
            wipe_string(&mut payload);
            child_guard.terminate().await;
            return Err((
                StatusCode::INTERNAL_SERVER_ERROR,
                "tablet registration command stdin unavailable".to_string(),
            ));
        }

        let timeout = self.current_timeout().min(TABLET_REGISTER_TIMEOUT);
        let now_ms = store::unix_timestamp_ms();
        let wait_res = tokio::time::timeout(timeout, child_guard.child.wait()).await;

        match wait_res {
            Ok(Ok(st)) => {
                child_guard.clear_pid();
                if st.success() {
                    svc.health_cache.invalidate();
                    let _ = svc.dashboard_events_tx.send(DashboardEvent::HealthChanged);
                    let _ = svc
                        .store
                        .append_audit_event(NewAuditEvent {
                            created_at: now_ms,
                            actor: "webauthn".to_string(),
                            device_id: None,
                            turn_id: None,
                            event_type: "tablet_register".to_string(),
                            summary: "registered tablet companion device".to_string(),
                            outcome: AuditOutcome::Ok,
                            meta: serde_json::json!({}),
                        })
                        .await;
                    Ok(())
                } else {
                    let _ = svc
                        .store
                        .append_audit_event(NewAuditEvent {
                            created_at: now_ms,
                            actor: "webauthn".to_string(),
                            device_id: None,
                            turn_id: None,
                            event_type: "tablet_register".to_string(),
                            summary: "tablet registration command failed".to_string(),
                            outcome: AuditOutcome::Error,
                            meta: serde_json::json!({}),
                        })
                        .await;
                    Err((
                        StatusCode::BAD_GATEWAY,
                        "tablet registration command failed".to_string(),
                    ))
                }
            }
            Ok(Err(_)) => {
                child_guard.terminate().await;
                let _ = svc
                    .store
                    .append_audit_event(NewAuditEvent {
                        created_at: now_ms,
                        actor: "webauthn".to_string(),
                        device_id: None,
                        turn_id: None,
                        event_type: "tablet_register".to_string(),
                        summary: "tablet registration process error".to_string(),
                        outcome: AuditOutcome::Error,
                        meta: serde_json::json!({}),
                    })
                    .await;
                Err((
                    StatusCode::BAD_GATEWAY,
                    "tablet registration process failed".to_string(),
                ))
            }
            Err(_) => {
                child_guard.terminate().await;
                let _ = svc
                    .store
                    .append_audit_event(NewAuditEvent {
                        created_at: now_ms,
                        actor: "webauthn".to_string(),
                        device_id: None,
                        turn_id: None,
                        event_type: "tablet_register".to_string(),
                        summary: "tablet registration command timed out".to_string(),
                        outcome: AuditOutcome::Error,
                        meta: serde_json::json!({}),
                    })
                    .await;
                Err((
                    StatusCode::GATEWAY_TIMEOUT,
                    "tablet registration command timed out".to_string(),
                ))
            }
        }
    }

    /// Trigger VPN / GitLab SSO login over the narrow Unix socket helper
    /// (`vpn_gitlab_auth_socket`, Option 1B): refuses symlinks, enforces a
    /// single in-flight request, sends fixed parameterless `{"op":"start_login"}\n`,
    /// reads bounded `<= 8 KiB` JSON reply, validates strict `https://` URL, and
    /// writes metadata-only `audit_log` (never logging SSO URL query tokens!).
    pub(crate) async fn start_vpn_gitlab_login(
        &self,
        svc: &DaemonServices,
    ) -> std::result::Result<StartVpnLoginResponse, (StatusCode, String)> {
        let Some(sock_path) = svc
            .config
            .server
            .integrations
            .vpn_gitlab_auth_socket
            .clone()
        else {
            return Err((
                StatusCode::SERVICE_UNAVAILABLE,
                "vpn_gitlab_auth_socket is not configured".to_string(),
            ));
        };

        if self
            .vpn_login_in_flight
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return Err((
                StatusCode::CONFLICT,
                "a VPN login request is already in progress".to_string(),
            ));
        }
        let _in_flight = AtomicFlagGuard {
            flag: Arc::clone(&self.vpn_login_in_flight),
        };

        let check_path = sock_path.clone();
        let meta_res = tokio::task::spawn_blocking(move || fs::symlink_metadata(&check_path)).await;
        match meta_res {
            Ok(Ok(meta)) => {
                if meta.file_type().is_symlink() {
                    return Err((
                        StatusCode::BAD_GATEWAY,
                        "refusing symlink vpn_gitlab_auth_socket".to_string(),
                    ));
                }
                if !meta.file_type().is_socket() {
                    return Err((
                        StatusCode::BAD_GATEWAY,
                        "vpn_gitlab_auth_socket is not a Unix domain socket".to_string(),
                    ));
                }
            }
            Ok(Err(e)) if e.kind() == std::io::ErrorKind::NotFound => {
                return Err((
                    StatusCode::SERVICE_UNAVAILABLE,
                    "VPN login helper socket is not available".to_string(),
                ));
            }
            _ => {
                return Err((
                    StatusCode::BAD_GATEWAY,
                    "failed to inspect VPN login helper socket".to_string(),
                ));
            }
        }

        let timeout = self.current_timeout().min(VPN_LOGIN_TIMEOUT);
        let now_ms = store::unix_timestamp_ms();
        let io_fut = async {
            let stream = UnixStream::connect(&sock_path).await.map_err(|_| {
                (
                    StatusCode::SERVICE_UNAVAILABLE,
                    "failed to connect to VPN login helper",
                )
            })?;
            let (read_half, mut write_half) = stream.into_split();
            write_half
                .write_all(b"{\"op\":\"start_login\"}\n")
                .await
                .map_err(|_| {
                    (
                        StatusCode::BAD_GATEWAY,
                        "failed sending request to VPN login helper",
                    )
                })?;
            let _ = write_half.flush().await;
            let mut reader = BufReader::new(read_half);
            match lines::read(&mut reader, MAX_VPN_REPLY_BYTES).await {
                Ok(Line::Text(raw)) => Ok(raw),
                Ok(Line::TooLong(_)) => Err((
                    StatusCode::BAD_GATEWAY,
                    "VPN login helper reply exceeded 8 KiB limit",
                )),
                _ => Err((
                    StatusCode::BAD_GATEWAY,
                    "VPN login helper returned invalid or empty reply",
                )),
            }
        };

        let mut raw_reply = match tokio::time::timeout(timeout, io_fut).await {
            Ok(Ok(line)) => line,
            Ok(Err((status, msg))) => {
                let _ = svc
                    .store
                    .append_audit_event(NewAuditEvent {
                        created_at: now_ms,
                        actor: "webauthn".to_string(),
                        device_id: None,
                        turn_id: None,
                        event_type: "vpn_gitlab_login_start".to_string(),
                        summary: "VPN login helper request failed".to_string(),
                        outcome: AuditOutcome::Error,
                        meta: serde_json::json!({ "status": "io_error" }),
                    })
                    .await;
                return Err((status, msg.to_string()));
            }
            Err(_) => {
                let _ = svc
                    .store
                    .append_audit_event(NewAuditEvent {
                        created_at: now_ms,
                        actor: "webauthn".to_string(),
                        device_id: None,
                        turn_id: None,
                        event_type: "vpn_gitlab_login_start".to_string(),
                        summary: "VPN login helper timed out".to_string(),
                        outcome: AuditOutcome::Error,
                        meta: serde_json::json!({ "status": "timeout" }),
                    })
                    .await;
                return Err((
                    StatusCode::GATEWAY_TIMEOUT,
                    "VPN login helper timed out".to_string(),
                ));
            }
        };

        let parsed: std::result::Result<VpnHelperReply, _> = serde_json::from_str(raw_reply.trim());
        wipe_string(&mut raw_reply);

        match parsed {
            Ok(VpnHelperReply::AlreadyConnected) => {
                svc.health_cache.invalidate();
                let _ = svc.dashboard_events_tx.send(DashboardEvent::HealthChanged);
                let _ = svc
                    .store
                    .append_audit_event(NewAuditEvent {
                        created_at: now_ms,
                        actor: "webauthn".to_string(),
                        device_id: None,
                        turn_id: None,
                        event_type: "vpn_gitlab_login_start".to_string(),
                        summary: "VPN session already connected".to_string(),
                        outcome: AuditOutcome::Ok,
                        meta: serde_json::json!({ "status": "already_connected" }),
                    })
                    .await;
                Ok(StartVpnLoginResponse {
                    status: "already_connected",
                    authorize_url: None,
                })
            }
            Ok(VpnHelperReply::Url { mut url }) => {
                let validated = validate_vpn_sso_https_url(&url);
                wipe_string(&mut url);
                match validated {
                    Ok(safe_url) => {
                        let _ = svc
                            .store
                            .append_audit_event(NewAuditEvent {
                                created_at: now_ms,
                                actor: "webauthn".to_string(),
                                device_id: None,
                                turn_id: None,
                                event_type: "vpn_gitlab_login_start".to_string(),
                                summary: "started VPN SSO login".to_string(),
                                outcome: AuditOutcome::Ok,
                                meta: serde_json::json!({ "status": "url" }),
                            })
                            .await;
                        Ok(StartVpnLoginResponse {
                            status: "url",
                            authorize_url: Some(safe_url),
                        })
                    }
                    Err(reason) => {
                        let _ = svc
                            .store
                            .append_audit_event(NewAuditEvent {
                                created_at: now_ms,
                                actor: "webauthn".to_string(),
                                device_id: None,
                                turn_id: None,
                                event_type: "vpn_gitlab_login_start".to_string(),
                                summary: "VPN login helper returned invalid URL".to_string(),
                                outcome: AuditOutcome::Error,
                                meta: serde_json::json!({ "status": "invalid_url" }),
                            })
                            .await;
                        Err((StatusCode::BAD_GATEWAY, reason.to_string()))
                    }
                }
            }
            Ok(VpnHelperReply::Error { message }) => {
                let clean_msg: String = message
                    .trim()
                    .chars()
                    .filter(|c| !c.is_control())
                    .take(200)
                    .collect();
                let display = if clean_msg.is_empty() {
                    "VPN login helper reported an error".to_string()
                } else {
                    clean_msg
                };
                let _ = svc
                    .store
                    .append_audit_event(NewAuditEvent {
                        created_at: now_ms,
                        actor: "webauthn".to_string(),
                        device_id: None,
                        turn_id: None,
                        event_type: "vpn_gitlab_login_start".to_string(),
                        summary: "VPN login helper returned error".to_string(),
                        outcome: AuditOutcome::Error,
                        meta: serde_json::json!({ "status": "error" }),
                    })
                    .await;
                Err((StatusCode::BAD_GATEWAY, display))
            }
            Err(_) => {
                let _ = svc
                    .store
                    .append_audit_event(NewAuditEvent {
                        created_at: now_ms,
                        actor: "webauthn".to_string(),
                        device_id: None,
                        turn_id: None,
                        event_type: "vpn_gitlab_login_start".to_string(),
                        summary: "VPN login helper returned malformed JSON".to_string(),
                        outcome: AuditOutcome::Error,
                        meta: serde_json::json!({ "status": "bad_json" }),
                    })
                    .await;
                Err((
                    StatusCode::BAD_GATEWAY,
                    "VPN login helper returned malformed JSON".to_string(),
                ))
            }
        }
    }
}

fn resolve_platform_dir(svc: &DaemonServices, platform: Platform) -> anyhow::Result<PathBuf> {
    match platform {
        Platform::Whatsapp => {
            if let Some(ref dir) = svc.config.server.integrations.whatsapp_session_dir {
                return Ok(dir.clone());
            }
            Ok(BridgeConfig::default()
                .resolved_state_dir()?
                .join("whatsapp"))
        }
        Platform::Signal => {
            if let Some(ref dir) = svc.config.server.integrations.signal_config_dir {
                return Ok(dir.clone());
            }
            Ok(BridgeConfig::default().resolved_state_dir()?.join("signal"))
        }
    }
}

fn parse_pairing_output_line(platform: Platform, raw: &str) -> Option<PairEvent> {
    let line = raw.trim();
    if line.is_empty() {
        return None;
    }
    match platform {
        Platform::Whatsapp => {
            let parsed = serde_json::from_str::<serde_json::Value>(line).ok()?;
            match parsed.get("type").and_then(|v| v.as_str())? {
                "qr" => {
                    let qr = parsed.get("qr").and_then(|v| v.as_str())?.trim();
                    if qr.is_empty() {
                        None
                    } else {
                        Some(PairEvent::Qr {
                            data: qr.to_string(),
                        })
                    }
                }
                "paired" => Some(PairEvent::Paired {
                    detail: "WhatsApp linked successfully".to_string(),
                }),
                "auth_required" => Some(PairEvent::Error {
                    message: "WhatsApp authentication rejected".to_string(),
                }),
                _ => None,
            }
        }
        Platform::Signal => {
            for token in line.split_whitespace() {
                if token.starts_with("sgnl://linkdevice") || token.starts_with("tsdevice:/") {
                    return Some(PairEvent::Qr {
                        data: token.to_string(),
                    });
                }
            }
            None
        }
    }
}

fn extract_auth_url(line: &str) -> Option<String> {
    for raw_token in line.split_whitespace() {
        let trimmed =
            raw_token.trim_matches(|c: char| matches!(c, '"' | '\'' | '(' | ')' | '<' | '>'));
        if let Ok(parsed) = url::Url::parse(trimmed) {
            match parsed.scheme() {
                "https" if parsed.host().is_some() => return Some(parsed.to_string()),
                "http" => {
                    let is_loopback = match parsed.host() {
                        Some(url::Host::Domain(d)) => d.eq_ignore_ascii_case("localhost"),
                        Some(url::Host::Ipv4(v4)) => v4.is_loopback(),
                        Some(url::Host::Ipv6(v6)) => v6.is_loopback(),
                        None => false,
                    };
                    if is_loopback {
                        return Some(parsed.to_string());
                    }
                }
                _ => {}
            }
        }
    }
    None
}

async fn terminate_child(child: &mut tokio::process::Child, pid_slot: &Arc<Mutex<Option<u32>>>) {
    let pid = pid_slot.lock().ok().and_then(|mut g| g.take());
    if let Some(p) = pid {
        kill_process_group(p);
    }
    if tokio::time::timeout(Duration::from_millis(200), child.wait())
        .await
        .is_err()
    {
        if let Some(p) = pid {
            force_kill_process_group(p);
        }
        let _ = child.start_kill();
        let _ = tokio::time::timeout(Duration::from_millis(500), child.wait()).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_whatsapp_json_qr_and_signal_link_uri() {
        assert_eq!(
            parse_pairing_output_line(Platform::Whatsapp, r#"{"type":"qr","qr":"2@abc123"}"#),
            Some(PairEvent::Qr {
                data: "2@abc123".to_string()
            })
        );
        assert_eq!(
            parse_pairing_output_line(Platform::Whatsapp, r#"{"type":"paired"}"#),
            Some(PairEvent::Paired {
                detail: "WhatsApp linked successfully".to_string()
            })
        );
        assert_eq!(
            parse_pairing_output_line(
                Platform::Signal,
                "Open link: sgnl://linkdevice?uuid=abc&pub_key=xyz"
            ),
            Some(PairEvent::Qr {
                data: "sgnl://linkdevice?uuid=abc&pub_key=xyz".to_string()
            })
        );
        assert_eq!(
            extract_auth_url("Visit https://auth.example.com/authorize?state=123 to continue"),
            Some("https://auth.example.com/authorize?state=123".to_string())
        );
        assert_eq!(extract_auth_url("http://evil.example.com/nope"), None);
    }

    #[test]
    fn validates_spotify_credentials_and_vpn_https_urls() {
        assert!(
            validate_spotify_credentials_json(
                r#"{"username":"listener-1","auth_type":1,"auth_data":"base64payload=="}"#
            )
            .is_ok()
        );
        assert!(
            validate_spotify_credentials_json(
                r#"{"username":"listener-1","auth_type":1,"auth_data":[1,2,3]}"#
            )
            .is_ok()
        );
        // Reject missing/empty fields, non-int auth_type, non-object, oversized.
        assert!(validate_spotify_credentials_json(r#"{"auth_type":1,"auth_data":"x"}"#).is_err());
        assert!(
            validate_spotify_credentials_json(
                r#"{"username":"u","auth_type":"1","auth_data":"x"}"#
            )
            .is_err()
        );
        assert!(
            validate_spotify_credentials_json(r#"{"username":"u","auth_type":1,"auth_data":""}"#)
                .is_err()
        );
        assert!(validate_spotify_credentials_json("[]").is_err());
        let big = format!(
            r#"{{"username":"u","auth_type":1,"auth_data":"{}"}}"#,
            "a".repeat(MAX_SPOTIFY_CREDENTIALS_BYTES)
        );
        assert!(validate_spotify_credentials_json(&big).is_err());

        // VPN SSO URL must be strictly https:// with no control chars or credentials.
        assert_eq!(
            validate_vpn_sso_https_url("https://sso.example.com/device?code=abc").unwrap(),
            "https://sso.example.com/device?code=abc"
        );
        for bad in [
            "http://sso.example.com/login",
            "http://127.0.0.1:8080/login",
            "javascript:alert(1)",
            "data:text/html,hi",
            "https://user:pass@sso.example.com/login",
            "https://sso.example.com/login\nX-Inject: 1",
        ] {
            assert!(
                validate_vpn_sso_https_url(bad).is_err(),
                "expected invalid VPN URL `{bad}` to be rejected"
            );
        }
    }
}
