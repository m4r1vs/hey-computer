//! End-to-end offline integration tests for centralized HTTPS/WSS server mode:
//! - SEC-1: Mandatory mTLS API, CSR enrollment, hostile-field stripping, renewal,
//!   admin denial + audit, instant revocation kill, and loopback proxy headers.
//! - SEC-2: WebAuthn/Passkey bootstrap registration, login, Origin/CSRF checks,
//!   WebSocket Origin enforcement, step-up gating, logout revocation, security
//!   headers, and IP rate limiting.

use std::io::BufReader;
use std::net::IpAddr;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use futures_util::{SinkExt, StreamExt};
use hey_computer::config::Config;
use hey_computer::context::ContextProvider;
use hey_computer::daemon;
use hey_computer::ipc;
use hey_computer::keyring::{KeyringStatus, KeyringWatcher};
use hey_computer::present::{Presentation, Presenter};
use hey_computer::protocol::{
    Attachment, AttachmentKind, InputSource, OriginContext, Reply, Request, WS_PROTOCOL_VERSION,
    WsClientFrame, WsServerFrame,
};
use hey_computer::server::ServerHandles;
use hey_computer::server::auth::{CSRF_HEADER, HEADER_SSL_CLIENT_CERT, HEADER_SSL_CLIENT_VERIFY};
use hey_computer::server::ca::{
    PrivateCa, first_cert_der_from_pem, generate_client_csr, generate_self_signed_server_cert,
};
use hey_computer::store::{self, AuditOutcome, DeviceRole, TurnStatus};
use rcgen::{
    BasicConstraints, CertificateParams, DistinguishedName, DnType, IsCa, KeyPair, KeyUsagePurpose,
};
use rustls::RootCertStore;
use rustls::pki_types::{CertificateDer, PrivateKeyDer};
use tokio::sync::oneshot;
use tokio_tungstenite::Connector;
use tokio_tungstenite::tungstenite::Message as WsMessage;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use url::Url;
use webauthn_authenticator_rs::WebauthnAuthenticator;
use webauthn_authenticator_rs::softpasskey::SoftPasskey;
use webauthn_rs::prelude::{CreationChallengeResponse, RequestChallengeResponse};
use x509_parser::prelude::{FromDer, X509Certificate};

static COUNTER: AtomicUsize = AtomicUsize::new(0);

const MOCK_SCRIPT: &str = r#"{
    "turns": [
        {"match": "slow", "steps": ["hang"]}
    ],
    "default": ["attachment_info"]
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

struct ServerHarness {
    dir: PathBuf,
    state_dir: PathBuf,
    socket: PathBuf,
    handles: ServerHandles,
    shutdown: Option<oneshot::Sender<()>>,
    task: tokio::task::JoinHandle<anyhow::Result<()>>,
}

impl ServerHarness {
    async fn start(tweak: impl FnOnce(&mut Config, &PathBuf)) -> Self {
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("hc-srv-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let state_dir = dir.join("state");
        let skills = dir.join("skills");
        let socket = dir.join("hc.sock");
        let script_path = dir.join("script.json");
        std::fs::create_dir_all(&state_dir).unwrap();
        std::fs::create_dir_all(&skills).unwrap();
        std::fs::write(&script_path, MOCK_SCRIPT).unwrap();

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
            daemon::serve_with_full_deps_and_ready(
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
            )
            .await
        });
        let handles = match ready_rx.await {
            Ok(Some(h)) => h,
            Ok(None) => panic!("server.enabled was true"),
            Err(_) => {
                let err = task.await;
                panic!("daemon exited before reporting server handles: {err:?}");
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

fn reqwest_tls_client(
    server_cert_pem: &str,
    client_cert_and_key: Option<(&str, &str)>,
) -> reqwest::Client {
    let tls = build_tls_client_config(server_cert_pem, client_cert_and_key);
    reqwest::Client::builder()
        .use_preconfigured_tls((*tls).clone())
        .timeout(Duration::from_secs(10))
        .build()
        .unwrap()
}

fn percent_encode_pem(pem: &str) -> String {
    let mut out = String::with_capacity(pem.len() * 2);
    for b in pem.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn hostile_csr() -> (String, String) {
    let key = KeyPair::generate_for(&rcgen::PKCS_ECDSA_P256_SHA256).unwrap();
    let mut params = CertificateParams::new(vec!["evil.example".to_string()]).unwrap();
    let mut dn = DistinguishedName::new();
    dn.push(DnType::CommonName, "admin");
    params.distinguished_name = dn;
    params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
    params.key_usages = vec![KeyUsagePurpose::KeyCertSign];
    let csr_pem = params.serialize_request(&key).unwrap().pem().unwrap();
    (key.serialize_pem(), csr_pem)
}

fn extract_cookie_pair(resp: &reqwest::Response) -> (String, String) {
    let raw = resp
        .headers()
        .get(reqwest::header::SET_COOKIE)
        .expect("missing Set-Cookie")
        .to_str()
        .unwrap()
        .to_string();
    let pair = raw.split(';').next().unwrap().trim().to_string();
    (raw, pair)
}

fn assert_security_headers(headers: &reqwest::header::HeaderMap) {
    assert_eq!(
        headers
            .get("x-content-type-options")
            .and_then(|v| v.to_str().ok()),
        Some("nosniff")
    );
    assert_eq!(
        headers.get("x-frame-options").and_then(|v| v.to_str().ok()),
        Some("DENY")
    );
    assert_eq!(
        headers.get("referrer-policy").and_then(|v| v.to_str().ok()),
        Some("no-referrer")
    );
    assert_eq!(
        headers.get("cache-control").and_then(|v| v.to_str().ok()),
        Some("no-store")
    );
}

/// The row of a turn in the store. The store is written through a channel,
/// so the row can come a moment after the answer the client has seen.
async fn stored_turn(state_dir: &std::path::Path, id: u64) -> store::TurnRecord {
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            if let Some(turn) = store::get_turn(state_dir, id).unwrap() {
                break turn;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("turn #{id} did not reach the store"))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn sec1_direct_mtls_enrollment_ws_renewal_and_revocation() {
    let ip: IpAddr = "127.0.0.1".parse().unwrap();
    let (server_cert_pem, server_key_pem) =
        generate_self_signed_server_cert(&["localhost"], &[ip]).unwrap();
    let cert_for_cfg = server_cert_pem.clone();
    let key_for_cfg = server_key_pem.clone();

    let h = ServerHarness::start(|cfg, dir| {
        let cert_path = dir.join("api.crt");
        let key_path = dir.join("api.key");
        std::fs::write(&cert_path, &cert_for_cfg).unwrap();
        std::fs::write(&key_path, &key_for_cfg).unwrap();
        cfg.server.api_listen = "127.0.0.1:0".to_string();
        cfg.server.api_tls_cert = Some(cert_path);
        cfg.server.api_tls_key = Some(key_path);
        cfg.server.dashboard_listen = "127.0.0.1:0".to_string();
        cfg.server.rp_id = "localhost".to_string();
        cfg.server.rp_origin = "http://localhost".to_string();
        cfg.server.cookie_secure = false;
        cfg.server.auth_rate_limit_per_min = 60;
    })
    .await;

    let api_addr = h.handles.api_addr.unwrap();
    let dash_addr = h.handles.dashboard_addr.unwrap();
    let api_base = format!("https://127.0.0.1:{}", api_addr.port());
    let dash_base = format!("http://127.0.0.1:{}", dash_addr.port());

    // 1. Unauthenticated client (no client cert) fails TLS handshake.
    let no_cert_client = reqwest_tls_client(&server_cert_pem, None);
    assert!(
        no_cert_client
            .get(format!("{api_base}/v1/whoami"))
            .send()
            .await
            .is_err(),
        "API listener must reject client without certificate"
    );

    // 2. Client with cert signed by a rogue CA fails TLS handshake.
    let rogue_dir = h.dir.join("rogue-ca");
    let rogue_ca = PrivateCa::load_or_init(&rogue_dir).unwrap();
    let (rogue_key_pem, rogue_csr_pem) = generate_client_csr("rogue").unwrap();
    let rogue_signed = rogue_ca
        .sign_client_csr(&rogue_csr_pem, "dev-rogue", DeviceRole::HostNode, 7)
        .unwrap();
    let rogue_client = reqwest_tls_client(
        &server_cert_pem,
        Some((&rogue_signed.cert_pem, &rogue_key_pem)),
    );
    assert!(
        rogue_client
            .get(format!("{api_base}/v1/whoami"))
            .send()
            .await
            .is_err(),
        "API listener must reject client signed by untrusted CA"
    );

    // 3. Mint enrollment token over local Unix socket.
    let enroll_token = match ipc::request(
        &h.socket,
        &Request::DeviceCreateEnrollToken {
            name: "workstation".to_string(),
            role: DeviceRole::HostNode,
            capabilities: vec!["notify".to_string()],
            ttl_secs: Some(300),
        },
    )
    .await
    .unwrap()
    {
        Reply::EnrollToken { token, .. } => token,
        other => panic!("expected EnrollToken, got {other:?}"),
    };

    let http = reqwest::Client::new();
    let (client_key_pem, csr_pem) = hostile_csr();

    // Invalid token rejected.
    let bad = http
        .post(format!("{dash_base}/api/v1/enroll"))
        .json(&serde_json::json!({ "token": "wrong", "csr_pem": csr_pem }))
        .send()
        .await
        .unwrap();
    assert_eq!(bad.status(), 401);

    // Valid token + hostile CSR succeeds once; CA overwrites hostile fields.
    let ok_resp = http
        .post(format!("{dash_base}/api/v1/enroll"))
        .json(&serde_json::json!({
            "token": enroll_token,
            "csr_pem": csr_pem,
            "platform": "linux"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(ok_resp.status(), 200);
    assert_security_headers(ok_resp.headers());
    let enrolled: serde_json::Value = ok_resp.json().await.unwrap();
    let device_id = enrolled["device_id"].as_str().unwrap().to_string();
    let cert_pem = enrolled["cert_pem"].as_str().unwrap().to_string();

    let cert_der = first_cert_der_from_pem(&cert_pem).unwrap();
    let (_, x509) = X509Certificate::from_der(&cert_der).unwrap();
    assert!(!x509.is_ca(), "issued cert must never be a CA");
    let cn = x509
        .subject()
        .iter_common_name()
        .next()
        .unwrap()
        .as_str()
        .unwrap();
    assert_eq!(cn, device_id);
    let eku = x509.extended_key_usage().unwrap().unwrap().value;
    assert!(eku.client_auth);

    // Replaying the same enrollment token is rejected.
    let replay = http
        .post(format!("{dash_base}/api/v1/enroll"))
        .json(&serde_json::json!({ "token": enroll_token, "csr_pem": csr_pem }))
        .send()
        .await
        .unwrap();
    assert_eq!(replay.status(), 401);

    // 4. Enrolled mTLS client calls /v1/whoami and /v1/rpc (Ask w/ inline attachment + origin stamping).
    let mtls_client = reqwest_tls_client(&server_cert_pem, Some((&cert_pem, &client_key_pem)));
    let who = mtls_client
        .get(format!("{api_base}/v1/whoami"))
        .send()
        .await
        .unwrap();
    assert_eq!(who.status(), 200);
    let who_json: serde_json::Value = who.json().await.unwrap();
    assert_eq!(who_json["id"], device_id);

    let ask_reply: Reply = mtls_client
        .post(format!("{api_base}/v1/rpc"))
        .json(&Request::Ask {
            text: "via mtls".to_string(),
            wait: true,
            new: false,
            profile: None,
            suppress_token: None,
            attachments: vec![Attachment {
                kind: AttachmentKind::File,
                path: PathBuf::new(),
                name: Some("note.txt".to_string()),
                data_base64: None,
                text: Some("hello mtls".to_string()),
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
            caller: None,
            caller_cwd: None,
            depth: 0,
            orchestrated_session_id: None,
            origin: Some(OriginContext {
                // Attempt to spoof device_id; server must overwrite with mTLS device_id.
                device_id: Some("spoofed-id".to_string()),
                host: Some("workstation".to_string()),
                platform: None,
                location: None,
                ambient_context: None,
            }),
        })
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let turn_id = match ask_reply {
        Reply::Answer { id, text, .. } => {
            assert!(text.contains("via mtls"), "{text}");
            assert!(text.contains("resource:inline://note.txt"), "{text}");
            id
        }
        other => panic!("expected Answer, got {other:?}"),
    };
    let turn_rec = stored_turn(&h.state_dir, turn_id).await;
    assert_eq!(
        turn_rec.origin_device_id.as_deref(),
        Some(device_id.as_str())
    );

    // 5. Enrolled mTLS device cannot invoke admin RPCs.
    let denied_reply: Reply = mtls_client
        .post(format!("{api_base}/v1/rpc"))
        .json(&Request::DeviceCreateEnrollToken {
            name: "escalate".to_string(),
            role: DeviceRole::HostNode,
            capabilities: vec![],
            ttl_secs: None,
        })
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(
        matches!(denied_reply, Reply::Error { .. }),
        "{denied_reply:?}"
    );
    let denied_revoke: Reply = mtls_client
        .post(format!("{api_base}/v1/rpc"))
        .json(&Request::DeviceRevoke {
            id: device_id.clone(),
        })
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(matches!(denied_revoke, Reply::Error { .. }));
    let denied_boot: Reply = mtls_client
        .post(format!("{api_base}/v1/rpc"))
        .json(&Request::PasskeyBootstrapCreate {
            label: "evil".to_string(),
            ttl_secs: None,
        })
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(matches!(denied_boot, Reply::Error { .. }));

    let audit = store::list_audit_events(&h.state_dir, 50).unwrap();
    assert!(
        audit
            .iter()
            .any(|e| e.event_type == "enroll_token_create" && e.outcome == AuditOutcome::Denied),
        "expected denied admin audit entry: {audit:?}"
    );

    // 6. Multiplexed WSS: Hello, Ping/Pong, concurrent Status + streaming Ask + CancelRequest.
    let ws_tls = build_tls_client_config(&server_cert_pem, Some((&cert_pem, &client_key_pem)));
    let ws_req = format!("wss://127.0.0.1:{}/v1/ws", api_addr.port())
        .into_client_request()
        .unwrap();
    let (mut ws, _) = tokio_tungstenite::connect_async_tls_with_config(
        ws_req,
        None,
        false,
        Some(Connector::Rustls(ws_tls)),
    )
    .await
    .expect("mTLS WSS connect should succeed");
    let hello: WsServerFrame =
        serde_json::from_str(&ws.next().await.unwrap().unwrap().into_text().unwrap()).unwrap();
    assert_eq!(
        hello,
        WsServerFrame::Hello {
            protocol_version: WS_PROTOCOL_VERSION,
            device_id: Some(device_id.clone()),
            role: Some(DeviceRole::HostNode),
        }
    );
    ws.send(WsMessage::Text(
        serde_json::to_string(&WsClientFrame::Ping { ts_ms: Some(99) })
            .unwrap()
            .into(),
    ))
    .await
    .unwrap();
    let pong: WsServerFrame =
        serde_json::from_str(&ws.next().await.unwrap().unwrap().into_text().unwrap()).unwrap();
    assert_eq!(pong, WsServerFrame::Pong { ts_ms: Some(99) });

    // Start slow streaming ask and concurrent status request.
    let slow_ask = WsClientFrame::Request {
        req_id: "slow-1".to_string(),
        request: Box::new(Request::Ask {
            text: "slow".to_string(),
            wait: true,
            new: false,
            profile: None,
            suppress_token: None,
            attachments: vec![],
            source: InputSource::Cli,
            reply_to: None,
            interrupt: false,
            thread_hop: 0,
            stream: true,
            distill: false,
            schedule_id: None,
            automated: false,
            project: None,
            caller: None,
            caller_cwd: None,
            depth: 0,
            orchestrated_session_id: None,
            origin: None,
        }),
    };
    ws.send(WsMessage::Text(
        serde_json::to_string(&slow_ask).unwrap().into(),
    ))
    .await
    .unwrap();
    ws.send(WsMessage::Text(
        serde_json::to_string(&WsClientFrame::Request {
            req_id: "status-1".to_string(),
            request: Box::new(Request::Status),
        })
        .unwrap()
        .into(),
    ))
    .await
    .unwrap();

    let mut saw_status = false;
    let mut saw_slow_accepted = false;
    while !(saw_status && saw_slow_accepted) {
        let frame: WsServerFrame =
            serde_json::from_str(&ws.next().await.unwrap().unwrap().into_text().unwrap()).unwrap();
        match frame {
            WsServerFrame::Reply { req_id, reply } if req_id == "status-1" => {
                assert!(matches!(*reply, Reply::Status(_)));
                saw_status = true;
            }
            WsServerFrame::Reply { req_id, reply } if req_id == "slow-1" => {
                if matches!(*reply, Reply::Accepted { .. }) {
                    saw_slow_accepted = true;
                }
            }
            _ => {}
        }
    }
    ws.send(WsMessage::Text(
        serde_json::to_string(&WsClientFrame::CancelRequest {
            req_id: "slow-1".to_string(),
        })
        .unwrap()
        .into(),
    ))
    .await
    .unwrap();
    drop(ws);

    // 7. Certificate renewal rotates cert; old cert immediately fails, new cert succeeds.
    let (new_key_pem, new_csr_pem) = generate_client_csr("renew").unwrap();
    let renew_resp = mtls_client
        .post(format!("{api_base}/v1/cert/renew"))
        .json(&serde_json::json!({ "csr_pem": new_csr_pem }))
        .send()
        .await
        .unwrap();
    assert_eq!(renew_resp.status(), 200);
    let renewed: serde_json::Value = renew_resp.json().await.unwrap();
    let new_cert_pem = renewed["cert_pem"].as_str().unwrap().to_string();

    assert_eq!(
        mtls_client
            .get(format!("{api_base}/v1/whoami"))
            .send()
            .await
            .unwrap()
            .status(),
        401,
        "old cert must fail immediately after renewal"
    );

    let new_client = reqwest_tls_client(&server_cert_pem, Some((&new_cert_pem, &new_key_pem)));
    assert_eq!(
        new_client
            .get(format!("{api_base}/v1/whoami"))
            .send()
            .await
            .unwrap()
            .status(),
        200
    );

    // 8. Open WS with new cert, revoke device, confirm live WS closes and HTTP fails 403.
    let rev_tls = build_tls_client_config(&server_cert_pem, Some((&new_cert_pem, &new_key_pem)));
    let rev_req = format!("wss://127.0.0.1:{}/v1/ws", api_addr.port())
        .into_client_request()
        .unwrap();
    let (mut rev_ws, _) = tokio_tungstenite::connect_async_tls_with_config(
        rev_req,
        None,
        false,
        Some(Connector::Rustls(rev_tls)),
    )
    .await
    .unwrap();
    let _ = rev_ws.next().await.unwrap().unwrap(); // Hello

    match ipc::request(
        &h.socket,
        &Request::DeviceRevoke {
            id: device_id.clone(),
        },
    )
    .await
    .unwrap()
    {
        Reply::DeviceRevoked { revoked: true, .. } => {}
        other => panic!("expected DeviceRevoked(true), got {other:?}"),
    }

    let closed_ev = tokio::time::timeout(Duration::from_secs(5), async {
        while let Some(msg) = rev_ws.next().await {
            if matches!(msg, Ok(WsMessage::Close(_)) | Err(_)) {
                return true;
            }
        }
        true
    })
    .await
    .expect("revoked WebSocket must close promptly");
    assert!(closed_ev);

    assert_eq!(
        new_client
            .get(format!("{api_base}/v1/whoami"))
            .send()
            .await
            .unwrap()
            .status(),
        403
    );

    // 9. Deleted after the revocation: its certificate still gets 403, never the 401
    //    on which a client keeps reconnecting.
    {
        let conn = rusqlite::Connection::open(h.state_dir.join("history.db")).unwrap();
        let deleted = conn
            .execute("DELETE FROM devices WHERE id = ?1", [&device_id])
            .unwrap();
        assert_eq!(deleted, 1);
    }
    assert_eq!(
        new_client
            .get(format!("{api_base}/v1/whoami"))
            .send()
            .await
            .unwrap()
            .status(),
        403
    );
    let audit = store::list_audit_events(&h.state_dir, 1).unwrap();
    assert_eq!(audit[0].event_type, "mtls_deleted_device");
    assert_eq!(audit[0].device_id.as_deref(), Some(device_id.as_str()));

    h.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn sec1_loopback_proxy_mtls_headers_mode() {
    let h = ServerHarness::start(|cfg, _| {
        cfg.server.api_listen = "127.0.0.1:0".to_string();
        cfg.server.trust_proxy_mtls_headers = true;
        cfg.server.dashboard_listen = "127.0.0.1:0".to_string();
        cfg.server.rp_id = "localhost".to_string();
        cfg.server.rp_origin = "http://localhost".to_string();
        cfg.server.cookie_secure = false;
    })
    .await;

    let api_base = format!("http://127.0.0.1:{}", h.handles.api_addr.unwrap().port());
    let dash_base = format!(
        "http://127.0.0.1:{}",
        h.handles.dashboard_addr.unwrap().port()
    );
    let client = reqwest::Client::new();

    // Missing header -> 401
    assert_eq!(
        client
            .get(format!("{api_base}/v1/whoami"))
            .send()
            .await
            .unwrap()
            .status(),
        401
    );
    // Failed verify -> 401
    assert_eq!(
        client
            .get(format!("{api_base}/v1/whoami"))
            .header(HEADER_SSL_CLIENT_VERIFY, "FAILED")
            .send()
            .await
            .unwrap()
            .status(),
        401
    );

    // Forged/untrusted cert -> 401
    let rogue_ca = PrivateCa::load_or_init(&h.dir.join("rogue")).unwrap();
    let (_, rogue_csr) = generate_client_csr("rogue").unwrap();
    let rogue_cert = rogue_ca
        .sign_client_csr(&rogue_csr, "dev-x", DeviceRole::Cli, 7)
        .unwrap();
    assert_eq!(
        client
            .get(format!("{api_base}/v1/whoami"))
            .header(HEADER_SSL_CLIENT_VERIFY, "SUCCESS")
            .header(
                HEADER_SSL_CLIENT_CERT,
                percent_encode_pem(&rogue_cert.cert_pem)
            )
            .send()
            .await
            .unwrap()
            .status(),
        401
    );

    // Enroll a legitimate device, verify SUCCESS header works, then revoke -> 403.
    let token = match ipc::request(
        &h.socket,
        &Request::DeviceCreateEnrollToken {
            name: "proxy-cli".to_string(),
            role: DeviceRole::Cli,
            capabilities: vec![],
            ttl_secs: Some(300),
        },
    )
    .await
    .unwrap()
    {
        Reply::EnrollToken { token, .. } => token,
        other => panic!("{other:?}"),
    };
    let (_, csr) = generate_client_csr("proxy-cli").unwrap();
    let enrolled: serde_json::Value = client
        .post(format!("{dash_base}/api/v1/enroll"))
        .json(&serde_json::json!({ "token": token, "csr_pem": csr }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let dev_id = enrolled["device_id"].as_str().unwrap().to_string();
    let encoded_cert = percent_encode_pem(enrolled["cert_pem"].as_str().unwrap());

    assert_eq!(
        client
            .get(format!("{api_base}/v1/whoami"))
            .header(HEADER_SSL_CLIENT_VERIFY, "SUCCESS")
            .header(HEADER_SSL_CLIENT_CERT, &encoded_cert)
            .send()
            .await
            .unwrap()
            .status(),
        200
    );

    let _ = ipc::request(&h.socket, &Request::DeviceRevoke { id: dev_id })
        .await
        .unwrap();
    assert_eq!(
        client
            .get(format!("{api_base}/v1/whoami"))
            .header(HEADER_SSL_CLIENT_VERIFY, "SUCCESS")
            .header(HEADER_SSL_CLIENT_CERT, &encoded_cert)
            .send()
            .await
            .unwrap()
            .status(),
        403
    );

    h.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn sec2_dashboard_webauthn_csrf_step_up_and_logout() {
    let rp_origin = "http://localhost";
    let h = ServerHarness::start(|cfg, _| {
        cfg.server.dashboard_listen = "127.0.0.1:0".to_string();
        cfg.server.rp_id = "localhost".to_string();
        cfg.server.rp_origin = rp_origin.to_string();
        cfg.server.cookie_secure = false;
        cfg.server.auth_rate_limit_per_min = 60;
    })
    .await;

    let base = format!(
        "http://127.0.0.1:{}",
        h.handles.dashboard_addr.unwrap().port()
    );
    let client = reqwest::Client::new();

    // 1. Unauthenticated access rejected with 401 and strict security headers.
    for (method, path) in [
        ("GET", "/api/v1/devices"),
        ("GET", "/api/v1/audit"),
        ("POST", "/api/v1/devices/enroll-token"),
        ("POST", "/api/v1/devices/dev-x/revoke"),
        ("DELETE", "/api/v1/devices/dev-x"),
    ] {
        let url = format!("{base}{path}");
        let req = match method {
            "GET" => client.get(url),
            "DELETE" => client.delete(url),
            _ => client.post(url).json(&serde_json::json!({})),
        };
        let resp = req.send().await.unwrap();
        assert_eq!(resp.status(), 401, "{method} {path} should return 401");
        assert_security_headers(resp.headers());
    }

    // Registration without bootstrap token or session is rejected.
    let no_tok = client
        .post(format!("{base}/api/v1/auth/register/start"))
        .json(&serde_json::json!({ "label": "Sneaky" }))
        .send()
        .await
        .unwrap();
    assert_eq!(no_tok.status(), 401);

    // 2. Mint bootstrap token and register real SoftPasskey.
    let bootstrap_token = match ipc::request(
        &h.socket,
        &Request::PasskeyBootstrapCreate {
            label: "Test Passkey".to_string(),
            ttl_secs: Some(300),
        },
    )
    .await
    .unwrap()
    {
        Reply::PasskeyBootstrap { token, .. } => token,
        other => panic!("{other:?}"),
    };

    let reg_start: serde_json::Value = client
        .post(format!("{base}/api/v1/auth/register/start"))
        .json(&serde_json::json!({
            "bootstrap_token": bootstrap_token,
            "label": "Test Passkey"
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let challenge_id = reg_start["challenge_id"].as_str().unwrap().to_string();
    let ccr: CreationChallengeResponse =
        serde_json::from_value(reg_start["options"].clone()).unwrap();

    let mut passkey = SoftPasskey::new(true);
    let origin_url = Url::parse(rp_origin).unwrap();
    let reg_cred = passkey.do_registration(origin_url.clone(), ccr).unwrap();

    let reg_finish = client
        .post(format!("{base}/api/v1/auth/register/finish"))
        .json(&serde_json::json!({
            "challenge_id": challenge_id,
            "credential": reg_cred
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(reg_finish.status(), 200);

    // Replaying bootstrap token is rejected.
    let replay = client
        .post(format!("{base}/api/v1/auth/register/start"))
        .json(&serde_json::json!({ "bootstrap_token": bootstrap_token }))
        .send()
        .await
        .unwrap();
    assert_eq!(replay.status(), 401);

    // 3. Login with SoftPasskey.
    let login_start: serde_json::Value = client
        .post(format!("{base}/api/v1/auth/login/start"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let login_cid = login_start["challenge_id"].as_str().unwrap().to_string();
    let rcr: RequestChallengeResponse =
        serde_json::from_value(login_start["options"].clone()).unwrap();
    let assertion = passkey.do_authentication(origin_url.clone(), rcr).unwrap();

    let login_finish = client
        .post(format!("{base}/api/v1/auth/login/finish"))
        .json(&serde_json::json!({
            "challenge_id": login_cid,
            "credential": assertion
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(login_finish.status(), 200);
    let (raw_set_cookie, cookie_pair) = extract_cookie_pair(&login_finish);
    assert!(raw_set_cookie.contains("HttpOnly"), "{raw_set_cookie}");
    assert!(
        raw_set_cookie.contains("SameSite=Strict"),
        "{raw_set_cookie}"
    );
    let login_body: serde_json::Value = login_finish.json().await.unwrap();
    let csrf_token = login_body["csrf_token"].as_str().unwrap().to_string();

    // 4. Origin & CSRF checks on a state-changing REST route (login grants step-up).
    let enroll_body = serde_json::json!({ "name": "phone", "role": "host_node" });
    let cases = [
        (None, Some(csrf_token.as_str()), 403),
        (Some("http://evil.example"), Some(csrf_token.as_str()), 403),
        (Some(rp_origin), None, 403),
        (Some(rp_origin), Some("wrong-csrf"), 403),
        (Some(rp_origin), Some(csrf_token.as_str()), 200),
    ];
    for (origin, csrf, expected) in cases {
        let mut req = client
            .post(format!("{base}/api/v1/devices/enroll-token"))
            .header(reqwest::header::COOKIE, &cookie_pair)
            .json(&enroll_body);
        if let Some(o) = origin {
            req = req.header(reqwest::header::ORIGIN, o);
        }
        if let Some(c) = csrf {
            req = req.header(CSRF_HEADER, c);
        }
        assert_eq!(req.send().await.unwrap().status(), expected);
    }

    // 5. Step-up gate: expire step_up_until in SQLite, verify 403, re-verify via SoftPasskey, verify 200.
    {
        let conn = rusqlite::Connection::open(h.state_dir.join("history.db")).unwrap();
        conn.execute("UPDATE web_sessions SET step_up_until = 1", [])
            .unwrap();
    }
    assert_eq!(
        client
            .post(format!("{base}/api/v1/devices/enroll-token"))
            .header(reqwest::header::COOKIE, &cookie_pair)
            .header(reqwest::header::ORIGIN, rp_origin)
            .header(CSRF_HEADER, &csrf_token)
            .json(&serde_json::json!({ "name": "laptop", "role": "host_node" }))
            .send()
            .await
            .unwrap()
            .status(),
        403
    );
    assert_eq!(
        client
            .post(format!("{base}/api/v1/devices/dev-x/revoke"))
            .header(reqwest::header::COOKIE, &cookie_pair)
            .header(reqwest::header::ORIGIN, rp_origin)
            .header(CSRF_HEADER, &csrf_token)
            .send()
            .await
            .unwrap()
            .status(),
        403
    );
    assert_eq!(
        client
            .delete(format!("{base}/api/v1/devices/dev-x"))
            .header(reqwest::header::COOKIE, &cookie_pair)
            .header(reqwest::header::ORIGIN, rp_origin)
            .header(CSRF_HEADER, &csrf_token)
            .send()
            .await
            .unwrap()
            .status(),
        403
    );

    let su_start: serde_json::Value = client
        .post(format!("{base}/api/v1/auth/step-up/start"))
        .header(reqwest::header::COOKIE, &cookie_pair)
        .header(reqwest::header::ORIGIN, rp_origin)
        .header(CSRF_HEADER, &csrf_token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let su_cid = su_start["challenge_id"].as_str().unwrap().to_string();
    let su_rcr: RequestChallengeResponse =
        serde_json::from_value(su_start["options"].clone()).unwrap();
    let su_assertion = passkey.do_authentication(origin_url, su_rcr).unwrap();
    assert_eq!(
        client
            .post(format!("{base}/api/v1/auth/step-up/finish"))
            .header(reqwest::header::COOKIE, &cookie_pair)
            .header(reqwest::header::ORIGIN, rp_origin)
            .header(CSRF_HEADER, &csrf_token)
            .json(&serde_json::json!({
                "challenge_id": su_cid,
                "credential": su_assertion
            }))
            .send()
            .await
            .unwrap()
            .status(),
        200
    );

    assert_eq!(
        client
            .post(format!("{base}/api/v1/devices/enroll-token"))
            .header(reqwest::header::COOKIE, &cookie_pair)
            .header(reqwest::header::ORIGIN, rp_origin)
            .header(CSRF_HEADER, &csrf_token)
            .json(&serde_json::json!({ "name": "laptop", "role": "host_node" }))
            .send()
            .await
            .unwrap()
            .status(),
        200
    );
    assert_eq!(
        client
            .post(format!("{base}/api/v1/devices/dev-x/revoke"))
            .header(reqwest::header::COOKIE, &cookie_pair)
            .header(reqwest::header::ORIGIN, rp_origin)
            .header(CSRF_HEADER, &csrf_token)
            .send()
            .await
            .unwrap()
            .status(),
        200
    );

    // 6. A revoked device can be deleted, an active one cannot, and both are audited.
    {
        let conn = rusqlite::Connection::open(h.state_dir.join("history.db")).unwrap();
        conn.execute(
            "INSERT INTO devices (id, name, role, created_at, revoked_at)
             VALUES ('dev-live', 'desk', 'host_node', 1, NULL), ('dev-gone', 'phone', 'mobile', 1, 2)",
            [],
        )
        .unwrap();
    }
    for (id, deleted) in [("dev-x", false), ("dev-live", false), ("dev-gone", true)] {
        let resp = client
            .delete(format!("{base}/api/v1/devices/{id}"))
            .header(reqwest::header::COOKIE, &cookie_pair)
            .header(reqwest::header::ORIGIN, rp_origin)
            .header(CSRF_HEADER, &csrf_token)
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), 200);
        let body: serde_json::Value = resp.json().await.unwrap();
        assert_eq!(body, serde_json::json!({ "id": id, "deleted": deleted }));
        let audit = store::list_audit_events(&h.state_dir, 1).unwrap();
        assert_eq!(audit[0].event_type, "device_delete");
        assert_eq!(audit[0].device_id.as_deref(), Some(id));
        let outcome = if deleted {
            AuditOutcome::Ok
        } else {
            AuditOutcome::Error
        };
        assert_eq!(audit[0].outcome, outcome);
    }
    let left: Vec<serde_json::Value> = client
        .get(format!("{base}/api/v1/devices"))
        .header(reqwest::header::COOKIE, &cookie_pair)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(left.len(), 1);
    assert_eq!(left[0]["id"], "dev-live");

    // 7. Logout revokes session.
    assert_eq!(
        client
            .post(format!("{base}/api/v1/auth/logout"))
            .header(reqwest::header::COOKIE, &cookie_pair)
            .header(reqwest::header::ORIGIN, rp_origin)
            .header(CSRF_HEADER, &csrf_token)
            .send()
            .await
            .unwrap()
            .status(),
        200
    );
    assert_eq!(
        client
            .get(format!("{base}/api/v1/devices"))
            .header(reqwest::header::COOKIE, &cookie_pair)
            .send()
            .await
            .unwrap()
            .status(),
        401
    );

    h.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn sec2_rate_limiter_enforces_429() {
    let h = ServerHarness::start(|cfg, _| {
        cfg.server.dashboard_listen = "127.0.0.1:0".to_string();
        cfg.server.rp_id = "localhost".to_string();
        cfg.server.rp_origin = "http://localhost".to_string();
        cfg.server.cookie_secure = false;
        cfg.server.auth_rate_limit_per_min = 3;
    })
    .await;

    let base = format!(
        "http://127.0.0.1:{}",
        h.handles.dashboard_addr.unwrap().port()
    );
    let client = reqwest::Client::new();
    for i in 0..3 {
        let resp = client
            .post(format!("{base}/api/v1/enroll"))
            .json(&serde_json::json!({ "token": "bad", "csr_pem": "nope" }))
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), 401, "attempt {i} should return 401");
    }
    let fourth = client
        .post(format!("{base}/api/v1/enroll"))
        .json(&serde_json::json!({ "token": "bad", "csr_pem": "nope" }))
        .send()
        .await
        .unwrap();
    assert_eq!(fourth.status(), 429);

    h.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn m1c_thin_cli_and_transport_work_with_zero_local_state() {
    use hey_computer::transport::{self, Transport};
    use std::os::unix::fs::PermissionsExt;

    let ip: IpAddr = "127.0.0.1".parse().unwrap();
    let (server_cert_pem, server_key_pem) =
        generate_self_signed_server_cert(&["localhost"], &[ip]).unwrap();
    let cert_for_cfg = server_cert_pem.clone();
    let key_for_cfg = server_key_pem.clone();

    let server_mem_dir =
        std::env::temp_dir().join(format!("hc-srv-m1c-mem-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&server_mem_dir);
    std::fs::create_dir_all(&server_mem_dir).unwrap();
    let server_mem_file = server_mem_dir.join("memory.md");
    std::fs::write(&server_mem_file, "# Memory\n- server seed\n").unwrap();
    let mem_for_cfg = server_mem_file.clone();

    let h = ServerHarness::start(|cfg, dir| {
        let cert_path = dir.join("api.crt");
        let key_path = dir.join("api.key");
        std::fs::write(&cert_path, &cert_for_cfg).unwrap();
        std::fs::write(&key_path, &key_for_cfg).unwrap();
        cfg.instructions.memory_file = mem_for_cfg;
        cfg.server.api_listen = "127.0.0.1:0".to_string();
        cfg.server.api_tls_cert = Some(cert_path);
        cfg.server.api_tls_key = Some(key_path);
        cfg.server.dashboard_listen = "127.0.0.1:0".to_string();
        cfg.server.rp_id = "localhost".to_string();
        cfg.server.rp_origin = "http://localhost".to_string();
        cfg.server.cookie_secure = false;
        cfg.server.auth_rate_limit_per_min = 60;
    })
    .await;

    let api_base = format!("https://127.0.0.1:{}", h.handles.api_addr.unwrap().port());
    let dash_base = format!(
        "http://127.0.0.1:{}",
        h.handles.dashboard_addr.unwrap().port()
    );
    let server_ca_path = h.dir.join("api.crt");

    // Mint enrollment token on the server's Unix socket.
    let enroll_token = match ipc::request(
        &h.socket,
        &Request::DeviceCreateEnrollToken {
            name: "thin-laptop".to_string(),
            role: DeviceRole::HostNode,
            capabilities: vec!["notify".to_string()],
            ttl_secs: Some(300),
        },
    )
    .await
    .unwrap()
    {
        Reply::EnrollToken { token, .. } => token,
        other => panic!("expected EnrollToken, got {other:?}"),
    };

    // Completely empty client directory (no history.db, no socket, no memory.md).
    let client_dir = std::env::temp_dir().join(format!("hc-thin-client-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&client_dir);
    let client_state = client_dir.join("state");
    let client_pki = client_dir.join("pki");
    std::fs::create_dir_all(&client_state).unwrap();

    let local_note = client_dir.join("snippet.txt");
    std::fs::write(&local_note, "inline remote text").unwrap();
    let local_png = client_dir.join("pixel.png");
    let png_bytes: [u8; 67] = [
        0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44,
        0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1f,
        0x15, 0xc4, 0x89, 0x00, 0x00, 0x00, 0x0a, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9c, 0x63, 0x00,
        0x01, 0x00, 0x00, 0x05, 0x00, 0x01, 0x0d, 0x0a, 0x2d, 0xb4, 0x00, 0x00, 0x00, 0x00, 0x49,
        0x45, 0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
    ];
    std::fs::write(&local_png, png_bytes).unwrap();

    let client_cfg_path = client_dir.join("config.toml");
    std::fs::write(
        &client_cfg_path,
        format!(
            "state_dir = \"{}\"\n\n[client]\napi_url = \"{api_base}\"\ndashboard_url = \"{dash_base}\"\ncert_dir = \"{}\"\nserver_ca_cert = \"{}\"\nprefer_local_socket = false\nhost_name = \"thin-laptop\"\nlocation = \"travel\"\n",
            client_state.display(),
            client_pki.display(),
            server_ca_path.display(),
        ),
    )
    .unwrap();

    let bin = env!("CARGO_BIN_EXE_hey-computer");
    let run_cli = |args: &[&str]| -> std::process::Output {
        let mut cmd = std::process::Command::new(bin);
        cmd.env("HEY_COMPUTER_SOCKET", client_dir.join("nonexistent.sock"))
            .env_remove("HEY_COMPUTER_API_URL")
            .args(args);
        cmd.output().expect("running hey-computer CLI")
    };
    let run_ok = |args: &[&str]| -> String {
        let out = run_cli(args);
        assert!(
            out.status.success(),
            "CLI {args:?} failed ({:?}):\nstdout: {}\nstderr: {}",
            out.status,
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr),
        );
        String::from_utf8_lossy(&out.stdout).into_owned()
    };

    // 1. Enroll over dashboard HTTP endpoint.
    let cfg_str = client_cfg_path.display().to_string();
    let pki_str = client_pki.display().to_string();
    let enroll_out = run_ok(&[
        "--config",
        &cfg_str,
        "enroll",
        "--url",
        &dash_base,
        "--token",
        &enroll_token,
        "--cert-dir",
        &pki_str,
        "--json",
    ]);
    let enroll_json: serde_json::Value = serde_json::from_str(&enroll_out).unwrap();
    let device_id = enroll_json["device_id"].as_str().unwrap().to_string();
    assert_eq!(
        std::fs::metadata(client_pki.join("client.key"))
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o600
    );
    assert!(client_pki.join("client.crt").exists());
    assert!(client_pki.join("ca.crt").exists());
    assert!(client_pki.join("device.json").exists());

    // 2. status
    let status_out = run_ok(&["--config", &cfg_str, "status", "--json"]);
    let status_json: serde_json::Value = serde_json::from_str(&status_out).unwrap();
    assert!(status_json.get("agent").is_some(), "{status_out}");

    // 3. ask with inline --file and --image
    let note_str = local_note.display().to_string();
    let png_str = local_png.display().to_string();
    let ask_out = run_ok(&[
        "--config",
        &cfg_str,
        "ask",
        "--print",
        "--file",
        &note_str,
        "--image",
        &png_str,
        "thin remote prompt",
    ]);
    assert!(ask_out.contains("thin remote prompt"), "{ask_out}");
    assert!(
        ask_out.contains("resource:inline://snippet.txt"),
        "{ask_out}"
    );
    assert!(ask_out.contains("image:image/png"), "{ask_out}");

    // Verify server persisted OriginContext with server-stamped device_id.
    let turn = stored_turn(&h.state_dir, 1).await;
    assert_eq!(turn.origin_device_id.as_deref(), Some(device_id.as_str()));
    assert_eq!(turn.origin_host.as_deref(), Some("thin-laptop"));
    assert_eq!(turn.origin_location.as_deref(), Some("travel"));

    // 4. last / history / recall
    let last_out = run_ok(&["--config", &cfg_str, "last"]);
    assert!(last_out.contains("thin remote prompt"), "{last_out}");

    let hist_out = run_ok(&["--config", &cfg_str, "history", "--json"]);
    let hist_json: serde_json::Value = serde_json::from_str(&hist_out).unwrap();
    assert!(!hist_json["items"].as_array().unwrap().is_empty());

    let recall_out = run_ok(&[
        "--config",
        &cfg_str,
        "recall",
        "--json",
        "thin remote prompt",
    ]);
    let recall_json: serde_json::Value = serde_json::from_str(&recall_out).unwrap();
    assert!(!recall_json.as_array().unwrap().is_empty());

    // 5. schedule CRUD
    let _ = run_ok(&[
        "--config",
        &cfg_str,
        "schedule",
        "add",
        "remote-job",
        "--schedule",
        "every 24h",
        "--prompt",
        "ping",
    ]);
    let sched_list = run_ok(&["--config", &cfg_str, "schedule", "list", "--all", "--json"]);
    assert!(sched_list.contains("remote-job"), "{sched_list}");
    let _ = run_ok(&["--config", &cfg_str, "schedule", "pause", "remote-job"]);
    let _ = run_ok(&["--config", &cfg_str, "schedule", "resume", "remote-job"]);
    let _ = run_ok(&["--config", &cfg_str, "schedule", "remove", "remote-job"]);

    // 6. memory show / add
    let mem_show1 = run_ok(&["--config", &cfg_str, "memory", "show", "--json"]);
    assert!(mem_show1.contains("server seed"), "{mem_show1}");
    let _ = run_ok(&["--config", &cfg_str, "memory", "add", "remote fact"]);
    let mem_show2 = run_ok(&["--config", &cfg_str, "memory", "show", "--json"]);
    assert!(mem_show2.contains("remote fact"), "{mem_show2}");

    // 7. draft list & projects list
    let _ = run_ok(&["--config", &cfg_str, "draft", "list", "--json"]);
    let _ = run_ok(&["--config", &cfg_str, "projects", "list", "--json"]);

    // 8. renew-cert rotates cert and subsequent status succeeds.
    let _ = run_ok(&["--config", &cfg_str, "renew-cert", "--json"]);
    let _ = run_ok(&["--config", &cfg_str, "status", "--json"]);

    // 9. Transport streaming ask + attach over remote mTLS WSS.
    let client_cfg = Config::load(Some(&client_cfg_path)).unwrap();
    let t = Transport::resolve(&client_cfg, None, false).unwrap();
    assert!(t.is_remote());
    let (stream_id, mut stream) = t
        .ask_request(&Request::Ask {
            text: "slow".to_string(),
            wait: true,
            new: true,
            profile: None,
            suppress_token: None,
            attachments: vec![],
            source: InputSource::Typed,
            reply_to: None,
            interrupt: false,
            thread_hop: 0,
            stream: true,
            distill: false,
            schedule_id: None,
            automated: false,
            project: None,
            caller: None,
            caller_cwd: None,
            depth: 0,
            orchestrated_session_id: None,
            origin: Some(transport::build_origin_context(&client_cfg, None)),
        })
        .await
        .unwrap();
    let (snap, attach_stream) = t.attach_request(stream_id).await.unwrap();
    assert!(matches!(snap, Reply::ThreadSnapshot { .. }));
    drop(attach_stream);
    let _ = t
        .request(&Request::Cancel {
            id: Some(stream_id),
            keep_coding: false,
        })
        .await
        .unwrap();
    let _ = stream.next(Some(Duration::from_secs(5))).await;

    // Zero local history DB was created on the thin client!
    assert!(
        !client_state.join("history.db").exists(),
        "thin client must never create a local history.db"
    );

    h.stop().await;
    let _ = std::fs::remove_dir_all(&client_dir);
    let _ = std::fs::remove_dir_all(&server_mem_dir);
}

/// Every operation in the OpenAPI document reaches a real route: without a
/// client certificate the answer may be 400, 401 or 422, but never the router's
/// 404 (no such path) or 405 (no such method). Limit: the paths come from
/// `server::openapi`, so a route added to the routers but not to the document
/// is not caught here.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn openapi_paths_are_routed() {
    let h = ServerHarness::start(|cfg, _| {
        cfg.server.api_listen = "127.0.0.1:0".to_string();
        cfg.server.trust_proxy_mtls_headers = true;
        cfg.server.dashboard_listen = "127.0.0.1:0".to_string();
        cfg.server.rp_id = "localhost".to_string();
        cfg.server.rp_origin = "http://localhost".to_string();
        cfg.server.cookie_secure = false;
    })
    .await;
    let api_base = format!("http://127.0.0.1:{}", h.handles.api_addr.unwrap().port());
    let dash_base = format!(
        "http://127.0.0.1:{}",
        h.handles.dashboard_addr.unwrap().port()
    );
    let client = reqwest::Client::new();

    let doc = hey_computer::server::openapi::openapi_document();
    let paths = doc["paths"].as_object().unwrap();
    let mut checked = 0;
    for (path, item) in paths {
        // Only the enrollment route overrides `servers`: it lives on the dashboard listener.
        let base = if item.get("servers").is_some() {
            &dash_base
        } else {
            &api_base
        };
        let url = format!("{base}{}", path.replace("{id}", "abc"));
        for method in item.as_object().unwrap().keys() {
            let req = match method.as_str() {
                "get" => client.get(&url),
                "post" => client.post(&url).json(&serde_json::json!({})),
                _ => continue,
            };
            let status = req.send().await.unwrap().status();
            assert!(
                status != 404 && status != 405,
                "{method} {path} answered {status}: not routed"
            );
            checked += 1;
        }
    }
    assert_eq!(checked, 7);

    h.stop().await;
}

/// A phone behind the proxy that checks its certificate.
struct Phone {
    client: reqwest::Client,
    api_base: String,
    cert: String,
}

impl Phone {
    fn config(cfg: &mut Config) {
        cfg.server.api_listen = "127.0.0.1:0".to_string();
        cfg.server.trust_proxy_mtls_headers = true;
        cfg.server.dashboard_listen = "127.0.0.1:0".to_string();
        cfg.server.rp_id = "localhost".to_string();
        cfg.server.rp_origin = "http://localhost".to_string();
        cfg.server.cookie_secure = false;
    }

    async fn enroll(h: &ServerHarness) -> Self {
        let client = reqwest::Client::new();
        let mint = Request::DeviceCreateEnrollToken {
            name: "phone".to_string(),
            role: DeviceRole::Mobile,
            capabilities: vec![],
            ttl_secs: Some(300),
        };
        let token = match ipc::request(&h.socket, &mint).await.unwrap() {
            Reply::EnrollToken { token, .. } => token,
            other => panic!("{other:?}"),
        };
        let (_, csr) = generate_client_csr("phone").unwrap();
        let dashboard = h.handles.dashboard_addr.unwrap().port();
        let enrolled: serde_json::Value = client
            .post(format!("http://127.0.0.1:{dashboard}/api/v1/enroll"))
            .json(&serde_json::json!({ "token": token, "csr_pem": csr }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        Self {
            client,
            api_base: format!("http://127.0.0.1:{}", h.handles.api_addr.unwrap().port()),
            cert: percent_encode_pem(enrolled["cert_pem"].as_str().unwrap()),
        }
    }

    async fn asks(&self, request: &Request) -> Reply {
        self.client
            .post(format!("{}/v1/rpc", self.api_base))
            .header(HEADER_SSL_CLIENT_VERIFY, "SUCCESS")
            .header(HEADER_SSL_CLIENT_CERT, &self.cert)
            .json(request)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap()
    }
}

/// An answer that was opened on one device was seen on all of them.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_answer_that_was_opened_on_one_device_is_seen_everywhere() {
    let h = ServerHarness::start(|cfg, dir| {
        Phone::config(cfg);
        let script = serde_json::json!({"turns": [
            {"match": "broken", "steps": [{"chunk": "par"}, {"exit": 3}]}
        ], "default": ["echo"]});
        std::fs::write(dir.join("script.json"), script.to_string()).unwrap();
    })
    .await;
    let phone = Phone::enroll(&h).await;
    let request = |json: serde_json::Value| serde_json::from_value::<Request>(json).unwrap();
    let feed = request(serde_json::json!({"type": "history_feed", "include_failed": true}));
    // The conversations with a mark, and those that failed.
    let marks = |reply: Reply| match reply {
        Reply::HistoryFeed { items, .. } => {
            let of = |is: fn(&hey_computer::store::HistoryItem) -> bool| {
                let found = items.iter().filter(|i| is(i)).map(|i| i.conversation_id);
                found.collect::<Vec<_>>()
            };
            (of(|i| i.unseen), of(|i| i.status == TurnStatus::Failed))
        }
        other => panic!("{other:?}"),
    };
    let local = async || marks(ipc::request(&h.socket, &feed).await.unwrap());
    let ask = async |json: serde_json::Value| {
        let (id, mut stream) = ipc::ask_request(&h.socket, &request(json)).await.unwrap();
        loop {
            match stream.next(Some(Duration::from_secs(20))).await.unwrap() {
                Reply::Answer { .. } | Reply::Failed { .. } => return id,
                _ => {}
            }
        }
    };
    // A stream says nothing of who looks at it: an app may be in the background.
    let first = ask(serde_json::json!({"type": "ask", "text": "one", "stream": true})).await;
    assert_eq!(local().await, (vec![first], vec![]));
    assert_eq!(marks(phone.asks(&feed).await), (vec![first], vec![]));

    let seen = phone.asks(&Request::TurnSeen { id: first }).await;
    assert!(matches!(seen, Reply::Ok { .. }), "{seen:?}");
    assert_eq!(local().await, (vec![], vec![]));
    let again = ipc::request(&h.socket, &Request::TurnSeen { id: first }).await;
    assert!(matches!(again.unwrap(), Reply::Ok { .. }));

    // Who waits for the answer has it on the screen.
    ask(serde_json::json!({"type": "ask", "text": "two", "new": true, "wait": true})).await;
    let none = Instant::now() + Duration::from_secs(10);
    while !local().await.0.is_empty() {
        assert!(Instant::now() < none);
        tokio::time::sleep(Duration::from_millis(20)).await;
    }

    let broken =
        ask(serde_json::json!({"type": "ask", "text": "broken", "new": true, "stream": true}))
            .await;
    assert_eq!(marks(phone.asks(&feed).await), (vec![], vec![broken]));
    h.stop().await;
}

/// The picture of a recipe of the vault, from the card to a device, while the
/// answer is written and after.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_device_gets_the_picture_of_a_card_and_nothing_else_of_the_vault() {
    use hey_computer::protocol::WidgetPictureOutcome as Outcome;

    const PHOTO: &[u8] = b"\xFF\xD8\xFFthe photo of a soup";
    let h = ServerHarness::start(|cfg, dir| {
        Phone::config(cfg);
        let vault = dir.join("vault");
        std::fs::create_dir_all(vault.join("Attachments")).unwrap();
        // As a Mac writes the name.
        std::fs::write(vault.join("Attachments/Ku\u{308}rbissuppe 1.jpg"), PHOTO).unwrap();
        cfg.instructions.vault = vault;
        let card = |id: &str, image: &str| {
            serde_json::json!({"permission": {"server": "mcp-ui", "command": "show_widget",
                "arguments": {"id": id, "kind": "recipe", "title": "Kürbissuppe", "data": {
                    "title": "Kürbissuppe", "image": image, "ingredients": [{"name": "Kürbis"}]}}}})
        };
        let script = serde_json::json!({"turns": [{"match": "soup", "steps": [
            card("soup", "![[Kürbissuppe 1.jpg]]"),
            card("web", "https://example.org/soup.jpg"),
            card("gone", "![[Gone.jpg]]"),
            {"wait_for": "go"},
            {"chunk": "Here."}
        ]}, {"match": "go on", "steps": [{"signal": "go"}, {"chunk": "Yes."}]}], "default": ["echo"]});
        std::fs::write(dir.join("script.json"), script.to_string()).unwrap();
    })
    .await;
    let phone = Phone::enroll(&h).await;
    let from_phone = async |request: &Request| phone.asks(request).await;

    let ask: Request =
        serde_json::from_value(serde_json::json!({"type": "ask", "text": "soup", "stream": true}))
            .unwrap();
    let (turn_id, mut stream) = ipc::ask_request(&h.socket, &ask).await.unwrap();
    let mut revs = std::collections::HashMap::new();
    while revs.len() < 3 {
        let reply = stream.next(Some(Duration::from_secs(20))).await.unwrap();
        if let Reply::Widget { widget, .. } = reply {
            let view = widget.view.unwrap();
            let cover = &view["children"][0];
            assert_eq!(cover["stored"] == true, widget.id != "web", "{cover}");
            assert!(!view.to_string().contains(".jpg]]"), "{view}");
            revs.insert(widget.id, widget.rev.unwrap());
        }
    }
    let wanted = |id: &str, etag: Option<&str>| Request::WidgetPicture {
        turn_id,
        widget_id: id.to_string(),
        rev: revs[id].clone(),
        etag: etag.map(str::to_string),
    };
    let photo = |reply: Reply| match reply {
        Reply::WidgetPicture {
            outcome: Outcome::Sent,
            etag: Some(etag),
            mime: Some(mime),
            data_base64: Some(data),
        } => {
            assert_eq!(mime, "image/jpeg");
            let bytes = hey_computer::browser::base64_decode(&data.0).unwrap();
            assert_eq!(bytes, PHOTO);
            etag
        }
        other => panic!("{other:?}"),
    };
    let without = |reply: Reply| match reply {
        Reply::WidgetPicture {
            outcome,
            etag,
            mime: None,
            data_base64: None,
        } => (outcome, etag),
        other => panic!("{other:?}"),
    };
    let missing = (Outcome::Missing, None);

    // The answer is still written, and its cards are in no store yet.
    let etag = photo(from_phone(&wanted("soup", None)).await);
    let go_on = serde_json::json!({"type": "ask", "text": "go on", "new": true});
    let go_on: Request = serde_json::from_value(go_on).unwrap();
    ipc::ask_request(&h.socket, &go_on).await.unwrap();
    while !matches!(
        stream.next(Some(Duration::from_secs(20))).await.unwrap(),
        Reply::Answer { .. }
    ) {}

    assert_eq!(photo(from_phone(&wanted("soup", None)).await), etag);
    let on_socket = ipc::request(&h.socket, &wanted("soup", None)).await;
    assert_eq!(photo(on_socket.unwrap()), etag);
    assert_eq!(
        without(from_phone(&wanted("soup", Some(&etag))).await),
        (Outcome::Unchanged, Some(etag))
    );
    photo(from_phone(&wanted("soup", Some("another"))).await);

    let other = |turn_id: u64, widget_id: &str, rev: &str| Request::WidgetPicture {
        turn_id,
        widget_id: widget_id.to_string(),
        rev: rev.to_string(),
        etag: None,
    };
    for request in [
        wanted("web", None),
        wanted("gone", None),
        other(turn_id, "soup", "an older one"),
        other(turn_id, "none", &revs["soup"]),
        other(turn_id + 99, "soup", &revs["soup"]),
    ] {
        assert_eq!(without(from_phone(&request).await), missing, "{request:?}");
    }

    // Whoever gets the picture may read the turn, and the other way round.
    let turn = from_phone(&Request::TurnGet { id: turn_id }).await;
    assert!(matches!(turn, Reply::Turn { turn: Some(_) }), "{turn:?}");

    // Nobody without a certificate.
    let nobody = phone
        .client
        .post(format!("{}/v1/rpc", phone.api_base))
        .json(&wanted("soup", None))
        .send();
    assert_eq!(nobody.await.unwrap().status(), 401);

    std::fs::remove_dir_all(h.dir.join("vault/Attachments")).unwrap();
    assert_eq!(without(from_phone(&wanted("soup", None)).await), missing);
    h.stop().await;
}

/// A message that a running turn takes in has an id of its own, and its client
/// gets the cards of that turn under it. The daemon knows which turn is meant,
/// while it runs and after.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_picture_is_found_by_the_id_of_a_message_that_was_taken_in() {
    use hey_computer::protocol::WidgetPictureOutcome as Outcome;

    let h = ServerHarness::start(|cfg, dir| {
        Phone::config(cfg);
        cfg.agent
            .command
            .extend(["--gemini-dir".to_string(), "{agent_dir}".to_string()]);
        let vault = dir.join("vault");
        std::fs::create_dir_all(&vault).unwrap();
        std::fs::write(vault.join("Soup.jpg"), b"\xFF\xD8\xFFa soup").unwrap();
        cfg.instructions.vault = vault;
        let reads = serde_json::json!({"mcp_threads": {
            "tool": "check_inbox", "arguments": {"caller_turn_id": "$TURN_ID"}}});
        let card = serde_json::json!({"permission": {"server": "mcp-ui", "command": "show_widget",
            "arguments": {"id": "soup", "kind": "recipe", "title": "Soup", "data": {
                "title": "Soup", "image": "Soup.jpg", "ingredients": [{"name": "Water"}]}}}});
        let script = serde_json::json!({"turns": [
            {"match": "cook", "steps": [{"wait_for": "queued"}, reads, card, {"wait_for": "seen"}, {"chunk": "Here."}]},
            {"match": "it is queued", "steps": [{"signal": "queued"}, {"chunk": "Yes."}]},
            {"match": "it is seen", "steps": [{"signal": "seen"}, {"chunk": "Yes."}]}
        ], "default": ["echo"]});
        std::fs::write(dir.join("script.json"), script.to_string()).unwrap();
    })
    .await;
    let phone = Phone::enroll(&h).await;
    let ask = |fields: serde_json::Value| -> Request {
        let mut ask = serde_json::json!({"type": "ask", "stream": true});
        ask.as_object_mut()
            .unwrap()
            .extend(fields.as_object().unwrap().clone());
        serde_json::from_value(ask).unwrap()
    };
    let begin = ask(serde_json::json!({"text": "cook"}));
    let (turn_id, _first) = ipc::ask_request(&h.socket, &begin).await.unwrap();
    let more = ask(serde_json::json!({"text": "for two", "reply_to": turn_id}));
    let (message_id, mut stream) = ipc::ask_request(&h.socket, &more).await.unwrap();
    assert_ne!(turn_id, message_id);
    let go_on = async |text: &str| {
        let request = ask(serde_json::json!({"text": text, "new": true}));
        ipc::ask_request(&h.socket, &request).await.unwrap()
    };
    let _queued = go_on("it is queued").await;

    let rev = loop {
        let reply = stream.next(Some(Duration::from_secs(20))).await.unwrap();
        if let Reply::Widget { id, widget } = reply {
            assert_eq!(id, message_id);
            break widget.rev.unwrap();
        }
    };
    let outcome = async |turn_id: u64, widget_id: &str| {
        let request = Request::WidgetPicture {
            turn_id,
            widget_id: widget_id.to_string(),
            rev: rev.clone(),
            etag: None,
        };
        match phone.asks(&request).await {
            Reply::WidgetPicture { outcome, .. } => outcome,
            other => panic!("{other:?}"),
        }
    };
    let both_find_it = async |when: &str| {
        for id in [turn_id, message_id] {
            assert_eq!(outcome(id, "soup").await, Outcome::Sent, "#{id} {when}");
            assert_eq!(outcome(id, "stew").await, Outcome::Missing);
        }
    };
    both_find_it("live").await;
    let _seen = go_on("it is seen").await;
    while !matches!(
        stream.next(Some(Duration::from_secs(20))).await.unwrap(),
        Reply::Answer { .. }
    ) {}
    both_find_it("after the end").await;
    h.stop().await;
}
