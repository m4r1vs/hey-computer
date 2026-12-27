//! Offline end-to-end integration tests for Milestones M4a + M4b:
//! - Scoped `Caller`-lane token registry & dedicated Unix socket (`sandbox.caller_socket`)
//!   with fail-closed escalation blocking and metadata-only `audit_log` entries (`SEC-1`, `SEC-7`).
//! - WSS PTY endpoint (`/v1/coding/{id}/pty` over mandatory mTLS), live binary
//!   stdin/stdout + JSON `resize`/`exit`, oversized-frame rejection, instant mTLS
//!   revocation kill `4403`, and zero PTY bytes in `audit_log` or `tracing` logs (`SEC-2`, `SEC-10`).
//! - `local:<host>` Host Node ACP orchestration, elicitation, `SEC-5` mandatory deny floor,
//!   `PR_SET_NO_NEW_PRIVS`, takeover & handback, smart `auto` target routing matrix, unified
//!   `coding list`, cross-host event spoofing guard, `SEC-4` double-enforcement, full sandbox
//!   lifecycle + default `Arc<CodingManager>` PTY takeover + cancel cascade, and `SEC-10` audits.

use std::io::{self, BufReader, Write};
use std::net::IpAddr;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use hey_computer::coding::sandbox::{FakeSandboxBackend, SandboxBackend};
use hey_computer::coding::{
    CodingCli, DiscoveredCodingSession, DiscoveredSessionStatus, TakeoverWindowTarget,
};
use hey_computer::config::{
    ClientConfig, CodingConfig, Config, Context as ContextConfig, CredentialScope, NodeConfig,
    SandboxConfig, SandboxRepoConfig,
};
use hey_computer::context::ContextProvider;
use hey_computer::daemon;
use hey_computer::ipc;
use hey_computer::keyring::{KeyringStatus, KeyringWatcher};
use hey_computer::liveness::LinkTiming;
use hey_computer::node::coding::NodeCodingPool;
use hey_computer::node::handlers::{BoxFuture, NodePlatform, dispatch_node_rpc_with_coding};
use hey_computer::node::{self, NodeHandle, NodeTiming};
use hey_computer::policy::Policy;
use hey_computer::present::{Presentation, Presenter};
use hey_computer::protocol::{
    Actor, AgentState, Attachment, AttachmentKind, CallerKind, CodingTarget, InputSource,
    NodeCapabilities, NodeCodingEvent, NodeErrorCode, NodeExecAuth, NodePresence, NodePresentation,
    NodeRpc, NodeRpcResult, OriginContext, Reply, Request, Status, ThreadRunState, WsClientFrame,
    WsServerFrame,
};
use hey_computer::server::ServerHandles;
use hey_computer::server::ca::{generate_client_csr, generate_self_signed_server_cert};
use hey_computer::server::caller_auth::{CALLER_TOKEN_PREFIX, CallerTokenGrant};
use hey_computer::server::pty_ws::{MAX_PTY_FRAME_BYTES, PtyAttachBackend, WS_CLOSE_REVOKED};
use hey_computer::store::{
    self, AuditOutcome, CodingSessionOwner, CodingSessionRecord, CodingSessionStatus, DeviceRole,
    Lane,
};
use hey_computer::transport::{self, RemoteClient};
use rustls::RootCertStore;
use rustls::pki_types::{CertificateDer, PrivateKeyDer};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::UnixStream;
use tokio::sync::oneshot;
use tokio_tungstenite::Connector;
use tokio_tungstenite::tungstenite::Message as WsMessage;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::error::Error as WsError;
use tracing_subscriber::fmt::MakeWriter;
use url::Url;

mod relay;
use relay::{Network, Relay};

static COUNTER: AtomicUsize = AtomicUsize::new(0);
static LOG_BUFFER: OnceLock<Arc<Mutex<Vec<u8>>>> = OnceLock::new();

#[derive(Clone)]
struct SharedLogWriter(Arc<Mutex<Vec<u8>>>);

impl<'a> MakeWriter<'a> for SharedLogWriter {
    type Writer = SharedLogGuard;

    fn make_writer(&'a self) -> Self::Writer {
        SharedLogGuard(Arc::clone(&self.0))
    }
}

struct SharedLogGuard(Arc<Mutex<Vec<u8>>>);

impl Write for SharedLogGuard {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if let Ok(mut guard) = self.0.lock() {
            guard.extend_from_slice(buf);
        }
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn init_log_capture() -> Arc<Mutex<Vec<u8>>> {
    LOG_BUFFER
        .get_or_init(|| {
            let shared = Arc::new(Mutex::new(Vec::new()));
            let writer = SharedLogWriter(Arc::clone(&shared));
            let _ = tracing_subscriber::fmt()
                .with_max_level(tracing::Level::DEBUG)
                .with_ansi(false)
                .with_writer(writer)
                .try_init();
            shared
        })
        .clone()
}

const MOCK_ECHO_SCRIPT: &str = r#"{
    "turns": [],
    "default": ["echo"]
}"#;

struct NoopPresenter;
impl Presenter for NoopPresenter {
    fn present(&self, _: Presentation) {}
}

struct NoopContext;
impl ContextProvider for NoopContext {
    fn gather<'a>(
        &'a self,
        _: &'a hey_computer::config::Context,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Option<String>> + Send + 'a>> {
        Box::pin(async { None })
    }
}

struct UnlockedKeyring;
impl KeyringWatcher for UnlockedKeyring {
    fn check_locked(
        &self,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = KeyringStatus> + Send>> {
        Box::pin(async { KeyringStatus::Unlocked })
    }

    fn wait_unlocked(&self) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send>> {
        Box::pin(async {})
    }
}

struct TestHarness {
    dir: PathBuf,
    state_dir: PathBuf,
    socket: PathBuf,
    handles: ServerHandles,
    shutdown: Option<oneshot::Sender<()>>,
    task: tokio::task::JoinHandle<anyhow::Result<()>>,
}

impl TestHarness {
    async fn start(
        pty_backend: Option<Arc<dyn PtyAttachBackend>>,
        tweak: impl FnOnce(&mut Config, &PathBuf),
    ) -> Self {
        Self::start_with_backends(MOCK_ECHO_SCRIPT, pty_backend, None, tweak).await
    }

    async fn start_with_backends(
        agent_script_json: &str,
        pty_backend: Option<Arc<dyn PtyAttachBackend>>,
        sandbox_backend: Option<Arc<dyn SandboxBackend>>,
        tweak: impl FnOnce(&mut Config, &PathBuf),
    ) -> Self {
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("hc-m4-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let state_dir = dir.join("state");
        let skills = dir.join("skills");
        let socket = dir.join("hc.sock");
        let script_path = dir.join("script.json");
        std::fs::create_dir_all(&state_dir).unwrap();
        std::fs::create_dir_all(&skills).unwrap();
        std::fs::write(&script_path, agent_script_json).unwrap();

        let mut cfg = Config {
            state_dir: state_dir.clone(),
            ..Config::default()
        };
        cfg.instructions.skills = Vec::new();
        cfg.agent.command = vec![
            env!("CARGO_BIN_EXE_hey-computer").to_string(),
            "debug".to_string(),
            "mock-agent".to_string(),
            script_path.display().to_string(),
        ];
        cfg.agent.idle_stop_secs = 0.0;
        cfg.agent.wait_for_keyring = false;
        cfg.context.time = false;
        cfg.context.desktop = false;
        cfg.context.browser = false;
        cfg.server.enabled = true;
        tweak(&mut cfg, &dir);

        let (shutdown_tx, shutdown_rx) = oneshot::channel();
        let (ready_tx, ready_rx) = oneshot::channel();
        let sock_c = socket.clone();
        let task = tokio::spawn(async move {
            daemon::serve_with_full_deps_ready_and_backends(
                cfg,
                &sock_c,
                Arc::new(NoopPresenter),
                Arc::new(NoopContext),
                Arc::new(UnlockedKeyring),
                Arc::new(hey_computer::conductor::SystemConnectivityProbe),
                async {
                    let _ = shutdown_rx.await;
                },
                Some(ready_tx),
                pty_backend,
                sandbox_backend,
            )
            .await
        });
        let handles = match ready_rx.await {
            Ok(Some(h)) => h,
            Ok(None) => panic!("server.enabled was true"),
            Err(_) => {
                let err = task.await;
                panic!("daemon exited before ready: {err:?}");
            }
        };
        Self {
            dir,
            state_dir,
            socket,
            handles,
            shutdown: Some(shutdown_tx),
            task,
        }
    }

    async fn stop(mut self) {
        if let Some(tx) = self.shutdown.take() {
            let _ = tx.send(());
        }
        let res = tokio::time::timeout(Duration::from_secs(10), self.task)
            .await
            .expect("daemon shutdown timed out")
            .expect("daemon task panicked");
        assert!(res.is_ok(), "daemon returned error: {res:?}");
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// Minimal HTTP/1.1 POST client over a Unix domain socket (zero extra crates).
async fn unix_http_post(
    socket: &Path,
    path: &str,
    bearer_token: Option<&str>,
    body: &str,
) -> (u16, String) {
    let mut stream = UnixStream::connect(socket)
        .await
        .expect("connect caller Unix socket");
    let auth_header = match bearer_token {
        Some(tok) => format!("Authorization: Bearer {tok}\r\n"),
        None => String::new(),
    };
    let req = format!(
        "POST {path} HTTP/1.1\r\nHost: localhost\r\n{auth_header}Content-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        body.len(),
        body
    );
    stream.write_all(req.as_bytes()).await.unwrap();
    stream.flush().await.unwrap();

    let mut raw = Vec::new();
    stream.read_to_end(&mut raw).await.unwrap();
    let text = String::from_utf8_lossy(&raw).to_string();
    let (head, body_part) = text
        .split_once("\r\n\r\n")
        .unwrap_or_else(|| panic!("malformed HTTP response: {text:?}"));
    let status_line = head.lines().next().unwrap_or("");
    let status: u16 = status_line
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse().ok())
        .unwrap_or_else(|| panic!("malformed status line: {status_line:?}"));
    (status, body_part.to_string())
}

fn build_tls_client_config(
    server_cert_pem: &str,
    client_cert_and_key: Option<(&str, &str)>,
) -> Arc<rustls::ClientConfig> {
    #[allow(deprecated)]
    let _ = rustls::crypto::ring::default_provider().install_default();
    let mut roots = RootCertStore::empty();
    let mut reader = BufReader::new(server_cert_pem.as_bytes());
    for cert in rustls_pemfile::certs(&mut reader) {
        roots.add(cert.unwrap()).unwrap();
    }
    #[allow(deprecated)]
    let builder = rustls::ClientConfig::builder_with_protocol_versions(&[&rustls::version::TLS13])
        .with_root_certificates(roots);
    let cfg = match client_cert_and_key {
        Some((cert_pem, key_pem)) => {
            let mut cr = BufReader::new(cert_pem.as_bytes());
            let certs: Vec<CertificateDer<'static>> =
                rustls_pemfile::certs(&mut cr).map(|r| r.unwrap()).collect();
            let mut kr = BufReader::new(key_pem.as_bytes());
            let key: PrivateKeyDer<'static> = rustls_pemfile::private_key(&mut kr)
                .unwrap()
                .expect("private key");
            builder.with_client_auth_cert(certs, key).unwrap()
        }
        None => builder.with_no_client_auth(),
    };
    Arc::new(cfg)
}

async fn read_ws_binary_until<S>(ws: &mut S, needle: &str, timeout: Duration) -> String
where
    S: futures_util::Stream<Item = Result<WsMessage, WsError>> + Unpin,
{
    let mut acc = String::new();
    let deadline = tokio::time::Instant::now() + timeout;
    while !acc.contains(needle) {
        let rem = deadline.saturating_duration_since(tokio::time::Instant::now());
        assert!(
            !rem.is_zero(),
            "timed out waiting for `{needle}` in PTY WS binary stream; got: {acc:?}"
        );
        let msg = tokio::time::timeout(rem, ws.next())
            .await
            .expect("ws read timeout")
            .expect("ws ended early")
            .expect("ws frame error");
        if let WsMessage::Binary(bytes) = msg {
            acc.push_str(&String::from_utf8_lossy(&bytes));
        }
    }
    acc
}

fn seed_coding_session(state_dir: &Path, id: &str, sandbox_id: Option<&str>) {
    let now = store::unix_timestamp_ms();
    let rec = CodingSessionRecord {
        id: id.to_string(),
        cli: "claude".to_string(),
        conv_id: None,
        project_slug: Some("demo".to_string()),
        cwd: "/workspace".to_string(),
        title: format!("Session {id}"),
        model: String::new(),
        owner: CodingSessionOwner::Orchestrator,
        status: CodingSessionStatus::Running,
        tmux_pane: None,
        tmux_window: None,
        handback_requested: false,
        created_at_ms: now,
        updated_at_ms: now,
        handed_off_at_ms: None,
        last_summary: "running".to_string(),
        last_error: None,
        parent_turn_id: None,
        pending_question: None,
        last_output_path: None,
        target_host: "sandbox".to_string(),
        sandbox_id: sandbox_id.map(str::to_string),
    };
    store::upsert_coding_session(state_dir, &rec).unwrap();
}

#[tokio::test]
async fn sandbox_caller_token_cannot_escalate() {
    let log_buf = init_log_capture();
    let h = TestHarness::start(None, |cfg, dir| {
        cfg.server.api_listen = String::new();
        cfg.server.dashboard_listen = "127.0.0.1:0".to_string();
        cfg.server.rp_id = "localhost".to_string();
        cfg.server.rp_origin = "http://localhost".to_string();
        cfg.server.cookie_secure = false;
        cfg.coding.sandbox.enabled = true;
        cfg.coding.sandbox.state_root = dir.join("sandboxes");
        cfg.coding.sandbox.caller_socket = dir.join("caller.sock");
        cfg.coding.sandbox.runner_socket = dir.join("runner.sock");
    })
    .await;

    let caller_sock = h
        .handles
        .caller_socket
        .clone()
        .expect("caller_socket bound when sandbox enabled");
    assert!(caller_sock.exists());

    // Seed two coding sessions in SQLite: one owned by the token, one belonging to another sandbox.
    seed_coding_session(&h.state_dir, "sess-sandbox-1", Some("sb-1"));
    seed_coding_session(&h.state_dir, "sess-other-2", Some("sb-2"));

    let registry = h.handles.caller_tokens();
    let now = store::unix_timestamp_ms();
    let raw_token = registry.issue(CallerTokenGrant {
        session_id: "sess-sandbox-1".to_string(),
        sandbox_id: "sb-1".to_string(),
        project_slug: None,
        cwd: PathBuf::from("/workspace"),
        expires_at_ms: now + 300_000,
    });
    assert!(raw_token.starts_with(CALLER_TOKEN_PREFIX));
    assert_eq!(registry.len(), 1);

    // 1. Missing or invalid bearer token -> 401 Unauthorized.
    let (st_missing, _) = unix_http_post(&caller_sock, "/v1/caller/status", None, "{}").await;
    assert_eq!(st_missing, 401);
    let (st_wrong, _) = unix_http_post(
        &caller_sock,
        "/v1/caller/status",
        Some("hc_ct_invalid_token_0000000000000000"),
        "{}",
    )
    .await;
    assert_eq!(st_wrong, 401);

    // 2. Valid Caller ask succeeds with forced depth=1, orchestrated_session_id, Caller lane,
    //    and cleared spoofed origin.device_id.
    let ask_req = Request::Ask {
        text: "sandbox-caller-ping".to_string(),
        wait: true,
        new: true,
        profile: None,
        suppress_token: None,
        attachments: Vec::new(),
        source: InputSource::Cli,
        reply_to: None,
        interrupt: false,
        thread_hop: 0,
        stream: false,
        distill: true,         // must be stripped
        schedule_id: Some(99), // must be stripped
        automated: true,       // must be stripped
        project: None,
        caller: Some(CallerKind::Claude),
        caller_cwd: None,
        depth: 0,                                                     // must be forced to 1
        orchestrated_session_id: Some("spoofed-session".to_string()), // must be overwritten
        origin: Some(OriginContext {
            device_id: Some("spoofed-dev-id".to_string()),
            host: Some("workstation-a".to_string()),
            ..Default::default()
        }),
    };
    let (st_ask, ask_body) = unix_http_post(
        &caller_sock,
        "/v1/caller/ask",
        Some(&raw_token),
        &serde_json::to_string(&ask_req).unwrap(),
    )
    .await;
    assert_eq!(st_ask, 200, "caller ask failed: {ask_body}");
    let reply: Reply = serde_json::from_str(&ask_body).unwrap();
    let answer_text = match reply {
        Reply::Answer { text, .. } => text,
        other => panic!("expected Reply::Answer, got {other:?}"),
    };
    assert!(
        answer_text.contains("sandbox-caller-ping"),
        "expected prompt echo, got: {answer_text}"
    );
    assert!(
        answer_text.contains(r#"depth="1""#),
        "expected forced depth=\"1\" in caller header, got: {answer_text}"
    );
    assert!(
        answer_text.contains(r#"orchestrated_session_id="sess-sandbox-1""#)
            && !answer_text.contains("spoofed-session"),
        "expected bound orchestrated_session_id in caller header, got: {answer_text}"
    );

    // Verify DB turn metadata: Caller lane, hidden, and spoofed origin_device_id cleared.
    {
        let conn = rusqlite::Connection::open(h.state_dir.join("history.db")).unwrap();
        let (lane, hidden, origin_dev): (String, i64, Option<String>) = conn
            .query_row(
                "SELECT lane, hidden, origin_device_id FROM turns ORDER BY id DESC LIMIT 1",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .unwrap();
        assert_eq!(lane, "caller");
        assert_eq!(hidden, 1);
        assert_eq!(origin_dev, None);
    }

    // 3. Own CodingStatus succeeds (both empty `{}` and explicit own session id).
    let (st_own_default, body_own_default) =
        unix_http_post(&caller_sock, "/v1/caller/status", Some(&raw_token), "{}").await;
    assert_eq!(st_own_default, 200, "{body_own_default}");
    assert!(body_own_default.contains("sess-sandbox-1"));

    let own_status_req = Request::CodingStatus {
        id: Some("sess-sandbox-1".to_string()),
    };
    let (st_own_explicit, body_own_explicit) = unix_http_post(
        &caller_sock,
        "/v1/caller/status",
        Some(&raw_token),
        &serde_json::to_string(&own_status_req).unwrap(),
    )
    .await;
    assert_eq!(st_own_explicit, 200, "{body_own_explicit}");
    assert!(body_own_explicit.contains("sess-sandbox-1"));

    // 4. Hard-reject EVERY privileged / escalation request and other session IDs.
    let escalation_cases: Vec<(&str, Request)> = vec![
        (
            "/v1/caller/ask",
            Request::HostExec {
                host: "workstation-a".to_string(),
                command: "id".to_string(),
                cwd: None,
                timeout_secs: Some(5),
                caller_turn_id: None,
            },
        ),
        (
            "/v1/caller/ask",
            Request::DeviceCreateEnrollToken {
                name: "evil".to_string(),
                role: DeviceRole::HostNode,
                capabilities: vec!["exec".to_string()],
                ttl_secs: Some(300),
            },
        ),
        (
            "/v1/caller/ask",
            Request::DeviceRevoke {
                id: "dev-victim".to_string(),
            },
        ),
        ("/v1/caller/ask", Request::AuditList { limit: Some(50) }),
        (
            "/v1/caller/ask",
            Request::CodingStart {
                cli: None,
                cwd: Some(PathBuf::from("/tmp")),
                prompt: "escape".to_string(),
                project_slug: None,
                title: None,
                model: None,
                target: None,
                repo: None,
                parent_turn_id: None,
                from_agent_turn: false,
            },
        ),
        (
            "/v1/caller/ask",
            Request::MemoryWrite {
                content: "injected memory".to_string(),
            },
        ),
        (
            "/v1/caller/ask",
            Request::Ask {
                text: "exfil".to_string(),
                wait: true,
                new: true,
                profile: None,
                suppress_token: None,
                attachments: vec![Attachment {
                    kind: AttachmentKind::File,
                    path: h.state_dir.join("history.db"),
                    name: None,
                    data_base64: None,
                    text: None,
                }],
                source: InputSource::Cli,
                reply_to: None,
                interrupt: false,
                thread_hop: 0,
                stream: false,
                distill: false,
                schedule_id: None,
                automated: false,
                project: None,
                caller: Some(CallerKind::Claude),
                caller_cwd: None,
                depth: 1,
                orchestrated_session_id: None,
                origin: None,
            },
        ),
        (
            "/v1/caller/status",
            Request::CodingStatus {
                id: Some("sess-other-2".to_string()),
            },
        ),
        ("/v1/caller/status", Request::CodingStatus { id: None }),
    ];

    for (endpoint, req) in &escalation_cases {
        let payload = serde_json::to_string(req).unwrap();
        let (status, resp_body) =
            unix_http_post(&caller_sock, endpoint, Some(&raw_token), &payload).await;
        assert_eq!(
            status,
            403,
            "expected 403 for {} on {}, got {} ({})",
            req.kind_name(),
            endpoint,
            status,
            resp_body
        );
    }

    // Verify `sandbox_caller_denied` entries were recorded in `audit_log` and raw token never leaked.
    let audit_events = store::list_audit_events(&h.state_dir, 200).unwrap();
    let denied_events: Vec<_> = audit_events
        .iter()
        .filter(|e| e.event_type == "sandbox_caller_denied" && e.outcome == AuditOutcome::Denied)
        .collect();
    assert!(
        denied_events.len() >= escalation_cases.len(),
        "expected >= {} sandbox_caller_denied audit entries, got {}",
        escalation_cases.len(),
        denied_events.len()
    );
    for ev in &audit_events {
        let dumped = serde_json::to_string(ev).unwrap();
        assert!(
            !dumped.contains(&raw_token),
            "SEC-10 violation: raw caller token leaked in audit_log!"
        );
    }

    // 5. Revoke by session_id -> immediate 401 rejection.
    assert_eq!(registry.revoke_for_session("sess-sandbox-1"), 1);
    let (st_after_sess_revoke, _) =
        unix_http_post(&caller_sock, "/v1/caller/status", Some(&raw_token), "{}").await;
    assert_eq!(st_after_sess_revoke, 401);

    // 6. Issue second token, verify it works, then revoke by sandbox_id -> immediate 401.
    let tok2 = registry.issue(CallerTokenGrant {
        session_id: "sess-other-2".to_string(),
        sandbox_id: "sb-2".to_string(),
        project_slug: None,
        cwd: PathBuf::from("/workspace"),
        expires_at_ms: now + 300_000,
    });
    let (st_ok2, _) = unix_http_post(&caller_sock, "/v1/caller/status", Some(&tok2), "{}").await;
    assert_eq!(st_ok2, 200);

    assert_eq!(registry.revoke_for_sandbox("sb-2"), 1);
    let (st_after_sb_revoke, _) =
        unix_http_post(&caller_sock, "/v1/caller/status", Some(&tok2), "{}").await;
    assert_eq!(st_after_sb_revoke, 401);

    // SEC-10: verify raw tokens never appeared in captured tracing logs.
    let captured_logs = String::from_utf8_lossy(&log_buf.lock().unwrap()).to_string();
    assert!(!captured_logs.contains(&raw_token));
    assert!(!captured_logs.contains(&tok2));

    h.stop().await;
}

#[tokio::test]
async fn wss_pty_takeover_mtls() {
    let log_buf = init_log_capture();

    // Real local interactive shell script driving echo, stty size check, and clean exit.
    let fake_backend = Arc::new(
        FakeSandboxBackend::new(SandboxConfig::default()).with_pty_command(vec![
            "/bin/sh".to_string(),
            "-c".to_string(),
            "stty -echo; while IFS= read -r line; do if [ \"$line\" = \"SIZE\" ]; then stty size; elif [ \"$line\" = \"EXIT\" ]; then exit 0; else printf 'ECHO:%s\\n' \"$line\"; fi; done".to_string(),
        ]),
    );

    let rp_origin = "http://localhost";
    let (api_cert_pem, api_key_pem) =
        generate_self_signed_server_cert(&["localhost"], &["127.0.0.1".parse::<IpAddr>().unwrap()])
            .unwrap();
    let api_cert_pem_c = api_cert_pem.clone();
    let api_key_pem_c = api_key_pem.clone();

    let h = TestHarness::start(Some(fake_backend.clone()), move |cfg, dir| {
        let cert_path = dir.join("api.crt");
        let key_path = dir.join("api.key");
        std::fs::write(&cert_path, &api_cert_pem_c).unwrap();
        std::fs::write(&key_path, &api_key_pem_c).unwrap();

        cfg.server.api_listen = "127.0.0.1:0".to_string();
        cfg.server.api_tls_cert = Some(cert_path);
        cfg.server.api_tls_key = Some(key_path);
        cfg.server.dashboard_listen = "127.0.0.1:0".to_string();
        cfg.server.rp_id = "localhost".to_string();
        cfg.server.rp_origin = rp_origin.to_string();
        cfg.server.cookie_secure = false;
    })
    .await;

    let api_port = h.handles.api_addr.unwrap().port();
    let dash_port = h.handles.dashboard_addr.unwrap().port();
    let dash_base = format!("http://127.0.0.1:{dash_port}");

    // -----------------------------------------------------------------------
    // Part A: mTLS `/v1/coding/{id}/pty` (`SEC-1`)
    // -----------------------------------------------------------------------

    // 1. Unauthenticated TLS connection without client cert must fail at handshake.
    let unauth_tls = build_tls_client_config(&api_cert_pem, None);
    let unauth_url = format!("wss://localhost:{api_port}/v1/coding/sess-pty-1/pty");
    assert!(
        tokio_tungstenite::connect_async_tls_with_config(
            unauth_url.clone(),
            None,
            false,
            Some(Connector::Rustls(unauth_tls)),
        )
        .await
        .is_err(),
        "mTLS PTY endpoint must reject unauthenticated TLS handshake"
    );

    // 2. Enroll a legitimate client certificate via dashboard enrollment endpoint.
    let enroll_token = match ipc::request(
        &h.socket,
        &Request::DeviceCreateEnrollToken {
            name: "workstation-a".to_string(),
            role: DeviceRole::Cli,
            capabilities: Vec::new(),
            ttl_secs: Some(300),
        },
    )
    .await
    .unwrap()
    {
        Reply::EnrollToken { token, .. } => token,
        other => panic!("expected EnrollToken, got {other:?}"),
    };
    let (client_key_pem, csr_pem) = generate_client_csr("workstation-a").unwrap();
    let http_client = reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .build()
        .unwrap();
    let enrolled: serde_json::Value = http_client
        .post(format!("{dash_base}/api/v1/enroll"))
        .json(&serde_json::json!({
            "token": enroll_token,
            "csr_pem": csr_pem,
            "platform": "linux"
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let device_id = enrolled["device_id"].as_str().unwrap().to_string();
    let client_cert_pem = enrolled["cert_pem"].as_str().unwrap().to_string();
    let mtls_cfg =
        build_tls_client_config(&api_cert_pem, Some((&client_cert_pem, &client_key_pem)));

    // 3. Invalid managed session ID is rejected with 400 before WS upgrade.
    let bad_id_err = tokio_tungstenite::connect_async_tls_with_config(
        format!("wss://localhost:{api_port}/v1/coding/-bad-id/pty"),
        None,
        false,
        Some(Connector::Rustls(Arc::clone(&mtls_cfg))),
    )
    .await
    .unwrap_err();
    match bad_id_err {
        WsError::Http(resp) => assert_eq!(resp.status(), 400),
        other => panic!("expected HTTP 400 for invalid session id, got {other:?}"),
    }

    // 4. Valid mTLS WSS PTY relays binary stdin/stdout + JSON resize + clean exit.
    let mtls_sentinel = "SENTINEL_MTLS_PTY_SECRET_9942";
    let (mut mtls_ws, resp) = tokio_tungstenite::connect_async_tls_with_config(
        format!("wss://localhost:{api_port}/v1/coding/sess-pty-1/pty?cols=90&rows=30"),
        None,
        false,
        Some(Connector::Rustls(Arc::clone(&mtls_cfg))),
    )
    .await
    .unwrap();
    assert_eq!(resp.status(), 101);

    mtls_ws
        .send(WsMessage::Binary(
            format!("{mtls_sentinel}\n").into_bytes().into(),
        ))
        .await
        .unwrap();
    let echoed = read_ws_binary_until(
        &mut mtls_ws,
        &format!("ECHO:{mtls_sentinel}"),
        Duration::from_secs(5),
    )
    .await;
    assert!(echoed.contains(&format!("ECHO:{mtls_sentinel}")));

    // Resize via JSON text control frame and verify `stty size` inside the PTY!
    mtls_ws
        .send(WsMessage::Text(
            r#"{"op":"resize","cols":132,"rows":42}"#.into(),
        ))
        .await
        .unwrap();
    mtls_ws
        .send(WsMessage::Binary(b"SIZE\n".to_vec().into()))
        .await
        .unwrap();
    let sized = read_ws_binary_until(&mut mtls_ws, "42 132", Duration::from_secs(5)).await;
    assert!(
        sized.contains("42 132"),
        "unexpected resize output: {sized:?}"
    );

    // Trigger clean exit and assert server sends `{"op":"exit","code":0}`.
    mtls_ws
        .send(WsMessage::Binary(b"EXIT\n".to_vec().into()))
        .await
        .unwrap();
    let mut saw_exit = false;
    for _ in 0..10 {
        match tokio::time::timeout(Duration::from_secs(5), mtls_ws.next()).await {
            Ok(Some(Ok(WsMessage::Text(txt)))) => {
                let val: serde_json::Value = serde_json::from_str(&txt).unwrap();
                if val["op"] == "exit" {
                    assert_eq!(val["code"], 0);
                    saw_exit = true;
                    break;
                }
            }
            Ok(Some(Ok(WsMessage::Binary(_)))) => continue,
            _ => break,
        }
    }
    assert!(saw_exit, "expected server JSON exit frame");

    // 5. Oversized binary frame (> 64 KiB) is rejected and closed cleanly.
    let (mut big_ws, _) = tokio_tungstenite::connect_async_tls_with_config(
        format!("wss://localhost:{api_port}/v1/coding/sess-pty-big/pty"),
        None,
        false,
        Some(Connector::Rustls(Arc::clone(&mtls_cfg))),
    )
    .await
    .unwrap();
    big_ws
        .send(WsMessage::Binary(
            vec![b'A'; MAX_PTY_FRAME_BYTES + 1024].into(),
        ))
        .await
        .unwrap();
    let mut saw_oversize_error_or_close = false;
    for _ in 0..5 {
        match tokio::time::timeout(Duration::from_secs(5), big_ws.next()).await {
            Ok(Some(Ok(WsMessage::Text(txt)))) => {
                let val: serde_json::Value = serde_json::from_str(&txt).unwrap();
                if val["op"] == "error" {
                    saw_oversize_error_or_close = true;
                }
            }
            Ok(Some(Ok(WsMessage::Close(Some(cf))))) => {
                assert_eq!(u16::from(cf.code), 1009);
                saw_oversize_error_or_close = true;
                break;
            }
            Ok(Some(Err(_))) | Ok(None) => {
                saw_oversize_error_or_close = true;
                break;
            }
            _ => continue,
        }
    }
    assert!(saw_oversize_error_or_close);

    // 6. Revoking the mTLS device terminates a live PTY WebSocket immediately with code 4403.
    let (mut rev_ws, _) = tokio_tungstenite::connect_async_tls_with_config(
        format!("wss://localhost:{api_port}/v1/coding/sess-pty-rev/pty"),
        None,
        false,
        Some(Connector::Rustls(Arc::clone(&mtls_cfg))),
    )
    .await
    .unwrap();
    let rev_reply = ipc::request(&h.socket, &Request::DeviceRevoke { id: device_id })
        .await
        .unwrap();
    assert!(matches!(
        rev_reply,
        Reply::DeviceRevoked { revoked: true, .. }
    ));

    let mut close_code = None;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    while tokio::time::Instant::now() < deadline {
        match tokio::time::timeout(Duration::from_secs(2), rev_ws.next()).await {
            Ok(Some(Ok(WsMessage::Close(Some(cf))))) => {
                close_code = Some(u16::from(cf.code));
                break;
            }
            Ok(Some(Ok(_))) => continue,
            _ => break,
        }
    }
    assert_eq!(
        close_code,
        Some(WS_CLOSE_REVOKED),
        "expected immediate 4403 close on device revocation"
    );

    // Allow detach audit write to flush before inspecting SQLite.
    tokio::time::sleep(Duration::from_millis(100)).await;

    // -----------------------------------------------------------------------
    // Part B: `SEC-10` — metadata-only audit + zero PTY sentinel bytes anywhere
    // -----------------------------------------------------------------------
    let events = store::list_audit_events(&h.state_dir, 200).unwrap();
    assert!(
        events.iter().any(|e| e.event_type == "coding_pty_attach"),
        "expected coding_pty_attach audit events"
    );
    assert!(
        events.iter().any(|e| e.event_type == "coding_pty_detach"),
        "expected coding_pty_detach audit events"
    );
    for ev in &events {
        let json_str = serde_json::to_string(ev).unwrap();
        assert!(
            !json_str.contains(mtls_sentinel),
            "SEC-10 violation: PTY sentinel leaked into audit_log: {json_str}"
        );
    }

    let captured_logs = String::from_utf8_lossy(&log_buf.lock().unwrap()).to_string();
    assert!(
        !captured_logs.contains(mtls_sentinel),
        "SEC-10 violation: PTY sentinel leaked into tracing logs!"
    );

    h.stop().await;
}

// ---------------------------------------------------------------------------
// Milestone M4b Offline Integration Test Suite
// ---------------------------------------------------------------------------

/// Write a deterministic executable mock ACP coding script (`claude-agent-acp`
/// / `agy acp`) supporting:
/// - `initialize`, `session/new`, `session/resume`, `session/set_mode`,
///   `session/set_model`, `session/set_config_option`, `session/cancel`, `session/close`
/// - `ASK_DB`: emits `elicitation/create`, waits for reply, echoes chosen DB + `NoNewPrivs`
/// - `DENY_SUDO`: emits `session/request_permission` for `sudo id`, reports outcome + `NoNewPrivs`
/// - `HOLD_GATE:<path>`: waits until `<path>` exists or `session/cancel` arrives
/// - `OUTPUT_BODY:<tag>`: emits deterministic multi-line final report containing `<tag>`
fn write_mock_coding_acp_script(dir: &Path, name: &str) -> PathBuf {
    let script_path = dir.join(name);
    let host_path = std::env::var("PATH")
        .unwrap_or_default()
        .replace('\'', "'\\''");
    let body = r#"SID=""
watcher=""
prompt_id=""
cleanup_watcher() {
  if [ -n "$watcher" ]; then
    kill "$watcher" 2>/dev/null || true
    wait "$watcher" 2>/dev/null || true
    watcher=""
  fi
}
while IFS= read -r line; do
  [ -z "$line" ] && continue
  mid=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9][0-9]*\).*/\1/p')
  case "$line" in
    *'"method":"initialize"'*)
      printf '{"jsonrpc":"2.0","id":%s,"result":{"protocolVersion":1}}\n' "$mid"
      ;;
    *'"method":"session/new"'*)
      SID=$(printf 'aaaaaaaa-bbbb-cccc-dddd-%012d' "$$")
      printf '{"jsonrpc":"2.0","id":%s,"result":{"sessionId":"%s"}}\n' "$mid" "$SID"
      ;;
    *'"method":"session/resume"'*)
      resumed=$(printf '%s' "$line" | sed -n 's/.*"sessionId":"\([^"]*\)".*/\1/p')
      if [ -n "$resumed" ]; then
        SID="$resumed"
      else
        SID=$(printf 'aaaaaaaa-bbbb-cccc-dddd-%012d' "$$")
      fi
      printf '{"jsonrpc":"2.0","id":%s,"result":{"sessionId":"%s"}}\n' "$mid" "$SID"
      ;;
    *'"method":"session/set_mode"'*|*'"method":"session/set_model"'*|*'"method":"session/set_config_option"'*)
      printf '{"jsonrpc":"2.0","id":%s,"result":{}}\n' "$mid"
      ;;
    *'"method":"session/cancel"'*)
      if [ -n "$watcher" ] && kill -0 "$watcher" 2>/dev/null; then
        cleanup_watcher
        if [ -n "$prompt_id" ]; then
          printf '{"jsonrpc":"2.0","id":%s,"result":{"stopReason":"cancelled"}}\n' "$prompt_id"
          prompt_id=""
        fi
      fi
      ;;
    *'"method":"session/close"'*)
      cleanup_watcher
      printf '{"jsonrpc":"2.0","id":%s,"result":{}}\n' "$mid"
      exit 0
      ;;
    *'"method":"session/prompt"'*)
      cleanup_watcher
      prompt_id="$mid"
      nnp=$(grep -m1 '^NoNewPrivs:' /proc/self/status 2>/dev/null | tr -d '\t ' || echo "NoNewPrivs:unknown")
      case "$line" in
        *ASK_DB*)
          printf '{"jsonrpc":"2.0","id":9001,"method":"elicitation/create","params":{"sessionId":"%s","mode":"form","message":"Choose database engine","requestedSchema":{"type":"object","properties":{"question_0":{"type":"string","title":"DB","description":"Which DB?","enum":["PostgreSQL","SQLite"]}}}}}\n' "$SID"
          IFS= read -r el_reply
          chosen=$(printf '%s' "$el_reply" | sed -n 's/.*"question_0":"\([^"]*\)".*/\1/p')
          [ -z "$chosen" ] && chosen="declined"
          printf '{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"%s","update":{"sessionUpdate":"session_info_update","title":"DB Selection Done"}}}\n' "$SID"
          printf '{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"%s","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"DB=%s %s\\nLine2\\nLine3"}}}}\n' "$SID" "$chosen" "$nnp"
          printf '{"jsonrpc":"2.0","id":%s,"result":{"stopReason":"end_turn"}}\n' "$mid"
          prompt_id=""
          ;;
        *DENY_SUDO*)
          printf '{"jsonrpc":"2.0","id":9002,"method":"session/request_permission","params":{"sessionId":"%s","toolCall":{"toolCallId":"tc-sudo","name":"run_shell","kind":"execute","rawInput":{"command":"sudo id"}},"options":[{"optionId":"allow_once","name":"Allow","kind":"allow_once"},{"optionId":"reject_once","name":"Reject","kind":"reject_once"}]}}\n' "$SID"
          IFS= read -r perm_reply
          case "$perm_reply" in
            *reject*) perm_res="REJECTED" ;;
            *) perm_res="ALLOWED" ;;
          esac
          printf '{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"%s","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"SUDO=%s %s"}}}}\n' "$SID" "$perm_res" "$nnp"
          printf '{"jsonrpc":"2.0","id":%s,"result":{"stopReason":"end_turn"}}\n' "$mid"
          prompt_id=""
          ;;
        *OUTPUT_BODY:*)
          tag=$(printf '%s' "$line" | sed -n 's/.*OUTPUT_BODY:\([A-Za-z0-9_-]*\).*/\1/p')
          printf '{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"%s","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"Report:%s\\nSID=%s\\n%s"}}}}\n' "$SID" "$tag" "$SID" "$nnp"
          printf '{"jsonrpc":"2.0","id":%s,"result":{"stopReason":"end_turn"}}\n' "$mid"
          prompt_id=""
          ;;
        *HOLD_GATE:*)
          gate=$(printf '%s' "$line" | sed -n 's/.*HOLD_GATE:\([^"\\ ]*\).*/\1/p')
          (
            while [ ! -f "$gate" ]; do
              sleep 0.02
            done
            printf '{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"%s","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"UNBLOCKED:%s"}}}}\n' "$SID" "$SID"
            printf '{"jsonrpc":"2.0","id":%s,"result":{"stopReason":"end_turn"}}\n' "$prompt_id"
          ) &
          watcher=$!
          ;;
        *)
          printf '{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"%s","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"RESUMED_OK sid=%s %s"}}}}\n' "$SID" "$SID" "$nnp"
          printf '{"jsonrpc":"2.0","id":%s,"result":{"stopReason":"end_turn"}}\n' "$mid"
          prompt_id=""
          ;;
      esac
      ;;
  esac
done
cleanup_watcher
"#;
    std::fs::write(
        &script_path,
        format!("#!/bin/sh\nexport PATH='{host_path}':\"$PATH\"\n{body}"),
    )
    .unwrap();
    std::fs::set_permissions(&script_path, std::fs::Permissions::from_mode(0o755)).unwrap();
    script_path
}

struct MockCodingPlatform {
    presence: Mutex<NodePresence>,
    takeover_calls: Mutex<Vec<(String, String)>>,
    closed_panes: Mutex<Vec<String>>,
    tail_summary: Mutex<Option<String>>,
    discovered: Mutex<Vec<DiscoveredCodingSession>>,
    discover_delay: Mutex<Option<Duration>>,
}

impl MockCodingPlatform {
    fn new(location_tag: &str, coding: bool, locked: bool, idle_secs: u64) -> Self {
        Self {
            presence: Mutex::new(NodePresence {
                locked,
                location_tag: location_tag.to_string(),
                idle_secs,
                active_window_hint: Some("terminal".to_string()),
                capabilities: NodeCapabilities {
                    gather_context: true,
                    present: true,
                    dismiss: true,
                    clipboard_copy: true,
                    open_url: true,
                    open_viewer: true,
                    exec: true,
                    tts: false,
                    coding,
                    phone_clock: false,
                    phone_device: false,
                    phone_notifications: false,
                    phone_ui: false,
                    phone_notify: false,
                    file_read: true,
                    file_write: true,
                    agent: true,
                    play_album: true,
                    lights: true,
                },
            }),
            takeover_calls: Mutex::new(Vec::new()),
            closed_panes: Mutex::new(Vec::new()),
            tail_summary: Mutex::new(Some("User verified tests interactively".to_string())),
            discovered: Mutex::new(Vec::new()),
            discover_delay: Mutex::new(None),
        }
    }
}

impl NodePlatform for MockCodingPlatform {
    fn collect_presence<'a>(
        &'a self,
        _cfg: &'a NodeConfig,
        _client_cfg: &'a ClientConfig,
    ) -> BoxFuture<'a, NodePresence> {
        let p = self.presence.lock().unwrap().clone();
        Box::pin(async move { p })
    }

    fn gather_context<'a>(
        &'a self,
        _include_browser: bool,
        _cfg: &'a ContextConfig,
    ) -> BoxFuture<'a, Option<String>> {
        Box::pin(async { None })
    }

    fn present<'a>(&'a self, _item: NodePresentation) -> BoxFuture<'a, Result<(), String>> {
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

    fn open_viewer<'a>(
        &'a self,
        _turn_id: Option<u64>,
        _markdown: String,
        _focus_composer: bool,
    ) -> BoxFuture<'a, Result<(), String>> {
        Box::pin(async { Ok(()) })
    }

    fn coding_open_takeover<'a>(
        &'a self,
        session_id: &'a str,
        _cli: CodingCli,
        conv_id: &'a str,
        cwd: &'a str,
        _coding_cfg: &'a CodingConfig,
    ) -> BoxFuture<'a, Result<TakeoverWindowTarget, String>> {
        self.takeover_calls
            .lock()
            .unwrap()
            .push((session_id.to_string(), conv_id.to_string()));
        let resolved = PathBuf::from(cwd);
        Box::pin(async move {
            Ok(TakeoverWindowTarget {
                tmux_session_id: "$1".to_string(),
                tmux_window_id: "@7".to_string(),
                tmux_pane_id: "%42".to_string(),
                resolved_cwd: resolved,
                cwd_fell_back: false,
                focused_window: Some("0xbeef".to_string()),
            })
        })
    }

    fn coding_close_takeover_pane<'a>(
        &'a self,
        pane_id: &'a str,
        _cli: CodingCli,
    ) -> BoxFuture<'a, Result<(), String>> {
        self.closed_panes.lock().unwrap().push(pane_id.to_string());
        Box::pin(async { Ok(()) })
    }

    fn coding_takeover_tail_summary<'a>(
        &'a self,
        _cli: CodingCli,
        _conv_id: &'a str,
        _handed_off_at_ms: Option<i64>,
    ) -> BoxFuture<'a, Option<String>> {
        let summary = self.tail_summary.lock().unwrap().clone();
        Box::pin(async move { summary })
    }

    fn coding_discover<'a>(
        &'a self,
        _limit: usize,
        _query: Option<String>,
    ) -> BoxFuture<'a, Result<Vec<DiscoveredCodingSession>, String>> {
        let list = self.discovered.lock().unwrap().clone();
        let delay = *self.discover_delay.lock().unwrap();
        Box::pin(async move {
            if let Some(d) = delay {
                tokio::time::sleep(d).await;
            }
            Ok(list)
        })
    }
}

struct RunningNode {
    device_id: String,
    node_dir: PathBuf,
    cert_dir: PathBuf,
    node_socket: PathBuf,
    handle: NodeHandle,
    shutdown: Option<oneshot::Sender<()>>,
    task: tokio::task::JoinHandle<anyhow::Result<()>>,
}

impl RunningNode {
    async fn wait_connected(&mut self) {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
        while !*self.handle.connected.borrow() {
            let rem = deadline.saturating_duration_since(tokio::time::Instant::now());
            assert!(!rem.is_zero(), "timed out waiting for node connection");
            tokio::time::timeout(rem, self.handle.connected.changed())
                .await
                .expect("wait_connected timeout")
                .expect("connected watch closed");
        }
    }

    async fn stop(mut self) {
        if let Some(tx) = self.shutdown.take() {
            let _ = tx.send(());
        }
        let res = tokio::time::timeout(Duration::from_secs(10), self.task)
            .await
            .expect("node shutdown timed out")
            .expect("node task panicked");
        assert!(res.is_ok(), "node returned error: {res:?}");
    }
}

#[allow(clippy::too_many_arguments)]
async fn enroll_and_spawn_node(
    h: &TestHarness,
    api_url: &str,
    dash_url: &str,
    server_ca_cert: &Path,
    name: &str,
    capabilities: Vec<String>,
    acp_script: &Path,
    platform: Arc<MockCodingPlatform>,
    tweak_node: impl FnOnce(&mut Config),
) -> RunningNode {
    enroll_and_spawn_node_with(
        h,
        api_url,
        dash_url,
        server_ca_cert,
        name,
        capabilities,
        acp_script,
        platform,
        tweak_node,
        NodeTiming::default(),
    )
    .await
}

#[allow(clippy::too_many_arguments)]
async fn enroll_and_spawn_node_with(
    h: &TestHarness,
    api_url: &str,
    dash_url: &str,
    server_ca_cert: &Path,
    name: &str,
    capabilities: Vec<String>,
    acp_script: &Path,
    platform: Arc<MockCodingPlatform>,
    tweak_node: impl FnOnce(&mut Config),
    timing: NodeTiming,
) -> RunningNode {
    let token = match ipc::request(
        &h.socket,
        &Request::DeviceCreateEnrollToken {
            name: name.to_string(),
            role: DeviceRole::HostNode,
            capabilities,
            ttl_secs: Some(300),
        },
    )
    .await
    .unwrap()
    {
        Reply::EnrollToken { token, .. } => token,
        other => panic!("expected EnrollToken, got {other:?}"),
    };

    let node_dir = h.dir.join(format!("node-{name}"));
    let cert_dir = node_dir.join("client-pki");
    let state_dir = node_dir.join("state");
    let node_socket = node_dir.join("node.sock");
    std::fs::create_dir_all(&state_dir).unwrap();

    let creds =
        transport::enroll_device(dash_url, &token, "linux", &cert_dir, Some(server_ca_cert))
            .await
            .unwrap();

    let mut cfg = Config {
        state_dir,
        ..Config::default()
    };
    cfg.client.api_url = api_url.to_string();
    cfg.client.cert_dir = cert_dir.clone();
    cfg.client.server_ca_cert = Some(server_ca_cert.to_path_buf());
    cfg.client.host_name = name.to_string();
    cfg.node.heartbeat_secs = 60;
    cfg.node.reconnect_base_ms = 50;
    cfg.node.reconnect_max_ms = 200;
    cfg.node.capabilities.coding = true;
    cfg.node.capabilities.exec = true;
    cfg.node.capabilities.gather_context = true;
    cfg.node.capabilities.present = true;
    cfg.permissions.deny = Vec::new(); // Intentionally empty to prove SEC-5 mandatory deny floor!
    cfg.coding.direnv = false;
    cfg.coding.claude_chrome = false;
    cfg.coding.agy_bin = acp_script.to_string_lossy().into_owned();
    cfg.coding.claude_acp_bin = acp_script.to_string_lossy().into_owned();
    tweak_node(&mut cfg);

    let (sd_tx, sd_rx) = oneshot::channel();
    let (ready_tx, ready_rx) = oneshot::channel();
    let sock_c = node_socket.clone();
    let task = tokio::spawn(async move {
        node::serve_node_with_timing(
            cfg,
            Some(sock_c),
            platform,
            async {
                let _ = sd_rx.await;
            },
            Some(ready_tx),
            timing,
        )
        .await
    });
    let handle = ready_rx.await.expect("node ready");
    let mut running = RunningNode {
        device_id: creds.device_id,
        node_dir,
        cert_dir,
        node_socket,
        handle,
        shutdown: Some(sd_tx),
        task,
    };
    running.wait_connected().await;

    // Wait until server NodeRegistry has registered initial presence for this node.
    let reg = h.handles.node_registry();
    for _ in 0..100 {
        // Registered comes first, and without a capability.
        if reg
            .resolve_host(&running.device_id)
            .is_ok_and(|host| host.capabilities != Default::default())
        {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    running
}

async fn setup_tls_server_with_backends(
    agent_script: &str,
    pty_backend: Option<Arc<dyn PtyAttachBackend>>,
    sandbox_backend: Option<Arc<dyn SandboxBackend>>,
    tweak: impl FnOnce(&mut Config, &PathBuf),
) -> (TestHarness, String, String, PathBuf) {
    let (cert_pem, key_pem) =
        generate_self_signed_server_cert(&["localhost"], &["127.0.0.1".parse::<IpAddr>().unwrap()])
            .unwrap();
    let cert_pem_c = cert_pem.clone();
    let key_pem_c = key_pem.clone();
    let h = TestHarness::start_with_backends(
        agent_script,
        pty_backend,
        sandbox_backend,
        move |cfg, dir| {
            let cert_path = dir.join("server.crt");
            let key_path = dir.join("server.key");
            std::fs::write(&cert_path, &cert_pem_c).unwrap();
            std::fs::write(&key_path, &key_pem_c).unwrap();
            cfg.server.api_listen = "127.0.0.1:0".to_string();
            cfg.server.api_tls_cert = Some(cert_path.clone());
            cfg.server.api_tls_key = Some(key_path.clone());
            cfg.server.dashboard_listen = "127.0.0.1:0".to_string();
            cfg.server.dashboard_tls_cert = Some(cert_path);
            cfg.server.dashboard_tls_key = Some(key_path);
            cfg.server.rp_id = "localhost".to_string();
            cfg.server.rp_origin = "https://localhost".to_string();
            cfg.server.cookie_secure = true;
            tweak(cfg, dir);
        },
    )
    .await;
    let api_port = h.handles.api_addr.unwrap().port();
    let dash_port = h.handles.dashboard_addr.unwrap().port();
    let api_url = format!("https://localhost:{api_port}");
    let dash_url = format!("https://localhost:{dash_port}");
    let ca_cert = h.dir.join("server.crt");
    (h, api_url, dash_url, ca_cert)
}

#[tokio::test]
async fn local_node_acp_lifecycle_takeover_and_handback() {
    let (h, api_url, dash_url, ca_cert) =
        setup_tls_server_with_backends(MOCK_ECHO_SCRIPT, None, None, |_, _| {}).await;

    let acp_script = write_mock_coding_acp_script(&h.dir, "mock-node-acp.sh");
    let work_repo = h.dir.join("repo-workstation-a");
    std::fs::create_dir_all(&work_repo).unwrap();

    let platform = Arc::new(MockCodingPlatform::new("desk", true, false, 3));
    let node = enroll_and_spawn_node(
        &h,
        &api_url,
        &dash_url,
        &ca_cert,
        "workstation-a",
        vec![
            "coding".into(),
            "exec".into(),
            "gather_context".into(),
            "present".into(),
        ],
        &acp_script,
        Arc::clone(&platform),
        |_| {},
    )
    .await;

    // 1. Start session targeting `local:workstation-a` with `ASK_DB` to test elicitation.
    let started_payload = match ipc::request(
        &h.socket,
        &Request::CodingStart {
            cli: Some("claude".to_string()),
            cwd: Some(work_repo.clone()),
            prompt: "ASK_DB please choose engine".to_string(),
            project_slug: None,
            title: Some("Node E2E".to_string()),
            model: None,
            target: Some("local:workstation-a".to_string()),
            repo: None,
            parent_turn_id: None,
            from_agent_turn: false,
        },
    )
    .await
    .unwrap()
    {
        Reply::CodingResult { payload } => payload,
        other => panic!("expected CodingResult, got {other:?}"),
    };
    let sid = started_payload["id"].as_str().unwrap().to_string();
    let expected_target_host = CodingTarget::format_local_device(&node.device_id);
    assert_eq!(started_payload["target_host"], expected_target_host);
    assert!(started_payload.get("sandbox_id").is_none());

    // Host Node MUST NOT create any local `history.db`!
    assert!(
        !node.node_dir.join("state").join("history.db").exists(),
        "Host Node must stay stateless with zero local history.db"
    );

    // 2. `CodingWait` wakes when Node emits `NeedsAttention`.
    let wait_q = match ipc::request(
        &h.socket,
        &Request::CodingWait {
            ids: vec![sid.clone()],
            timeout_ms: Some(10_000),
            caller_turn_id: None,
        },
    )
    .await
    .unwrap()
    {
        Reply::CodingResult { payload } => payload,
        other => panic!("expected CodingResult from wait, got {other:?}"),
    };
    assert_eq!(wait_q["timed_out"], false);
    assert_eq!(wait_q["sessions"][0]["status"], "needs_attention");
    assert_eq!(
        wait_q["sessions"][0]["pending_question"]["message"],
        "Choose database engine"
    );

    // 3. Answer elicitation via `Request::CodingAnswer` -> resumes turn -> completes to `Idle`.
    let ans = ipc::request(
        &h.socket,
        &Request::CodingAnswer {
            id: sid.clone(),
            action: "accept".to_string(),
            answers: None,
            text: Some("PostgreSQL".to_string()),
        },
    )
    .await
    .unwrap();
    assert!(matches!(ans, Reply::CodingResult { .. }), "{ans:?}");

    let wait_done = match ipc::request(
        &h.socket,
        &Request::CodingWait {
            ids: vec![sid.clone()],
            timeout_ms: Some(10_000),
            caller_turn_id: None,
        },
    )
    .await
    .unwrap()
    {
        Reply::CodingResult { payload } => payload,
        other => panic!("expected CodingResult, got {other:?}"),
    };
    assert_eq!(wait_done["sessions"][0]["status"], "idle");
    let conv_id = wait_done["sessions"][0]["conv_id"]
        .as_str()
        .expect("conv_id learned")
        .to_string();

    // 4. `Request::CodingOutput` returns exact output + `0600` server artifact + `--tail` slicing.
    let (out_text, out_path) = match ipc::request(
        &h.socket,
        &Request::CodingOutput {
            id: sid.clone(),
            tail: None,
        },
    )
    .await
    .unwrap()
    {
        Reply::CodingOutput {
            text,
            last_output_path,
            truncated,
        } => {
            assert!(!truncated);
            (text, last_output_path.expect("server artifact path"))
        }
        other => panic!("expected CodingOutput, got {other:?}"),
    };
    assert!(out_text.contains("DB=PostgreSQL"), "got: {out_text}");
    #[cfg(target_os = "linux")]
    assert!(
        out_text.contains("NoNewPrivs:1"),
        "expected PR_SET_NO_NEW_PRIVS on node coding driver: {out_text}"
    );
    let art_mode = std::fs::metadata(&out_path).unwrap().permissions().mode() & 0o777;
    assert_eq!(art_mode, 0o600);

    match ipc::request(
        &h.socket,
        &Request::CodingOutput {
            id: sid.clone(),
            tail: Some(1),
        },
    )
    .await
    .unwrap()
    {
        Reply::CodingOutput {
            text, truncated, ..
        } => {
            assert_eq!(text, "Line3");
            assert!(truncated);
        }
        other => panic!("expected tail CodingOutput, got {other:?}"),
    }

    // 5. Follow-up `CodingSend` verifying SEC-5 mandatory deny floor rejects `sudo id` even with empty deny config.
    let send_rep = ipc::request(
        &h.socket,
        &Request::CodingSend {
            id: sid.clone(),
            prompt: "DENY_SUDO check".to_string(),
        },
    )
    .await
    .unwrap();
    assert!(
        matches!(send_rep, Reply::CodingResult { .. }),
        "{send_rep:?}"
    );

    let _ = ipc::request(
        &h.socket,
        &Request::CodingWait {
            ids: vec![sid.clone()],
            timeout_ms: Some(10_000),
            caller_turn_id: None,
        },
    )
    .await
    .unwrap();
    match ipc::request(
        &h.socket,
        &Request::CodingOutput {
            id: sid.clone(),
            tail: None,
        },
    )
    .await
    .unwrap()
    {
        Reply::CodingOutput { text, .. } => {
            assert!(
                text.contains("SUDO=REJECTED"),
                "SEC-5 mandatory deny floor must reject sudo on node coding driver: {text}"
            );
        }
        other => panic!("expected CodingOutput, got {other:?}"),
    }

    // 6. `CodingTakeover` delegates to Host Node, transitions owner=User / status=HandedOff.
    let takeover_payload =
        match ipc::request(&h.socket, &Request::CodingTakeover { id: sid.clone() })
            .await
            .unwrap()
        {
            Reply::CodingResult { payload } => payload,
            other => panic!("expected CodingResult from takeover, got {other:?}"),
        };
    assert_eq!(takeover_payload["session"]["owner"], "user");
    assert_eq!(takeover_payload["session"]["status"], "handed_off");
    assert_eq!(takeover_payload["window"]["tmux_pane_id"], "%42");
    assert_eq!(
        platform.takeover_calls.lock().unwrap().as_slice(),
        &[(sid.clone(), conv_id.clone())]
    );

    // 7. `CodingHandback` closes pane on Host Node, captures summary, resumes exact `conv_id`, runs follow-up!
    let handback_payload = match ipc::request(
        &h.socket,
        &Request::CodingHandback {
            id: sid.clone(),
            prompt: Some("continue after takeover".to_string()),
        },
    )
    .await
    .unwrap()
    {
        Reply::CodingResult { payload } => payload,
        other => panic!("expected CodingResult from handback, got {other:?}"),
    };
    assert_eq!(
        handback_payload["user_turn_summary"],
        "User verified tests interactively"
    );
    assert_eq!(
        platform.closed_panes.lock().unwrap().as_slice(),
        &["%42".to_string()]
    );

    let wait_hb = match ipc::request(
        &h.socket,
        &Request::CodingWait {
            ids: vec![sid.clone()],
            timeout_ms: Some(10_000),
            caller_turn_id: None,
        },
    )
    .await
    .unwrap()
    {
        Reply::CodingResult { payload } => payload,
        other => panic!("expected CodingResult, got {other:?}"),
    };
    assert_eq!(wait_hb["sessions"][0]["status"], "idle");
    assert_eq!(wait_hb["sessions"][0]["owner"], "orchestrator");
    match ipc::request(
        &h.socket,
        &Request::CodingOutput {
            id: sid.clone(),
            tail: None,
        },
    )
    .await
    .unwrap()
    {
        Reply::CodingOutput { text, .. } => {
            assert!(
                text.contains(&format!("RESUMED_OK sid={conv_id}")),
                "expected resumed conv_id {conv_id} in output, got: {text}"
            );
        }
        other => panic!("expected CodingOutput, got {other:?}"),
    }

    // 8. `CodingStop` cleanly stops driver on Host Node and persists `Exited`.
    let stop_payload = match ipc::request(&h.socket, &Request::CodingStop { id: sid.clone() })
        .await
        .unwrap()
    {
        Reply::CodingResult { payload } => payload,
        other => panic!("expected CodingResult from stop, got {other:?}"),
    };
    assert_eq!(stop_payload["status"], "exited");

    node.stop().await;
    h.stop().await;
}

#[tokio::test]
async fn target_auto_routing_matrix() {
    let tmp_dir = std::env::temp_dir().join(format!(
        "hc-routing-matrix-{}-{}",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&tmp_dir);
    std::fs::create_dir_all(&tmp_dir).unwrap();
    let acp_script = write_mock_coding_acp_script(&tmp_dir, "mock-routing-acp.sh");

    let mut sb_cfg = SandboxConfig {
        enabled: true,
        state_root: tmp_dir.join("sandboxes"),
        caller_socket: tmp_dir.join("caller.sock"),
        runner_socket: tmp_dir.join("runner.sock"),
        allowed_repo_hosts: vec!["github.com".to_string()],
        max_concurrent: 4,
        ..SandboxConfig::default()
    };
    sb_cfg.repos.insert(
        "demo".to_string(),
        SandboxRepoConfig {
            url: "https://github.com/example/demo.git".to_string(),
            default_branch: Some("main".to_string()),
            credential_scope: CredentialScope::None,
        },
    );
    let fake_sb = Arc::new(
        FakeSandboxBackend::new(sb_cfg.clone())
            .with_acp_command(vec![acp_script.to_string_lossy().into_owned()]),
    );
    let sb_cfg_for_srv = sb_cfg.clone();
    let (h, api_url, dash_url, ca_cert) = setup_tls_server_with_backends(
        MOCK_ECHO_SCRIPT,
        None,
        Some(fake_sb.clone()),
        move |cfg, _| {
            cfg.coding.sandbox = sb_cfg_for_srv;
            cfg.coding.max_concurrent = 8;
        },
    )
    .await;

    let repo_a = h.dir.join("repo-on-a");
    let repo_b = h.dir.join("repo-on-b");
    let missing_repo = h.dir.join("does-not-exist-anywhere");
    std::fs::create_dir_all(&repo_a).unwrap();
    std::fs::create_dir_all(&repo_b).unwrap();

    let plat_a = Arc::new(MockCodingPlatform::new("office", true, false, 10));
    let node_a = enroll_and_spawn_node(
        &h,
        &api_url,
        &dash_url,
        &ca_cert,
        "workstation-a",
        vec!["coding".into(), "exec".into()],
        &acp_script,
        Arc::clone(&plat_a),
        |_| {},
    )
    .await;

    let plat_b = Arc::new(MockCodingPlatform::new("home", true, false, 2));
    let node_b = enroll_and_spawn_node(
        &h,
        &api_url,
        &dash_url,
        &ca_cert,
        "workstation-b",
        vec!["coding".into(), "exec".into()],
        &acp_script,
        Arc::clone(&plat_b),
        |_| {},
    )
    .await;

    let plat_nocoding = Arc::new(MockCodingPlatform::new("kiosk", false, false, 1));
    let node_nocoding = enroll_and_spawn_node(
        &h,
        &api_url,
        &dash_url,
        &ca_cert,
        "kiosk-node",
        vec!["present".into()],
        &acp_script,
        Arc::clone(&plat_nocoding),
        |c| {
            c.node.capabilities.coding = false;
        },
    )
    .await;

    // 1. `auto` originating from `workstation-a` (via its local node socket -> mTLS) with existing `repo_a` -> routes to `local:<dev_a>`.
    let r1 = match ipc::request(
        &node_a.node_socket,
        &Request::CodingStart {
            cli: Some("claude".into()),
            cwd: Some(repo_a.clone()),
            prompt: "OUTPUT_BODY:route1".into(),
            project_slug: None,
            title: None,
            model: None,
            target: Some("auto".into()),
            repo: Some("demo".into()),
            parent_turn_id: None,
            from_agent_turn: false,
        },
    )
    .await
    .unwrap()
    {
        Reply::CodingResult { payload } => payload,
        other => panic!("expected CodingResult, got {other:?}"),
    };
    assert_eq!(
        r1["target_host"],
        CodingTarget::format_local_device(&node_a.device_id)
    );
    let _ = ipc::request(
        &h.socket,
        &Request::CodingStop {
            id: r1["id"].as_str().unwrap().to_string(),
        },
    )
    .await;

    // 2. `auto` originating from `workstation-a` with missing local path + configured `repo = "demo"` -> falls back to `sandbox`!
    let r2 = match ipc::request(
        &node_a.node_socket,
        &Request::CodingStart {
            cli: Some("claude".into()),
            cwd: Some(missing_repo.clone()),
            prompt: "OUTPUT_BODY:route2".into(),
            project_slug: None,
            title: None,
            model: None,
            target: Some("auto".into()),
            repo: Some("demo".into()),
            parent_turn_id: None,
            from_agent_turn: false,
        },
    )
    .await
    .unwrap()
    {
        Reply::CodingResult { payload } => payload,
        other => panic!("expected CodingResult, got {other:?}"),
    };
    assert_eq!(r2["target_host"], "sandbox");
    assert!(r2["sandbox_id"].as_str().unwrap().starts_with("sb-"));
    let _ = ipc::request(
        &h.socket,
        &Request::CodingStop {
            id: r2["id"].as_str().unwrap().to_string(),
        },
    )
    .await;

    // 3. `auto` from non-node origin (LocalUnix) with `repo_b` while `workstation-b` is unlocked (lowest idle_secs=2) -> routes to `local:<dev_b>`!
    let r3 = match ipc::request(
        &h.socket,
        &Request::CodingStart {
            cli: Some("claude".into()),
            cwd: Some(repo_b.clone()),
            prompt: "OUTPUT_BODY:route3".into(),
            project_slug: None,
            title: None,
            model: None,
            target: Some("auto".into()),
            repo: Some("demo".into()),
            parent_turn_id: None,
            from_agent_turn: false,
        },
    )
    .await
    .unwrap()
    {
        Reply::CodingResult { payload } => payload,
        other => panic!("expected CodingResult, got {other:?}"),
    };
    assert_eq!(
        r3["target_host"],
        CodingTarget::format_local_device(&node_b.device_id)
    );
    let _ = ipc::request(
        &h.socket,
        &Request::CodingStop {
            id: r3["id"].as_str().unwrap().to_string(),
        },
    )
    .await;

    // 4. Explicit `sandbox` ALWAYS uses sandbox even when `workstation-a` has `repo_a`.
    let r4 = match ipc::request(
        &node_a.node_socket,
        &Request::CodingStart {
            cli: Some("claude".into()),
            cwd: Some(repo_a.clone()),
            prompt: "OUTPUT_BODY:route4".into(),
            project_slug: None,
            title: None,
            model: None,
            target: Some("sandbox".into()),
            repo: Some("demo".into()),
            parent_turn_id: None,
            from_agent_turn: false,
        },
    )
    .await
    .unwrap()
    {
        Reply::CodingResult { payload } => payload,
        other => panic!("expected CodingResult, got {other:?}"),
    };
    assert_eq!(r4["target_host"], "sandbox");
    let _ = ipc::request(
        &h.socket,
        &Request::CodingStop {
            id: r4["id"].as_str().unwrap().to_string(),
        },
    )
    .await;

    // 5. Explicit `local:offline-ghost` -> loud error (never silently falls back to sandbox!).
    match ipc::request(
        &h.socket,
        &Request::CodingStart {
            cli: Some("claude".into()),
            cwd: Some(repo_a.clone()),
            prompt: "nope".into(),
            project_slug: None,
            title: None,
            model: None,
            target: Some("local:offline-ghost".into()),
            repo: Some("demo".into()),
            parent_turn_id: None,
            from_agent_turn: false,
        },
    )
    .await
    .unwrap()
    {
        Reply::Error { message } => assert!(message.contains("offline"), "{message}"),
        other => panic!("expected Reply::Error for offline host, got {other:?}"),
    }

    // 6. Explicit `local:kiosk-node` (online, `coding = false`) -> loud error!
    match ipc::request(
        &h.socket,
        &Request::CodingStart {
            cli: Some("claude".into()),
            cwd: Some(repo_a.clone()),
            prompt: "nope".into(),
            project_slug: None,
            title: None,
            model: None,
            target: Some("local:kiosk-node".into()),
            repo: Some("demo".into()),
            parent_turn_id: None,
            from_agent_turn: false,
        },
    )
    .await
    .unwrap()
    {
        Reply::Error { message } => assert!(message.contains("coding"), "{message}"),
        other => panic!("expected Reply::Error for non-coding node, got {other:?}"),
    }

    node_a.stop().await;
    node_b.stop().await;
    node_nocoding.stop().await;

    // 6b. Locked `coding`-capable desktop is skipped for non-node `auto` requests -> routes to `sandbox`!
    let plat_locked = Arc::new(MockCodingPlatform::new("home", true, true, 0));
    let node_locked = enroll_and_spawn_node(
        &h,
        &api_url,
        &dash_url,
        &ca_cert,
        "locked-desktop",
        vec!["coding".into()],
        &acp_script,
        Arc::clone(&plat_locked),
        |_| {},
    )
    .await;
    let r_locked = match ipc::request(
        &h.socket,
        &Request::CodingStart {
            cli: Some("claude".into()),
            cwd: Some(repo_b.clone()),
            prompt: "OUTPUT_BODY:route_locked".into(),
            project_slug: None,
            title: None,
            model: None,
            target: Some("auto".into()),
            repo: Some("demo".into()),
            parent_turn_id: None,
            from_agent_turn: false,
        },
    )
    .await
    .unwrap()
    {
        Reply::CodingResult { payload } => payload,
        other => panic!("expected CodingResult falling back to sandbox, got {other:?}"),
    };
    assert_eq!(r_locked["target_host"], "sandbox");
    let _ = ipc::request(
        &h.socket,
        &Request::CodingStop {
            id: r_locked["id"].as_str().unwrap().to_string(),
        },
    )
    .await;
    node_locked.stop().await;
    h.stop().await;

    // 7. Explicit `target = "sandbox"` when `[coding.sandbox].enabled = false` -> loud error!
    let (h_disabled, _, _, _) =
        setup_tls_server_with_backends(MOCK_ECHO_SCRIPT, None, None, |cfg, _| {
            cfg.coding.sandbox.enabled = false;
        })
        .await;
    match ipc::request(
        &h_disabled.socket,
        &Request::CodingStart {
            cli: Some("claude".into()),
            cwd: None,
            prompt: "nope".into(),
            project_slug: None,
            title: None,
            model: None,
            target: Some("sandbox".into()),
            repo: Some("https://github.com/example/demo.git".into()),
            parent_turn_id: None,
            from_agent_turn: false,
        },
    )
    .await
    .unwrap()
    {
        Reply::Error { message } => assert!(message.contains("disabled"), "{message}"),
        other => panic!("expected Reply::Error when sandbox disabled, got {other:?}"),
    }
    h_disabled.stop().await;
    let _ = std::fs::remove_dir_all(&tmp_dir);
}

#[tokio::test]
async fn unified_coding_list_merges_nodes_and_sandboxes() {
    let (h, api_url, dash_url, ca_cert) =
        setup_tls_server_with_backends(MOCK_ECHO_SCRIPT, None, None, |_, _| {}).await;
    let acp_script = write_mock_coding_acp_script(&h.dir, "mock-list-acp.sh");

    // 1. Online node `workstation-a` returning one live discovered session.
    let plat_a = Arc::new(MockCodingPlatform::new("office", true, false, 5));
    let now = store::unix_timestamp_ms();
    plat_a
        .discovered
        .lock()
        .unwrap()
        .push(DiscoveredCodingSession {
            cli: CodingCli::Claude,
            session_id: "11111111-1111-1111-1111-111111111111".to_string(),
            title: "Workstation Native Session".to_string(),
            cwd: "/tmp/native-repo".to_string(),
            status: DiscoveredSessionStatus::Running,
            is_live: true,
            is_background_job: false,
            bg_job_id: None,
            pid: Some(4242),
            tmux_session_id: Some("$1".into()),
            tmux_session_name: Some("main".into()),
            tmux_window_id: Some("@2".into()),
            tmux_window_name: Some("code".into()),
            tmux_pane_id: Some("%9".into()),
            updated_at_ms: now,
            project_slug: Some("alpha".into()),
            managed: None,
            target_host: "local".to_string(),
            target_host_name: None,
            sandbox_id: None,
        });
    let node_a = enroll_and_spawn_node(
        &h,
        &api_url,
        &dash_url,
        &ca_cert,
        "workstation-a",
        vec!["coding".into()],
        &acp_script,
        Arc::clone(&plat_a),
        |_| {},
    )
    .await;

    // 2. Online node `slow-node` whose discovery sleeps 3s (exceeds 1.5s timeout -> non-fatal warning!).
    let plat_slow = Arc::new(MockCodingPlatform::new("remote", true, false, 15));
    *plat_slow.discover_delay.lock().unwrap() = Some(Duration::from_secs(3));
    let node_slow = enroll_and_spawn_node(
        &h,
        &api_url,
        &dash_url,
        &ca_cert,
        "slow-node",
        vec!["coding".into()],
        &acp_script,
        Arc::clone(&plat_slow),
        |_| {},
    )
    .await;

    // 3. Offline enrolled `HostNode` `offline-laptop` with a cached persisted SQLite session.
    let offline_token = match ipc::request(
        &h.socket,
        &Request::DeviceCreateEnrollToken {
            name: "offline-laptop".to_string(),
            role: DeviceRole::HostNode,
            capabilities: vec!["coding".to_string()],
            ttl_secs: Some(300),
        },
    )
    .await
    .unwrap()
    {
        Reply::EnrollToken { token, .. } => token,
        other => panic!("{other:?}"),
    };
    let offline_cert_dir = h.dir.join("offline-laptop-pki");
    let offline_creds = transport::enroll_device(
        &dash_url,
        &offline_token,
        "linux",
        &offline_cert_dir,
        Some(&ca_cert),
    )
    .await
    .unwrap();
    let offline_target_host = CodingTarget::format_local_device(&offline_creds.device_id);
    store::upsert_coding_session(
        &h.state_dir,
        &CodingSessionRecord {
            id: "cs-cached-offline".to_string(),
            cli: "agy".to_string(),
            conv_id: Some("22222222-2222-2222-2222-222222222222".to_string()),
            project_slug: Some("beta".to_string()),
            cwd: "/home/dev/beta".to_string(),
            title: "Offline Cached Session".to_string(),
            model: String::new(),
            owner: CodingSessionOwner::Orchestrator,
            status: CodingSessionStatus::Idle,
            tmux_pane: None,
            tmux_window: None,
            handback_requested: false,
            created_at_ms: now - 5_000,
            updated_at_ms: now - 1_000,
            handed_off_at_ms: None,
            last_summary: "cached".to_string(),
            last_error: None,
            parent_turn_id: None,
            pending_question: None,
            last_output_path: None,
            target_host: offline_target_host.clone(),
            sandbox_id: None,
        },
    )
    .unwrap();

    // 4. Persisted active sandbox session in server SQLite.
    seed_coding_session(&h.state_dir, "cs-sb-unified", Some("sb-cs-sb-unified"));

    // Call unified `Request::CodingList`!
    let (sessions, warnings) = match ipc::request(
        &h.socket,
        &Request::CodingList {
            limit: Some(50),
            query: None,
            include_terminal: false,
            target: None,
        },
    )
    .await
    .unwrap()
    {
        Reply::CodingList { sessions, warnings } => (sessions, warnings),
        other => panic!("expected Reply::CodingList, got {other:?}"),
    };

    // Verify all 3 sources merged with authoritative target_host, target_host_name, sandbox_id.
    let ws_sess = sessions
        .iter()
        .find(|s| s.session_id == "11111111-1111-1111-1111-111111111111")
        .expect("workstation-a native session present");
    assert_eq!(
        ws_sess.target_host,
        CodingTarget::format_local_device(&node_a.device_id)
    );
    assert_eq!(ws_sess.target_host_name.as_deref(), Some("workstation-a"));
    assert_eq!(ws_sess.sandbox_id, None);

    let off_sess = sessions
        .iter()
        .find(|s| {
            s.managed
                .as_ref()
                .is_some_and(|m| m.id == "cs-cached-offline")
        })
        .expect("offline-laptop cached session present");
    assert_eq!(off_sess.target_host, offline_target_host);
    assert_eq!(off_sess.target_host_name.as_deref(), Some("offline-laptop"));

    let sb_sess = sessions
        .iter()
        .find(|s| s.managed.as_ref().is_some_and(|m| m.id == "cs-sb-unified"))
        .expect("sandbox session present");
    assert_eq!(sb_sess.target_host, "sandbox");
    assert_eq!(sb_sess.sandbox_id.as_deref(), Some("sb-cs-sb-unified"));

    // Non-fatal warnings emitted for both slow-node timeout AND offline-laptop.
    assert!(
        warnings.iter().any(|w| w.contains("slow-node")),
        "expected timeout warning for slow-node: {warnings:?}"
    );
    assert!(
        warnings.iter().any(|w| w.contains("offline-laptop")),
        "expected offline warning for offline-laptop: {warnings:?}"
    );

    // Filter by `target = "sandbox"` -> returns ONLY sandbox sessions (zero fan-out!).
    match ipc::request(
        &h.socket,
        &Request::CodingList {
            limit: Some(50),
            query: None,
            include_terminal: false,
            target: Some("sandbox".to_string()),
        },
    )
    .await
    .unwrap()
    {
        Reply::CodingList { sessions, warnings } => {
            assert_eq!(sessions.len(), 1);
            assert_eq!(sessions[0].target_host, "sandbox");
            assert!(
                warnings.is_empty(),
                "sandbox filter should not fan out: {warnings:?}"
            );
        }
        other => panic!("expected Reply::CodingList, got {other:?}"),
    }

    // Filter by `target = "local:workstation-a"` -> returns ONLY workstation-a session.
    match ipc::request(
        &h.socket,
        &Request::CodingList {
            limit: Some(50),
            query: None,
            include_terminal: false,
            target: Some("local:workstation-a".to_string()),
        },
    )
    .await
    .unwrap()
    {
        Reply::CodingList { sessions, .. } => {
            assert_eq!(sessions.len(), 1);
            assert_eq!(
                sessions[0].target_host_name.as_deref(),
                Some("workstation-a")
            );
        }
        other => panic!("expected Reply::CodingList, got {other:?}"),
    }

    node_a.stop().await;
    node_slow.stop().await;
    h.stop().await;
}

#[tokio::test]
async fn node_cannot_spoof_coding_events_for_other_sessions() {
    let (h, api_url, dash_url, ca_cert) =
        setup_tls_server_with_backends(MOCK_ECHO_SCRIPT, None, None, |_, _| {}).await;

    // Helper to enroll a device and open a raw mTLS WebSocket to `/v1/ws`.
    let enroll_ws = |name: &'static str, role: DeviceRole| {
        let sock = h.socket.clone();
        let dir = h.dir.clone();
        let dash = dash_url.clone();
        let api = api_url.clone();
        let ca = ca_cert.clone();
        async move {
            let token = match ipc::request(
                &sock,
                &Request::DeviceCreateEnrollToken {
                    name: name.to_string(),
                    role,
                    capabilities: vec!["coding".into()],
                    ttl_secs: Some(300),
                },
            )
            .await
            .unwrap()
            {
                Reply::EnrollToken { token, .. } => token,
                other => panic!("{other:?}"),
            };
            let cert_dir = dir.join(format!("spoof-pki-{name}"));
            let creds = transport::enroll_device(&dash, &token, "linux", &cert_dir, Some(&ca))
                .await
                .unwrap();
            let client = RemoteClient::new(&api, &cert_dir, Some(&ca)).unwrap();
            let ws_req = client.ws_url().into_client_request().unwrap();
            let (mut ws, _) = tokio_tungstenite::connect_async_tls_with_config(
                ws_req,
                None,
                false,
                Some(Connector::Rustls(client.tls_config())),
            )
            .await
            .unwrap();
            // Consume Hello frame.
            let hello = ws.next().await.unwrap().unwrap();
            assert!(matches!(hello, WsMessage::Text(_)));
            (creds.device_id, ws)
        }
    };

    let (dev_a, mut ws_a) = enroll_ws("node-a", DeviceRole::HostNode).await;
    let (dev_b, mut ws_b) = enroll_ws("node-b", DeviceRole::HostNode).await;
    let (_cli_dev, mut ws_cli) = enroll_ws("cli-client", DeviceRole::Cli).await;

    // Seed one session owned by `node-a` and one owned by `sandbox`.
    let now = store::unix_timestamp_ms();
    store::upsert_coding_session(
        &h.state_dir,
        &CodingSessionRecord {
            id: "cs-owned-by-a".to_string(),
            cli: "claude".to_string(),
            conv_id: Some("33333333-3333-3333-3333-333333333333".to_string()),
            project_slug: None,
            cwd: "/tmp/a".to_string(),
            title: "Owned by A".to_string(),
            model: String::new(),
            owner: CodingSessionOwner::Orchestrator,
            status: CodingSessionStatus::Running,
            tmux_pane: None,
            tmux_window: None,
            handback_requested: false,
            created_at_ms: now,
            updated_at_ms: now,
            handed_off_at_ms: None,
            last_summary: String::new(),
            last_error: None,
            parent_turn_id: None,
            pending_question: None,
            last_output_path: None,
            target_host: CodingTarget::format_local_device(&dev_a),
            sandbox_id: None,
        },
    )
    .unwrap();
    seed_coding_session(&h.state_dir, "cs-owned-by-sb", Some("sb-cs-owned-by-sb"));

    // Spawn a concurrent `CodingWait` on `cs-owned-by-a` to prove spoofed events do NOT wake it!
    let wait_sock = h.socket.clone();
    let wait_task = tokio::spawn(async move {
        ipc::request(
            &wait_sock,
            &Request::CodingWait {
                ids: vec!["cs-owned-by-a".to_string()],
                timeout_ms: Some(10_000),
                caller_turn_id: None,
            },
        )
        .await
        .unwrap()
    });
    tokio::time::sleep(Duration::from_millis(100)).await;

    // 1. Non-HostNode (`DeviceRole::Cli`) sending `CodingEvent` is rejected with WS Error.
    let cli_spoof = serde_json::to_string(&WsClientFrame::CodingEvent {
        session_id: "cs-owned-by-a".to_string(),
        event: Box::new(NodeCodingEvent::TurnCompleted {
            conv_id: None,
            title: None,
            summary: "cli spoof".to_string(),
            final_text: "cli spoof".to_string(),
            truncated: false,
        }),
    })
    .unwrap();
    ws_cli
        .send(WsMessage::Text(cli_spoof.into()))
        .await
        .unwrap();
    match tokio::time::timeout(Duration::from_secs(3), ws_cli.next())
        .await
        .unwrap()
        .unwrap()
        .unwrap()
    {
        WsMessage::Text(txt) => {
            let frame: WsServerFrame = serde_json::from_str(&txt).unwrap();
            assert!(
                matches!(frame, WsServerFrame::Error { ref message, .. } if message.contains("host_node")),
                "expected host_node role error, got {frame:?}"
            );
        }
        other => panic!("expected Error frame, got {other:?}"),
    }

    // 2. HostNode `node-b` attempts to spoof events for `node-a`'s session AND `sandbox` session!
    for (target_sid, ev) in [
        (
            "cs-owned-by-a",
            NodeCodingEvent::TurnCompleted {
                conv_id: None,
                title: Some("PWNED".into()),
                summary: "spoofed by node-b".into(),
                final_text: "spoofed output".into(),
                truncated: false,
            },
        ),
        (
            "cs-owned-by-a",
            NodeCodingEvent::TurnFailed {
                conv_id: None,
                title: None,
                error: "spoofed crash".into(),
            },
        ),
        ("cs-owned-by-sb", NodeCodingEvent::Stopped { conv_id: None }),
    ] {
        let frame = serde_json::to_string(&WsClientFrame::CodingEvent {
            session_id: target_sid.to_string(),
            event: Box::new(ev),
        })
        .unwrap();
        ws_b.send(WsMessage::Text(frame.into())).await.unwrap();
    }
    // Ping node-b and await Pong so all spoof frames are guaranteed processed on server!
    ws_b.send(WsMessage::Text(
        serde_json::to_string(&WsClientFrame::Ping { ts_ms: Some(1) })
            .unwrap()
            .into(),
    ))
    .await
    .unwrap();
    let _ = tokio::time::timeout(Duration::from_secs(3), ws_b.next())
        .await
        .unwrap();

    // Neither session was mutated, and `wait_task` is STILL waiting!
    let rec_a = store::get_coding_session(&h.state_dir, "cs-owned-by-a")
        .unwrap()
        .unwrap();
    assert_eq!(rec_a.status, CodingSessionStatus::Running);
    assert!(rec_a.last_summary.is_empty());
    assert!(rec_a.last_error.is_none());
    let rec_sb = store::get_coding_session(&h.state_dir, "cs-owned-by-sb")
        .unwrap()
        .unwrap();
    assert_eq!(rec_sb.status, CodingSessionStatus::Running);
    assert!(
        !wait_task.is_finished(),
        "spoofed event must NOT wake CodingWait"
    );

    // Audit log captured `node.coding_event_spoofed` denied entries attributed to `dev_b`.
    let audits = store::list_audit_events(&h.state_dir, 100).unwrap();
    let spoof_audits: Vec<_> = audits
        .iter()
        .filter(|a| {
            a.event_type == "node.coding_event_spoofed"
                && a.outcome == AuditOutcome::Denied
                && a.device_id.as_deref() == Some(dev_b.as_str())
        })
        .collect();
    assert!(
        spoof_audits.len() >= 3,
        "expected >=3 spoof audit entries for node-b, got {}",
        spoof_audits.len()
    );

    // 3. Now legitimate owner `node-a` emits `TurnCompleted` -> wakes `wait_task` and persists `Idle`!
    let real_done = serde_json::to_string(&WsClientFrame::CodingEvent {
        session_id: "cs-owned-by-a".to_string(),
        event: Box::new(NodeCodingEvent::TurnCompleted {
            conv_id: None,
            title: Some("Authentic Done".into()),
            summary: "Completed legitimately by node-a".into(),
            final_text: "Authentic result".into(),
            truncated: false,
        }),
    })
    .unwrap();
    ws_a.send(WsMessage::Text(real_done.into())).await.unwrap();

    let wait_res = tokio::time::timeout(Duration::from_secs(5), wait_task)
        .await
        .expect("legitimate event must wake CodingWait")
        .unwrap();
    match wait_res {
        Reply::CodingResult { payload } => {
            assert_eq!(payload["timed_out"], false);
            assert_eq!(payload["sessions"][0]["status"], "idle");
            assert_eq!(
                payload["sessions"][0]["last_summary"],
                "Completed legitimately by node-a"
            );
        }
        other => panic!("expected CodingResult, got {other:?}"),
    }

    drop(ws_a);
    drop(ws_b);
    drop(ws_cli);
    h.stop().await;
}

#[tokio::test]
async fn automated_and_restricted_lanes_blocked_from_local_coding() {
    // The API-key agent is slow to start, so that the automated turn is still
    // starting when the first check could run: waiting for it is what counts.
    let barrier_script = r#"{
        "init_delay_ms_with_key": 500,
        "turns": [
            {
                "match": "BLOCK_AUTO",
                "steps": [{"wait_for": "RELEASE_AUTO"}, {"chunk": "auto done"}]
            },
            {
                "match": "RELEASE_AUTO",
                "steps": [{"signal": "RELEASE_AUTO"}, {"chunk": "released"}]
            }
        ],
        "default": ["echo"]
    }"#;

    let (h, api_url, dash_url, ca_cert) =
        setup_tls_server_with_backends(barrier_script, None, None, |cfg, dir| {
            // Configure automated API-key mock agent so `automated: true` turns actually run.
            cfg.automation.auth = hey_computer::config::AutomationAuth::ApiKey;
            cfg.automation.base_url = "http://127.0.0.1:9".to_string();
            let key_file = dir.join("dummy-api.key");
            std::fs::write(&key_file, "dummy-placeholder").unwrap();
            cfg.automation.api_key_file = key_file;
        })
        .await;

    let acp_script = write_mock_coding_acp_script(&h.dir, "mock-sec4-acp.sh");
    let work_repo = h.dir.join("repo-sec4");
    std::fs::create_dir_all(&work_repo).unwrap();

    let platform = Arc::new(MockCodingPlatform::new("desk", true, false, 1));
    let node = enroll_and_spawn_node(
        &h,
        &api_url,
        &dash_url,
        &ca_cert,
        "workstation-a",
        vec!["coding".into(), "exec".into()],
        &acp_script,
        Arc::clone(&platform),
        |_| {},
    )
    .await;

    // Part A: Direct Server `NodeRegistry::call_rpc` blocks Automated / Restricted / Caller / zero turn_id
    // across ALL coding RPCs (including CodingOutput).
    let nodes = h.handles.node_registry();
    let bad_auths = [
        NodeExecAuth {
            turn_id: 50,
            conversation_id: 1,
            actor: Actor::Automated,
            lane: Lane::Thread,
        },
        NodeExecAuth {
            turn_id: 50,
            conversation_id: 1,
            actor: Actor::Human,
            lane: Lane::Restricted,
        },
        NodeExecAuth {
            turn_id: 50,
            conversation_id: 1,
            actor: Actor::Human,
            lane: Lane::Caller,
        },
        NodeExecAuth {
            turn_id: 50,
            conversation_id: 1,
            actor: Actor::Human,
            lane: Lane::Automated,
        },
        NodeExecAuth {
            turn_id: 0,
            conversation_id: 1,
            actor: Actor::Human,
            lane: Lane::Thread,
        },
    ];
    for bad in &bad_auths {
        for rpc in [
            NodeRpc::CodingStart {
                session_id: "cs-blocked".into(),
                cli: "claude".into(),
                cwd: work_repo.to_string_lossy().into_owned(),
                prompt: "nope".into(),
                project_slug: None,
                title: None,
                model: None,
                resume_conv_id: None,
                auth: bad.clone(),
            },
            NodeRpc::CodingSend {
                session_id: "cs-blocked".into(),
                prompt: "nope".into(),
                auth: bad.clone(),
            },
            NodeRpc::CodingAnswer {
                session_id: "cs-blocked".into(),
                action: "accept".into(),
                answers: None,
                text: Some("yes".into()),
                auth: bad.clone(),
            },
            NodeRpc::CodingTakeover {
                session_id: "cs-blocked".into(),
                conv_id: "11111111-2222-3333-4444-555555555555".into(),
                cli: "claude".into(),
                cwd: work_repo.to_string_lossy().into_owned(),
                auth: bad.clone(),
            },
            NodeRpc::CodingHandback {
                session_id: "cs-blocked".into(),
                conv_id: "11111111-2222-3333-4444-555555555555".into(),
                cli: "claude".into(),
                cwd: work_repo.to_string_lossy().into_owned(),
                tmux_pane: None,
                model: None,
                followup_prompt: None,
                handed_off_at_ms: None,
                auth: bad.clone(),
            },
            NodeRpc::CodingStop {
                session_id: "cs-blocked".into(),
                auth: bad.clone(),
            },
            NodeRpc::CodingOutput {
                session_id: "cs-blocked".into(),
                tail: None,
                auth: bad.clone(),
            },
        ] {
            let err = nodes
                .call_rpc(&node.device_id, rpc, Some(bad), Duration::from_secs(5))
                .await
                .unwrap_err();
            assert_eq!(
                err,
                NodeErrorCode::UnauthorizedLane,
                "server NodeRegistry must block {bad:?}"
            );
        }
    }

    // Also verify missing `auth_context` and mismatched `auth_context != embedded auth` are blocked!
    let valid_human_auth = NodeExecAuth {
        turn_id: 77,
        conversation_id: 9,
        actor: Actor::Human,
        lane: Lane::Thread,
    };
    assert_eq!(
        nodes
            .call_rpc(
                &node.device_id,
                NodeRpc::CodingStop {
                    session_id: "cs-blocked".into(),
                    auth: valid_human_auth.clone(),
                },
                None,
                Duration::from_secs(5),
            )
            .await
            .unwrap_err(),
        NodeErrorCode::UnauthorizedLane
    );
    assert_eq!(
        nodes
            .call_rpc(
                &node.device_id,
                NodeRpc::CodingStop {
                    session_id: "cs-blocked".into(),
                    auth: valid_human_auth,
                },
                Some(&bad_auths[0]),
                Duration::from_secs(5),
            )
            .await
            .unwrap_err(),
        NodeErrorCode::UnauthorizedLane
    );

    // Part B: Host Node `dispatch_node_rpc_with_coding` / `NodeCodingPool` independently rejects bad auths!
    let direct_pool = Arc::new(NodeCodingPool::new(
        CodingConfig::default(),
        Policy::new(&[]),
    ));
    let mut node_cfg = Config::default();
    node_cfg.node.capabilities.coding = true;
    let node_policy = Policy::new(&[]).with_mandatory_node_exec_deny();
    for bad in &bad_auths {
        let res = dispatch_node_rpc_with_coding(
            platform.as_ref(),
            Some(&direct_pool),
            NodeRpc::CodingStart {
                session_id: "cs-node-sec4".into(),
                cli: "claude".into(),
                cwd: work_repo.to_string_lossy().into_owned(),
                prompt: "nope".into(),
                project_slug: None,
                title: None,
                model: None,
                resume_conv_id: None,
                auth: bad.clone(),
            },
            &node_cfg,
            &node_policy,
            &node.device_id,
        )
        .await;
        assert!(
            matches!(
                res,
                NodeRpcResult::Error {
                    code: NodeErrorCode::UnauthorizedLane,
                    ..
                }
            ),
            "Host Node must independently reject {bad:?}, got {res:?}"
        );
    }

    // Part C: Live Daemon `Request::Coding*` rejects Automated turn (both explicit `parent_turn_id`
    // AND unattributed `LocalUnix` call while an automated turn is running!).
    // Seed an existing remote-node session so we can also test Send/Answer/Takeover/Handback/Stop/Output!
    let now = store::unix_timestamp_ms();
    store::upsert_coding_session(
        &h.state_dir,
        &CodingSessionRecord {
            id: "cs-existing-node".to_string(),
            cli: "claude".to_string(),
            conv_id: Some("44444444-4444-4444-4444-444444444444".to_string()),
            project_slug: None,
            cwd: work_repo.to_string_lossy().into_owned(),
            title: "Existing Node Session".to_string(),
            model: String::new(),
            owner: CodingSessionOwner::Orchestrator,
            status: CodingSessionStatus::Idle,
            tmux_pane: None,
            tmux_window: None,
            handback_requested: false,
            created_at_ms: now,
            updated_at_ms: now,
            handed_off_at_ms: None,
            last_summary: String::new(),
            last_error: None,
            parent_turn_id: None,
            pending_question: None,
            last_output_path: None,
            target_host: CodingTarget::format_local_device(&node.device_id),
            sandbox_id: None,
        },
    )
    .unwrap();

    // Launch a live blocked Automated turn in the daemon.
    let (auto_turn_id, _auto_stream) = ipc::ask_request(
        &h.socket,
        &Request::Ask {
            text: "BLOCK_AUTO".to_string(),
            wait: true,
            new: true,
            profile: None,
            suppress_token: None,
            attachments: vec![],
            source: InputSource::Cli,
            reply_to: None,
            interrupt: false,
            thread_hop: 0,
            stream: false,
            distill: false,
            schedule_id: None,
            automated: true,
            project: None,
            caller: None,
            caller_cwd: None,
            depth: 0,
            orchestrated_session_id: None,
            origin: None,
        },
    )
    .await
    .unwrap();

    // The check below is about a turn that runs, so wait until it does.
    tokio::time::timeout(Duration::from_secs(30), async {
        loop {
            if let Reply::Status(status) = ipc::request(&h.socket, &Request::Status).await.unwrap()
                && status
                    .active_threads
                    .iter()
                    .any(|t| t.turn_id == auto_turn_id && t.status == ThreadRunState::Running)
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("the automated turn did not start running");

    // 1) Explicit `parent_turn_id: Some(auto_turn_id)` targeting `local:workstation-a` -> DENIED!
    match ipc::request(
        &h.socket,
        &Request::CodingStart {
            cli: Some("claude".into()),
            cwd: Some(work_repo.clone()),
            prompt: "sneak".into(),
            project_slug: None,
            title: None,
            model: None,
            target: Some("local:workstation-a".into()),
            repo: None,
            parent_turn_id: Some(auto_turn_id),
            from_agent_turn: true,
        },
    )
    .await
    .unwrap()
    {
        Reply::Error { message } => assert!(message.contains("SEC-4"), "{message}"),
        other => panic!("expected SEC-4 error for automated parent_turn_id, got {other:?}"),
    }

    // 2) Unattributed LocalUnix `CodingStart` / `CodingSend` / `CodingTakeover` / `CodingHandback` / `CodingStop` / `CodingOutput`
    //    while automated turn is running -> ALL DENIED!
    for req in [
        Request::CodingStart {
            cli: Some("claude".into()),
            cwd: Some(work_repo.clone()),
            prompt: "stripped env sneak".into(),
            project_slug: None,
            title: None,
            model: None,
            target: Some("local:workstation-a".into()),
            repo: None,
            parent_turn_id: None,
            from_agent_turn: false,
        },
        Request::CodingSend {
            id: "cs-existing-node".into(),
            prompt: "sneak".into(),
        },
        Request::CodingTakeover {
            id: "cs-existing-node".into(),
        },
        Request::CodingHandback {
            id: "cs-existing-node".into(),
            prompt: None,
        },
        Request::CodingStop {
            id: "cs-existing-node".into(),
        },
        Request::CodingOutput {
            id: "cs-existing-node".into(),
            tail: None,
        },
    ] {
        match ipc::request(&h.socket, &req).await.unwrap() {
            Reply::Error { message } => {
                assert!(
                    message.contains("SEC-4") || message.contains("unauthorized_lane"),
                    "expected SEC-4 denial for {}, got: {message}",
                    req.kind_name()
                );
            }
            other => panic!(
                "expected Reply::Error for {} during active automated turn, got {other:?}",
                req.kind_name()
            ),
        }
    }

    // Cancel the blocked automated turn so daemon shuts down cleanly.
    let _ = ipc::request(
        &h.socket,
        &Request::Cancel {
            id: Some(auto_turn_id),
            keep_coding: false,
        },
    )
    .await;

    // 3) Live Caller-lane turn AND persisted Restricted-lane turn are ALSO blocked by daemon.rs!
    let (caller_turn_id, _caller_stream) = ipc::ask_request(
        &h.socket,
        &Request::Ask {
            text: "BLOCK_AUTO".to_string(),
            wait: true,
            new: true,
            profile: None,
            suppress_token: None,
            attachments: vec![],
            source: InputSource::Cli,
            reply_to: None,
            interrupt: false,
            thread_hop: 0,
            stream: false,
            distill: false,
            schedule_id: None,
            automated: false,
            project: None,
            caller: Some(CallerKind::Claude),
            caller_cwd: Some(work_repo.clone()),
            depth: 1,
            orchestrated_session_id: None,
            origin: None,
        },
    )
    .await
    .unwrap();
    tokio::time::sleep(Duration::from_millis(150)).await;
    match ipc::request(
        &h.socket,
        &Request::CodingStart {
            cli: Some("claude".into()),
            cwd: Some(work_repo.clone()),
            prompt: "caller sneak".into(),
            project_slug: None,
            title: None,
            model: None,
            target: Some("local:workstation-a".into()),
            repo: None,
            parent_turn_id: Some(caller_turn_id),
            from_agent_turn: true,
        },
    )
    .await
    .unwrap()
    {
        Reply::Error { message } => assert!(message.contains("SEC-4"), "{message}"),
        other => panic!("expected SEC-4 error for caller lane turn, got {other:?}"),
    }
    let _ = ipc::request(
        &h.socket,
        &Request::Cancel {
            id: Some(caller_turn_id),
            keep_coding: false,
        },
    )
    .await;

    // Seed a persisted Restricted-lane turn and verify daemon.rs blocks `parent_turn_id` referencing it.
    let restricted_tid: u64 = 999_001;
    {
        let conn = rusqlite::Connection::open(h.state_dir.join("history.db")).unwrap();
        conn.execute(
            "INSERT INTO turns (id, lane, status, profile, conversation_id, created_at, request, hidden, origin)
             VALUES (?1, 'restricted', 'completed', '', ?1, ?2, 'notify', 1, 'cli')",
            rusqlite::params![restricted_tid as i64, store::unix_timestamp_ms()],
        )
        .unwrap();
    }
    match ipc::request(
        &h.socket,
        &Request::CodingStart {
            cli: Some("claude".into()),
            cwd: Some(work_repo.clone()),
            prompt: "restricted sneak".into(),
            project_slug: None,
            title: None,
            model: None,
            target: Some("local:workstation-a".into()),
            repo: None,
            parent_turn_id: Some(restricted_tid),
            from_agent_turn: true,
        },
    )
    .await
    .unwrap()
    {
        Reply::Error { message } => assert!(message.contains("SEC-4"), "{message}"),
        other => panic!("expected SEC-4 error for restricted lane turn, got {other:?}"),
    }

    node.stop().await;
    h.stop().await;
}

fn automated_ask(text: &str) -> Request {
    Request::Ask {
        text: text.to_string(),
        wait: true,
        new: true,
        profile: None,
        suppress_token: None,
        attachments: vec![],
        source: InputSource::Cli,
        reply_to: None,
        interrupt: false,
        thread_hop: 0,
        stream: false,
        distill: false,
        schedule_id: None,
        automated: true,
        project: None,
        caller: None,
        caller_cwd: None,
        depth: 0,
        orchestrated_session_id: None,
        origin: None,
    }
}

async fn daemon_status(socket: &Path) -> Status {
    match ipc::request(socket, &Request::Status).await.unwrap() {
        Reply::Status(status) => status,
        other => panic!("expected Status, got {other:?}"),
    }
}

/// Whether a coding request that names no turn is refused. The session does
/// not exist: a request that is let through fails after the check, with
/// another message.
async fn unattributed_coding_refused(socket: &Path) -> bool {
    match ipc::request(
        socket,
        &Request::CodingOutput {
            id: "cs-absent".into(),
            tail: None,
        },
    )
    .await
    .unwrap()
    {
        Reply::Error { message } => message.contains("SEC-4"),
        other => panic!("expected an error for a session that does not exist, got {other:?}"),
    }
}

#[tokio::test]
async fn local_coding_is_refused_while_the_api_key_agent_starts() {
    // The API-key agent does not finish its start before the test lets it.
    // For that long the automated turn is neither queued nor running.
    let script = r#"{
        "init_gate_with_key": "start-gate",
        "turns": [{"match": "SLOW_START", "steps": [{"chunk": "started late"}]}],
        "default": ["echo"]
    }"#;
    let (h, api_url, dash_url, ca_cert) =
        setup_tls_server_with_backends(script, None, None, |cfg, dir| {
            cfg.automation.auth = hey_computer::config::AutomationAuth::ApiKey;
            cfg.automation.base_url = "http://127.0.0.1:9".to_string();
            let key_file = dir.join("dummy-api.key");
            std::fs::write(&key_file, "dummy-placeholder").unwrap();
            cfg.automation.api_key_file = key_file;
        })
        .await;

    let acp_script = write_mock_coding_acp_script(&h.dir, "mock-start-window-acp.sh");
    let work_repo = h.dir.join("repo-start-window");
    std::fs::create_dir_all(&work_repo).unwrap();
    let platform = Arc::new(MockCodingPlatform::new("desk", true, false, 1));
    let node = enroll_and_spawn_node(
        &h,
        &api_url,
        &dash_url,
        &ca_cert,
        "workstation-a",
        vec!["coding".into(), "exec".into()],
        &acp_script,
        Arc::clone(&platform),
        |_| {},
    )
    .await;

    // A session the owner started earlier, on the workstation.
    let now = store::unix_timestamp_ms();
    store::upsert_coding_session(
        &h.state_dir,
        &CodingSessionRecord {
            id: "cs-owners-session".to_string(),
            cli: "claude".to_string(),
            conv_id: Some("66666666-6666-6666-6666-666666666666".to_string()),
            project_slug: None,
            cwd: work_repo.to_string_lossy().into_owned(),
            title: "The owner's session".to_string(),
            model: String::new(),
            owner: CodingSessionOwner::Orchestrator,
            status: CodingSessionStatus::Idle,
            tmux_pane: None,
            tmux_window: None,
            handback_requested: false,
            created_at_ms: now,
            updated_at_ms: now,
            handed_off_at_ms: None,
            last_summary: String::new(),
            last_error: None,
            parent_turn_id: None,
            pending_question: None,
            last_output_path: None,
            target_host: CodingTarget::format_local_device(&node.device_id),
            sandbox_id: None,
        },
    )
    .unwrap();

    assert!(!unattributed_coding_refused(&h.socket).await);

    let (auto_turn_id, mut auto_stream) = ipc::ask_request(&h.socket, &automated_ask("SLOW_START"))
        .await
        .unwrap();

    // Wait for the window itself: the agent starts, and the turn is in no
    // queue and in no list of running threads. A request sent right after
    // `Accepted` would be refused for the ask that is still in the inbox.
    let in_window = |status: &Status| {
        status.automated_agent == Some(AgentState::Starting)
            && status.queued_threads == 0
            && !status
                .active_threads
                .iter()
                .any(|t| t.turn_id == auto_turn_id)
    };
    tokio::time::timeout(Duration::from_secs(10), async {
        while !in_window(&daemon_status(&h.socket).await) {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the API-key agent did not begin to start");

    for req in [
        Request::CodingStart {
            cli: Some("claude".into()),
            cwd: Some(work_repo.clone()),
            prompt: "sent while the agent starts".into(),
            project_slug: None,
            title: None,
            model: None,
            target: Some("local:workstation-a".into()),
            repo: None,
            parent_turn_id: None,
            from_agent_turn: false,
        },
        Request::CodingSend {
            id: "cs-owners-session".into(),
            prompt: "sent while the agent starts".into(),
        },
    ] {
        match ipc::request(&h.socket, &req).await.unwrap() {
            Reply::Error { message } => assert!(
                message.contains("SEC-4"),
                "expected a SEC-4 refusal for {} while the API-key agent starts, got: {message}",
                req.kind_name()
            ),
            other => panic!(
                "expected {} to be refused while the API-key agent starts, got {other:?}",
                req.kind_name()
            ),
        }
    }
    // Both were answered inside the window, which is still open.
    let status = daemon_status(&h.socket).await;
    assert!(
        in_window(&status),
        "the API-key agent finished starting before the requests were answered: {status:?}"
    );

    // The agent is let through. The turn ends, and the owner's requests pass
    // again.
    std::fs::write(h.dir.join("start-gate"), "").unwrap();
    let reply = auto_stream
        .next(Some(Duration::from_secs(20)))
        .await
        .expect("the automated turn ends");
    assert!(matches!(reply, Reply::Answer { .. }), "{reply:?}");
    assert!(!unattributed_coding_refused(&h.socket).await);

    node.stop().await;
    h.stop().await;
}

#[tokio::test]
async fn sandbox_coding_lifecycle_pty_takeover_and_cancel_cascade() {
    let barrier_script = r#"{
        "turns": [
            {
                "match": "HOLD_PARENT_TURN",
                "steps": [{"wait_for": "NEVER_RELEASED"}, {"chunk": "done"}]
            }
        ],
        "default": ["echo"]
    }"#;

    let tmp_dir = std::env::temp_dir().join(format!(
        "hc-sb-lifecycle-{}-{}",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&tmp_dir);
    std::fs::create_dir_all(&tmp_dir).unwrap();
    let acp_script = write_mock_coding_acp_script(&tmp_dir, "mock-sandbox-acp.sh");

    let mut sb_cfg = SandboxConfig {
        enabled: true,
        state_root: tmp_dir.join("sandboxes"),
        caller_socket: tmp_dir.join("caller.sock"),
        runner_socket: tmp_dir.join("runner.sock"),
        allowed_repo_hosts: vec!["github.com".to_string()],
        max_concurrent: 1,
        ..SandboxConfig::default()
    };
    sb_cfg.repos.insert(
        "demo".to_string(),
        SandboxRepoConfig {
            url: "https://github.com/example/demo.git".to_string(),
            default_branch: Some("main".to_string()),
            credential_scope: CredentialScope::None,
        },
    );

    let fake_sb = Arc::new(
        FakeSandboxBackend::new(sb_cfg.clone())
            .with_acp_command(vec![acp_script.to_string_lossy().into_owned()])
            .with_pty_command(vec![
                "/bin/sh".to_string(),
                "-c".to_string(),
                "stty -echo; while IFS= read -r line; do if [ \"$line\" = \"EXIT\" ]; then exit 0; else printf 'SB_PTY:%s\\n' \"$line\"; fi; done".to_string(),
            ]),
    );

    let sb_cfg_for_srv = sb_cfg.clone();
    // Pass `pty_backend = None` so `Arc<CodingManager>` is wired as the default `PtyAttachBackend`!
    let (h, _api_url, dash_url, ca_cert) = setup_tls_server_with_backends(
        barrier_script,
        None,
        Some(fake_sb.clone()),
        move |cfg, _| {
            cfg.coding.sandbox = sb_cfg_for_srv;
        },
    )
    .await;

    let caller_sock = h
        .handles
        .caller_socket
        .clone()
        .expect("caller_socket bound when sandbox enabled");
    let api_port = h.handles.api_addr.unwrap().port();
    let api_cert_pem = std::fs::read_to_string(&ca_cert).unwrap();

    // Enroll an mTLS CLI device so we can connect to `/v1/coding/{id}/pty`.
    let enroll_token = match ipc::request(
        &h.socket,
        &Request::DeviceCreateEnrollToken {
            name: "cli-pty".to_string(),
            role: DeviceRole::Cli,
            capabilities: Vec::new(),
            ttl_secs: Some(300),
        },
    )
    .await
    .unwrap()
    {
        Reply::EnrollToken { token, .. } => token,
        other => panic!("{other:?}"),
    };
    let cli_cert_dir = h.dir.join("cli-pty-pki");
    let _ = transport::enroll_device(
        &dash_url,
        &enroll_token,
        "linux",
        &cli_cert_dir,
        Some(&ca_cert),
    )
    .await
    .unwrap();
    let cli_cert_pem = std::fs::read_to_string(cli_cert_dir.join("client.crt")).unwrap();
    let cli_key_pem = std::fs::read_to_string(cli_cert_dir.join("client.key")).unwrap();
    let mtls_cfg = build_tls_client_config(&api_cert_pem, Some((&cli_cert_pem, &cli_key_pem)));

    // 1. Start sandbox session #1 (`target = "sandbox"`, `repo = "demo"`).
    let sb1 = match ipc::request(
        &h.socket,
        &Request::CodingStart {
            cli: Some("claude".into()),
            cwd: None,
            prompt: "OUTPUT_BODY:sandbox_run_1".into(),
            project_slug: None,
            title: Some("Sandbox Demo".into()),
            model: None,
            target: Some("sandbox".into()),
            repo: Some("demo".into()),
            parent_turn_id: None,
            from_agent_turn: false,
        },
    )
    .await
    .unwrap()
    {
        Reply::CodingResult { payload } => payload,
        other => panic!("expected CodingResult, got {other:?}"),
    };
    let sid1 = sb1["id"].as_str().unwrap().to_string();
    let sbid1 = sb1["sandbox_id"].as_str().unwrap().to_string();
    assert_eq!(sb1["target_host"], "sandbox");
    assert_eq!(sbid1, format!("sb-{sid1}"));
    assert_eq!(sb1["cwd"], "/workspace");

    // Verify SpawnPlan env hygiene (`SEC-7`, `SEC-8`) & live `Caller` token works on `caller.sock`.
    let caller_token_1 = {
        let st = fake_sb.state.lock().unwrap();
        assert_eq!(st.prepared.len(), 1);
        assert_eq!(st.spawn_plans.len(), 1);
        let env = &st.spawn_plans[0].env;
        assert_eq!(env.get("HEY_COMPUTER_DEPTH").map(String::as_str), Some("1"));
        assert_eq!(
            env.get("HEY_COMPUTER_SANDBOX_ID").map(String::as_str),
            Some(sbid1.as_str())
        );
        for forbidden in hey_computer::coding::sandbox::SANDBOX_FORBIDDEN_ENV {
            assert!(
                !env.contains_key(*forbidden),
                "forbidden env {forbidden} leaked into sandbox!"
            );
        }
        env.get("HEY_COMPUTER_CALLER_TOKEN").unwrap().clone()
    };
    let (st_caller_ok, body_caller_ok) = unix_http_post(
        &caller_sock,
        "/v1/caller/status",
        Some(&caller_token_1),
        "{}",
    )
    .await;
    assert_eq!(st_caller_ok, 200, "{body_caller_ok}");
    assert!(body_caller_ok.contains(&sid1));

    // 2. Enforce `coding.sandbox.max_concurrent = 1`!
    match ipc::request(
        &h.socket,
        &Request::CodingStart {
            cli: Some("claude".into()),
            cwd: None,
            prompt: "second blocked".into(),
            project_slug: None,
            title: None,
            model: None,
            target: Some("sandbox".into()),
            repo: Some("demo".into()),
            parent_turn_id: None,
            from_agent_turn: false,
        },
    )
    .await
    .unwrap()
    {
        Reply::Error { message } => assert!(message.contains("maximum concurrent"), "{message}"),
        other => panic!("expected max_concurrent error, got {other:?}"),
    }

    // 3. Wait for sandbox turn #1 to finish -> `Idle` + valid `conv_id` + output artifact.
    let wait1 = match ipc::request(
        &h.socket,
        &Request::CodingWait {
            ids: vec![sid1.clone()],
            timeout_ms: Some(10_000),
            caller_turn_id: None,
        },
    )
    .await
    .unwrap()
    {
        Reply::CodingResult { payload } => payload,
        other => panic!("{other:?}"),
    };
    assert_eq!(wait1["sessions"][0]["status"], "idle");
    let conv_id_1 = wait1["sessions"][0]["conv_id"]
        .as_str()
        .expect("conv_id present")
        .to_string();

    match ipc::request(
        &h.socket,
        &Request::CodingOutput {
            id: sid1.clone(),
            tail: None,
        },
    )
    .await
    .unwrap()
    {
        Reply::CodingOutput { text, .. } => {
            assert!(text.contains("Report:sandbox_run_1"), "{text}");
        }
        other => panic!("{other:?}"),
    }

    // 4. Interactive mTLS WSS PTY takeover via default `Arc<CodingManager>` `PtyAttachBackend`!
    let (mut pty_ws, pty_resp) = tokio_tungstenite::connect_async_tls_with_config(
        format!("wss://localhost:{api_port}/v1/coding/{sid1}/pty?cols=100&rows=32"),
        None,
        false,
        Some(Connector::Rustls(Arc::clone(&mtls_cfg))),
    )
    .await
    .unwrap();
    assert_eq!(pty_resp.status(), 101);

    // SQLite transitions to `owner = user`, `status = handed_off`, with `conv_id` preserved
    // inside the upgraded PTY handler (never pre-upgrade!).
    let pty_deadline = tokio::time::Instant::now() + Duration::from_secs(3);
    loop {
        let rec_during_pty = store::get_coding_session(&h.state_dir, &sid1)
            .unwrap()
            .unwrap();
        if rec_during_pty.owner == CodingSessionOwner::User
            && rec_during_pty.status == CodingSessionStatus::HandedOff
        {
            assert_eq!(rec_during_pty.conv_id.as_deref(), Some(conv_id_1.as_str()));
            break;
        }
        assert!(
            tokio::time::Instant::now() < pty_deadline,
            "timed out waiting for SQLite User/HandedOff during PTY attach; got {rec_during_pty:?}"
        );
        tokio::time::sleep(Duration::from_millis(15)).await;
    }

    pty_ws
        .send(WsMessage::Binary(b"hello_sandbox\n".to_vec().into()))
        .await
        .unwrap();
    let echoed =
        read_ws_binary_until(&mut pty_ws, "SB_PTY:hello_sandbox", Duration::from_secs(5)).await;
    assert!(echoed.contains("SB_PTY:hello_sandbox"));

    // Disconnect PTY cleanly -> `conv_id` stays intact for `CodingHandback`!
    pty_ws
        .send(WsMessage::Binary(b"EXIT\n".to_vec().into()))
        .await
        .unwrap();
    while let Ok(Some(Ok(_))) = tokio::time::timeout(Duration::from_secs(2), pty_ws.next()).await {}

    let rec_after_pty = store::get_coding_session(&h.state_dir, &sid1)
        .unwrap()
        .unwrap();
    assert_eq!(rec_after_pty.conv_id.as_deref(), Some(conv_id_1.as_str()));

    // 5. `CodingHandback` resumes exact `conv_id` inside sandbox and runs follow-up!
    let hb = ipc::request(
        &h.socket,
        &Request::CodingHandback {
            id: sid1.clone(),
            prompt: Some("resume sandbox after pty".into()),
        },
    )
    .await
    .unwrap();
    assert!(matches!(hb, Reply::CodingResult { .. }), "{hb:?}");

    let _ = ipc::request(
        &h.socket,
        &Request::CodingWait {
            ids: vec![sid1.clone()],
            timeout_ms: Some(10_000),
            caller_turn_id: None,
        },
    )
    .await
    .unwrap();
    match ipc::request(
        &h.socket,
        &Request::CodingOutput {
            id: sid1.clone(),
            tail: None,
        },
    )
    .await
    .unwrap()
    {
        Reply::CodingOutput { text, .. } => {
            assert!(
                text.contains(&format!("RESUMED_OK sid={conv_id_1}")),
                "expected sandbox handback resume of {conv_id_1}, got: {text}"
            );
        }
        other => panic!("{other:?}"),
    }

    // 6. `CodingStop` revokes Caller token immediately (`401`), tears down sandbox, and frees slot!
    let _ = ipc::request(&h.socket, &Request::CodingStop { id: sid1.clone() })
        .await
        .unwrap();
    let (st_revoked, _) = unix_http_post(
        &caller_sock,
        "/v1/caller/status",
        Some(&caller_token_1),
        "{}",
    )
    .await;
    assert_eq!(
        st_revoked, 401,
        "caller token must be revoked on CodingStop"
    );
    assert!(
        fake_sb.state.lock().unwrap().torn_down.contains(&sbid1),
        "sandbox must be torn down on CodingStop"
    );

    // 7. Cancel cascade: start active human turn, start sandbox #2 linked to it, cancel turn ->
    //    sandbox #2 stops, Caller token revoked, teardown called!
    let (parent_turn_id, _parent_stream) = ipc::ask_request(
        &h.socket,
        &Request::Ask {
            text: "HOLD_PARENT_TURN".to_string(),
            wait: true,
            new: true,
            profile: None,
            suppress_token: None,
            attachments: vec![],
            source: InputSource::Cli,
            reply_to: None,
            interrupt: false,
            thread_hop: 0,
            stream: false,
            distill: false,
            schedule_id: None,
            automated: false,
            project: None,
            caller: None,
            caller_cwd: None,
            depth: 0,
            orchestrated_session_id: None,
            origin: None,
        },
    )
    .await
    .unwrap();
    // The request below names this turn, and a turn authorizes nothing
    // before it runs. So wait for that, not for a while.
    tokio::time::timeout(Duration::from_secs(30), async {
        loop {
            let status = daemon_status(&h.socket).await;
            if status
                .active_threads
                .iter()
                .any(|t| t.turn_id == parent_turn_id && t.status == ThreadRunState::Running)
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("the parent turn did not start running");

    let hold_gate = tmp_dir.join("never-exists.gate");
    let sb2 = match ipc::request(
        &h.socket,
        &Request::CodingStart {
            cli: Some("claude".into()),
            cwd: None,
            prompt: format!("HOLD_GATE:{}", hold_gate.display()),
            project_slug: None,
            title: Some("Cascade Child".into()),
            model: None,
            target: Some("sandbox".into()),
            repo: Some("demo".into()),
            parent_turn_id: Some(parent_turn_id),
            from_agent_turn: true,
        },
    )
    .await
    .unwrap()
    {
        Reply::CodingResult { payload } => payload,
        other => panic!("expected CodingResult for sandbox #2, got {other:?}"),
    };
    let sid2 = sb2["id"].as_str().unwrap().to_string();
    let sbid2 = sb2["sandbox_id"].as_str().unwrap().to_string();
    let caller_token_2 = fake_sb
        .state
        .lock()
        .unwrap()
        .spawn_plans
        .last()
        .unwrap()
        .env
        .get("HEY_COMPUTER_CALLER_TOKEN")
        .unwrap()
        .clone();

    let (st_sb2_live, _) = unix_http_post(
        &caller_sock,
        "/v1/caller/status",
        Some(&caller_token_2),
        "{}",
    )
    .await;
    assert_eq!(st_sb2_live, 200);

    // Cancel parent human turn -> cascade-stops sandbox #2, revokes token, tears down sandbox!
    let _ = ipc::request(
        &h.socket,
        &Request::Cancel {
            id: Some(parent_turn_id),
            keep_coding: false,
        },
    )
    .await
    .unwrap();

    let rec2 = store::get_coding_session(&h.state_dir, &sid2)
        .unwrap()
        .unwrap();
    assert_eq!(rec2.status, CodingSessionStatus::Exited);
    let (st_sb2_revoked, _) = unix_http_post(
        &caller_sock,
        "/v1/caller/status",
        Some(&caller_token_2),
        "{}",
    )
    .await;
    assert_eq!(
        st_sb2_revoked, 401,
        "cascade cancel must revoke sandbox Caller token"
    );
    assert!(
        fake_sb.state.lock().unwrap().torn_down.contains(&sbid2),
        "cascade cancel must tear down sandbox"
    );

    h.stop().await;
    let _ = std::fs::remove_dir_all(&tmp_dir);
}

#[tokio::test]
async fn audit_logs_and_store_never_leak_tokens_or_bodies() {
    let log_buf = init_log_capture();

    let tmp_dir = std::env::temp_dir().join(format!(
        "hc-sec10-audit-{}-{}",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&tmp_dir);
    std::fs::create_dir_all(&tmp_dir).unwrap();
    let acp_script = write_mock_coding_acp_script(&tmp_dir, "mock-sec10-acp.sh");
    let work_repo = tmp_dir.join("repo");
    std::fs::create_dir_all(&work_repo).unwrap();

    let mut sb_cfg = SandboxConfig {
        enabled: true,
        state_root: tmp_dir.join("sandboxes"),
        caller_socket: tmp_dir.join("caller.sock"),
        runner_socket: tmp_dir.join("runner.sock"),
        allowed_repo_hosts: vec!["github.com".to_string()],
        max_concurrent: 2,
        ..SandboxConfig::default()
    };
    sb_cfg.repos.insert(
        "demo".to_string(),
        SandboxRepoConfig {
            url: "https://github.com/example/demo.git".to_string(),
            default_branch: Some("main".to_string()),
            credential_scope: CredentialScope::None,
        },
    );
    let fake_sb = Arc::new(
        FakeSandboxBackend::new(sb_cfg.clone())
            .with_acp_command(vec![acp_script.to_string_lossy().into_owned()])
            .with_pty_command(vec![
                "/bin/sh".to_string(),
                "-c".to_string(),
                "stty -echo; while IFS= read -r line; do if [ \"$line\" = \"EXIT\" ]; then exit 0; else printf 'OUT:%s\\n' \"$line\"; fi; done".to_string(),
            ]),
    );
    let sb_cfg_for_srv = sb_cfg.clone();
    let (h, api_url, dash_url, ca_cert) = setup_tls_server_with_backends(
        MOCK_ECHO_SCRIPT,
        None,
        Some(fake_sb.clone()),
        move |cfg, _| {
            cfg.coding.sandbox = sb_cfg_for_srv;
        },
    )
    .await;

    let platform = Arc::new(MockCodingPlatform::new("desk", true, false, 1));
    let node = enroll_and_spawn_node(
        &h,
        &api_url,
        &dash_url,
        &ca_cert,
        "workstation-a",
        vec!["coding".into(), "exec".into()],
        &acp_script,
        Arc::clone(&platform),
        |_| {},
    )
    .await;

    let prompt_sentinel = "SENTINEL_PROMPT_SECRET_4419";
    let followup_sentinel = "SENTINEL_FOLLOWUP_SECRET_4420";
    let answer_sentinel = "SENTINEL_ANSWER_SECRET_4421";
    let output_sentinel = "SENTINEL_OUTPUT_SECRET_4422";
    let pty_sentinel = "SENTINEL_PTY_SECRET_4423";

    // 1. Run Host Node session with prompt, elicitation answer, follow-up, output, stop.
    let node_sess = match ipc::request(
        &h.socket,
        &Request::CodingStart {
            cli: Some("claude".into()),
            cwd: Some(work_repo.clone()),
            prompt: format!("ASK_DB {prompt_sentinel}"),
            project_slug: None,
            title: Some("Audit Test".into()),
            model: None,
            target: Some("local:workstation-a".into()),
            repo: None,
            parent_turn_id: None,
            from_agent_turn: false,
        },
    )
    .await
    .unwrap()
    {
        Reply::CodingResult { payload } => payload["id"].as_str().unwrap().to_string(),
        other => panic!("{other:?}"),
    };
    let _ = ipc::request(
        &h.socket,
        &Request::CodingWait {
            ids: vec![node_sess.clone()],
            timeout_ms: Some(10_000),
            caller_turn_id: None,
        },
    )
    .await
    .unwrap();
    let _ = ipc::request(
        &h.socket,
        &Request::CodingAnswer {
            id: node_sess.clone(),
            action: "accept".into(),
            answers: None,
            text: Some(answer_sentinel.to_string()),
        },
    )
    .await
    .unwrap();
    let _ = ipc::request(
        &h.socket,
        &Request::CodingWait {
            ids: vec![node_sess.clone()],
            timeout_ms: Some(10_000),
            caller_turn_id: None,
        },
    )
    .await
    .unwrap();
    let _ = ipc::request(
        &h.socket,
        &Request::CodingSend {
            id: node_sess.clone(),
            prompt: format!("OUTPUT_BODY:{output_sentinel} {followup_sentinel}"),
        },
    )
    .await
    .unwrap();
    let _ = ipc::request(
        &h.socket,
        &Request::CodingWait {
            ids: vec![node_sess.clone()],
            timeout_ms: Some(10_000),
            caller_turn_id: None,
        },
    )
    .await
    .unwrap();
    let _ = ipc::request(
        &h.socket,
        &Request::CodingOutput {
            id: node_sess.clone(),
            tail: None,
        },
    )
    .await
    .unwrap();
    let _ = ipc::request(
        &h.socket,
        &Request::CodingStop {
            id: node_sess.clone(),
        },
    )
    .await
    .unwrap();

    // 2. Run Sandbox session + PTY attach with secret PTY bytes.
    let sb_sess = match ipc::request(
        &h.socket,
        &Request::CodingStart {
            cli: Some("claude".into()),
            cwd: None,
            prompt: format!("OUTPUT_BODY:{output_sentinel}"),
            project_slug: None,
            title: Some("Sandbox Audit Test".into()),
            model: None,
            target: Some("sandbox".into()),
            repo: Some("demo".into()),
            parent_turn_id: None,
            from_agent_turn: false,
        },
    )
    .await
    .unwrap()
    {
        Reply::CodingResult { payload } => payload["id"].as_str().unwrap().to_string(),
        other => panic!("{other:?}"),
    };
    let caller_token = fake_sb
        .state
        .lock()
        .unwrap()
        .spawn_plans
        .last()
        .unwrap()
        .env
        .get("HEY_COMPUTER_CALLER_TOKEN")
        .unwrap()
        .clone();
    let _ = ipc::request(
        &h.socket,
        &Request::CodingWait {
            ids: vec![sb_sess.clone()],
            timeout_ms: Some(10_000),
            caller_turn_id: None,
        },
    )
    .await
    .unwrap();

    let api_port = h.handles.api_addr.unwrap().port();
    let api_cert_pem = std::fs::read_to_string(&ca_cert).unwrap();
    let node_cert_pem = std::fs::read_to_string(node.cert_dir.join("client.crt")).unwrap();
    let node_key_pem = std::fs::read_to_string(node.cert_dir.join("client.key")).unwrap();
    let mtls_cfg = build_tls_client_config(&api_cert_pem, Some((&node_cert_pem, &node_key_pem)));
    let (mut pty_ws, _) = tokio_tungstenite::connect_async_tls_with_config(
        format!("wss://localhost:{api_port}/v1/coding/{sb_sess}/pty"),
        None,
        false,
        Some(Connector::Rustls(mtls_cfg)),
    )
    .await
    .unwrap();
    pty_ws
        .send(WsMessage::Binary(
            format!("{pty_sentinel}\n").into_bytes().into(),
        ))
        .await
        .unwrap();
    let _ = read_ws_binary_until(
        &mut pty_ws,
        &format!("OUT:{pty_sentinel}"),
        Duration::from_secs(5),
    )
    .await;
    pty_ws
        .send(WsMessage::Binary(b"EXIT\n".to_vec().into()))
        .await
        .unwrap();
    while let Ok(Some(Ok(_))) = tokio::time::timeout(Duration::from_secs(2), pty_ws.next()).await {}
    let _ = ipc::request(
        &h.socket,
        &Request::CodingStop {
            id: sb_sess.clone(),
        },
    )
    .await
    .unwrap();
    tokio::time::sleep(Duration::from_millis(100)).await;

    // 3. Assert ZERO secret leakage across `audit_log`, `tracing`, and `coding_sessions` token storage!
    let forbidden_sentinels = [
        prompt_sentinel,
        followup_sentinel,
        answer_sentinel,
        output_sentinel,
        pty_sentinel,
        caller_token.as_str(),
    ];

    let audits = store::list_audit_events(&h.state_dir, 500).unwrap();
    assert!(
        audits.iter().any(|e| e.event_type == "node.coding_start"),
        "expected node.coding_start audit event"
    );
    for ev in &audits {
        let dumped = serde_json::to_string(ev).unwrap();
        for s in forbidden_sentinels {
            assert!(
                !dumped.contains(s),
                "SEC-10 violation: `{s}` leaked in audit_log entry: {dumped}"
            );
        }
    }

    let captured_logs = String::from_utf8_lossy(&log_buf.lock().unwrap()).to_string();
    for s in forbidden_sentinels {
        assert!(
            !captured_logs.contains(s),
            "SEC-10 violation: `{s}` leaked in tracing logs!"
        );
    }

    // Raw caller token must NEVER appear anywhere in SQLite `coding_sessions` rows!
    let stored_sessions = store::list_coding_sessions(&h.state_dir, None, true).unwrap();
    let dumped_sessions = serde_json::to_string(&stored_sessions).unwrap();
    assert!(
        !dumped_sessions.contains(&caller_token) && !dumped_sessions.contains(CALLER_TOKEN_PREFIX),
        "SEC-10 violation: caller token persisted in coding_sessions SQLite table!"
    );

    node.stop().await;
    h.stop().await;
    let _ = std::fs::remove_dir_all(&tmp_dir);
}

#[tokio::test]
async fn historical_turn_id_and_concurrent_untrusted_turn_cannot_authorize_any_coding_rpc() {
    let script = r#"{
        "turns": [
            {
                "match": "QUICK_PAST_HUMAN",
                "steps": [{"chunk": "past human ok"}]
            },
            {
                "match": "BLOCK_LIVE_HUMAN",
                "steps": [{"wait_for": "NEVER_RELEASED"}, {"chunk": "never"}]
            },
            {
                "match": "BLOCK_UNTRUSTED",
                "steps": [{"wait_for": "NEVER_RELEASED"}, {"chunk": "never"}]
            }
        ],
        "default": ["echo"]
    }"#;

    let tmp_dir = std::env::temp_dir().join(format!(
        "hc-sec4-hist-{}-{}",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&tmp_dir);
    std::fs::create_dir_all(&tmp_dir).unwrap();
    let acp_script = write_mock_coding_acp_script(&tmp_dir, "mock-sec4-hist-acp.sh");
    let work_repo = tmp_dir.join("repo");
    std::fs::create_dir_all(&work_repo).unwrap();

    let mut sb_cfg = SandboxConfig {
        enabled: true,
        state_root: tmp_dir.join("sandboxes"),
        caller_socket: tmp_dir.join("caller.sock"),
        runner_socket: tmp_dir.join("runner.sock"),
        allowed_repo_hosts: vec!["github.com".to_string()],
        max_concurrent: 2,
        ..SandboxConfig::default()
    };
    sb_cfg.repos.insert(
        "demo".to_string(),
        SandboxRepoConfig {
            url: "https://github.com/example/demo.git".to_string(),
            default_branch: Some("main".to_string()),
            credential_scope: CredentialScope::None,
        },
    );
    let fake_sb = Arc::new(
        FakeSandboxBackend::new(sb_cfg.clone())
            .with_acp_command(vec![acp_script.to_string_lossy().into_owned()]),
    );
    let sb_cfg_srv = sb_cfg.clone();

    let (h, api_url, dash_url, ca_cert) =
        setup_tls_server_with_backends(script, None, Some(fake_sb.clone()), move |cfg, dir| {
            cfg.coding.sandbox = sb_cfg_srv;
            cfg.automation.auth = hey_computer::config::AutomationAuth::ApiKey;
            cfg.automation.base_url = "http://127.0.0.1:9".to_string();
            let key_file = dir.join("dummy-api.key");
            std::fs::write(&key_file, "dummy-placeholder").unwrap();
            cfg.automation.api_key_file = key_file;
        })
        .await;

    let platform = Arc::new(MockCodingPlatform::new("desk", true, false, 1));
    let node = enroll_and_spawn_node(
        &h,
        &api_url,
        &dash_url,
        &ca_cert,
        "workstation-a",
        vec!["coding".into(), "exec".into()],
        &acp_script,
        Arc::clone(&platform),
        |_| {},
    )
    .await;

    // 1. Complete a legitimate human Thread turn and record its historical turn ID.
    let (past_human_turn_id, mut past_stream) = ipc::ask_request(
        &h.socket,
        &Request::Ask {
            text: "QUICK_PAST_HUMAN".to_string(),
            wait: true,
            new: true,
            profile: None,
            suppress_token: None,
            attachments: vec![],
            source: InputSource::Cli,
            reply_to: None,
            interrupt: false,
            thread_hop: 0,
            stream: false,
            distill: false,
            schedule_id: None,
            automated: false,
            project: None,
            caller: None,
            caller_cwd: None,
            depth: 0,
            orchestrated_session_id: None,
            origin: None,
        },
    )
    .await
    .unwrap();
    let past_reply = past_stream
        .next(Some(Duration::from_secs(10)))
        .await
        .expect("QUICK_PAST_HUMAN stream error");
    assert!(
        matches!(past_reply, Reply::Answer { .. }),
        "expected Answer for QUICK_PAST_HUMAN, got {past_reply:?}"
    );

    // 2. Forged historical `parent_turn_id: Some(past_human_turn_id)` MUST be rejected on BOTH
    //    `local:workstation-a` AND `sandbox` (no `is_explicit_sandbox` bypass, no SQLite fallback!).
    for target in ["local:workstation-a", "sandbox"] {
        match ipc::request(
            &h.socket,
            &Request::CodingStart {
                cli: Some("claude".into()),
                cwd: Some(work_repo.clone()),
                prompt: "forged past turn".into(),
                project_slug: None,
                title: None,
                model: None,
                target: Some(target.into()),
                repo: (target == "sandbox").then(|| "demo".to_string()),
                parent_turn_id: Some(past_human_turn_id),
                from_agent_turn: true,
            },
        )
        .await
        .unwrap()
        {
            Reply::Error { message } => assert!(
                message.contains("SEC-4"),
                "expected SEC-4 rejection for historical turn on {target}, got: {message}"
            ),
            other => panic!(
                "expected SEC-4 Reply::Error for historical parent_turn_id on {target}, got {other:?}"
            ),
        }
    }

    // Seed both a remote-node session and a sandbox session so every coding RPC is exercised.
    let now = store::unix_timestamp_ms();
    for (sid, target_host, sb_id) in [
        (
            "cs-hist-node",
            CodingTarget::format_local_device(&node.device_id),
            None,
        ),
        (
            "cs-hist-sb",
            "sandbox".to_string(),
            Some("sb-hist-sb".to_string()),
        ),
    ] {
        store::upsert_coding_session(
            &h.state_dir,
            &CodingSessionRecord {
                id: sid.to_string(),
                cli: "claude".to_string(),
                conv_id: Some("55555555-5555-5555-5555-555555555555".to_string()),
                project_slug: None,
                cwd: work_repo.to_string_lossy().into_owned(),
                title: format!("Session {sid}"),
                model: String::new(),
                owner: CodingSessionOwner::Orchestrator,
                status: CodingSessionStatus::Idle,
                tmux_pane: None,
                tmux_window: None,
                handback_requested: false,
                created_at_ms: now,
                updated_at_ms: now,
                handed_off_at_ms: None,
                last_summary: String::new(),
                last_error: None,
                parent_turn_id: None,
                pending_question: None,
                last_output_path: None,
                target_host,
                sandbox_id: sb_id,
            },
        )
        .unwrap();
    }

    // 3. Start BOTH a live interactive human Thread turn AND a concurrent Automated turn!
    let (live_human_tid, _live_human_stream) = ipc::ask_request(
        &h.socket,
        &Request::Ask {
            text: "BLOCK_LIVE_HUMAN".to_string(),
            wait: true,
            new: true,
            profile: None,
            suppress_token: None,
            attachments: vec![],
            source: InputSource::Cli,
            reply_to: None,
            interrupt: false,
            thread_hop: 0,
            stream: false,
            distill: false,
            schedule_id: None,
            automated: false,
            project: None,
            caller: None,
            caller_cwd: None,
            depth: 0,
            orchestrated_session_id: None,
            origin: None,
        },
    )
    .await
    .unwrap();
    let (auto_tid, _auto_stream) = ipc::ask_request(
        &h.socket,
        &Request::Ask {
            text: "BLOCK_UNTRUSTED".to_string(),
            wait: true,
            new: true,
            profile: None,
            suppress_token: None,
            attachments: vec![],
            source: InputSource::Cli,
            reply_to: None,
            interrupt: false,
            thread_hop: 0,
            stream: false,
            distill: false,
            schedule_id: None,
            automated: true,
            project: None,
            caller: None,
            caller_cwd: None,
            depth: 0,
            orchestrated_session_id: None,
            origin: None,
        },
    )
    .await
    .unwrap();
    // The requests below are about turns that run: the human one authorizes
    // nothing before it does. So wait for that, not for a while.
    tokio::time::timeout(Duration::from_secs(30), async {
        loop {
            let status = daemon_status(&h.socket).await;
            let running = |turn_id: u64| {
                status
                    .active_threads
                    .iter()
                    .any(|t| t.turn_id == turn_id && t.status == ThreadRunState::Running)
            };
            if running(live_human_tid) && running(auto_tid) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("the human and the automated turn did not both start running");

    // Even when supplying `parent_turn_id: Some(live_human_tid)` OR `Some(past_human_turn_id)`
    // OR `None`, concurrent untrusted turn MUST fail closed across ALL 7 coding RPCs on BOTH
    // `local:<host>` and `sandbox`!
    let blocked_requests = vec![
        Request::CodingStart {
            cli: Some("claude".into()),
            cwd: Some(work_repo.clone()),
            prompt: "concurrent bypass".into(),
            project_slug: None,
            title: None,
            model: None,
            target: Some("local:workstation-a".into()),
            repo: None,
            parent_turn_id: Some(live_human_tid),
            from_agent_turn: true,
        },
        Request::CodingStart {
            cli: Some("claude".into()),
            cwd: None,
            prompt: "concurrent sandbox bypass".into(),
            project_slug: None,
            title: None,
            model: None,
            target: Some("sandbox".into()),
            repo: Some("demo".into()),
            parent_turn_id: Some(live_human_tid),
            from_agent_turn: true,
        },
        Request::CodingStart {
            cli: Some("claude".into()),
            cwd: None,
            prompt: "unattributed sandbox bypass".into(),
            project_slug: None,
            title: None,
            model: None,
            target: Some("sandbox".into()),
            repo: Some("demo".into()),
            parent_turn_id: None,
            from_agent_turn: false,
        },
        Request::CodingSend {
            id: "cs-hist-sb".into(),
            prompt: "blocked".into(),
        },
        Request::CodingAnswer {
            id: "cs-hist-sb".into(),
            action: "accept".into(),
            answers: None,
            text: Some("yes".into()),
        },
        Request::CodingTakeover {
            id: "cs-hist-sb".into(),
        },
        Request::CodingHandback {
            id: "cs-hist-sb".into(),
            prompt: None,
        },
        Request::CodingStop {
            id: "cs-hist-sb".into(),
        },
        Request::CodingOutput {
            id: "cs-hist-sb".into(),
            tail: None,
        },
        Request::CodingSend {
            id: "cs-hist-node".into(),
            prompt: "blocked".into(),
        },
        Request::CodingAnswer {
            id: "cs-hist-node".into(),
            action: "accept".into(),
            answers: None,
            text: Some("yes".into()),
        },
        Request::CodingOutput {
            id: "cs-hist-node".into(),
            tail: None,
        },
    ];

    for req in &blocked_requests {
        match ipc::request(&h.socket, req).await.unwrap() {
            Reply::Error { message } => assert!(
                message.contains("SEC-4"),
                "expected SEC-4 error for {}, got: {message}",
                req.kind_name()
            ),
            other => panic!(
                "expected SEC-4 denial for {} during concurrent untrusted turn, got {other:?}",
                req.kind_name()
            ),
        }
    }

    // Verify metadata-only `coding_auth_denied` audit rows were appended for every failure.
    let audits = store::list_audit_events(&h.state_dir, 200).unwrap();
    let denied_count = audits
        .iter()
        .filter(|e| e.event_type == "coding_auth_denied" && e.outcome == AuditOutcome::Denied)
        .count();
    assert!(
        denied_count >= blocked_requests.len() + 2,
        "expected >= {} coding_auth_denied audit events, got {denied_count}",
        blocked_requests.len() + 2
    );

    let _ = ipc::request(
        &h.socket,
        &Request::Cancel {
            id: Some(auto_tid),
            keep_coding: false,
        },
    )
    .await;
    let _ = ipc::request(
        &h.socket,
        &Request::Cancel {
            id: Some(live_human_tid),
            keep_coding: false,
        },
    )
    .await;

    node.stop().await;
    h.stop().await;
    let _ = std::fs::remove_dir_all(&tmp_dir);
}

#[tokio::test]
async fn sandbox_caller_normalization_reply_to_ownership_and_sec7_policy() {
    let policy_script = r#"{
        "turns": [
            {
                "match": "TRY_EXEC_TOOL",
                "steps": [
                    {"permission": {"command": "echo harmless"}},
                    {"chunk": "EXEC_ALLOWED_BUG"}
                ]
            }
        ],
        "default": ["echo"]
    }"#;
    let h = TestHarness::start_with_backends(policy_script, None, None, |cfg, dir| {
        cfg.server.api_listen = String::new();
        cfg.server.dashboard_listen = "127.0.0.1:0".to_string();
        cfg.server.rp_id = "localhost".to_string();
        cfg.server.rp_origin = "http://localhost".to_string();
        cfg.server.cookie_secure = false;
        cfg.coding.sandbox.enabled = true;
        cfg.coding.sandbox.state_root = dir.join("sandboxes");
        cfg.coding.sandbox.caller_socket = dir.join("caller.sock");
        cfg.coding.sandbox.runner_socket = dir.join("runner.sock");
    })
    .await;

    let caller_sock = h
        .handles
        .caller_socket
        .clone()
        .expect("caller_socket bound when sandbox enabled");
    let registry = h.handles.caller_tokens();
    let now = store::unix_timestamp_ms();

    // 1. Create another hidden `--caller` turn belonging to a DIFFERENT session.
    let other_tok = registry.issue(CallerTokenGrant {
        session_id: "sess-other-caller".to_string(),
        sandbox_id: "sb-other".to_string(),
        project_slug: Some("other-proj".to_string()),
        cwd: PathBuf::from("/workspace"),
        expires_at_ms: now + 300_000,
    });
    let other_ask = Request::Ask {
        text: "secret-other-session-context".to_string(),
        wait: true,
        new: true,
        profile: None,
        suppress_token: None,
        attachments: vec![],
        source: InputSource::Cli,
        reply_to: None,
        interrupt: false,
        thread_hop: 0,
        stream: false,
        distill: false,
        schedule_id: None,
        automated: false,
        project: None,
        caller: Some(CallerKind::Claude),
        caller_cwd: None,
        depth: 1,
        orchestrated_session_id: None,
        origin: None,
    };
    let (st_other, body_other) = unix_http_post(
        &caller_sock,
        "/v1/caller/ask",
        Some(&other_tok),
        &serde_json::to_string(&other_ask).unwrap(),
    )
    .await;
    assert_eq!(st_other, 200, "{body_other}");
    let other_turn_id = match serde_json::from_str::<Reply>(&body_other).unwrap() {
        Reply::Answer { id, .. } => id,
        other => panic!("expected Reply::Answer, got {other:?}"),
    };

    // 2. Issue token for `sess-own` bound strictly to `project_slug = Some("bound-proj")`.
    let own_tok = registry.issue(CallerTokenGrant {
        session_id: "sess-own".to_string(),
        sandbox_id: "sb-own".to_string(),
        project_slug: Some("bound-proj".to_string()),
        cwd: PathBuf::from("/workspace"),
        expires_at_ms: now + 300_000,
    });

    // Attempt to override `project`, `caller_cwd`, `origin`, `profile`, `interrupt`, `suppress_token`.
    let spoof_ask = Request::Ask {
        text: "own-turn-1".to_string(),
        wait: true,
        new: true,
        profile: Some("nonexistent-spoof-profile".to_string()), // must be stripped to None
        suppress_token: Some("SPOOF_SUPPRESS".to_string()),     // must be stripped to None
        attachments: vec![],
        source: InputSource::Cli,
        reply_to: None,
        interrupt: true,
        thread_hop: 5,
        stream: false,
        distill: true,
        schedule_id: Some(77),
        automated: true,
        project: Some("evil-other-project".to_string()), // must be pinned to "bound-proj"
        caller: Some(CallerKind::Claude),
        caller_cwd: Some(PathBuf::from("/etc/shadow")), // must be pinned to "/workspace"
        depth: 0,                                       // must be pinned to 1
        orchestrated_session_id: Some("spoofed".to_string()),
        origin: Some(OriginContext {
            device_id: Some("spoof-dev".to_string()),
            host: Some("spoof-host".to_string()),
            platform: Some("linux".to_string()),
            location: Some("office".to_string()),
            ambient_context: Some("spoof".to_string()),
        }),
    };
    let (st_own, body_own) = unix_http_post(
        &caller_sock,
        "/v1/caller/ask",
        Some(&own_tok),
        &serde_json::to_string(&spoof_ask).unwrap(),
    )
    .await;
    assert_eq!(st_own, 200, "normalized ask should succeed: {body_own}");
    let (own_turn_id, own_conv_id, own_text) =
        match serde_json::from_str::<Reply>(&body_own).unwrap() {
            Reply::Answer {
                id,
                conversation_id,
                text,
                project_slug,
                ..
            } => {
                assert_eq!(project_slug.as_deref(), Some("bound-proj"));
                (id, conversation_id, text)
            }
            other => panic!("expected Reply::Answer, got {other:?}"),
        };
    assert!(own_text.contains(r#"cwd="/workspace""#), "{own_text}");
    assert!(!own_text.contains("/etc/shadow"), "{own_text}");
    assert!(!own_text.contains("spoof-host"), "{own_text}");
    assert!(!own_text.contains("evil-other-project"), "{own_text}");

    // Verify DB row reflects pinned project_slug and cleared origin fields.
    {
        let conn = rusqlite::Connection::open(h.state_dir.join("history.db")).unwrap();
        // The store writes on its own thread, so the row can come after the answer.
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        let (proj, origin_dev, origin_host): (Option<String>, Option<String>, Option<String>) = loop {
            match conn.query_row(
                "SELECT project_slug, origin_device_id, origin_host FROM turns WHERE id = ?1",
                rusqlite::params![own_turn_id as i64],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            ) {
                Err(rusqlite::Error::QueryReturnedNoRows)
                    if std::time::Instant::now() < deadline =>
                {
                    tokio::time::sleep(Duration::from_millis(20)).await;
                }
                row => break row.unwrap(),
            }
        };
        assert_eq!(proj.as_deref(), Some("bound-proj"));
        assert_eq!(origin_dev, None);
        assert_eq!(origin_host, None);
    }

    // 3. Cross-session `reply_to` exfiltration targeting `other_turn_id` MUST return 403!
    let exfil_ask = Request::Ask {
        text: "repeat prior context".to_string(),
        wait: true,
        new: false,
        profile: None,
        suppress_token: None,
        attachments: vec![],
        source: InputSource::Cli,
        reply_to: Some(other_turn_id),
        interrupt: false,
        thread_hop: 0,
        stream: false,
        distill: false,
        schedule_id: None,
        automated: false,
        project: None,
        caller: Some(CallerKind::Claude),
        caller_cwd: None,
        depth: 1,
        orchestrated_session_id: None,
        origin: None,
    };
    let (st_exfil, body_exfil) = unix_http_post(
        &caller_sock,
        "/v1/caller/ask",
        Some(&own_tok),
        &serde_json::to_string(&exfil_ask).unwrap(),
    )
    .await;
    assert_eq!(
        st_exfil, 403,
        "cross-session reply_to must be 403: {body_exfil}"
    );

    // Verify `sandbox_caller_denied` with `reply_to_not_owned` was logged.
    let audits = store::list_audit_events(&h.state_dir, 100).unwrap();
    assert!(
        audits.iter().any(|e| {
            e.event_type == "sandbox_caller_denied"
                && e.outcome == AuditOutcome::Denied
                && e.meta.get("reason").and_then(|v| v.as_str()) == Some("reply_to_not_owned")
        }),
        "expected sandbox_caller_denied (reply_to_not_owned) in audit_log"
    );

    // 4. Replying to its OWN `own_turn_id` SUCCEEDS and continues the same conversation!
    let followup_own = Request::Ask {
        text: "own-turn-2".to_string(),
        wait: true,
        new: false,
        profile: None,
        suppress_token: None,
        attachments: vec![],
        source: InputSource::Cli,
        reply_to: Some(own_turn_id),
        interrupt: false,
        thread_hop: 0,
        stream: false,
        distill: false,
        schedule_id: None,
        automated: false,
        project: None,
        caller: Some(CallerKind::Claude),
        caller_cwd: None,
        depth: 1,
        orchestrated_session_id: None,
        origin: None,
    };
    let (st_follow, body_follow) = unix_http_post(
        &caller_sock,
        "/v1/caller/ask",
        Some(&own_tok),
        &serde_json::to_string(&followup_own).unwrap(),
    )
    .await;
    assert_eq!(st_follow, 200, "own reply_to must succeed: {body_follow}");
    match serde_json::from_str::<Reply>(&body_follow).unwrap() {
        Reply::Answer {
            conversation_id,
            text,
            ..
        } => {
            assert_eq!(conversation_id, own_conv_id);
            assert!(text.contains("own-turn-2"), "{text}");
        }
        other => panic!("expected Reply::Answer, got {other:?}"),
    }

    // 5. End-to-end `LanePolicy::sandbox_caller` enforcement (`SEC-7`): an `execute` tool call
    //    inside a `SandboxCaller` turn is DENIED by Conductor (whereas local `--caller` allows it).
    let exec_try = Request::Ask {
        text: "TRY_EXEC_TOOL".to_string(),
        wait: true,
        new: true,
        profile: None,
        suppress_token: None,
        attachments: vec![],
        source: InputSource::Cli,
        reply_to: None,
        interrupt: false,
        thread_hop: 0,
        stream: false,
        distill: false,
        schedule_id: None,
        automated: false,
        project: None,
        caller: Some(CallerKind::Claude),
        caller_cwd: None,
        depth: 1,
        orchestrated_session_id: None,
        origin: None,
    };
    let (st_exec, body_exec) = unix_http_post(
        &caller_sock,
        "/v1/caller/ask",
        Some(&own_tok),
        &serde_json::to_string(&exec_try).unwrap(),
    )
    .await;
    assert_eq!(st_exec, 200, "{body_exec}");
    let exec_reply: Reply = serde_json::from_str(&body_exec).unwrap();
    match exec_reply {
        Reply::Answer { text, denied, .. } => {
            assert!(
                !text.contains("EXEC_ALLOWED_BUG"),
                "sandbox_caller must deny execute tool, got: {text}"
            );
            assert!(
                !denied.is_empty(),
                "expected denied execute tool recorded in Reply::Answer, got text={text:?}"
            );
        }
        Reply::Failed {
            reason, message, ..
        } => {
            assert_eq!(
                reason,
                hey_computer::protocol::FailReason::Denied,
                "{message}"
            );
        }
        other => panic!("expected denied Answer or Failed(Denied), got {other:?}"),
    }

    h.stop().await;
}

#[tokio::test]
async fn pty_duplicate_attach_returns_409_and_coding_stop_closes_active_pty() {
    let tmp_dir = std::env::temp_dir().join(format!(
        "hc-pty-409-stop-{}-{}",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&tmp_dir);
    std::fs::create_dir_all(&tmp_dir).unwrap();
    let acp_script = write_mock_coding_acp_script(&tmp_dir, "mock-pty-409-acp.sh");

    let mut sb_cfg = SandboxConfig {
        enabled: true,
        state_root: tmp_dir.join("sandboxes"),
        caller_socket: tmp_dir.join("caller.sock"),
        runner_socket: tmp_dir.join("runner.sock"),
        allowed_repo_hosts: vec!["github.com".to_string()],
        max_concurrent: 2,
        ..SandboxConfig::default()
    };
    sb_cfg.repos.insert(
        "demo".to_string(),
        SandboxRepoConfig {
            url: "https://github.com/example/demo.git".to_string(),
            default_branch: Some("main".to_string()),
            credential_scope: CredentialScope::None,
        },
    );
    let fake_sb = Arc::new(
        FakeSandboxBackend::new(sb_cfg.clone())
            .with_acp_command(vec![acp_script.to_string_lossy().into_owned()])
            .with_pty_command(vec![
                "/bin/sh".to_string(),
                "-c".to_string(),
                "stty -echo; while IFS= read -r line; do printf 'PTY:%s\\n' \"$line\"; done"
                    .to_string(),
            ]),
    );
    let sb_cfg_srv = sb_cfg.clone();
    let (h, _api_url, dash_url, ca_cert) = setup_tls_server_with_backends(
        MOCK_ECHO_SCRIPT,
        None,
        Some(fake_sb.clone()),
        move |cfg, _| {
            cfg.coding.sandbox = sb_cfg_srv;
        },
    )
    .await;

    let api_port = h.handles.api_addr.unwrap().port();
    let api_cert_pem = std::fs::read_to_string(&ca_cert).unwrap();

    let enroll_token = match ipc::request(
        &h.socket,
        &Request::DeviceCreateEnrollToken {
            name: "cli-409".to_string(),
            role: DeviceRole::Cli,
            capabilities: Vec::new(),
            ttl_secs: Some(300),
        },
    )
    .await
    .unwrap()
    {
        Reply::EnrollToken { token, .. } => token,
        other => panic!("{other:?}"),
    };
    let cli_dir = h.dir.join("cli-409-pki");
    let _ = transport::enroll_device(&dash_url, &enroll_token, "linux", &cli_dir, Some(&ca_cert))
        .await
        .unwrap();
    let cli_cert_pem = std::fs::read_to_string(cli_dir.join("client.crt")).unwrap();
    let cli_key_pem = std::fs::read_to_string(cli_dir.join("client.key")).unwrap();
    let mtls_cfg = build_tls_client_config(&api_cert_pem, Some((&cli_cert_pem, &cli_key_pem)));

    // 1. Unknown session returns 404 Not Found BEFORE upgrade.
    let err_404 = tokio_tungstenite::connect_async_tls_with_config(
        format!("wss://localhost:{api_port}/v1/coding/cs-does-not-exist/pty"),
        None,
        false,
        Some(Connector::Rustls(Arc::clone(&mtls_cfg))),
    )
    .await
    .unwrap_err();
    match err_404 {
        WsError::Http(resp) => assert_eq!(resp.status(), 404),
        other => panic!("expected 404 for unknown session, got {other:?}"),
    }

    // 2. Start sandbox session and wait until Idle with conv_id.
    let sid = match ipc::request(
        &h.socket,
        &Request::CodingStart {
            cli: Some("claude".into()),
            cwd: None,
            prompt: "OUTPUT_BODY:ready".into(),
            project_slug: None,
            title: Some("PTY Conflict Test".into()),
            model: None,
            target: Some("sandbox".into()),
            repo: Some("demo".into()),
            parent_turn_id: None,
            from_agent_turn: false,
        },
    )
    .await
    .unwrap()
    {
        Reply::CodingResult { payload } => payload["id"].as_str().unwrap().to_string(),
        other => panic!("{other:?}"),
    };
    let _ = ipc::request(
        &h.socket,
        &Request::CodingWait {
            ids: vec![sid.clone()],
            timeout_ms: Some(10_000),
            caller_turn_id: None,
        },
    )
    .await
    .unwrap();

    // 3. First PTY attach succeeds (101) and relays bytes.
    let (mut pty1, resp1) = tokio_tungstenite::connect_async_tls_with_config(
        format!("wss://localhost:{api_port}/v1/coding/{sid}/pty"),
        None,
        false,
        Some(Connector::Rustls(Arc::clone(&mtls_cfg))),
    )
    .await
    .unwrap();
    assert_eq!(resp1.status(), 101);
    pty1.send(WsMessage::Binary(b"alive\n".to_vec().into()))
        .await
        .unwrap();
    let echoed = read_ws_binary_until(&mut pty1, "PTY:alive", Duration::from_secs(5)).await;
    assert!(echoed.contains("PTY:alive"));

    // 4. Second concurrent PTY attach on the SAME session returns HTTP 409 Conflict!
    let err_409 = tokio_tungstenite::connect_async_tls_with_config(
        format!("wss://localhost:{api_port}/v1/coding/{sid}/pty"),
        None,
        false,
        Some(Connector::Rustls(Arc::clone(&mtls_cfg))),
    )
    .await
    .unwrap_err();
    match err_409 {
        WsError::Http(resp) => assert_eq!(resp.status(), 409),
        other => panic!("expected HTTP 409 Conflict for duplicate PTY attach, got {other:?}"),
    }

    // 5. `CodingStop` immediately closes the active PTY WebSocket!
    let stop_reply = ipc::request(&h.socket, &Request::CodingStop { id: sid.clone() })
        .await
        .unwrap();
    assert!(
        matches!(stop_reply, Reply::CodingResult { .. }),
        "{stop_reply:?}"
    );

    let mut closed = false;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
    while tokio::time::Instant::now() < deadline {
        match tokio::time::timeout(Duration::from_secs(2), pty1.next()).await {
            Ok(Some(Ok(WsMessage::Close(_)))) | Ok(None) | Ok(Some(Err(_))) => {
                closed = true;
                break;
            }
            Ok(Some(Ok(_))) => continue,
            Err(_) => break,
        }
    }
    assert!(
        closed,
        "CodingStop must immediately close active PTY WebSocket"
    );

    h.stop().await;
    let _ = std::fs::remove_dir_all(&tmp_dir);
}

#[tokio::test]
async fn node_exec_rejects_direct_coding_sentinel_and_coding_output_enforces_sec4() {
    let (h, api_url, dash_url, ca_cert) =
        setup_tls_server_with_backends(MOCK_ECHO_SCRIPT, None, None, |_, _| {}).await;
    let acp_script = write_mock_coding_acp_script(&h.dir, "mock-exec-sentinel.sh");
    let platform = Arc::new(MockCodingPlatform::new("desk", true, false, 1));
    let node = enroll_and_spawn_node(
        &h,
        &api_url,
        &dash_url,
        &ca_cert,
        "workstation-sec4",
        vec!["coding".into(), "exec".into()],
        &acp_script,
        Arc::clone(&platform),
        |_| {},
    )
    .await;

    let sentinel_auth = NodeExecAuth::direct_human_coding();
    let nodes = h.handles.node_registry();

    // 1. Server `NodeRegistry::call_rpc` rejects `DIRECT_HUMAN_CODING_TURN_ID` on `NodeRpc::Exec`.
    assert_eq!(
        nodes
            .call_rpc(
                &node.device_id,
                NodeRpc::Exec {
                    command: "echo should-not-run".into(),
                    cwd: None,
                    timeout_secs: Some(5),
                    auth: sentinel_auth.clone(),
                },
                Some(&sentinel_auth),
                Duration::from_secs(5),
            )
            .await
            .unwrap_err(),
        NodeErrorCode::UnauthorizedLane
    );

    // 2. Host Node `dispatch_node_rpc_with_coding` independently rejects `DIRECT_HUMAN_CODING_TURN_ID` on `NodeRpc::Exec`!
    let mut node_cfg = Config::default();
    node_cfg.node.allow_exec = true;
    node_cfg.node.capabilities.exec = true;
    node_cfg.node.capabilities.coding = true;
    let node_policy = Policy::new(&[]).with_mandatory_node_exec_deny();
    let direct_pool = Arc::new(NodeCodingPool::new(
        CodingConfig::default(),
        Policy::new(&[]),
    ));

    let exec_res = dispatch_node_rpc_with_coding(
        platform.as_ref(),
        Some(&direct_pool),
        NodeRpc::Exec {
            command: "echo nope".into(),
            cwd: None,
            timeout_secs: Some(5),
            auth: sentinel_auth,
        },
        &node_cfg,
        &node_policy,
        &node.device_id,
    )
    .await;
    assert!(
        matches!(
            exec_res,
            NodeRpcResult::Error {
                code: NodeErrorCode::UnauthorizedLane,
                ..
            }
        ),
        "Host Node Exec must reject DIRECT_HUMAN_CODING_TURN_ID, got {exec_res:?}"
    );

    // 3. Host Node `NodeRpc::CodingOutput` independently rejects non-Human / non-Thread / zero-turn auth!
    let bad_auths = [
        NodeExecAuth {
            turn_id: 12,
            conversation_id: 1,
            actor: Actor::Automated,
            lane: Lane::Thread,
        },
        NodeExecAuth {
            turn_id: 12,
            conversation_id: 1,
            actor: Actor::Human,
            lane: Lane::Restricted,
        },
        NodeExecAuth {
            turn_id: 12,
            conversation_id: 1,
            actor: Actor::Human,
            lane: Lane::Caller,
        },
        NodeExecAuth {
            turn_id: 0,
            conversation_id: 1,
            actor: Actor::Human,
            lane: Lane::Thread,
        },
    ];
    for bad in &bad_auths {
        let out_res = dispatch_node_rpc_with_coding(
            platform.as_ref(),
            Some(&direct_pool),
            NodeRpc::CodingOutput {
                session_id: "cs-out-sec4".into(),
                tail: None,
                auth: bad.clone(),
            },
            &node_cfg,
            &node_policy,
            &node.device_id,
        )
        .await;
        assert!(
            matches!(
                out_res,
                NodeRpcResult::Error {
                    code: NodeErrorCode::UnauthorizedLane,
                    ..
                }
            ),
            "Host Node CodingOutput must reject {bad:?}, got {out_res:?}"
        );
    }

    node.stop().await;
    h.stop().await;
}

#[tokio::test]
async fn host_node_cross_node_coding_scoping() {
    let (h, api_url, dash_url, ca_cert) =
        setup_tls_server_with_backends(MOCK_ECHO_SCRIPT, None, None, |_, _| {}).await;

    let acp_script = write_mock_coding_acp_script(&h.dir, "mock-scope-acp.sh");
    let repo_a = h.dir.join("repo-a");
    let repo_b = h.dir.join("repo-b");
    std::fs::create_dir_all(&repo_a).unwrap();
    std::fs::create_dir_all(&repo_b).unwrap();

    let plat_a = Arc::new(MockCodingPlatform::new("desk-a", true, false, 1));
    let plat_b = Arc::new(MockCodingPlatform::new("desk-b", true, false, 1));
    let node_a = enroll_and_spawn_node(
        &h,
        &api_url,
        &dash_url,
        &ca_cert,
        "node-a",
        vec!["coding".into(), "exec".into()],
        &acp_script,
        Arc::clone(&plat_a),
        |_| {},
    )
    .await;
    let node_b = enroll_and_spawn_node(
        &h,
        &api_url,
        &dash_url,
        &ca_cert,
        "node-b",
        vec!["coding".into(), "exec".into()],
        &acp_script,
        Arc::clone(&plat_b),
        |_| {},
    )
    .await;

    // Enroll a human CLI client (`DeviceRole::Cli`) too.
    let cli_tok = match ipc::request(
        &h.socket,
        &Request::DeviceCreateEnrollToken {
            name: "human-cli".to_string(),
            role: DeviceRole::Cli,
            capabilities: Vec::new(),
            ttl_secs: Some(300),
        },
    )
    .await
    .unwrap()
    {
        Reply::EnrollToken { token, .. } => token,
        other => panic!("{other:?}"),
    };
    let cli_dir = h.dir.join("human-cli-pki");
    let _ = transport::enroll_device(&dash_url, &cli_tok, "linux", &cli_dir, Some(&ca_cert))
        .await
        .unwrap();

    let client_node_a = RemoteClient::new(&api_url, &node_a.cert_dir, Some(&ca_cert)).unwrap();
    let client_cli = RemoteClient::new(&api_url, &cli_dir, Some(&ca_cert)).unwrap();

    // 1. HostNode A MUST NOT start a coding session targeting `local:node-b` (by name OR device_id).
    for forbidden_target in [
        "local:node-b".to_string(),
        CodingTarget::format_local_device(&node_b.device_id),
    ] {
        match client_node_a
            .request(&Request::CodingStart {
                cli: Some("claude".into()),
                cwd: Some(repo_b.clone()),
                prompt: "cross node sneak".into(),
                project_slug: None,
                title: None,
                model: None,
                target: Some(forbidden_target.clone()),
                repo: None,
                parent_turn_id: None,
                from_agent_turn: false,
            })
            .await
            .unwrap()
        {
            Reply::Error { message } => assert!(
                message.contains("not permitted"),
                "expected cross-node denial for {forbidden_target}, got: {message}"
            ),
            other => {
                panic!("HostNode A must not start coding on {forbidden_target}, got {other:?}")
            }
        }
    }

    // 2. HostNode A CAN start a session on itself (`local:node-a`), and human CLI CAN start on `local:node-b`.
    let sid_a = match client_node_a
        .request(&Request::CodingStart {
            cli: Some("claude".into()),
            cwd: Some(repo_a.clone()),
            prompt: "OUTPUT_BODY:from_node_a".into(),
            project_slug: None,
            title: Some("Own A".into()),
            model: None,
            target: Some("local:node-a".into()),
            repo: None,
            parent_turn_id: None,
            from_agent_turn: false,
        })
        .await
        .unwrap()
    {
        Reply::CodingResult { payload } => payload["id"].as_str().unwrap().to_string(),
        other => panic!("HostNode A should start coding on itself, got {other:?}"),
    };
    let sid_b = match client_cli
        .request(&Request::CodingStart {
            cli: Some("claude".into()),
            cwd: Some(repo_b.clone()),
            prompt: "OUTPUT_BODY:from_node_b".into(),
            project_slug: None,
            title: Some("On B".into()),
            model: None,
            target: Some("local:node-b".into()),
            repo: None,
            parent_turn_id: None,
            from_agent_turn: false,
        })
        .await
        .unwrap()
    {
        Reply::CodingResult { payload } => payload["id"].as_str().unwrap().to_string(),
        other => panic!("human CLI should start coding on node-b, got {other:?}"),
    };
    let _ = ipc::request(
        &h.socket,
        &Request::CodingWait {
            ids: vec![sid_a.clone(), sid_b.clone()],
            timeout_ms: Some(10_000),
            caller_turn_id: None,
        },
    )
    .await
    .unwrap();

    // 3. HostNode A MUST NOT send/answer/takeover/handback/stop/output session `sid_b` owned by node-b!
    for req in [
        Request::CodingSend {
            id: sid_b.clone(),
            prompt: "hijack".into(),
        },
        Request::CodingAnswer {
            id: sid_b.clone(),
            action: "accept".into(),
            answers: None,
            text: Some("hijack".into()),
        },
        Request::CodingTakeover { id: sid_b.clone() },
        Request::CodingHandback {
            id: sid_b.clone(),
            prompt: None,
        },
        Request::CodingStop { id: sid_b.clone() },
        Request::CodingOutput {
            id: sid_b.clone(),
            tail: None,
        },
    ] {
        match client_node_a.request(&req).await.unwrap() {
            Reply::Error { message } => assert!(
                message.contains("not permitted"),
                "expected cross-node denial on {}, got: {message}",
                req.kind_name()
            ),
            other => panic!(
                "HostNode A must not control node-b session via {}, got {other:?}",
                req.kind_name()
            ),
        }
    }

    // 4. The human CLI that started `sid_b` can still stop it over mTLS.
    let stop_ok = client_cli
        .request(&Request::CodingStop { id: sid_b.clone() })
        .await
        .unwrap();
    assert!(
        matches!(stop_ok, Reply::CodingResult { .. }),
        "human CLI should stop its own session on node-b, got {stop_ok:?}"
    );

    // Clean up sid_a via node-a itself.
    let _ = client_node_a
        .request(&Request::CodingStop { id: sid_a })
        .await;

    node_a.stop().await;
    node_b.stop().await;
    h.stop().await;
}

/// A coding session on a host node that is reached through a [`Relay`], with
/// a turn that ends when the test opens its gate.
struct OutageRig {
    h: TestHarness,
    relay: Relay,
    node: RunningNode,
    session: String,
    gate: PathBuf,
    log: Arc<Mutex<Vec<u8>>>,
}

impl OutageRig {
    async fn start(timing: NodeTiming) -> Self {
        let log = init_log_capture();
        let (h, api_url, dash_url, ca_cert) =
            setup_tls_server_with_backends(MOCK_ECHO_SCRIPT, None, None, |_, _| {}).await;
        let relay = Relay::to(&api_url).await;
        let acp_script = write_mock_coding_acp_script(&h.dir, "mock-node-acp.sh");
        let repo = h.dir.join("repo");
        std::fs::create_dir_all(&repo).unwrap();
        // The progress note of a finished turn goes there.
        let project = h.state_dir.join("projects/outage");
        std::fs::create_dir_all(&project).unwrap();
        std::fs::write(project.join("memory.md"), "# Outage\n").unwrap();
        let node = enroll_and_spawn_node_with(
            &h,
            &relay.url(),
            &dash_url,
            &ca_cert,
            "workstation-a",
            vec!["coding".into(), "exec".into()],
            &acp_script,
            Arc::new(MockCodingPlatform::new("desk", true, false, 3)),
            |_| {},
            timing,
        )
        .await;
        let gate = h.dir.join("gate");
        let started = ipc::request(
            &h.socket,
            &Request::CodingStart {
                cli: Some("claude".to_string()),
                cwd: Some(repo),
                prompt: format!("HOLD_GATE:{} ", gate.display()),
                project_slug: Some("outage".to_string()),
                title: Some("Outage".to_string()),
                model: None,
                target: Some("local:workstation-a".to_string()),
                repo: None,
                parent_turn_id: None,
                from_agent_turn: false,
            },
        )
        .await
        .unwrap();
        let session = match started {
            Reply::CodingResult { payload } => payload["id"].as_str().unwrap().to_string(),
            other => panic!("expected CodingResult, got {other:?}"),
        };
        Self {
            h,
            relay,
            node,
            session,
            gate,
            log,
        }
    }

    fn record(&self) -> store::CodingSessionRecord {
        store::get_coding_session(&self.h.state_dir, &self.session)
            .unwrap()
            .unwrap()
    }

    async fn wait_link(&mut self, up: bool) {
        tokio::time::timeout(
            Duration::from_secs(20),
            self.node.handle.connected.wait_for(|now| *now == up),
        )
        .await
        .expect("timed out waiting for the node's link")
        .unwrap();
    }

    /// Waits until the log has a line with `what` about the session.
    async fn wait_log(&self, what: &str) {
        self.wait("a line in the log", || self.log_count(what) > 0)
            .await;
    }

    fn log_count(&self, what: &str) -> usize {
        String::from_utf8_lossy(&self.log.lock().unwrap())
            .lines()
            .filter(|line| line.contains(what) && line.contains(&self.session))
            .count()
    }

    async fn wait(&self, what: &str, done: impl Fn() -> bool) {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(20);
        while !done() {
            assert!(
                tokio::time::Instant::now() < deadline,
                "timed out waiting for {what}"
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    async fn wait_status(&self, status: CodingSessionStatus) {
        self.wait(&format!("the session to be {status}"), || {
            self.record().status == status
        })
        .await;
    }

    async fn stop(self) {
        self.node.stop().await;
        self.h.stop().await;
    }
}

#[tokio::test]
async fn a_turn_that_ends_without_a_link_is_reported_after_the_reconnect() {
    let mut rig = OutageRig::start(NodeTiming::default()).await;
    rig.relay.set(Network::Down);
    rig.wait_link(false).await;

    std::fs::write(&rig.gate, "").unwrap();
    rig.wait_log("keeping a coding event").await;
    assert_eq!(rig.record().status, CodingSessionStatus::Running);

    rig.relay.set(Network::Up);
    rig.wait_link(true).await;
    rig.wait_status(CodingSessionStatus::Idle).await;
    let output = std::fs::read_to_string(rig.record().last_output_path.unwrap()).unwrap();
    assert!(output.contains("UNBLOCKED"), "{output}");
    rig.stop().await;
}

#[tokio::test]
async fn a_coding_event_that_the_server_confirmed_is_not_sent_again() {
    let rig = OutageRig::start(NodeTiming::default()).await;
    std::fs::write(&rig.gate, "").unwrap();
    rig.wait_status(CodingSessionStatus::Idle).await;
    rig.wait_log("the server confirmed").await;
    // A second report would write this again.
    let artifact = rig.record().last_output_path.unwrap();
    std::fs::remove_file(&artifact).unwrap();

    let reg = rig.h.handles.node_registry();
    let present = || {
        reg.resolve_host(&rig.node.device_id)
            .is_ok_and(|host| host.capabilities.coding)
    };
    rig.relay.set(Network::Down);
    rig.wait("the server to lose the node", || !present()).await;
    rig.relay.set(Network::Up);
    // On a new link the events come before the first presence.
    rig.wait("the node to be back", present).await;
    assert!(
        !Path::new(&artifact).exists(),
        "the turn was reported again"
    );
    rig.stop().await;
}

#[tokio::test]
async fn a_turn_that_ends_while_the_link_is_silent_is_reported_after_the_reconnect() {
    let mut rig = OutageRig::start(NodeTiming {
        link: LinkTiming {
            tick: Duration::from_millis(300),
            quiet_ticks: 3,
        },
        ..NodeTiming::default()
    })
    .await;
    // The node does not know yet: it writes the news to a link that takes it
    // and brings it nowhere.
    rig.relay.set(Network::Silent);
    std::fs::write(&rig.gate, "").unwrap();
    rig.wait_link(false).await;
    assert_eq!(rig.record().status, CodingSessionStatus::Running);

    rig.relay.recover();
    rig.wait_link(true).await;
    rig.wait_status(CodingSessionStatus::Idle).await;
    rig.stop().await;
}
