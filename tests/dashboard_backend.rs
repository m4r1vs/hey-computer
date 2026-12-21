//! End-to-end offline integration tests for Milestone M5a:
//! - Static asset serving, strict CSP, cache headers, path traversal defense,
//!   `/api/v1/nonexistent` 404 JSON, and mTLS `api_router` isolation.
//! - Unauthenticated 401 and un-stepped-up 403 -> SoftPasskey step-up 200
//!   gating across integrations, OAuth, pairing, and Web Push routes.
//! - Full SameSite=Strict OAuth2 PKCE S256 flow (start -> CSP interstitial
//!   callback -> finish against local mock token endpoint) + negative CSRF,
//!   Origin, state replay, expiry, and cross-session checks.
//! - Bridge `SEC-9` read-only enforcement + `PairingManager` `.pairing.lock`,
//!   single-job 409, mock `--json-qr` SSE streaming, cancel/timeout kill,
//!   Signal `sgnl://linkdevice`, headless `agy login`, Claude token `0600`,
//!   and tablet pairing code generation.
//! - 11-integration `probe_all_integrations` + `SEC-10` secret-hygiene checks.
//! - Schema v12 VAPID Web Push (`0600`/`0644`, RFC 8291 decrypt, `201` + `410`
//!   stale deletion, SSRF rejection, `MultiHostPresenter` offline push wiring).
//! - Live `DashboardEvent` broadcast over `/api/v1/ws` `WebSession`.

use std::collections::HashSet;
use std::io::BufReader;
use std::net::{IpAddr, SocketAddr};
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::Router;
use axum::body::Bytes;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::routing::{get, post};
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use futures_util::{SinkExt, StreamExt};
use hey_computer::bridge::protocol::{BridgeEvent, parse_request as parse_bridge_request};
use hey_computer::coding::sandbox::FakeSandboxBackend;
use hey_computer::config::{Config, History, OAuthProviderConfig, SandboxConfig};
use hey_computer::context::ContextProvider;
use hey_computer::daemon;
use hey_computer::ipc;
use hey_computer::keyring::{KeyringStatus, KeyringWatcher};
use hey_computer::policy::Policy;
use hey_computer::present::{Presentation, Presenter};
use hey_computer::protocol::{DashboardEvent, Reply, Request, WsClientFrame, WsServerFrame};
use hey_computer::server::ServerHandles;
use hey_computer::server::auth::CSRF_HEADER;
use hey_computer::server::ca::generate_self_signed_server_cert;
use hey_computer::server::health::{IntegrationId, IntegrationStatus};
use hey_computer::server::nodes::NodeRegistry;
use hey_computer::server::oauth::pkce_s256_challenge;
use hey_computer::server::pty_ws::PtyAttachBackend;
use hey_computer::server::push::{
    OfflinePushSink, PushPayload, VapidKeys, WebPushSink, decrypt_web_push_payload,
};
use hey_computer::server::routing::MultiHostPresenter;
use hey_computer::store::{self, DeviceRole, Store, WebPushSubscription};
use p256::SecretKey;
use p256::elliptic_curve::sec1::ToSec1Point;
use rand::RngCore;
use rustls::RootCertStore;
use tokio::net::TcpListener;
use tokio::sync::oneshot;
use tokio_tungstenite::Connector;
use tokio_tungstenite::tungstenite::Message as WsMessage;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use url::Url;
use webauthn_authenticator_rs::WebauthnAuthenticator;
use webauthn_authenticator_rs::softpasskey::SoftPasskey;
use webauthn_rs::prelude::{CreationChallengeResponse, RequestChallengeResponse};

static COUNTER: AtomicUsize = AtomicUsize::new(0);

const MOCK_SCRIPT: &str = r#"{
    "turns": [],
    "default": [{"chunk": "ok"}]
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

struct DashboardHarness {
    dir: PathBuf,
    state_dir: PathBuf,
    socket: PathBuf,
    handles: ServerHandles,
    server_cert_pem: String,
    origin: String,
    dash_base: String,
    shutdown: Option<oneshot::Sender<()>>,
    task: tokio::task::JoinHandle<anyhow::Result<()>>,
}

impl DashboardHarness {
    async fn start(tweak: impl FnOnce(&mut Config, &Path)) -> Self {
        Self::start_with_pty(tweak, None).await
    }

    async fn start_with_pty(
        tweak: impl FnOnce(&mut Config, &Path),
        pty_backend: Option<Arc<dyn PtyAttachBackend>>,
    ) -> Self {
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("hc-dash-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let state_dir = dir.join("state");
        let skills = dir.join("skills");
        let socket = dir.join("hc.sock");
        let script_path = dir.join("script.json");
        std::fs::create_dir_all(&state_dir).unwrap();
        std::fs::create_dir_all(&skills).unwrap();
        std::fs::write(&script_path, MOCK_SCRIPT).unwrap();

        let (server_cert_pem, server_key_pem) =
            generate_self_signed_server_cert(&["localhost"], &[IpAddr::from([127, 0, 0, 1])])
                .unwrap();
        let tls_cert = dir.join("dash.crt");
        let tls_key = dir.join("dash.key");
        std::fs::write(&tls_cert, &server_cert_pem).unwrap();
        std::fs::write(&tls_key, &server_key_pem).unwrap();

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
        cfg.server.dashboard_listen = "127.0.0.1:0".to_string();
        cfg.server.dashboard_tls_cert = Some(tls_cert.clone());
        cfg.server.dashboard_tls_key = Some(tls_key.clone());
        cfg.server.rp_id = "localhost".to_string();
        cfg.server.rp_origin = "https://localhost".to_string();
        cfg.server.cookie_secure = true;
        cfg.server.auth_rate_limit_per_min = 100;
        tweak(&mut cfg, &dir);

        let (shutdown_tx, shutdown_rx) = oneshot::channel();
        let (ready_tx, ready_rx) = oneshot::channel();
        let sock_c = socket.clone();
        let task = tokio::spawn(async move {
            daemon::serve_with_full_deps_ready_and_pty(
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
        let dash_addr = handles.dashboard_addr.expect("dashboard_addr");
        let dash_base = format!("https://127.0.0.1:{}", dash_addr.port());

        Self {
            dir,
            state_dir,
            socket,
            handles,
            server_cert_pem,
            origin: "https://localhost".to_string(),
            dash_base,
            shutdown: Some(shutdown_tx),
            task,
        }
    }

    fn client(&self) -> reqwest::Client {
        let tls = build_tls_client_config(&self.server_cert_pem);
        reqwest::Client::builder()
            .use_preconfigured_tls((*tls).clone())
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(10))
            .build()
            .unwrap()
    }

    /// Bootstrap a Passkey and log in, returning `(passkey, cookie_pair, csrf_token)`.
    async fn register_and_login(&self, client: &reqwest::Client) -> (SoftPasskey, String, String) {
        let boot = match ipc::request(
            &self.socket,
            &Request::PasskeyBootstrapCreate {
                label: "test-passkey".to_string(),
                ttl_secs: Some(300),
            },
        )
        .await
        .unwrap()
        {
            Reply::PasskeyBootstrap { token, .. } => token,
            other => panic!("expected PasskeyBootstrap, got {other:?}"),
        };

        let mut authn = SoftPasskey::new(true);
        let origin_url = Url::parse(&self.origin).unwrap();

        let reg_start: serde_json::Value = client
            .post(format!("{}/api/v1/auth/register/start", self.dash_base))
            .json(&serde_json::json!({ "bootstrap_token": boot, "label": "M5a Key" }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let reg_cid = reg_start["challenge_id"].as_str().unwrap().to_string();
        let ccr: CreationChallengeResponse =
            serde_json::from_value(reg_start["options"].clone()).unwrap();
        let reg_cred = authn.do_registration(origin_url.clone(), ccr).unwrap();
        let reg_fin = client
            .post(format!("{}/api/v1/auth/register/finish", self.dash_base))
            .json(&serde_json::json!({
                "challenge_id": reg_cid,
                "credential": reg_cred,
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(reg_fin.status(), StatusCode::OK);

        let (cookie, csrf) = self.login_with_passkey(client, &mut authn).await;
        (authn, cookie, csrf)
    }

    async fn login_with_passkey(
        &self,
        client: &reqwest::Client,
        authn: &mut SoftPasskey,
    ) -> (String, String) {
        let origin_url = Url::parse(&self.origin).unwrap();
        let login_start: serde_json::Value = client
            .post(format!("{}/api/v1/auth/login/start", self.dash_base))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let login_cid = login_start["challenge_id"].as_str().unwrap().to_string();
        let rcr: RequestChallengeResponse =
            serde_json::from_value(login_start["options"].clone()).unwrap();
        let auth_cred = authn.do_authentication(origin_url, rcr).unwrap();
        let login_fin = client
            .post(format!("{}/api/v1/auth/login/finish", self.dash_base))
            .json(&serde_json::json!({
                "challenge_id": login_cid,
                "credential": auth_cred,
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(login_fin.status(), StatusCode::OK);
        let raw_cookie = login_fin
            .headers()
            .get(reqwest::header::SET_COOKIE)
            .unwrap()
            .to_str()
            .unwrap()
            .to_string();
        assert!(raw_cookie.contains("SameSite=Strict"));
        assert!(raw_cookie.contains("__Host-hc_session="));
        let cookie_pair = raw_cookie.split(';').next().unwrap().trim().to_string();
        let body: serde_json::Value = login_fin.json().await.unwrap();
        let csrf = body["csrf_token"].as_str().unwrap().to_string();
        (cookie_pair, csrf)
    }

    async fn perform_step_up(
        &self,
        client: &reqwest::Client,
        authn: &mut SoftPasskey,
        cookie: &str,
        csrf: &str,
    ) {
        let origin_url = Url::parse(&self.origin).unwrap();
        let su_start: serde_json::Value = client
            .post(format!("{}/api/v1/auth/step-up/start", self.dash_base))
            .header("Cookie", cookie)
            .header("Origin", &self.origin)
            .header(CSRF_HEADER, csrf)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let su_cid = su_start["challenge_id"].as_str().unwrap().to_string();
        let rcr: RequestChallengeResponse =
            serde_json::from_value(su_start["options"].clone()).unwrap();
        let auth_cred = authn.do_authentication(origin_url, rcr).unwrap();
        let su_fin = client
            .post(format!("{}/api/v1/auth/step-up/finish", self.dash_base))
            .header("Cookie", cookie)
            .header("Origin", &self.origin)
            .header(CSRF_HEADER, csrf)
            .json(&serde_json::json!({
                "challenge_id": su_cid,
                "credential": auth_cred,
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(su_fin.status(), StatusCode::OK);
    }

    fn expire_all_step_ups(&self) {
        let conn = rusqlite::Connection::open(self.state_dir.join(store::DB_FILE)).unwrap();
        conn.execute("UPDATE web_sessions SET step_up_until = 0", [])
            .unwrap();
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

fn build_tls_client_config(server_cert_pem: &str) -> Arc<rustls::ClientConfig> {
    #[allow(deprecated)]
    let _ = rustls::crypto::ring::default_provider().install_default();
    let mut roots = RootCertStore::empty();
    let mut reader = BufReader::new(server_cert_pem.as_bytes());
    for cert in rustls_pemfile::certs(&mut reader) {
        roots.add(cert.unwrap()).unwrap();
    }
    #[allow(deprecated)]
    let cfg = rustls::ClientConfig::builder_with_protocol_versions(&[&rustls::version::TLS13])
        .with_root_certificates(roots)
        .with_no_client_auth();
    Arc::new(cfg)
}

fn write_executable_script(path: &Path, script: &str) {
    std::fs::write(path, script).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

fn random_ua_keypair_and_auth() -> (SecretKey, String, String) {
    let mut raw = [0u8; 32];
    let sk = loop {
        rand::rngs::OsRng.fill_bytes(&mut raw);
        if let Ok(sk) = SecretKey::from_bytes(&raw.into()) {
            break sk;
        }
    };
    let pub_b64 = URL_SAFE_NO_PAD.encode(sk.public_key().to_sec1_point(false).as_bytes());
    let mut auth = [0u8; 16];
    rand::rngs::OsRng.fill_bytes(&mut auth);
    let auth_b64 = URL_SAFE_NO_PAD.encode(auth);
    (sk, pub_b64, auth_b64)
}

#[tokio::test]
async fn static_assets_csp_cache_headers_path_traversal_and_mtls_isolation() {
    let h = DashboardHarness::start(|cfg, dir| {
        // Mount a disk dashboard_dir alongside an outside secret file + escaping symlink.
        let dash_dir = dir.join("dist");
        let assets_dir = dash_dir.join("assets");
        std::fs::create_dir_all(&assets_dir).unwrap();
        std::fs::write(
            dash_dir.join("index.html"),
            "<!doctype html><html><body>SPA SHELL</body></html>",
        )
        .unwrap();
        std::fs::write(assets_dir.join("bundle-abc123.js"), "console.log('ok');").unwrap();
        std::fs::write(dash_dir.join("sw.js"), "// sw").unwrap();
        std::fs::write(dash_dir.join("manifest.webmanifest"), r#"{"name":"HC"}"#).unwrap();

        let secret_outside = dir.join("outside-secret.txt");
        std::fs::write(&secret_outside, "DO-NOT-SERVE").unwrap();
        symlink(&secret_outside, dash_dir.join("escape.txt")).unwrap();
        symlink(&secret_outside, dash_dir.join("escape-no-ext")).unwrap();

        cfg.server.integrations.dashboard_dir = Some(dash_dir);

        // Also bind mTLS API listener to verify ZERO static/OAuth routes live on api_router.
        cfg.server.api_listen = "127.0.0.1:0".to_string();
        cfg.server.trust_proxy_mtls_headers = true;
    })
    .await;

    let client = h.client();

    // 1. Root & SPA fallback routes (including trailing slash) serve index.html with strict CSP and no-store.
    for path in ["/", "/connections", "/connections/", "/threads/42"] {
        let resp = client
            .get(format!("{}{path}", h.dash_base))
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK, "path={path}");
        assert_eq!(
            resp.headers()
                .get("cache-control")
                .unwrap()
                .to_str()
                .unwrap(),
            "no-store"
        );
        let csp = resp
            .headers()
            .get("content-security-policy")
            .unwrap()
            .to_str()
            .unwrap();
        assert!(csp.contains("default-src 'self'"));
        assert!(csp.contains("script-src 'self'"));
        assert!(csp.contains("connect-src 'self' wss://localhost"));
        assert!(csp.contains("frame-ancestors 'none'"));
        assert!(csp.contains("base-uri 'none'"));
        assert_eq!(
            resp.headers()
                .get("x-content-type-options")
                .unwrap()
                .to_str()
                .unwrap(),
            "nosniff"
        );
        assert_eq!(
            resp.headers()
                .get("x-frame-options")
                .unwrap()
                .to_str()
                .unwrap(),
            "DENY"
        );
        assert_eq!(
            resp.headers()
                .get("referrer-policy")
                .unwrap()
                .to_str()
                .unwrap(),
            "no-referrer"
        );
        let body = resp.text().await.unwrap();
        assert!(body.contains("SPA SHELL"));
    }

    // 2. Hashed asset under /assets/* gets immutable 1-year Cache-Control.
    let asset_resp = client
        .get(format!("{}/assets/bundle-abc123.js", h.dash_base))
        .send()
        .await
        .unwrap();
    assert_eq!(asset_resp.status(), StatusCode::OK);
    assert_eq!(
        asset_resp
            .headers()
            .get("cache-control")
            .unwrap()
            .to_str()
            .unwrap(),
        "public, max-age=31536000, immutable"
    );
    assert!(asset_resp.text().await.unwrap().contains("console.log"));

    // 3. sw.js & manifest.webmanifest get no-store.
    for path in ["/sw.js", "/manifest.webmanifest"] {
        let r = client
            .get(format!("{}{path}", h.dash_base))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), StatusCode::OK);
        assert_eq!(
            r.headers().get("cache-control").unwrap().to_str().unwrap(),
            "no-store"
        );
    }

    // 4. Raw un-normalized path traversal over TLS (`GET /../../etc/passwd` and
    //    `GET /%2e%2e/...`) must be rejected with 400 Bad Request, along with
    //    escaping symlinks and missing assets with file extensions.
    for raw_bad_path in [
        "/../../etc/passwd",
        "/%2e%2e/etc/passwd",
        "/%2e%2e/outside-secret.txt",
    ] {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let dash_addr = h.handles.dashboard_addr.unwrap();
        let tcp = tokio::net::TcpStream::connect(dash_addr).await.unwrap();
        let tls_connector =
            tokio_rustls::TlsConnector::from(build_tls_client_config(&h.server_cert_pem));
        let server_name = rustls::pki_types::ServerName::try_from("localhost").unwrap();
        let mut tls_stream = tls_connector.connect(server_name, tcp).await.unwrap();
        let req_raw =
            format!("GET {raw_bad_path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n");
        tls_stream.write_all(req_raw.as_bytes()).await.unwrap();
        let mut raw_resp = Vec::new();
        let _ = tls_stream.read_to_end(&mut raw_resp).await;
        let resp_str = String::from_utf8_lossy(&raw_resp);
        assert!(
            resp_str.starts_with("HTTP/1.1 400"),
            "expected 400 for raw {raw_bad_path}, got: {resp_str}"
        );
        assert!(!resp_str.contains("root:"));
        assert!(!resp_str.contains("DO-NOT-SERVE"));
    }
    for bad_path in ["/escape.txt", "/escape-no-ext", "/missing.js"] {
        let r = client
            .get(format!("{}{bad_path}", h.dash_base))
            .send()
            .await
            .unwrap();
        assert!(
            r.status() == StatusCode::BAD_REQUEST || r.status() == StatusCode::NOT_FOUND,
            "expected 400/404 for {bad_path}, got {}",
            r.status()
        );
        let text = r.text().await.unwrap();
        assert!(!text.contains("DO-NOT-SERVE"));
        assert!(!text.contains("root:"));
    }

    // 5. Unknown /api/* route ALWAYS returns 404 JSON (never index.html).
    let api_404 = client
        .get(format!("{}/api/v1/nonexistent", h.dash_base))
        .send()
        .await
        .unwrap();
    assert_eq!(api_404.status(), StatusCode::NOT_FOUND);
    let ct = api_404
        .headers()
        .get("content-type")
        .unwrap()
        .to_str()
        .unwrap();
    assert!(ct.contains("application/json"));
    let body: serde_json::Value = api_404.json().await.unwrap();
    assert_eq!(body["type"], "error");

    // 6. mTLS api_router serves ZERO static assets or OAuth routes.
    let api_addr = h.handles.api_addr.unwrap();
    let plain_client = reqwest::Client::new();
    for path in ["/", "/api/v1/oauth/linear/callback", "/index.html"] {
        let r = plain_client
            .get(format!("http://127.0.0.1:{}{path}", api_addr.port()))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), StatusCode::NOT_FOUND, "api_router path={path}");
    }

    h.stop().await;
}

#[tokio::test]
async fn auth_step_up_gating_integrations_and_sec10_secret_hygiene() {
    // Local mock health server for VPN/GitLab probe.
    let vpn_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let vpn_addr = vpn_listener.local_addr().unwrap();
    let vpn_app = Router::new().route("/health", get(|| async { StatusCode::OK }));
    let vpn_task = tokio::spawn(async move {
        let _ = axum::serve(vpn_listener, vpn_app).await;
    });

    let claude_canary = "CANARY_CLAUDE_TOKEN_SECRET_999";
    let agy_code_canary = "CANARY_AGY_PASTE_CODE_999";
    let tablet_code_canary = "CANARY_TABLET_PAIR_CODE_999";
    let oauth_access_canary = "CANARY_OAUTH_ACCESS_999";
    let oauth_refresh_canary = "CANARY_OAUTH_REFRESH_999";

    let h = DashboardHarness::start(|cfg, dir| {
        let claude_path = dir.join("secrets/claude-oauth");
        let oauth_secret = dir.join("secrets/linear-client-secret");
        let oauth_tok = dir.join("tokens/linear.json");
        let vault_dir = dir.join("vault");
        std::fs::create_dir_all(dir.join("secrets")).unwrap();
        std::fs::create_dir_all(dir.join("tokens")).unwrap();
        std::fs::create_dir_all(&vault_dir).unwrap();
        std::fs::write(&oauth_secret, "CANARY_CLIENT_SECRET_999").unwrap();
        std::fs::write(
            &oauth_tok,
            serde_json::json!({
                "access_token": oauth_access_canary,
                "refresh_token": oauth_refresh_canary,
                "expires_at_ms": store::unix_timestamp_ms() + 72 * 3600 * 1000,
            })
            .to_string(),
        )
        .unwrap();

        let mock_agy = dir.join("mock-agy-login.sh");
        let agy_recorded = dir.join("agy-code-received.txt");
        write_executable_script(
            &mock_agy,
            &format!(
                "#!/bin/sh\necho 'Open https://auth.example.com/device?flow=test'\nread code\nprintf '%s' \"$code\" > '{}'\nexit 0\n",
                agy_recorded.display()
            ),
        );

        let mock_tablet = dir.join("mock-tablet-code.sh");
        write_executable_script(
            &mock_tablet,
            &format!("#!/bin/sh\necho '{tablet_code_canary}'\n"),
        );

        cfg.server.integrations.claude_oauth_token_file = Some(claude_path);
        cfg.server.integrations.agy_login_cmd = vec![mock_agy.display().to_string()];
        cfg.server.integrations.tablet_pairing_cmd = vec![mock_tablet.display().to_string()];
        cfg.server.integrations.vpn_gitlab_health_url =
            Some(format!("http://127.0.0.1:{}/health", vpn_addr.port()));
        cfg.server.integrations.vpn_gitlab_login_url =
            Some("https://sso.example.com/login".to_string());
        cfg.server.integrations.obsidian_vault_dir = Some(vault_dir);
        cfg.server.oauth.insert(
            "linear".to_string(),
            OAuthProviderConfig {
                client_id: "linear-id".to_string(),
                client_secret_file: Some(oauth_secret),
                scopes: vec!["read".to_string()],
                token_file: Some(oauth_tok),
                authorize_url: "https://linear.app/oauth/authorize".to_string(),
                token_url: "https://api.linear.app/oauth/token".to_string(),
            },
        );
        cfg.server.web_push.enabled = true;
        cfg.server.web_push.subject = "mailto:ops@example.com".to_string();
    })
    .await;

    let client = h.client();

    // 1. Unauthenticated requests all return 401.
    for (method, path) in [
        ("GET", "/api/v1/integrations/health"),
        ("POST", "/api/v1/integrations/agy/login/start"),
        ("POST", "/api/v1/integrations/agy/login/finish"),
        ("POST", "/api/v1/integrations/claude/token"),
        ("POST", "/api/v1/integrations/whatsapp/pair/start"),
        ("GET", "/api/v1/integrations/whatsapp/pair/stream"),
        ("POST", "/api/v1/integrations/tablet/pair-code"),
        ("POST", "/api/v1/oauth/linear/start"),
        ("POST", "/api/v1/oauth/linear/finish"),
        ("GET", "/api/v1/push/vapid-key"),
        ("POST", "/api/v1/push/subscribe"),
        ("POST", "/api/v1/push/test"),
    ] {
        let req = match method {
            "GET" => client.get(format!("{}{path}", h.dash_base)),
            _ => client.post(format!("{}{path}", h.dash_base)),
        };
        let r = req.send().await.unwrap();
        assert_eq!(r.status(), StatusCode::UNAUTHORIZED, "{method} {path}");
    }

    // 2. Authenticate with Passkey, then expire step-up to verify 403 gating.
    let (mut authn, cookie, csrf) = h.register_and_login(&client).await;
    h.expire_all_step_ups();

    let st: serde_json::Value = client
        .get(format!("{}/api/v1/auth/status", h.dash_base))
        .header("Cookie", &cookie)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(st["authenticated"], true);
    assert_eq!(st["step_up_active"], false);
    assert_eq!(st["step_up_until_ms"], 0);
    assert_eq!(st["csrf_token"], csrf);

    // Un-stepped-up sensitive endpoints MUST return 403.
    for (method, path, body) in [
        (
            "POST",
            "/api/v1/integrations/agy/login/start",
            serde_json::json!({}),
        ),
        (
            "POST",
            "/api/v1/integrations/claude/token",
            serde_json::json!({ "token": claude_canary }),
        ),
        (
            "POST",
            "/api/v1/integrations/whatsapp/pair/start",
            serde_json::json!({}),
        ),
        (
            "GET",
            "/api/v1/integrations/whatsapp/pair/stream",
            serde_json::json!({}),
        ),
        (
            "POST",
            "/api/v1/integrations/tablet/pair-code",
            serde_json::json!({}),
        ),
        ("POST", "/api/v1/oauth/linear/start", serde_json::json!({})),
    ] {
        let builder = match method {
            "GET" => client.get(format!("{}{path}", h.dash_base)),
            _ => client.post(format!("{}{path}", h.dash_base)).json(&body),
        };
        let r = builder
            .header("Cookie", &cookie)
            .header("Origin", &h.origin)
            .header(CSRF_HEADER, &csrf)
            .send()
            .await
            .unwrap();
        assert_eq!(
            r.status(),
            StatusCode::FORBIDDEN,
            "expected 403 without step-up on {method} {path}"
        );
    }

    // 3. Complete Passkey step-up -> all sensitive routes now succeed (200).
    h.perform_step_up(&client, &mut authn, &cookie, &csrf).await;

    let st_after: serde_json::Value = client
        .get(format!("{}/api/v1/auth/status", h.dash_base))
        .header("Cookie", &cookie)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(st_after["step_up_active"], true);
    assert!(
        st_after["step_up_until_ms"].as_i64().unwrap() > store::unix_timestamp_ms(),
        "auth/status must expose future step_up_until_ms after step-up"
    );

    // Claude token save -> 0600 file.
    let r = client
        .post(format!("{}/api/v1/integrations/claude/token", h.dash_base))
        .header("Cookie", &cookie)
        .header("Origin", &h.origin)
        .header(CSRF_HEADER, &csrf)
        .json(&serde_json::json!({ "token": claude_canary }))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::OK);
    let claude_file = h.dir.join("secrets/claude-oauth");
    assert_eq!(
        std::fs::read_to_string(&claude_file).unwrap(),
        claude_canary
    );
    assert_eq!(
        std::fs::metadata(&claude_file)
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o600
    );

    // Headless agy login start + finish.
    let agy_start = client
        .post(format!(
            "{}/api/v1/integrations/agy/login/start",
            h.dash_base
        ))
        .header("Cookie", &cookie)
        .header("Origin", &h.origin)
        .header(CSRF_HEADER, &csrf)
        .send()
        .await
        .unwrap();
    assert_eq!(agy_start.status(), StatusCode::OK);
    let agy_body: serde_json::Value = agy_start.json().await.unwrap();
    assert_eq!(
        agy_body["authorize_url"].as_str().unwrap(),
        "https://auth.example.com/device?flow=test"
    );

    let agy_fin = client
        .post(format!(
            "{}/api/v1/integrations/agy/login/finish",
            h.dash_base
        ))
        .header("Cookie", &cookie)
        .header("Origin", &h.origin)
        .header(CSRF_HEADER, &csrf)
        .json(&serde_json::json!({ "code": agy_code_canary }))
        .send()
        .await
        .unwrap();
    assert_eq!(agy_fin.status(), StatusCode::OK);
    assert_eq!(
        std::fs::read_to_string(h.dir.join("agy-code-received.txt")).unwrap(),
        agy_code_canary
    );

    // Tablet pairing code returned in response body only.
    let tab_resp = client
        .post(format!(
            "{}/api/v1/integrations/tablet/pair-code",
            h.dash_base
        ))
        .header("Cookie", &cookie)
        .header("Origin", &h.origin)
        .header(CSRF_HEADER, &csrf)
        .send()
        .await
        .unwrap();
    assert_eq!(tab_resp.status(), StatusCode::OK);
    let tab_json: serde_json::Value = tab_resp.json().await.unwrap();
    assert_eq!(tab_json["code"].as_str().unwrap(), tablet_code_canary);

    // 4. 11-integration health hub check + SEC-10 canary sweep on health & audit_log.
    let health_resp = client
        .get(format!("{}/api/v1/integrations/health", h.dash_base))
        .header("Cookie", &cookie)
        .send()
        .await
        .unwrap();
    assert_eq!(health_resp.status(), StatusCode::OK);
    let health_text = health_resp.text().await.unwrap();
    let health_json: serde_json::Value = serde_json::from_str(&health_text).unwrap();
    let integrations: Vec<IntegrationStatus> =
        serde_json::from_value(health_json["integrations"].clone()).unwrap();
    assert_eq!(integrations.len(), 11);
    let ids: HashSet<IntegrationId> = integrations.iter().map(|i| i.id).collect();
    assert_eq!(ids.len(), 11);
    for expected in [
        IntegrationId::Agy,
        IntegrationId::Claude,
        IntegrationId::GoogleWorkspace,
        IntegrationId::Linear,
        IntegrationId::Spotify,
        IntegrationId::Whatsapp,
        IntegrationId::Signal,
        IntegrationId::Tablet,
        IntegrationId::VpnGitlab,
        IntegrationId::Obsidian,
        IntegrationId::McpSlack,
    ] {
        assert!(ids.contains(&expected), "missing integration {expected:?}");
    }

    let audit_text = client
        .get(format!("{}/api/v1/audit?limit=100", h.dash_base))
        .header("Cookie", &cookie)
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();

    for canary in [
        claude_canary,
        agy_code_canary,
        tablet_code_canary,
        oauth_access_canary,
        oauth_refresh_canary,
        "CANARY_CLIENT_SECRET_999",
    ] {
        assert!(
            !health_text.contains(canary),
            "SEC-10 violation: canary leaked in /integrations/health"
        );
        assert!(
            !audit_text.contains(canary),
            "SEC-10 violation: canary leaked in /audit"
        );
    }

    vpn_task.abort();
    h.stop().await;
}

#[tokio::test]
async fn oauth_pkce_samesite_strict_interstitial_and_negative_cases() {
    #[derive(Clone, Default)]
    struct MockOAuthState {
        exchanges: Arc<Mutex<Vec<HashMap<String, String>>>>,
    }
    use std::collections::HashMap;

    let mock_state = MockOAuthState::default();
    let mock_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let mock_addr = mock_listener.local_addr().unwrap();
    let app_state = mock_state.clone();
    let mock_app = Router::new()
        .route(
            "/token",
            post(|State(st): State<MockOAuthState>, body: Bytes| async move {
                let parsed: HashMap<String, String> = url::form_urlencoded::parse(&body)
                    .map(|(k, v)| (k.into_owned(), v.into_owned()))
                    .collect();
                st.exchanges.lock().unwrap().push(parsed);
                (
                    StatusCode::OK,
                    axum::Json(serde_json::json!({
                        "access_token": "MOCK_OAUTH_ACCESS_SECRET",
                        "refresh_token": "MOCK_OAUTH_REFRESH_SECRET",
                        "token_type": "Bearer",
                        "expires_in": 3600
                    })),
                )
            }),
        )
        .with_state(app_state);
    let mock_task = tokio::spawn(async move {
        let _ = axum::serve(mock_listener, mock_app).await;
    });

    let h = DashboardHarness::start(|cfg, dir| {
        let secret_file = dir.join("linear-client-secret");
        let token_file = dir.join("linear-token.json");
        std::fs::write(&secret_file, "MOCK_CLIENT_SECRET_XYZ\n").unwrap();
        cfg.server.oauth.insert(
            "linear".to_string(),
            OAuthProviderConfig {
                client_id: "linear-client-id".to_string(),
                client_secret_file: Some(secret_file),
                scopes: vec!["read".to_string(), "issues:create".to_string()],
                token_file: Some(token_file),
                authorize_url: format!("http://127.0.0.1:{}/authorize", mock_addr.port()),
                token_url: format!("http://127.0.0.1:{}/token", mock_addr.port()),
            },
        );
    })
    .await;

    let client = h.client();
    let (mut authn, cookie1, csrf1) = h.register_and_login(&client).await;
    // Create a second independent session to verify cross-session state isolation.
    let (cookie2, csrf2) = h.login_with_passkey(&client, &mut authn).await;

    // 1. Start OAuth flow under session 1.
    let start_resp = client
        .post(format!("{}/api/v1/oauth/linear/start", h.dash_base))
        .header("Cookie", &cookie1)
        .header("Origin", &h.origin)
        .header(CSRF_HEADER, &csrf1)
        .send()
        .await
        .unwrap();
    assert_eq!(start_resp.status(), StatusCode::OK);
    let start_json: serde_json::Value = start_resp.json().await.unwrap();
    let auth_url = Url::parse(start_json["authorize_url"].as_str().unwrap()).unwrap();
    let state_param = start_json["state"].as_str().unwrap().to_string();
    let params: HashMap<String, String> = auth_url
        .query_pairs()
        .map(|(k, v)| (k.into_owned(), v.into_owned()))
        .collect();
    assert_eq!(
        params.get("state").map(String::as_str),
        Some(state_param.as_str())
    );
    assert_eq!(
        params.get("code_challenge_method").map(String::as_str),
        Some("S256")
    );
    let expected_challenge = params.get("code_challenge").unwrap().clone();

    // 2. GET /callback WITHOUT session cookie (SameSite=Strict cross-site redirect!)
    //    must return strict nonced CSP HTML and perform ZERO token exchange.
    let cb_resp = client
        .get(format!(
            "{}/api/v1/oauth/linear/callback?code=MOCK_AUTH_CODE_123&state={state_param}",
            h.dash_base
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(cb_resp.status(), StatusCode::OK);
    assert_eq!(
        cb_resp
            .headers()
            .get("cache-control")
            .unwrap()
            .to_str()
            .unwrap(),
        "no-store"
    );
    let cb_csp = cb_resp
        .headers()
        .get("content-security-policy")
        .unwrap()
        .to_str()
        .unwrap();
    assert!(cb_csp.contains("default-src 'none'"));
    assert!(cb_csp.contains("script-src 'nonce-"));
    assert!(cb_csp.contains("connect-src 'self'"));
    assert!(cb_csp.contains("frame-ancestors 'none'"));
    let cb_html = cb_resp.text().await.unwrap();
    assert!(cb_html.contains("/api/v1/auth/status"));
    assert!(cb_html.contains("/finish"));
    assert!(mock_state.exchanges.lock().unwrap().is_empty());

    // XSS payload in callback error query must be safely escaped.
    let xss_resp = client
        .get(format!(
            "{}/api/v1/oauth/linear/callback?error=%3C/script%3E%3Cimg%20src=x%3E",
            h.dash_base
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(xss_resp.status(), StatusCode::OK);
    let xss_html = xss_resp.text().await.unwrap();
    assert!(!xss_html.contains("</script><img"));
    assert!(xss_html.contains("\\u003c/script\\u003e"));

    // 3. Negative checks on POST /finish:
    // Bad Origin -> 403.
    let bad_origin = client
        .post(format!("{}/api/v1/oauth/linear/finish", h.dash_base))
        .header("Cookie", &cookie1)
        .header("Origin", "https://evil.example.com")
        .header(CSRF_HEADER, &csrf1)
        .json(&serde_json::json!({ "code": "MOCK_AUTH_CODE_123", "state": state_param }))
        .send()
        .await
        .unwrap();
    assert_eq!(bad_origin.status(), StatusCode::FORBIDDEN);

    // Bad CSRF -> 403.
    let bad_csrf = client
        .post(format!("{}/api/v1/oauth/linear/finish", h.dash_base))
        .header("Cookie", &cookie1)
        .header("Origin", &h.origin)
        .header(CSRF_HEADER, "wrong-csrf")
        .json(&serde_json::json!({ "code": "MOCK_AUTH_CODE_123", "state": state_param }))
        .send()
        .await
        .unwrap();
    assert_eq!(bad_csrf.status(), StatusCode::FORBIDDEN);

    // Cross-session state -> 403.
    let cross_sess = client
        .post(format!("{}/api/v1/oauth/linear/finish", h.dash_base))
        .header("Cookie", &cookie2)
        .header("Origin", &h.origin)
        .header(CSRF_HEADER, &csrf2)
        .json(&serde_json::json!({ "code": "MOCK_AUTH_CODE_123", "state": state_param }))
        .send()
        .await
        .unwrap();
    assert_eq!(cross_sess.status(), StatusCode::FORBIDDEN);

    // Wrong state -> 400.
    let wrong_state = client
        .post(format!("{}/api/v1/oauth/linear/finish", h.dash_base))
        .header("Cookie", &cookie1)
        .header("Origin", &h.origin)
        .header(CSRF_HEADER, &csrf1)
        .json(&serde_json::json!({ "code": "MOCK_AUTH_CODE_123", "state": "nonexistent-state" }))
        .send()
        .await
        .unwrap();
    assert_eq!(wrong_state.status(), StatusCode::BAD_REQUEST);

    // 4. Valid POST /finish succeeds, verifies PKCE S256 verifier, writes 0600 token.
    let ok_fin = client
        .post(format!("{}/api/v1/oauth/linear/finish", h.dash_base))
        .header("Cookie", &cookie1)
        .header("Origin", &h.origin)
        .header(CSRF_HEADER, &csrf1)
        .json(&serde_json::json!({ "code": "MOCK_AUTH_CODE_123", "state": state_param }))
        .send()
        .await
        .unwrap();
    assert_eq!(ok_fin.status(), StatusCode::OK);
    let fin_json: serde_json::Value = ok_fin.json().await.unwrap();
    assert_eq!(fin_json["ok"], true);
    assert_eq!(fin_json["provider"], "linear");

    // Verify PKCE code_verifier matched the original code_challenge.
    let exchanges = mock_state.exchanges.lock().unwrap().clone();
    assert_eq!(exchanges.len(), 1);
    assert_eq!(
        exchanges[0].get("code").map(String::as_str),
        Some("MOCK_AUTH_CODE_123")
    );
    assert_eq!(
        exchanges[0].get("client_secret").map(String::as_str),
        Some("MOCK_CLIENT_SECRET_XYZ")
    );
    let verifier = exchanges[0].get("code_verifier").unwrap();
    assert_eq!(pkce_s256_challenge(verifier), expected_challenge);

    // Token file exists with mode 0600.
    let tok_path = h.dir.join("linear-token.json");
    assert_eq!(
        std::fs::metadata(&tok_path).unwrap().permissions().mode() & 0o777,
        0o600
    );
    let tok_data: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&tok_path).unwrap()).unwrap();
    assert_eq!(tok_data["access_token"], "MOCK_OAUTH_ACCESS_SECRET");
    assert!(tok_data["expires_at_ms"].as_i64().is_some());

    // 5. Replayed state rejected (400).
    let replay = client
        .post(format!("{}/api/v1/oauth/linear/finish", h.dash_base))
        .header("Cookie", &cookie1)
        .header("Origin", &h.origin)
        .header(CSRF_HEADER, &csrf1)
        .json(&serde_json::json!({ "code": "MOCK_AUTH_CODE_123", "state": state_param }))
        .send()
        .await
        .unwrap();
    assert_eq!(replay.status(), StatusCode::BAD_REQUEST);

    // 6. Expired state rejected (400).
    let start2: serde_json::Value = client
        .post(format!("{}/api/v1/oauth/linear/start", h.dash_base))
        .header("Cookie", &cookie1)
        .header("Origin", &h.origin)
        .header(CSRF_HEADER, &csrf1)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let state2 = start2["state"].as_str().unwrap();
    h.handles.oauth_store().expire_all();
    let expired = client
        .post(format!("{}/api/v1/oauth/linear/finish", h.dash_base))
        .header("Cookie", &cookie1)
        .header("Origin", &h.origin)
        .header(CSRF_HEADER, &csrf1)
        .json(&serde_json::json!({ "code": "MOCK_AUTH_CODE_456", "state": state2 }))
        .send()
        .await
        .unwrap();
    assert_eq!(expired.status(), StatusCode::BAD_REQUEST);

    // Verify audit log has oauth_finish Ok and Denied entries with ZERO secret values.
    let audit_events = store::list_audit_events(&h.state_dir, 50).unwrap();
    let oauth_events: Vec<_> = audit_events
        .iter()
        .filter(|e| e.event_type == "oauth_finish")
        .collect();
    assert!(
        oauth_events
            .iter()
            .any(|e| e.outcome == store::AuditOutcome::Ok)
    );
    assert!(
        oauth_events
            .iter()
            .any(|e| e.outcome == store::AuditOutcome::Denied)
    );
    let audit_dump = serde_json::to_string(&audit_events).unwrap();
    for secret in [
        "MOCK_AUTH_CODE_123",
        "MOCK_CLIENT_SECRET_XYZ",
        "MOCK_OAUTH_ACCESS_SECRET",
        "MOCK_OAUTH_REFRESH_SECRET",
        verifier.as_str(),
    ] {
        assert!(!audit_dump.contains(secret), "secret leaked in audit_log");
    }

    mock_task.abort();
    h.stop().await;
}

#[tokio::test]
async fn bridge_sec9_readonly_and_pairing_manager_sse_lock_cancel_timeout() {
    // SEC-9: Bridge protocol strictly rejects mutating `send` and `pair` RPCs.
    let send_err = parse_bridge_request(r#"{"type":"send","chat":"123","text":"hi"}"#).unwrap_err();
    assert!(send_err.contains("strictly read-only"));
    let pair_err = parse_bridge_request(r#"{"type":"pair","platform":"whatsapp"}"#).unwrap_err();
    assert!(pair_err.contains("strictly read-only"));
    // Verify BridgeEvent::Error is untouched and no mutating variants exist.
    let _ = BridgeEvent::Error {
        message: "ok".to_string(),
    };

    let h = DashboardHarness::start(|cfg, dir| {
        let wa_dir = dir.join("wa-session");
        let sig_dir = dir.join("sig-config");
        std::fs::create_dir_all(&wa_dir).unwrap();
        std::fs::create_dir_all(&sig_dir).unwrap();

        let mock_baileys = dir.join("mock-baileys.sh");
        let args_log = dir.join("wa-args.txt");
        let mode_file = dir.join("wa-mode.txt");
        let pid_file = dir.join("wa-pid.txt");
        std::fs::write(&mode_file, "fast").unwrap();

        write_executable_script(
            &mock_baileys,
            &format!(
                r#"#!/bin/sh
echo "$$" > '{pid}'
printf '%s\n' "$*" > '{args}'
if [ ! -f '{wa_dir}/.pairing.lock' ]; then
  echo "missing lock" >&2
  exit 2
fi
mode=$(cat '{mode}')
echo '{{"type":"qr","qr":"2@mock-qr-payload-1"}}'
if [ "$mode" = "hang" ]; then
  sleep 60
  exit 0
fi
sleep 0.25
echo '{{"type":"paired","self_jid":"1000@s.whatsapp.net"}}'
exit 0
"#,
                pid = pid_file.display(),
                args = args_log.display(),
                wa_dir = wa_dir.display(),
                mode = mode_file.display(),
            ),
        );

        let mock_signal = dir.join("mock-signal.sh");
        write_executable_script(
            &mock_signal,
            &format!(
                r#"#!/bin/sh
if [ ! -f '{sig_dir}/.pairing.lock' ]; then
  exit 2
fi
echo 'sgnl://linkdevice?uuid=test-sig-uuid&pub_key=test-sig-pub'
sleep 0.2
exit 0
"#,
                sig_dir = sig_dir.display(),
            ),
        );

        cfg.server.integrations.whatsapp_session_dir = Some(wa_dir);
        cfg.server.integrations.signal_config_dir = Some(sig_dir);
        cfg.server.integrations.baileys_reader_bin = mock_baileys.display().to_string();
        cfg.server.integrations.signal_cli_bin = mock_signal.display().to_string();
    })
    .await;

    let client = h.client();
    let (_authn, cookie, csrf) = h.register_and_login(&client).await;
    let wa_dir = h.dir.join("wa-session");

    // 1. WhatsApp pair start -> single-job 409 -> SSE receives `qr` + `paired` -> lock removed.
    let start_resp = client
        .post(format!(
            "{}/api/v1/integrations/whatsapp/pair/start",
            h.dash_base
        ))
        .header("Cookie", &cookie)
        .header("Origin", &h.origin)
        .header(CSRF_HEADER, &csrf)
        .send()
        .await
        .unwrap();
    assert_eq!(start_resp.status(), StatusCode::OK);

    // Second concurrent start returns 409 Conflict.
    let conflict = client
        .post(format!(
            "{}/api/v1/integrations/whatsapp/pair/start",
            h.dash_base
        ))
        .header("Cookie", &cookie)
        .header("Origin", &h.origin)
        .header(CSRF_HEADER, &csrf)
        .send()
        .await
        .unwrap();
    assert_eq!(conflict.status(), StatusCode::CONFLICT);

    // Subscribe to SSE stream and collect until end.
    let sse_resp = client
        .get(format!(
            "{}/api/v1/integrations/whatsapp/pair/stream",
            h.dash_base
        ))
        .header("Cookie", &cookie)
        .send()
        .await
        .unwrap();
    assert_eq!(sse_resp.status(), StatusCode::OK);
    let sse_body = sse_resp.text().await.unwrap();
    assert!(sse_body.contains("2@mock-qr-payload-1"), "sse={sse_body}");
    assert!(sse_body.contains("event: paired"), "sse={sse_body}");

    // Verify flags passed to baileys-reader and .pairing.lock cleaned up.
    let passed_args = std::fs::read_to_string(h.dir.join("wa-args.txt")).unwrap();
    assert!(passed_args.contains("--pair-only"));
    assert!(passed_args.contains("--json-qr"));
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(!wa_dir.join(".pairing.lock").exists());

    // 2. Signal pair start + SSE link URI.
    let sig_start = client
        .post(format!(
            "{}/api/v1/integrations/signal/pair/start",
            h.dash_base
        ))
        .header("Cookie", &cookie)
        .header("Origin", &h.origin)
        .header(CSRF_HEADER, &csrf)
        .send()
        .await
        .unwrap();
    assert_eq!(sig_start.status(), StatusCode::OK);
    let sig_sse = client
        .get(format!(
            "{}/api/v1/integrations/signal/pair/stream",
            h.dash_base
        ))
        .header("Cookie", &cookie)
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(
        sig_sse.contains("sgnl://linkdevice?uuid=test-sig-uuid"),
        "sig_sse={sig_sse}"
    );
    assert!(sig_sse.contains("event: paired"), "sig_sse={sig_sse}");

    // 3. Cancel kills hanging subprocess cleanly and removes `.pairing.lock`.
    std::fs::write(h.dir.join("wa-mode.txt"), "hang").unwrap();
    let _ = std::fs::remove_file(h.dir.join("wa-pid.txt"));
    let start_hang = client
        .post(format!(
            "{}/api/v1/integrations/whatsapp/pair/start",
            h.dash_base
        ))
        .header("Cookie", &cookie)
        .header("Origin", &h.origin)
        .header(CSRF_HEADER, &csrf)
        .send()
        .await
        .unwrap();
    assert_eq!(start_hang.status(), StatusCode::OK);
    // Wait briefly until child writes its PID and lock exists.
    let mut child_pid: Option<libc::pid_t> = None;
    for _ in 0..40 {
        if let Ok(raw) = std::fs::read_to_string(h.dir.join("wa-pid.txt"))
            && let Ok(pid) = raw.trim().parse::<libc::pid_t>()
        {
            child_pid = Some(pid);
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    let child_pid = child_pid.expect("mock baileys did not write PID");
    assert!(wa_dir.join(".pairing.lock").exists());

    let cancel_resp = client
        .post(format!(
            "{}/api/v1/integrations/whatsapp/pair/cancel",
            h.dash_base
        ))
        .header("Cookie", &cookie)
        .header("Origin", &h.origin)
        .header(CSRF_HEADER, &csrf)
        .send()
        .await
        .unwrap();
    assert_eq!(cancel_resp.status(), StatusCode::OK);
    let cancel_json: serde_json::Value = cancel_resp.json().await.unwrap();
    assert_eq!(cancel_json["cancelled"], true);

    // Verify child died and .pairing.lock removed.
    let mut lock_gone = false;
    for _ in 0..40 {
        if !wa_dir.join(".pairing.lock").exists() {
            lock_gone = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(lock_gone, ".pairing.lock was not cleaned up after cancel");
    // SAFETY: kill(pid, 0) checks process liveness without signalling.
    let alive = unsafe { libc::kill(child_pid, 0) == 0 };
    assert!(
        !alive,
        "cancelled pairing subprocess {child_pid} is still alive"
    );

    // 4. Hard timeout kills hanging subprocess and emits SSE `timeout` event.
    h.handles
        .pairing_manager()
        .set_timeout(Duration::from_millis(350));
    let start_to = client
        .post(format!(
            "{}/api/v1/integrations/whatsapp/pair/start",
            h.dash_base
        ))
        .header("Cookie", &cookie)
        .header("Origin", &h.origin)
        .header(CSRF_HEADER, &csrf)
        .send()
        .await
        .unwrap();
    assert_eq!(start_to.status(), StatusCode::OK);
    let to_sse = client
        .get(format!(
            "{}/api/v1/integrations/whatsapp/pair/stream",
            h.dash_base
        ))
        .header("Cookie", &cookie)
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(to_sse.contains("event: timeout"), "to_sse={to_sse}");
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(!wa_dir.join(".pairing.lock").exists());

    h.stop().await;
}

#[tokio::test]
async fn web_push_vapid_rfc8291_ssrf_and_offline_sink_delivery() {
    // 1. Test HTTP endpoints: VAPID key + SSRF rejection + subscribe/unsubscribe.
    let h = DashboardHarness::start(|cfg, _dir| {
        cfg.server.web_push.enabled = true;
        cfg.server.web_push.subject = "mailto:ops@example.com".to_string();
    })
    .await;

    let client = h.client();
    let (_authn, cookie, csrf) = h.register_and_login(&client).await;

    let vk_resp: serde_json::Value = client
        .get(format!("{}/api/v1/push/vapid-key", h.dash_base))
        .header("Cookie", &cookie)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(vk_resp["enabled"], true);
    let pub_key = vk_resp["public_key"].as_str().unwrap();
    assert_eq!(URL_SAFE_NO_PAD.decode(pub_key).unwrap().len(), 65);

    let vapid_dir = h.state_dir.join("vapid");
    assert_eq!(
        std::fs::metadata(vapid_dir.join("vapid.key"))
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o600
    );
    assert_eq!(
        std::fs::metadata(vapid_dir.join("vapid.pub"))
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o644
    );

    let (_ua_sk, ua_pub, ua_auth) = random_ua_keypair_and_auth();

    // SSRF targets, NAT64/IPv6 special ranges, and unresolvable domains rejected by POST /api/v1/push/subscribe.
    for bad_ep in [
        "http://127.0.0.1:8080/sub",
        "https://127.0.0.1/sub",
        "https://10.0.0.1/sub",
        "https://169.254.169.254/latest/meta-data",
        "https://metadata.google.internal/computeMetadata/v1/",
        "https://[::1]/sub",
        "https://[64:ff9b::169.254.169.254]/sub",
        "https://[::127.0.0.1]/sub",
        "https://[2002::1]/sub",
        "https://[2001:db8::1]/sub",
        "https://nonexistent.invalid/sub",
    ] {
        let r = client
            .post(format!("{}/api/v1/push/subscribe", h.dash_base))
            .header("Cookie", &cookie)
            .header("Origin", &h.origin)
            .header(CSRF_HEADER, &csrf)
            .json(&serde_json::json!({
                "endpoint": bad_ep,
                "keys": { "p256dh": ua_pub, "auth": ua_auth },
                "label": "bad",
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(
            r.status(),
            StatusCode::BAD_REQUEST,
            "expected SSRF/DNS rejection for {bad_ep}"
        );
    }

    // Oversized p256dh/auth keys rejected pre-decode with 400.
    let bad_keys = client
        .post(format!("{}/api/v1/push/subscribe", h.dash_base))
        .header("Cookie", &cookie)
        .header("Origin", &h.origin)
        .header(CSRF_HEADER, &csrf)
        .json(&serde_json::json!({
            "endpoint": "https://203.0.113.10/sub/oversized",
            "keys": { "p256dh": "A".repeat(129), "auth": ua_auth },
            "label": "bad-keys",
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(bad_keys.status(), StatusCode::BAD_REQUEST);

    // Valid public HTTPS endpoint accepted and then cleanly deleted.
    let sub_ok = client
        .post(format!("{}/api/v1/push/subscribe", h.dash_base))
        .header("Cookie", &cookie)
        .header("Origin", &h.origin)
        .header(CSRF_HEADER, &csrf)
        .json(&serde_json::json!({
            "endpoint": "https://203.0.113.10/sub/valid-1",
            "keys": { "p256dh": ua_pub, "auth": ua_auth },
            "label": "Phone",
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(sub_ok.status(), StatusCode::OK);
    assert_eq!(
        store::list_web_push_subscriptions(&h.state_dir)
            .unwrap()
            .len(),
        1
    );

    // Hard cap of 32 subscriptions enforced over HTTP (33rd returns 429).
    for i in 1..store::MAX_WEB_PUSH_SUBSCRIPTIONS {
        let r = client
            .post(format!("{}/api/v1/push/subscribe", h.dash_base))
            .header("Cookie", &cookie)
            .header("Origin", &h.origin)
            .header(CSRF_HEADER, &csrf)
            .json(&serde_json::json!({
                "endpoint": format!("https://203.0.113.10/sub/cap-{i}"),
                "keys": { "p256dh": ua_pub, "auth": ua_auth },
                "label": format!("Dev {i}"),
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), StatusCode::OK);
    }
    let over_cap = client
        .post(format!("{}/api/v1/push/subscribe", h.dash_base))
        .header("Cookie", &cookie)
        .header("Origin", &h.origin)
        .header(CSRF_HEADER, &csrf)
        .json(&serde_json::json!({
            "endpoint": "https://203.0.113.10/sub/cap-overflow",
            "keys": { "p256dh": ua_pub, "auth": ua_auth },
            "label": "Overflow",
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(over_cap.status(), StatusCode::TOO_MANY_REQUESTS);

    // Cleanly delete the original subscription.
    let unsub = client
        .delete(format!("{}/api/v1/push/subscribe", h.dash_base))
        .header("Cookie", &cookie)
        .header("Origin", &h.origin)
        .header(CSRF_HEADER, &csrf)
        .json(&serde_json::json!({ "endpoint": "https://203.0.113.10/sub/valid-1" }))
        .send()
        .await
        .unwrap();
    assert_eq!(unsub.status(), StatusCode::OK);
    assert_eq!(
        store::list_web_push_subscriptions(&h.state_dir)
            .unwrap()
            .len(),
        store::MAX_WEB_PUSH_SUBSCRIPTIONS - 1
    );

    h.stop().await;

    // 2. End-to-end WebPushSink delivery (201 decrypt + 410 stale deletion)
    //    and MultiHostPresenter offline_queue push trigger against a mock push server.
    type CapturedPush = (HeaderMap, Vec<u8>);

    #[derive(Clone, Default)]
    struct MockPushServer {
        received: Arc<Mutex<Vec<CapturedPush>>>,
    }
    let push_state = MockPushServer::default();
    let push_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let push_addr: SocketAddr = push_listener.local_addr().unwrap();
    let ps = push_state.clone();
    let push_app = Router::new()
        .route(
            "/ok",
            post(
                |State(st): State<MockPushServer>, headers: HeaderMap, body: Bytes| async move {
                    st.received.lock().unwrap().push((headers, body.to_vec()));
                    StatusCode::CREATED
                },
            ),
        )
        .route("/gone", post(|| async { StatusCode::GONE }))
        .with_state(ps);
    let push_task = tokio::spawn(async move {
        let _ = axum::serve(push_listener, push_app).await;
    });

    let sink_dir = std::env::temp_dir().join(format!(
        "hc-push-sink-{}-{}",
        std::process::id(),
        rand::random::<u32>()
    ));
    let _ = std::fs::remove_dir_all(&sink_dir);
    let (store_handle, _) = Store::open(&sink_dir, &History::default()).unwrap();
    let vapid = Arc::new(VapidKeys::load_or_init(&sink_dir.join("vapid")).unwrap());
    let (ua_sk_a, ua_pub_a, ua_auth_a) = random_ua_keypair_and_auth();
    let (_ua_sk_b, ua_pub_b, ua_auth_b) = random_ua_keypair_and_auth();

    let ep_ok = format!("http://127.0.0.1:{}/ok", push_addr.port());
    let ep_gone = format!("http://127.0.0.1:{}/gone", push_addr.port());
    let now_ms = store::unix_timestamp_ms();
    store_handle
        .upsert_web_push_subscription(WebPushSubscription {
            endpoint: ep_ok.clone(),
            p256dh: ua_pub_a,
            auth: ua_auth_a.clone(),
            label: "Active".to_string(),
            created_at: now_ms,
            last_success_at: None,
            failure_count: 0,
        })
        .await
        .unwrap();
    store_handle
        .upsert_web_push_subscription(WebPushSubscription {
            endpoint: ep_gone.clone(),
            p256dh: ua_pub_b,
            auth: ua_auth_b,
            label: "Stale".to_string(),
            created_at: now_ms,
            last_success_at: None,
            failure_count: 0,
        })
        .await
        .unwrap();

    let sink = Arc::new(
        WebPushSink::new(
            sink_dir.clone(),
            store_handle.clone(),
            Arc::clone(&vapid),
            "mailto:ops@example.com".to_string(),
        )
        .unwrap()
        .with_allow_loopback_http(true),
    );

    let test_payload = PushPayload::clamped(
        "evt-push-1",
        "completion",
        "Answer ready",
        "Summary delivered over RFC 8291.",
        Some("15".to_string()),
        Some(42),
        "/#/threads/15",
        "hc-completion-15",
    );
    let delivered = sink.send_push(&test_payload).await.unwrap();
    assert_eq!(delivered, 1);

    // Verify 201 payload decrypts cleanly and VAPID header is valid.
    let captured = push_state.received.lock().unwrap().clone();
    assert_eq!(captured.len(), 1);
    assert_eq!(
        captured[0]
            .0
            .get("content-encoding")
            .unwrap()
            .to_str()
            .unwrap(),
        "aes128gcm"
    );
    let auth_hdr = captured[0]
        .0
        .get("authorization")
        .unwrap()
        .to_str()
        .unwrap();
    assert!(auth_hdr.starts_with("vapid t="));
    assert!(auth_hdr.contains(&format!(", k={}", vapid.public_key_b64url())));

    let decrypted = decrypt_web_push_payload(&ua_sk_a, &ua_auth_a, &captured[0].1).unwrap();
    let decoded: PushPayload = serde_json::from_slice(&decrypted).unwrap();
    assert_eq!(decoded, test_payload);

    // Verify stale 410 subscription was deleted and active subscription recorded last_success_at.
    let remaining = store::list_web_push_subscriptions(&sink_dir).unwrap();
    assert_eq!(remaining.len(), 1);
    assert_eq!(remaining[0].endpoint, ep_ok);
    assert!(remaining[0].last_success_at.is_some());
    assert_eq!(remaining[0].failure_count, 0);

    // Verify MultiHostPresenter triggers OfflinePushSink when queuing offline!
    let nodes = Arc::new(NodeRegistry::new(store_handle.clone(), Policy::default()));
    let router = MultiHostPresenter::new(Arc::new(NoopPresenter), nodes).with_push_sink(sink);
    router.record_turn_origin(88, 880, Some("offline-dev".to_string()));
    router.present(Presentation::ThreadComplete {
        conversation_id: 88,
        turn_id: 880,
        request: "run build".to_string(),
        text: "Build passed".to_string(),
        denied: Vec::new(),
        profile: None,
        project_slug: None,
        widgets: Vec::new(),
        icons: Vec::new(),
        elapsed: Duration::from_secs(90),
        is_voice: false,
        fast_return_secs: 30.0,
    });
    assert_eq!(router.offline_queue_len(), 1);

    let mut received_second = false;
    for _ in 0..40 {
        if push_state.received.lock().unwrap().len() >= 2 {
            received_second = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(
        received_second,
        "MultiHostPresenter did not trigger offline WebPushSink"
    );
    let second_body = push_state.received.lock().unwrap()[1].1.clone();
    let dec2 = decrypt_web_push_payload(&ua_sk_a, &ua_auth_a, &second_body).unwrap();
    let p2: PushPayload = serde_json::from_slice(&dec2).unwrap();
    assert_eq!(p2.kind, "completion");
    assert_eq!(p2.turn_id, Some(880));

    store_handle.shutdown().await;
    push_task.abort();
    let _ = std::fs::remove_dir_all(&sink_dir);
}

#[tokio::test]
async fn live_dashboard_events_stream_over_web_session_ws() {
    let h = DashboardHarness::start(|cfg, dir| {
        cfg.server.integrations.claude_oauth_token_file = Some(dir.join("claude-token"));
    })
    .await;

    let client = h.client();
    // Verify compile-time embedded assets (`rust-embed` from `dashboard/dist`) serve cleanly.
    let emb_root = client
        .get(format!("{}/", h.dash_base))
        .send()
        .await
        .unwrap();
    assert_eq!(emb_root.status(), StatusCode::OK);
    assert!(
        emb_root
            .text()
            .await
            .unwrap()
            .contains("Hey Computer Dashboard")
    );
    let emb_sw = client
        .get(format!("{}/sw.js", h.dash_base))
        .send()
        .await
        .unwrap();
    assert_eq!(emb_sw.status(), StatusCode::OK);
    let emb_manifest = client
        .get(format!("{}/manifest.webmanifest", h.dash_base))
        .send()
        .await
        .unwrap();
    assert_eq!(emb_manifest.status(), StatusCode::OK);

    let (_authn, cookie, csrf) = h.register_and_login(&client).await;

    // Connect WebSocket to /api/v1/ws with authenticated Passkey session cookie + Origin.
    let ws_url = format!(
        "wss://127.0.0.1:{}/api/v1/ws",
        h.handles.dashboard_addr.unwrap().port()
    );
    let mut req = ws_url.into_client_request().unwrap();
    req.headers_mut().insert("Cookie", cookie.parse().unwrap());
    req.headers_mut()
        .insert("Origin", h.origin.parse().unwrap());

    let connector = Connector::Rustls(build_tls_client_config(&h.server_cert_pem));
    let (mut ws, _) =
        tokio_tungstenite::connect_async_tls_with_config(req, None, false, Some(connector))
            .await
            .unwrap();

    // First frame must be Hello with role Web.
    let first = ws.next().await.unwrap().unwrap();
    let WsMessage::Text(hello_txt) = first else {
        panic!("expected Text Hello frame");
    };
    let hello: WsServerFrame = serde_json::from_str(&hello_txt).unwrap();
    assert!(matches!(
        hello,
        WsServerFrame::Hello {
            role: Some(DeviceRole::Web),
            ..
        }
    ));

    // Trigger HealthChanged via Claude token update, MemoryChanged via MemoryReload,
    // and ThreadsChanged via a quick Ask RPC.
    let r = client
        .post(format!("{}/api/v1/integrations/claude/token", h.dash_base))
        .header("Cookie", &cookie)
        .header("Origin", &h.origin)
        .header(CSRF_HEADER, &csrf)
        .json(&serde_json::json!({ "token": "live-ws-test-token" }))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::OK);

    let _ = ipc::request(&h.socket, &Request::MemoryReload)
        .await
        .unwrap();
    let _ = ipc::request(&h.socket, &Request::ScheduleReload)
        .await
        .unwrap();
    let _ = ipc::request(
        &h.socket,
        &Request::Ask {
            text: "ping".to_string(),
            wait: true,
            new: true,
            profile: None,
            suppress_token: None,
            attachments: vec![],
            source: hey_computer::protocol::InputSource::Cli,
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

    let mut seen: HashSet<String> = HashSet::new();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    while tokio::time::Instant::now() < deadline
        && !(seen.contains("health_changed")
            && seen.contains("memory_changed")
            && seen.contains("schedules_changed")
            && seen.contains("threads_changed"))
    {
        match tokio::time::timeout(Duration::from_millis(500), ws.next()).await {
            Ok(Some(Ok(WsMessage::Text(txt)))) => {
                if let Ok(WsServerFrame::DashboardEvent { event }) =
                    serde_json::from_str::<WsServerFrame>(&txt)
                {
                    let name = match event {
                        DashboardEvent::ThreadsChanged => "threads_changed",
                        DashboardEvent::HealthChanged => "health_changed",
                        DashboardEvent::DevicesChanged => "devices_changed",
                        DashboardEvent::DraftsChanged => "drafts_changed",
                        DashboardEvent::AuditAppended => "audit_appended",
                        DashboardEvent::CodingChanged => "coding_changed",
                        DashboardEvent::SchedulesChanged => "schedules_changed",
                        DashboardEvent::MemoryChanged => "memory_changed",
                    };
                    seen.insert(name.to_string());
                }
            }
            _ => break,
        }
    }

    assert!(seen.contains("health_changed"), "seen={seen:?}");
    assert!(seen.contains("memory_changed"), "seen={seen:?}");
    assert!(seen.contains("schedules_changed"), "seen={seen:?}");
    assert!(seen.contains("threads_changed"), "seen={seen:?}");

    h.stop().await;
}

#[tokio::test]
async fn ws_dynamic_step_up_recheck_logout_close_pty_logout_and_rate_limits() {
    let fake_pty = Arc::new(
        FakeSandboxBackend::new(SandboxConfig::default()).with_pty_command(vec![
            "/bin/sh".to_string(),
            "-c".to_string(),
            "printf 'PTY_READY\\n'; sleep 30".to_string(),
        ]),
    );

    let h = DashboardHarness::start_with_pty(
        |cfg, _dir| {
            cfg.server.web_push.enabled = true;
            cfg.server.web_push.subject = "mailto:ops@example.com".to_string();
        },
        Some(fake_pty),
    )
    .await;

    let client = h.client();
    let (mut authn, cookie, csrf) = h.register_and_login(&client).await;

    // 1. Connect to /api/v1/ws while step-up is active.
    let ws_url = format!(
        "wss://127.0.0.1:{}/api/v1/ws",
        h.handles.dashboard_addr.unwrap().port()
    );
    let mut req = ws_url.clone().into_client_request().unwrap();
    req.headers_mut().insert("Cookie", cookie.parse().unwrap());
    req.headers_mut()
        .insert("Origin", h.origin.parse().unwrap());
    let connector = Connector::Rustls(build_tls_client_config(&h.server_cert_pem));
    let (mut ws, _) =
        tokio_tungstenite::connect_async_tls_with_config(req, None, false, Some(connector))
            .await
            .unwrap();
    // Consume Hello.
    let _ = ws.next().await.unwrap().unwrap();

    // Send ScheduleAdd while step-up is active -> succeeds!
    let add_ok = WsClientFrame::Request {
        req_id: "sched-1".to_string(),
        request: Box::new(Request::ScheduleAdd {
            name: "ws-stepup-ok".to_string(),
            schedule_spec: "every 1h".to_string(),
            prompt: "ping".to_string(),
            profile: String::new(),
            script: String::new(),
            no_agent: false,
            suppress_token: None,
            failure_deliver: store::FailureDeliver::Log,
            max_runs: None,
            expires_at: None,
        }),
    };
    ws.send(WsMessage::Text(
        serde_json::to_string(&add_ok).unwrap().into(),
    ))
    .await
    .unwrap();

    let mut got_schedule = false;
    loop {
        let msg = tokio::time::timeout(Duration::from_secs(3), ws.next())
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        if let WsMessage::Text(txt) = msg
            && let Ok(frame) = serde_json::from_str::<WsServerFrame>(&txt)
        {
            match frame {
                WsServerFrame::Reply { req_id, reply } if req_id == "sched-1" => {
                    assert!(
                        matches!(*reply, Reply::Schedule { .. }),
                        "expected Schedule reply, got {reply:?}"
                    );
                    got_schedule = true;
                }
                WsServerFrame::Done { req_id } if req_id == "sched-1" => break,
                _ => {}
            }
        }
    }
    assert!(got_schedule);

    // 2. Expire step_up_until in SQLite WITHOUT reconnecting WebSocket!
    h.expire_all_step_ups();

    // Send another ScheduleAdd on the SAME WebSocket -> MUST be denied dynamically!
    let add_denied = WsClientFrame::Request {
        req_id: "sched-2".to_string(),
        request: Box::new(Request::ScheduleAdd {
            name: "ws-stepup-denied".to_string(),
            schedule_spec: "every 1h".to_string(),
            prompt: "ping".to_string(),
            profile: String::new(),
            script: String::new(),
            no_agent: false,
            suppress_token: None,
            failure_deliver: store::FailureDeliver::Log,
            max_runs: None,
            expires_at: None,
        }),
    };
    ws.send(WsMessage::Text(
        serde_json::to_string(&add_denied).unwrap().into(),
    ))
    .await
    .unwrap();

    let mut got_stepup_err = false;
    loop {
        let msg = tokio::time::timeout(Duration::from_secs(3), ws.next())
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        if let WsMessage::Text(txt) = msg
            && let Ok(frame) = serde_json::from_str::<WsServerFrame>(&txt)
        {
            match frame {
                WsServerFrame::Reply { req_id, reply } if req_id == "sched-2" => match *reply {
                    Reply::Error { message } => {
                        assert!(
                            message.to_lowercase().contains("step-up"),
                            "expected step-up denial, got: {message}"
                        );
                        got_stepup_err = true;
                    }
                    other => panic!("expected Error after step-up expiry, got {other:?}"),
                },
                WsServerFrame::Done { req_id } if req_id == "sched-2" => break,
                _ => {}
            }
        }
    }
    assert!(got_stepup_err);

    // 3. Re-step-up and also open an active dashboard PTY on the same session,
    //    then call POST /api/v1/auth/logout -> BOTH /api/v1/ws AND /api/v1/coding/{id}/pty
    //    MUST close immediately with WebSocket code 4401!
    h.perform_step_up(&client, &mut authn, &cookie, &csrf).await;

    let pty_url = format!(
        "wss://127.0.0.1:{}/api/v1/coding/cs-logout-test/pty?cols=80&rows=24",
        h.handles.dashboard_addr.unwrap().port()
    );
    let mut pty_req = pty_url.into_client_request().unwrap();
    pty_req
        .headers_mut()
        .insert("Cookie", cookie.parse().unwrap());
    pty_req
        .headers_mut()
        .insert("Origin", h.origin.parse().unwrap());
    let pty_connector = Connector::Rustls(build_tls_client_config(&h.server_cert_pem));
    let (mut pty_ws, _) =
        tokio_tungstenite::connect_async_tls_with_config(pty_req, None, false, Some(pty_connector))
            .await
            .unwrap();

    // Confirm PTY is live and emitting output.
    let mut saw_ready = false;
    for _ in 0..10 {
        let m = tokio::time::timeout(Duration::from_secs(3), pty_ws.next())
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        if let WsMessage::Binary(b) = m
            && String::from_utf8_lossy(&b).contains("PTY_READY")
        {
            saw_ready = true;
            break;
        }
    }
    assert!(saw_ready, "PTY did not emit PTY_READY");

    // Now log out!
    let logout_resp = client
        .post(format!("{}/api/v1/auth/logout", h.dash_base))
        .header("Cookie", &cookie)
        .header("Origin", &h.origin)
        .header(CSRF_HEADER, &csrf)
        .send()
        .await
        .unwrap();
    assert_eq!(logout_resp.status(), StatusCode::OK);

    // /api/v1/ws must immediately receive Close(4401).
    let mut ws_closed_4401 = false;
    let ws_deadline = tokio::time::Instant::now() + Duration::from_secs(3);
    while tokio::time::Instant::now() < ws_deadline {
        match tokio::time::timeout(Duration::from_millis(500), ws.next()).await {
            Ok(Some(Ok(WsMessage::Close(Some(cf))))) => {
                assert_eq!(u16::from(cf.code), 4401, "unexpected WS close code");
                ws_closed_4401 = true;
                break;
            }
            Ok(Some(Ok(_))) => continue,
            _ => break,
        }
    }
    assert!(
        ws_closed_4401,
        "/api/v1/ws did not close with 4401 on logout"
    );

    // /api/v1/coding/{id}/pty must immediately receive Close(4401).
    let mut pty_closed_4401 = false;
    let pty_deadline = tokio::time::Instant::now() + Duration::from_secs(3);
    while tokio::time::Instant::now() < pty_deadline {
        match tokio::time::timeout(Duration::from_millis(500), pty_ws.next()).await {
            Ok(Some(Ok(WsMessage::Close(Some(cf))))) => {
                assert_eq!(u16::from(cf.code), 4401, "unexpected PTY close code");
                pty_closed_4401 = true;
                break;
            }
            Ok(Some(Ok(_))) => continue,
            _ => break,
        }
    }
    assert!(
        pty_closed_4401,
        "/api/v1/coding/{{id}}/pty did not close with 4401 on logout"
    );

    h.stop().await;

    // 4. Verify rate limiter applies to /api/v1/auth/step-up/start and /api/v1/push/test.
    let h_rl = DashboardHarness::start(|cfg, _dir| {
        cfg.server.auth_rate_limit_per_min = 6;
        cfg.server.web_push.enabled = true;
        cfg.server.web_push.subject = "mailto:ops@example.com".to_string();
    })
    .await;
    let rl_client = h_rl.client();
    // Registration (2 reqs) + login (2 reqs) consume 4 of 6 slots; 2 slots remain.
    let (_authn2, cookie2, csrf2) = h_rl.register_and_login(&rl_client).await;

    let mut hit_429_stepup = false;
    for _ in 0..5 {
        let r = rl_client
            .post(format!("{}/api/v1/auth/step-up/start", h_rl.dash_base))
            .header("Cookie", &cookie2)
            .header("Origin", &h_rl.origin)
            .header(CSRF_HEADER, &csrf2)
            .send()
            .await
            .unwrap();
        if r.status() == StatusCode::TOO_MANY_REQUESTS {
            hit_429_stepup = true;
            break;
        }
    }
    assert!(
        hit_429_stepup,
        "/api/v1/auth/step-up/start was not rate limited"
    );

    let push_test_rl = rl_client
        .post(format!("{}/api/v1/push/test", h_rl.dash_base))
        .header("Cookie", &cookie2)
        .header("Origin", &h_rl.origin)
        .header(CSRF_HEADER, &csrf2)
        .send()
        .await
        .unwrap();
    assert_eq!(
        push_test_rl.status(),
        StatusCode::TOO_MANY_REQUESTS,
        "/api/v1/push/test must be rate limited"
    );

    h_rl.stop().await;
}

#[tokio::test]
async fn pairing_cancel_restart_preserves_lock_agy_single_job_cancel_and_oauth_cap() {
    // Local mock OAuth server that returns an oversized (>64 KiB) token payload.
    let big_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let big_addr = big_listener.local_addr().unwrap();
    let big_app = Router::new().route(
        "/token",
        post(|| async {
            let huge = "x".repeat(70 * 1024);
            (
                StatusCode::OK,
                axum::Json(serde_json::json!({ "access_token": huge })),
            )
        }),
    );
    let big_task = tokio::spawn(async move {
        let _ = axum::serve(big_listener, big_app).await;
    });

    let h = DashboardHarness::start(|cfg, dir| {
        let wa_dir = dir.join("wa-race");
        std::fs::create_dir_all(&wa_dir).unwrap();

        // Mock baileys that emits an oversized (>8192-byte) line first, then a valid QR, then waits.
        let mock_baileys = dir.join("mock-baileys-race.sh");
        write_executable_script(
            &mock_baileys,
            r#"#!/bin/sh
# Emit a >9000 byte garbage line to verify bounded line reader skips it safely.
awk 'BEGIN { for (i=0; i<9000; i++) printf "A"; printf "\n" }'
echo '{"type":"qr","qr":"2@after-oversized-line"}'
sleep 30
"#,
        );

        // Mock agy login that sleeps briefly before emitting URL and appends to spawn counter.
        let spawn_log = dir.join("agy-spawns.log");
        let mock_agy = dir.join("mock-agy-slow.sh");
        write_executable_script(
            &mock_agy,
            &format!(
                r#"#!/bin/sh
echo "$$" >> '{}'
sleep 0.3
echo 'Open https://auth.example.com/device?flow=race'
read code
exit 0
"#,
                spawn_log.display()
            ),
        );

        let oauth_secret = dir.join("big-oauth-secret");
        std::fs::write(&oauth_secret, "SECRET").unwrap();

        cfg.server.integrations.whatsapp_session_dir = Some(wa_dir);
        cfg.server.integrations.baileys_reader_bin = mock_baileys.display().to_string();
        cfg.server.integrations.agy_login_cmd = vec![mock_agy.display().to_string()];
        cfg.server.oauth.insert(
            "spotify".to_string(),
            OAuthProviderConfig {
                client_id: "sp-id".to_string(),
                client_secret_file: Some(oauth_secret),
                scopes: vec!["user-read-email".to_string()],
                token_file: Some(dir.join("spotify-token.json")),
                authorize_url: format!("http://127.0.0.1:{}/authorize", big_addr.port()),
                token_url: format!("http://127.0.0.1:{}/token", big_addr.port()),
            },
        );
    })
    .await;

    let client = h.client();
    let (_authn, cookie, csrf) = h.register_and_login(&client).await;
    let wa_dir = h.dir.join("wa-race");

    // 1. Rapid WhatsApp start -> cancel -> immediate restart MUST preserve Job 2's `.pairing.lock`
    //    AND skip the >8192-byte line to still deliver the valid QR payload.
    let s1 = client
        .post(format!(
            "{}/api/v1/integrations/whatsapp/pair/start",
            h.dash_base
        ))
        .header("Cookie", &cookie)
        .header("Origin", &h.origin)
        .header(CSRF_HEADER, &csrf)
        .send()
        .await
        .unwrap();
    assert_eq!(s1.status(), StatusCode::OK);
    assert!(wa_dir.join(".pairing.lock").exists());

    let c1 = client
        .post(format!(
            "{}/api/v1/integrations/whatsapp/pair/cancel",
            h.dash_base
        ))
        .header("Cookie", &cookie)
        .header("Origin", &h.origin)
        .header(CSRF_HEADER, &csrf)
        .send()
        .await
        .unwrap();
    assert_eq!(c1.status(), StatusCode::OK);
    // Cancel awaited full cleanup so lock is already removed before returning.
    assert!(!wa_dir.join(".pairing.lock").exists());

    // Immediately start Job 2!
    let s2 = client
        .post(format!(
            "{}/api/v1/integrations/whatsapp/pair/start",
            h.dash_base
        ))
        .header("Cookie", &cookie)
        .header("Origin", &h.origin)
        .header(CSRF_HEADER, &csrf)
        .send()
        .await
        .unwrap();
    assert_eq!(s2.status(), StatusCode::OK);
    tokio::time::sleep(Duration::from_millis(250)).await;
    assert!(
        wa_dir.join(".pairing.lock").exists(),
        "Job 2 .pairing.lock must still exist after rapid cancel->restart"
    );

    // Read SSE stream via reqwest::Response::chunk and confirm valid QR arrived after oversized >8192-byte line.
    let mut sse_resp = client
        .get(format!(
            "{}/api/v1/integrations/whatsapp/pair/stream",
            h.dash_base
        ))
        .header("Cookie", &cookie)
        .send()
        .await
        .unwrap();
    let mut saw_qr = false;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
    let mut acc = String::new();
    while tokio::time::Instant::now() < deadline {
        if let Ok(Ok(Some(chunk))) =
            tokio::time::timeout(Duration::from_millis(500), sse_resp.chunk()).await
        {
            acc.push_str(&String::from_utf8_lossy(&chunk));
            if acc.contains("2@after-oversized-line") {
                saw_qr = true;
                break;
            }
        }
    }
    assert!(
        saw_qr,
        "valid QR was not delivered after oversized line: {acc}"
    );
    drop(sse_resp);

    // Cleanly cancel Job 2.
    let c2 = client
        .post(format!(
            "{}/api/v1/integrations/whatsapp/pair/cancel",
            h.dash_base
        ))
        .header("Cookie", &cookie)
        .header("Origin", &h.origin)
        .header(CSRF_HEADER, &csrf)
        .send()
        .await
        .unwrap();
    assert_eq!(c2.status(), StatusCode::OK);
    assert!(!wa_dir.join(".pairing.lock").exists());

    // 2. Concurrent start_agy_login: strictly one succeeds (200), second gets 409 Conflict,
    //    and strictly ONE agy subprocess is spawned.
    let url_agy = format!("{}/api/v1/integrations/agy/login/start", h.dash_base);
    let req_a = client
        .post(&url_agy)
        .header("Cookie", &cookie)
        .header("Origin", &h.origin)
        .header(CSRF_HEADER, &csrf)
        .send();
    let req_b = client
        .post(&url_agy)
        .header("Cookie", &cookie)
        .header("Origin", &h.origin)
        .header(CSRF_HEADER, &csrf)
        .send();
    let (res_a, res_b) = tokio::join!(req_a, req_b);
    let statuses = [res_a.unwrap().status(), res_b.unwrap().status()];
    assert!(
        statuses.contains(&StatusCode::OK) && statuses.contains(&StatusCode::CONFLICT),
        "expected one 200 and one 409 for concurrent start_agy_login, got {statuses:?}"
    );
    let spawn_lines: Vec<String> = std::fs::read_to_string(h.dir.join("agy-spawns.log"))
        .unwrap()
        .lines()
        .map(str::to_string)
        .collect();
    assert_eq!(
        spawn_lines.len(),
        1,
        "concurrent start_agy_login must spawn strictly 1 process, got {spawn_lines:?}"
    );
    let agy_pid: libc::pid_t = spawn_lines[0].trim().parse().unwrap();

    // 3. POST /api/v1/integrations/agy/login/cancel kills the child and frees the slot immediately.
    let cancel_agy = client
        .post(format!(
            "{}/api/v1/integrations/agy/login/cancel",
            h.dash_base
        ))
        .header("Cookie", &cookie)
        .header("Origin", &h.origin)
        .header(CSRF_HEADER, &csrf)
        .send()
        .await
        .unwrap();
    assert_eq!(cancel_agy.status(), StatusCode::OK);
    let cancel_agy_json: serde_json::Value = cancel_agy.json().await.unwrap();
    assert_eq!(cancel_agy_json["cancelled"], true);

    // SAFETY: kill(pid, 0) checks liveness without signalling.
    let alive = unsafe { libc::kill(agy_pid, 0) == 0 };
    assert!(!alive, "cancelled agy process {agy_pid} is still alive");

    // Slot is immediately reusable -> next start returns 200!
    let restart_agy = client
        .post(&url_agy)
        .header("Cookie", &cookie)
        .header("Origin", &h.origin)
        .header(CSRF_HEADER, &csrf)
        .send()
        .await
        .unwrap();
    assert_eq!(restart_agy.status(), StatusCode::OK);
    // Cancel again so clean shutdown.
    let _ = client
        .post(format!(
            "{}/api/v1/integrations/agy/login/cancel",
            h.dash_base
        ))
        .header("Cookie", &cookie)
        .header("Origin", &h.origin)
        .header(CSRF_HEADER, &csrf)
        .send()
        .await
        .unwrap();

    // 4. OAuth token endpoint returning >64 KiB body is rejected with 502 Bad Gateway.
    let oauth_start: serde_json::Value = client
        .post(format!("{}/api/v1/oauth/spotify/start", h.dash_base))
        .header("Cookie", &cookie)
        .header("Origin", &h.origin)
        .header(CSRF_HEADER, &csrf)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let oauth_fin = client
        .post(format!("{}/api/v1/oauth/spotify/finish", h.dash_base))
        .header("Cookie", &cookie)
        .header("Origin", &h.origin)
        .header(CSRF_HEADER, &csrf)
        .json(&serde_json::json!({
            "code": "BIG_CODE",
            "state": oauth_start["state"].as_str().unwrap(),
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(oauth_fin.status(), StatusCode::BAD_GATEWAY);
    assert!(!h.dir.join("spotify-token.json").exists());

    big_task.abort();
    h.stop().await;
}

#[tokio::test]
async fn headless_agy_login_warm_starts_stopped_oauth_agent_and_broadcasts_health() {
    let h = DashboardHarness::start(|cfg, dir| {
        cfg.agent.warm_start = false;
        let mock_agy = dir.join("mock-agy-login.sh");
        write_executable_script(
            &mock_agy,
            "#!/bin/sh\necho 'Open https://auth.example.com/device?flow=warm'\nread code\nexit 0\n",
        );
        cfg.server.integrations.agy_login_cmd = vec![mock_agy.display().to_string()];
    })
    .await;

    let client = h.client();
    let (_authn, cookie, csrf) = h.register_and_login(&client).await;

    // 1. Before login, warm_start=false leaves the OAuth agent stopped (Offline).
    let health_before: serde_json::Value = client
        .get(format!("{}/api/v1/integrations/health", h.dash_base))
        .header("Cookie", &cookie)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let agy_before = health_before["integrations"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["id"] == "agy")
        .expect("agy row present");
    assert_eq!(agy_before["state"], "offline");

    // 2. Subscribe to /api/v1/ws to observe live DashboardEvent::HealthChanged.
    let ws_url = format!(
        "wss://127.0.0.1:{}/api/v1/ws",
        h.handles.dashboard_addr.unwrap().port()
    );
    let mut req = ws_url.into_client_request().unwrap();
    req.headers_mut().insert("Cookie", cookie.parse().unwrap());
    req.headers_mut()
        .insert("Origin", h.origin.parse().unwrap());
    let connector = Connector::Rustls(build_tls_client_config(&h.server_cert_pem));
    let (mut ws, _) =
        tokio_tungstenite::connect_async_tls_with_config(req, None, false, Some(connector))
            .await
            .unwrap();
    let _hello = ws.next().await.unwrap().unwrap();

    // 3. Complete headless agy login start + finish.
    let start_resp = client
        .post(format!(
            "{}/api/v1/integrations/agy/login/start",
            h.dash_base
        ))
        .header("Cookie", &cookie)
        .header("Origin", &h.origin)
        .header(CSRF_HEADER, &csrf)
        .send()
        .await
        .unwrap();
    assert_eq!(start_resp.status(), StatusCode::OK);

    let finish_resp = client
        .post(format!(
            "{}/api/v1/integrations/agy/login/finish",
            h.dash_base
        ))
        .header("Cookie", &cookie)
        .header("Origin", &h.origin)
        .header(CSRF_HEADER, &csrf)
        .json(&serde_json::json!({ "code": "test-auth-code-123" }))
        .send()
        .await
        .unwrap();
    assert_eq!(finish_resp.status(), StatusCode::OK);

    // 4. Verify HealthChanged was broadcast over /api/v1/ws and agy is now Ok.
    let mut saw_health_changed = false;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    while tokio::time::Instant::now() < deadline && !saw_health_changed {
        match tokio::time::timeout(Duration::from_millis(500), ws.next()).await {
            Ok(Some(Ok(WsMessage::Text(txt)))) => {
                if let Ok(WsServerFrame::DashboardEvent {
                    event: DashboardEvent::HealthChanged,
                }) = serde_json::from_str::<WsServerFrame>(&txt)
                {
                    saw_health_changed = true;
                }
            }
            _ => break,
        }
    }
    assert!(
        saw_health_changed,
        "expected DashboardEvent::HealthChanged after headless agy login"
    );

    let health_after: serde_json::Value = client
        .get(format!("{}/api/v1/integrations/health", h.dash_base))
        .header("Cookie", &cookie)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let agy_after = health_after["integrations"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["id"] == "agy")
        .expect("agy row present");
    assert_eq!(
        agy_after["state"], "ok",
        "agy integration should be ok immediately after login finish: {agy_after:?}"
    );

    h.stop().await;
}

#[tokio::test]
async fn self_service_endpoints_enforce_auth_csrf_step_up_and_deny_unknown_fields() {
    let h = DashboardHarness::start(|cfg, dir| {
        cfg.server.integrations.spotify_credentials_file =
            Some(dir.join("spotify/credentials.json"));
        cfg.server.integrations.tablet_register_cmd = vec!["true".to_string()];
        cfg.server.integrations.vpn_gitlab_auth_socket = Some(dir.join("vpn.sock"));
    })
    .await;
    let client = h.client();

    let endpoints = [
        (
            "/api/v1/integrations/google-workspace/oauth/start",
            serde_json::json!({}),
        ),
        (
            "/api/v1/integrations/google-workspace/oauth/finish",
            serde_json::json!({ "code": "c", "state": "s" }),
        ),
        (
            "/api/v1/integrations/spotify/credentials",
            serde_json::json!({ "credentials_json": "{}" }),
        ),
        (
            "/api/v1/integrations/tablet/register",
            serde_json::json!({ "code": "ABCDEFGH" }),
        ),
        (
            "/api/v1/integrations/vpn-gitlab/login/start",
            serde_json::json!({}),
        ),
    ];

    // 1. Unauthenticated -> 401.
    for (path, body) in &endpoints {
        let r = client
            .post(format!("{}{path}", h.dash_base))
            .json(body)
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), StatusCode::UNAUTHORIZED, "401 on {path}");
    }

    // 2. Authenticated session: check Origin (403), CSRF (403), and expired step-up (403).
    let (mut authn, cookie, csrf) = h.register_and_login(&client).await;

    for (path, body) in &endpoints {
        let bad_origin = client
            .post(format!("{}{path}", h.dash_base))
            .header("Cookie", &cookie)
            .header("Origin", "https://evil.example.com")
            .header(CSRF_HEADER, &csrf)
            .json(body)
            .send()
            .await
            .unwrap();
        assert_eq!(
            bad_origin.status(),
            StatusCode::FORBIDDEN,
            "bad Origin 403 on {path}"
        );

        let bad_csrf = client
            .post(format!("{}{path}", h.dash_base))
            .header("Cookie", &cookie)
            .header("Origin", &h.origin)
            .header(CSRF_HEADER, "wrong-csrf")
            .json(body)
            .send()
            .await
            .unwrap();
        assert_eq!(
            bad_csrf.status(),
            StatusCode::FORBIDDEN,
            "bad CSRF 403 on {path}"
        );
    }

    h.expire_all_step_ups();
    for (path, body) in &endpoints {
        let no_step_up = client
            .post(format!("{}{path}", h.dash_base))
            .header("Cookie", &cookie)
            .header("Origin", &h.origin)
            .header(CSRF_HEADER, &csrf)
            .json(body)
            .send()
            .await
            .unwrap();
        assert_eq!(
            no_step_up.status(),
            StatusCode::FORBIDDEN,
            "step-up 403 on {path}"
        );
    }

    // 3. After fresh step-up, unknown JSON fields are rejected (400 via deny_unknown_fields).
    h.perform_step_up(&client, &mut authn, &cookie, &csrf).await;
    for (path, _) in &endpoints {
        let unknown = client
            .post(format!("{}{path}", h.dash_base))
            .header("Cookie", &cookie)
            .header("Origin", &h.origin)
            .header(CSRF_HEADER, &csrf)
            .json(&serde_json::json!({ "unexpected_field": true }))
            .send()
            .await
            .unwrap();
        assert_eq!(
            unknown.status(),
            StatusCode::BAD_REQUEST,
            "deny_unknown_fields 400 on {path}"
        );
    }

    h.stop().await;
}

#[tokio::test]
async fn google_workspace_web_callback_and_desktop_paste_multi_account_sec10() {
    use std::collections::HashMap;

    #[derive(Clone)]
    struct MockGoogleState {
        exchanges: Arc<Mutex<Vec<HashMap<String, String>>>>,
    }

    let mock_state = MockGoogleState {
        exchanges: Arc::new(Mutex::new(Vec::new())),
    };
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let mock_addr = listener.local_addr().unwrap();
    let mock_base = format!("http://127.0.0.1:{}", mock_addr.port());

    let mock_app = Router::new()
        .route(
            "/token",
            post(
                |State(st): State<MockGoogleState>, body: Bytes| async move {
                    let params: HashMap<String, String> = url::form_urlencoded::parse(&body)
                        .into_owned()
                        .collect();
                    let code = params.get("code").cloned().unwrap_or_default();
                    st.exchanges.lock().unwrap().push(params);
                    let (access, refresh) = if code == "GW_CODE_ALICE" {
                        ("GW_ACCESS_CANARY_ALICE_111", "GW_REFRESH_CANARY_ALICE_222")
                    } else {
                        ("GW_ACCESS_CANARY_BOB_333", "GW_REFRESH_CANARY_BOB_444")
                    };
                    (
                        StatusCode::OK,
                        axum::Json(serde_json::json!({
                            "access_token": access,
                            "refresh_token": refresh,
                            "expires_in": 3600,
                            "scope": "openid https://www.googleapis.com/auth/userinfo.email https://www.googleapis.com/auth/gmail.modify",
                            "token_type": "Bearer"
                        })),
                    )
                },
            ),
        )
        .route(
            "/userinfo",
            get(|headers: HeaderMap| async move {
                let auth = headers
                    .get("authorization")
                    .and_then(|v| v.to_str().ok())
                    .unwrap_or("");
                let email = if auth.contains("GW_ACCESS_CANARY_ALICE_111") {
                    "Alice@Example.COM"
                } else {
                    "bob@example.com"
                };
                (
                    StatusCode::OK,
                    axum::Json(serde_json::json!({
                        "email": email,
                        "email_verified": true
                    })),
                )
            }),
        )
        .with_state(mock_state.clone());
    let mock_task = tokio::spawn(async move {
        let _ = axum::serve(listener, mock_app).await;
    });

    let mock_base_c = mock_base.clone();
    let h = DashboardHarness::start(|cfg, dir| {
        let creds_dir = dir.join("gw-creds");
        let secret_file = dir.join("gw-client-secret.json");
        std::fs::write(
            &secret_file,
            serde_json::json!({
                "web": {
                    "client_id": "gw-web-client-id",
                    "client_secret": "GW_CLIENT_SECRET_CANARY_999",
                    "auth_uri": format!("{mock_base_c}/auth"),
                    "token_uri": format!("{mock_base_c}/token"),
                    "redirect_uris": ["https://localhost/api/v1/oauth/google_workspace/callback"]
                }
            })
            .to_string(),
        )
        .unwrap();

        let mut mcp_gw = hey_computer::config::McpServer {
            enabled: true,
            command: "workspace-mcp".to_string(),
            ..Default::default()
        };
        mcp_gw.env.insert(
            "WORKSPACE_MCP_CREDENTIALS_DIR".to_string(),
            creds_dir.display().to_string(),
        );
        cfg.mcp.insert("google-workspace".to_string(), mcp_gw);
        cfg.server.integrations.google_workspace_client_secret_file = Some(secret_file);
        cfg.server.integrations.google_workspace_accounts =
            vec!["acct-primary".to_string(), "acct-secondary".to_string()];
    })
    .await;

    h.handles
        .oauth_store()
        .set_google_userinfo_url(format!("{mock_base}/userinfo"));

    let client = h.client();
    let (_, cookie, csrf) = h.register_and_login(&client).await;

    // 0. Initial health: 0 of 2 -> AuthRequired with GoogleWorkspaceOAuth action.
    let h0: serde_json::Value = client
        .get(format!(
            "{}/api/v1/integrations/health?refresh=1",
            h.dash_base
        ))
        .header("Cookie", &cookie)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let gw0 = h0["integrations"]
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["id"] == "google_workspace")
        .unwrap();
    assert_eq!(gw0["state"], "auth_required");
    assert_eq!(gw0["action_kind"], "google_workspace_oauth");
    assert_eq!(gw0["summary"], "0 of 2 accounts authenticated");

    // 1. Web client 1-click flow: start -> callback interstitial -> finish.
    let start_web: serde_json::Value = client
        .post(format!(
            "{}/api/v1/integrations/google-workspace/oauth/start",
            h.dash_base
        ))
        .header("Cookie", &cookie)
        .header("Origin", &h.origin)
        .header(CSRF_HEADER, &csrf)
        .json(&serde_json::json!({ "login_hint": "alice@example.com" }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(start_web["mode"], "web_callback");
    let web_auth_url = Url::parse(start_web["authorize_url"].as_str().unwrap()).unwrap();
    let web_params: HashMap<String, String> = web_auth_url.query_pairs().into_owned().collect();
    assert_eq!(
        web_params.get("redirect_uri").map(String::as_str),
        Some("https://localhost/api/v1/oauth/google_workspace/callback")
    );
    assert_eq!(
        web_params.get("access_type").map(String::as_str),
        Some("offline")
    );
    assert_eq!(
        web_params.get("prompt").map(String::as_str),
        Some("consent")
    );
    assert_eq!(
        web_params.get("login_hint").map(String::as_str),
        Some("alice@example.com")
    );
    let web_state = start_web["state"].as_str().unwrap().to_string();

    // GET /api/v1/oauth/google_workspace/callback without cookie returns CSP interstitial.
    let cb = client
        .get(format!(
            "{}/api/v1/oauth/google_workspace/callback?code=GW_CODE_ALICE&state={web_state}",
            h.dash_base
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(cb.status(), StatusCode::OK);
    assert!(cb.headers().contains_key("content-security-policy"));

    // Interstitial POSTs to /api/v1/oauth/google_workspace/finish.
    let fin_web = client
        .post(format!(
            "{}/api/v1/oauth/google_workspace/finish",
            h.dash_base
        ))
        .header("Cookie", &cookie)
        .header("Origin", &h.origin)
        .header(CSRF_HEADER, &csrf)
        .json(&serde_json::json!({ "code": "GW_CODE_ALICE", "state": web_state }))
        .send()
        .await
        .unwrap();
    assert_eq!(fin_web.status(), StatusCode::OK);

    // Verify alice@example.com.json schema + 0600 permissions + PKCE S256 verifier.
    let alice_path = h.dir.join("gw-creds/alice@example.com.json");
    assert_eq!(
        std::fs::metadata(&alice_path).unwrap().permissions().mode() & 0o777,
        0o600
    );
    let alice_json: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&alice_path).unwrap()).unwrap();
    assert_eq!(alice_json["token"], "GW_ACCESS_CANARY_ALICE_111");
    assert_eq!(alice_json["refresh_token"], "GW_REFRESH_CANARY_ALICE_222");
    assert_eq!(alice_json["client_id"], "gw-web-client-id");
    assert_eq!(alice_json["client_secret"], "GW_CLIENT_SECRET_CANARY_999");
    assert_eq!(alice_json["token_uri"], format!("{mock_base}/token"));
    assert!(alice_json["scopes"].is_array());
    let alice_expiry = alice_json["expiry"].as_str().unwrap();
    assert!(
        !alice_expiry.ends_with('Z') && alice_expiry.contains('T'),
        "expected naive-UTC ISO expiry, got {alice_expiry}"
    );
    {
        let ex = mock_state.exchanges.lock().unwrap();
        assert_eq!(
            pkce_s256_challenge(ex[0].get("code_verifier").unwrap()),
            *web_params.get("code_challenge").unwrap()
        );
    }

    // Health now shows Warn: "1 of 2 accounts authenticated".
    let h1: serde_json::Value = client
        .get(format!("{}/api/v1/integrations/health", h.dash_base))
        .header("Cookie", &cookie)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let gw1 = h1["integrations"]
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["id"] == "google_workspace")
        .unwrap();
    assert_eq!(gw1["state"], "warn");
    assert_eq!(gw1["summary"], "1 of 2 accounts authenticated");

    // 2. Desktop ("installed") fallback flow: swap client secret JSON to "installed" type.
    std::fs::write(
        h.dir.join("gw-client-secret.json"),
        serde_json::json!({
            "installed": {
                "client_id": "gw-desktop-client-id",
                "client_secret": "GW_DESKTOP_SECRET_CANARY_888",
                "auth_uri": format!("{mock_base}/auth"),
                "token_uri": format!("{mock_base}/token"),
                "redirect_uris": ["http://localhost"]
            }
        })
        .to_string(),
    )
    .unwrap();

    let start_desktop: serde_json::Value = client
        .post(format!(
            "{}/api/v1/integrations/google-workspace/oauth/start",
            h.dash_base
        ))
        .header("Cookie", &cookie)
        .header("Origin", &h.origin)
        .header(CSRF_HEADER, &csrf)
        .json(&serde_json::json!({}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(start_desktop["mode"], "paste_redirect");
    let desk_url = Url::parse(start_desktop["authorize_url"].as_str().unwrap()).unwrap();
    let desk_params: HashMap<String, String> = desk_url.query_pairs().into_owned().collect();
    assert_eq!(
        desk_params.get("redirect_uri").map(String::as_str),
        Some("http://127.0.0.1:18766/oauth2callback")
    );
    let desk_state = start_desktop["state"].as_str().unwrap().to_string();

    // Pasted callback_url missing `state` MUST be rejected (400) even when `state`
    // is supplied in the JSON body (prevents CSRF state bypass).
    let missing_state_paste = client
        .post(format!(
            "{}/api/v1/integrations/google-workspace/oauth/finish",
            h.dash_base
        ))
        .header("Cookie", &cookie)
        .header("Origin", &h.origin)
        .header(CSRF_HEADER, &csrf)
        .json(&serde_json::json!({
            "callback_url": "http://127.0.0.1:18766/oauth2callback?code=GW_CODE_BOB",
            "state": desk_state
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(missing_state_paste.status(), StatusCode::BAD_REQUEST);

    // Finish by pasting full localhost callback URL.
    let pasted = format!(
        "http://127.0.0.1:18766/oauth2callback?code=GW_CODE_BOB&state={desk_state}&scope=openid"
    );
    let fin_desk = client
        .post(format!(
            "{}/api/v1/integrations/google-workspace/oauth/finish",
            h.dash_base
        ))
        .header("Cookie", &cookie)
        .header("Origin", &h.origin)
        .header(CSRF_HEADER, &csrf)
        .json(&serde_json::json!({ "callback_url": pasted, "state": desk_state }))
        .send()
        .await
        .unwrap();
    assert_eq!(fin_desk.status(), StatusCode::OK);

    let bob_path = h.dir.join("gw-creds/bob@example.com.json");
    assert_eq!(
        std::fs::metadata(&bob_path).unwrap().permissions().mode() & 0o777,
        0o600
    );

    // Health now shows Ok: "2 account(s) authenticated", ZERO email/secret leakage!
    let health_text = client
        .get(format!("{}/api/v1/integrations/health", h.dash_base))
        .header("Cookie", &cookie)
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    let health_json: serde_json::Value = serde_json::from_str(&health_text).unwrap();
    let gw2 = health_json["integrations"]
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["id"] == "google_workspace")
        .unwrap();
    assert_eq!(gw2["state"], "ok");
    assert_eq!(gw2["summary"], "2 account(s) authenticated");

    let audit_text = client
        .get(format!("{}/api/v1/audit?limit=100", h.dash_base))
        .header("Cookie", &cookie)
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();

    for canary in [
        "alice@example.com",
        "bob@example.com",
        "GW_ACCESS_CANARY_ALICE_111",
        "GW_REFRESH_CANARY_ALICE_222",
        "GW_ACCESS_CANARY_BOB_333",
        "GW_REFRESH_CANARY_BOB_444",
        "GW_CLIENT_SECRET_CANARY_999",
        "GW_DESKTOP_SECRET_CANARY_888",
    ] {
        assert!(
            !health_text.contains(canary),
            "SEC-10 violation: {canary} leaked into health"
        );
        assert!(
            !audit_text.contains(canary),
            "SEC-10 violation: {canary} leaked into audit_log"
        );
    }

    mock_task.abort();
    h.stop().await;
}

#[tokio::test]
async fn linear_mcp_dcr_oauth_preserves_siblings_links_agents_and_decouples_mcp_slack() {
    use std::collections::HashMap;

    #[derive(Clone)]
    struct MockLinearDcrState {
        base: String,
        spoof_issuer: Arc<std::sync::atomic::AtomicBool>,
        dcr_payloads: Arc<Mutex<Vec<serde_json::Value>>>,
        token_exchanges: Arc<Mutex<Vec<HashMap<String, String>>>>,
    }

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let mock_addr = listener.local_addr().unwrap();
    let mock_base = format!("http://127.0.0.1:{}", mock_addr.port());
    let mcp_url = format!("{mock_base}/mcp");

    let dcr_state = MockLinearDcrState {
        base: mock_base.clone(),
        spoof_issuer: Arc::new(std::sync::atomic::AtomicBool::new(false)),
        dcr_payloads: Arc::new(Mutex::new(Vec::new())),
        token_exchanges: Arc::new(Mutex::new(Vec::new())),
    };

    let mock_app = Router::new()
        .route(
            "/.well-known/oauth-protected-resource/mcp",
            get(|State(st): State<MockLinearDcrState>| async move {
                axum::Json(serde_json::json!({
                    "resource": format!("{}/mcp", st.base),
                    "authorization_servers": [st.base],
                    "scopes_supported": ["read", "write"]
                }))
            }),
        )
        .route(
            "/.well-known/oauth-authorization-server",
            get(|State(st): State<MockLinearDcrState>| async move {
                let issuer = if st.spoof_issuer.load(Ordering::Relaxed) {
                    "https://mismatched-issuer.example.com".to_string()
                } else {
                    st.base.clone()
                };
                axum::Json(serde_json::json!({
                    "issuer": issuer,
                    "authorization_endpoint": format!("{}/authorize", st.base),
                    "token_endpoint": format!("{}/token", st.base),
                    "registration_endpoint": format!("{}/register", st.base),
                    "code_challenge_methods_supported": ["S256"],
                    "authorization_response_iss_parameter_supported": true
                }))
            }),
        )
        .route(
            "/register",
            post(
                |State(st): State<MockLinearDcrState>,
                 axum::Json(body): axum::Json<serde_json::Value>| async move {
                    st.dcr_payloads.lock().unwrap().push(body);
                    (
                        StatusCode::CREATED,
                        axum::Json(serde_json::json!({
                            "client_id": "dcr-linear-client-123"
                        })),
                    )
                },
            ),
        )
        .route(
            "/token",
            post(
                |State(st): State<MockLinearDcrState>, body: Bytes| async move {
                    let params: HashMap<String, String> =
                        url::form_urlencoded::parse(&body).into_owned().collect();
                    st.token_exchanges.lock().unwrap().push(params);
                    (
                        StatusCode::OK,
                        axum::Json(serde_json::json!({
                            "access_token": "LIN_DCR_ACCESS_CANARY_111",
                            "refresh_token": "LIN_DCR_REFRESH_CANARY_222",
                            "token_type": "Bearer",
                            "expires_in": 7200
                        })),
                    )
                },
            ),
        )
        .with_state(dcr_state.clone());

    let mock_task = tokio::spawn(async move {
        let _ = axum::serve(listener, mock_app).await;
    });

    let mcp_url_c = mcp_url.clone();
    let h = DashboardHarness::start(|cfg, dir| {
        let shared_tokens = dir.join("shared-mcp-oauth-tokens.json");
        std::fs::write(
            &shared_tokens,
            serde_json::json!({
                "https://mcp.sibling.example/mcp": {
                    "client_id": "sibling-client",
                    "token": {
                        "access_token": "SIBLING_TOKEN_KEEP",
                        "refresh_token": "SIBLING_REFRESH_KEEP"
                    }
                }
            })
            .to_string(),
        )
        .unwrap();
        cfg.agent.mcp_oauth_tokens_file = shared_tokens;

        cfg.mcp.insert(
            "linear".to_string(),
            hey_computer::config::McpServer {
                enabled: true,
                url: mcp_url_c,
                ..Default::default()
            },
        );

        let slack_tok = dir.join("slack-xoxc");
        std::fs::write(&slack_tok, "xoxc-slack-canary-000").unwrap();
        let mut slack_srv = hey_computer::config::McpServer {
            enabled: true,
            command: "slack-mcp".to_string(),
            ..Default::default()
        };
        slack_srv
            .env_files
            .insert("SLACK_MCP_XOXC_TOKEN".to_string(), slack_tok);
        cfg.mcp.insert("slack".to_string(), slack_srv);
    })
    .await;

    h.handles
        .oauth_store()
        .set_allow_loopback_mcp_discovery(true);

    let client = h.client();
    let (_, cookie, csrf) = h.register_and_login(&client).await;

    // 1. Before Linear auth: linear card is AuthRequired + OAuth (NOT AgyLogin);
    //    mcp_slack card is Ok + GuidedHelp (decoupled from Linear!).
    let h0: serde_json::Value = client
        .get(format!(
            "{}/api/v1/integrations/health?refresh=1",
            h.dash_base
        ))
        .header("Cookie", &cookie)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let linear0 = h0["integrations"]
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["id"] == "linear")
        .unwrap();
    assert_eq!(linear0["state"], "auth_required");
    assert_eq!(linear0["action_kind"], "oauth");

    let slack0 = h0["integrations"]
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["id"] == "mcp_slack")
        .unwrap();
    assert_eq!(slack0["state"], "ok");
    assert_eq!(slack0["action_kind"], "guided_help");
    assert!(slack0["guide"]["steps"].as_array().unwrap().len() >= 2);

    // 2. Start Linear MCP OAuth (RFC 9728 -> RFC 8414 -> RFC 7591 DCR).
    let start1: serde_json::Value = client
        .post(format!("{}/api/v1/oauth/linear/start", h.dash_base))
        .header("Cookie", &cookie)
        .header("Origin", &h.origin)
        .header(CSRF_HEADER, &csrf)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let auth_url = Url::parse(start1["authorize_url"].as_str().unwrap()).unwrap();
    let auth_params: HashMap<String, String> = auth_url.query_pairs().into_owned().collect();
    assert_eq!(
        auth_params.get("client_id").map(String::as_str),
        Some("dcr-linear-client-123")
    );
    assert_eq!(
        auth_params.get("resource").map(String::as_str),
        Some(mcp_url.as_str())
    );
    assert_eq!(
        auth_params.get("code_challenge_method").map(String::as_str),
        Some("S256")
    );
    {
        let dcr = dcr_state.dcr_payloads.lock().unwrap();
        assert_eq!(dcr.len(), 1);
        assert_eq!(dcr[0]["token_endpoint_auth_method"], "none");
        assert_eq!(dcr[0]["client_name"], "Hey Computer");
        assert_eq!(
            dcr[0]["redirect_uris"],
            serde_json::json!(["https://localhost/api/v1/oauth/linear/callback"])
        );
    }

    // 3a. RFC 8414 §3.3 mismatched metadata `issuer` fails closed (502).
    dcr_state.spoof_issuer.store(true, Ordering::Relaxed);
    let spoofed_start = client
        .post(format!("{}/api/v1/oauth/linear/start", h.dash_base))
        .header("Cookie", &cookie)
        .header("Origin", &h.origin)
        .header(CSRF_HEADER, &csrf)
        .send()
        .await
        .unwrap();
    assert_eq!(spoofed_start.status(), StatusCode::BAD_GATEWAY);
    dcr_state.spoof_issuer.store(false, Ordering::Relaxed);

    // 3b. RFC 9207 issuer mismatch rejected (400).
    let bad_iss = client
        .post(format!("{}/api/v1/oauth/linear/finish", h.dash_base))
        .header("Cookie", &cookie)
        .header("Origin", &h.origin)
        .header(CSRF_HEADER, &csrf)
        .json(&serde_json::json!({
            "code": "LIN_CODE_1",
            "state": start1["state"].as_str().unwrap(),
            "iss": "https://attacker.example.com"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(bad_iss.status(), StatusCode::BAD_REQUEST);

    // 3c. RFC 9207 `iss` stripping attack: omitting `iss` when server advertises
    // `authorization_response_iss_parameter_supported: true` MUST fail closed (400).
    let start_omit: serde_json::Value = client
        .post(format!("{}/api/v1/oauth/linear/start", h.dash_base))
        .header("Cookie", &cookie)
        .header("Origin", &h.origin)
        .header(CSRF_HEADER, &csrf)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let omitted_iss = client
        .post(format!("{}/api/v1/oauth/linear/finish", h.dash_base))
        .header("Cookie", &cookie)
        .header("Origin", &h.origin)
        .header(CSRF_HEADER, &csrf)
        .json(&serde_json::json!({
            "code": "LIN_CODE_OMIT",
            "state": start_omit["state"].as_str().unwrap()
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(omitted_iss.status(), StatusCode::BAD_REQUEST);

    // 4. Fresh start + valid finish with matching RFC 9207 `iss`.
    let start2: serde_json::Value = client
        .post(format!("{}/api/v1/oauth/linear/start", h.dash_base))
        .header("Cookie", &cookie)
        .header("Origin", &h.origin)
        .header(CSRF_HEADER, &csrf)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let auth_url2 = Url::parse(start2["authorize_url"].as_str().unwrap()).unwrap();
    let auth_params2: HashMap<String, String> = auth_url2.query_pairs().into_owned().collect();

    let fin_ok = client
        .post(format!("{}/api/v1/oauth/linear/finish", h.dash_base))
        .header("Cookie", &cookie)
        .header("Origin", &h.origin)
        .header(CSRF_HEADER, &csrf)
        .json(&serde_json::json!({
            "code": "LIN_CODE_2",
            "state": start2["state"].as_str().unwrap(),
            "iss": mock_base
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(fin_ok.status(), StatusCode::OK);

    // Verify PKCE S256 verifier + RFC 8707 resource sent to token endpoint.
    {
        let ex = dcr_state.token_exchanges.lock().unwrap();
        assert_eq!(ex.len(), 1);
        assert_eq!(
            pkce_s256_challenge(ex[0].get("code_verifier").unwrap()),
            *auth_params2.get("code_challenge").unwrap()
        );
        assert_eq!(
            ex[0].get("resource").map(String::as_str),
            Some(mcp_url.as_str())
        );
    }

    // Verify mcp_oauth_tokens.json mode 0600, sibling preserved, Linear entry written, and linked into BOTH agents!
    let shared_tokens = h.dir.join("shared-mcp-oauth-tokens.json");
    assert_eq!(
        std::fs::metadata(&shared_tokens)
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o600
    );
    let saved: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&shared_tokens).unwrap()).unwrap();
    assert_eq!(
        saved["https://mcp.sibling.example/mcp"]["token"]["access_token"],
        "SIBLING_TOKEN_KEEP"
    );
    assert_eq!(saved[&mcp_url]["client_id"], "dcr-linear-client-123");
    assert_eq!(
        saved[&mcp_url]["token"]["access_token"],
        "LIN_DCR_ACCESS_CANARY_111"
    );
    assert_eq!(
        saved[&mcp_url]["token"]["refresh_token"],
        "LIN_DCR_REFRESH_CANARY_222"
    );
    assert!(saved[&mcp_url]["token"]["expiry"].as_str().is_some());

    let agy_link = h
        .state_dir
        .join("agy/antigravity-cli/mcp_oauth_tokens.json");
    let auto_link = h
        .state_dir
        .join("automated/agy/antigravity-cli/mcp_oauth_tokens.json");
    assert_eq!(std::fs::read_link(&agy_link).unwrap(), shared_tokens);
    assert_eq!(std::fs::read_link(&auto_link).unwrap(), shared_tokens);

    // Linear card is now Ok with action_kind == "oauth" (reconnect), zero secrets leaked.
    let health_text = client
        .get(format!("{}/api/v1/integrations/health", h.dash_base))
        .header("Cookie", &cookie)
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    let health_json: serde_json::Value = serde_json::from_str(&health_text).unwrap();
    let linear1 = health_json["integrations"]
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["id"] == "linear")
        .unwrap();
    assert_eq!(linear1["state"], "ok");
    assert_eq!(linear1["action_kind"], "oauth");

    let audit_text = client
        .get(format!("{}/api/v1/audit?limit=100", h.dash_base))
        .header("Cookie", &cookie)
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    for canary in [
        "LIN_DCR_ACCESS_CANARY_111",
        "LIN_DCR_REFRESH_CANARY_222",
        "xoxc-slack-canary-000",
    ] {
        assert!(!health_text.contains(canary));
        assert!(!audit_text.contains(canary));
    }

    mock_task.abort();
    h.stop().await;
}

#[tokio::test]
async fn spotify_credentials_and_tablet_register_stdin_only_and_timeout_pgid() {
    let spotify_canary = "SPOTIFY_AUTH_DATA_CANARY_555";
    let tablet_canary = "RM-CODE-9876";

    let h = DashboardHarness::start(|cfg, dir| {
        let spotify_path = dir.join("spotify/credentials.json");
        let tablet_script = dir.join("mock-tablet-reg.sh");
        let argv_file = dir.join("tablet-argv.txt");
        let stdin_file = dir.join("tablet-stdin.txt");
        let mode_file = dir.join("tablet-mode.txt");
        let child_pid_file = dir.join("tablet-child.pid");
        std::fs::write(&mode_file, "ok").unwrap();

        write_executable_script(
            &tablet_script,
            &format!(
                r#"#!/bin/sh
mode="$(cat '{}')"
if [ "$mode" = "hang" ]; then
    sleep 30 &
    echo "$!" > '{}'
    wait
    exit 0
fi
printf '%s' "$*" > '{}'
read code
printf '%s' "$code" > '{}'
exit 0
"#,
                mode_file.display(),
                child_pid_file.display(),
                argv_file.display(),
                stdin_file.display(),
            ),
        );

        cfg.server.integrations.spotify_credentials_file = Some(spotify_path);
        cfg.server.integrations.tablet_register_url =
            Some("https://connect.example.com/device".to_string());
        cfg.server.integrations.tablet_register_cmd = vec![
            tablet_script.display().to_string(),
            "--static-flag".to_string(),
        ];
    })
    .await;
    let client = h.client();
    let (_, cookie, csrf) = h.register_and_login(&client).await;

    // 1. Spotify validation: invalid JSON, missing fields, oversized, and symlink rejection.
    for bad_payload in [
        "not json".to_string(),
        r#"{"username":"u","auth_type":"wrong","auth_data":"x"}"#.to_string(),
        r#"{"username":"","auth_type":1,"auth_data":"x"}"#.to_string(),
        format!(
            r#"{{"username":"u","auth_type":1,"auth_data":"{}"}}"#,
            "A".repeat(17 * 1024)
        ),
    ] {
        let r = client
            .post(format!(
                "{}/api/v1/integrations/spotify/credentials",
                h.dash_base
            ))
            .header("Cookie", &cookie)
            .header("Origin", &h.origin)
            .header(CSRF_HEADER, &csrf)
            .json(&serde_json::json!({ "credentials_json": bad_payload }))
            .send()
            .await
            .unwrap();
        assert!(
            r.status() == StatusCode::BAD_REQUEST || r.status() == StatusCode::PAYLOAD_TOO_LARGE,
            "expected 400/413 for bad spotify payload, got {}",
            r.status()
        );
    }

    // Symlink target refused without modifying outside file.
    let spotify_dir = h.dir.join("spotify");
    std::fs::create_dir_all(&spotify_dir).unwrap();
    let outside = h.dir.join("outside.txt");
    std::fs::write(&outside, "PROTECTED").unwrap();
    let spotify_file = spotify_dir.join("credentials.json");
    symlink(&outside, &spotify_file).unwrap();

    let valid_spotify = serde_json::json!({
        "username": "listener-user",
        "auth_type": 1,
        "auth_data": spotify_canary
    })
    .to_string();
    let sym_resp = client
        .post(format!(
            "{}/api/v1/integrations/spotify/credentials",
            h.dash_base
        ))
        .header("Cookie", &cookie)
        .header("Origin", &h.origin)
        .header(CSRF_HEADER, &csrf)
        .json(&serde_json::json!({ "credentials_json": valid_spotify }))
        .send()
        .await
        .unwrap();
    assert_eq!(sym_resp.status(), StatusCode::BAD_REQUEST);
    assert_eq!(std::fs::read_to_string(&outside).unwrap(), "PROTECTED");
    std::fs::remove_file(&spotify_file).unwrap();

    // Valid Spotify save -> 200, 0600, zero secret echo.
    let ok_spotify = client
        .post(format!(
            "{}/api/v1/integrations/spotify/credentials",
            h.dash_base
        ))
        .header("Cookie", &cookie)
        .header("Origin", &h.origin)
        .header(CSRF_HEADER, &csrf)
        .json(&serde_json::json!({ "credentials_json": valid_spotify }))
        .send()
        .await
        .unwrap();
    assert_eq!(ok_spotify.status(), StatusCode::OK);
    let ok_spotify_text = ok_spotify.text().await.unwrap();
    assert!(!ok_spotify_text.contains(spotify_canary));
    assert_eq!(
        std::fs::metadata(&spotify_file)
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o600
    );

    // 2. Tablet register: reject invalid chars, verify stdin-only pipe (NOT argv!).
    for bad_code in ["", "BAD;INJECT", "has space", &"A".repeat(65)] {
        let r = client
            .post(format!(
                "{}/api/v1/integrations/tablet/register",
                h.dash_base
            ))
            .header("Cookie", &cookie)
            .header("Origin", &h.origin)
            .header(CSRF_HEADER, &csrf)
            .json(&serde_json::json!({ "code": bad_code }))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), StatusCode::BAD_REQUEST);
    }

    let ok_tablet = client
        .post(format!(
            "{}/api/v1/integrations/tablet/register",
            h.dash_base
        ))
        .header("Cookie", &cookie)
        .header("Origin", &h.origin)
        .header(CSRF_HEADER, &csrf)
        .json(&serde_json::json!({ "code": tablet_canary }))
        .send()
        .await
        .unwrap();
    assert_eq!(ok_tablet.status(), StatusCode::OK);
    let argv_seen = std::fs::read_to_string(h.dir.join("tablet-argv.txt")).unwrap();
    let stdin_seen = std::fs::read_to_string(h.dir.join("tablet-stdin.txt")).unwrap();
    assert_eq!(argv_seen, "--static-flag");
    assert!(
        !argv_seen.contains(tablet_canary),
        "tablet code must NEVER appear in argv"
    );
    assert_eq!(stdin_seen, tablet_canary);

    // Verify tablet card reports action_kind == "tablet_register" and action_url.
    let health: serde_json::Value = client
        .get(format!("{}/api/v1/integrations/health", h.dash_base))
        .header("Cookie", &cookie)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let tablet_row = health["integrations"]
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["id"] == "tablet")
        .unwrap();
    assert_eq!(tablet_row["action_kind"], "tablet_register");
    assert_eq!(
        tablet_row["action_url"],
        "https://connect.example.com/device"
    );

    // 3. Timeout kills entire process group.
    h.handles
        .pairing_manager()
        .set_timeout(Duration::from_millis(300));
    std::fs::write(h.dir.join("tablet-mode.txt"), "hang").unwrap();
    let timeout_resp = client
        .post(format!(
            "{}/api/v1/integrations/tablet/register",
            h.dash_base
        ))
        .header("Cookie", &cookie)
        .header("Origin", &h.origin)
        .header(CSRF_HEADER, &csrf)
        .json(&serde_json::json!({ "code": "TIMEOUT1" }))
        .send()
        .await
        .unwrap();
    assert_eq!(timeout_resp.status(), StatusCode::GATEWAY_TIMEOUT);

    // Give kernel a brief moment to reap the killed child group.
    tokio::time::sleep(Duration::from_millis(100)).await;
    if let Ok(pid_str) = std::fs::read_to_string(h.dir.join("tablet-child.pid"))
        && let Ok(pid) = pid_str.trim().parse::<i32>()
    {
        let alive = unsafe { libc::kill(pid, 0) == 0 };
        assert!(
            !alive,
            "grandchild sleep pid {pid} should be killed with process group"
        );
    }

    // SEC-10 audit sweep.
    let audit_text = client
        .get(format!("{}/api/v1/audit?limit=100", h.dash_base))
        .header("Cookie", &cookie)
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(!audit_text.contains(spotify_canary));
    assert!(!audit_text.contains(tablet_canary));

    h.stop().await;
}

#[tokio::test]
async fn vpn_gitlab_socket_helper_obsidian_exit_codes_and_refresh_rate_floor() {
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt};
    use tokio::net::UnixListener;

    let replies = Arc::new(Mutex::new(std::collections::VecDeque::from([
        r#"{"status":"already_connected"}"#.to_string(),
        r#"{"status":"url","url":"https://sso.example.com/netbird?token=VPN_SSO_SECRET_CANARY_777"}"#
            .to_string(),
        r#"{"status":"url","url":"javascript:alert(1)"}"#.to_string(),
        r#"{"status":"url","url":"http://insecure.example.com/sso"}"#.to_string(),
    ])));
    let seen_requests = Arc::new(Mutex::new(Vec::<String>::new()));

    let h = DashboardHarness::start(|cfg, dir| {
        let obsidian_code_file = dir.join("obsidian-rc.txt");
        std::fs::write(&obsidian_code_file, "0").unwrap();
        let obsidian_script = dir.join("mock-obsidian-status.sh");
        write_executable_script(
            &obsidian_script,
            &format!(
                "#!/bin/sh\nexit \"$(cat '{}')\"\n",
                obsidian_code_file.display()
            ),
        );

        cfg.server.integrations.obsidian_status_cmd = vec![obsidian_script.display().to_string()];
        cfg.server.integrations.vpn_gitlab_auth_socket = Some(dir.join("vpn-helper.sock"));
    })
    .await;

    // Bind mock Unix socket helper at vpn-helper.sock.
    let sock_path = h.dir.join("vpn-helper.sock");
    let unix_listener = UnixListener::bind(&sock_path).unwrap();
    let replies_c = Arc::clone(&replies);
    let seen_c = Arc::clone(&seen_requests);
    let sock_task = tokio::spawn(async move {
        while let Ok((stream, _)) = unix_listener.accept().await {
            let (read_half, mut write_half) = stream.into_split();
            let mut reader = tokio::io::BufReader::new(read_half);
            let mut line = String::new();
            let _ = reader.read_line(&mut line).await;
            seen_c.lock().unwrap().push(line.trim().to_string());
            let reply = replies_c
                .lock()
                .unwrap()
                .pop_front()
                .unwrap_or_else(|| r#"{"status":"error","message":"exhausted"}"#.to_string());
            let _ = write_half.write_all(format!("{reply}\n").as_bytes()).await;
            let _ = write_half.flush().await;
        }
    });

    let client = h.client();
    let (_, cookie, csrf) = h.register_and_login(&client).await;

    // 1. VPN socket helper: already_connected -> 200.
    let r1: serde_json::Value = client
        .post(format!(
            "{}/api/v1/integrations/vpn-gitlab/login/start",
            h.dash_base
        ))
        .header("Cookie", &cookie)
        .header("Origin", &h.origin)
        .header(CSRF_HEADER, &csrf)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(r1["status"], "already_connected");
    assert!(r1.get("authorize_url").is_none());

    // 2. VPN socket helper: valid https:// SSO URL -> 200.
    let r2: serde_json::Value = client
        .post(format!(
            "{}/api/v1/integrations/vpn-gitlab/login/start",
            h.dash_base
        ))
        .header("Cookie", &cookie)
        .header("Origin", &h.origin)
        .header(CSRF_HEADER, &csrf)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(r2["status"], "url");
    assert_eq!(
        r2["authorize_url"],
        "https://sso.example.com/netbird?token=VPN_SSO_SECRET_CANARY_777"
    );

    // Verify fixed parameterless request was sent.
    {
        let reqs = seen_requests.lock().unwrap();
        assert_eq!(reqs[0], r#"{"op":"start_login"}"#);
        assert_eq!(reqs[1], r#"{"op":"start_login"}"#);
    }

    // 3. Malicious javascript: and non-HTTPS http:// replies rejected (502).
    for _ in 0..2 {
        let bad = client
            .post(format!(
                "{}/api/v1/integrations/vpn-gitlab/login/start",
                h.dash_base
            ))
            .header("Cookie", &cookie)
            .header("Origin", &h.origin)
            .header(CSRF_HEADER, &csrf)
            .send()
            .await
            .unwrap();
        assert_eq!(bad.status(), StatusCode::BAD_GATEWAY);
    }

    // 4. Symlink socket path refused (502).
    sock_task.abort();
    let real_sock = h.dir.join("real-vpn.sock");
    let _kept_listener = UnixListener::bind(&real_sock).unwrap();
    std::fs::remove_file(&sock_path).unwrap();
    symlink(&real_sock, &sock_path).unwrap();
    let sym_vpn = client
        .post(format!(
            "{}/api/v1/integrations/vpn-gitlab/login/start",
            h.dash_base
        ))
        .header("Cookie", &cookie)
        .header("Origin", &h.origin)
        .header(CSRF_HEADER, &csrf)
        .send()
        .await
        .unwrap();
    assert_eq!(sym_vpn.status(), StatusCode::BAD_GATEWAY);

    // Verify SSO query token NEVER leaked into audit_log.
    let audit_text = client
        .get(format!("{}/api/v1/audit?limit=100", h.dash_base))
        .header("Cookie", &cookie)
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(!audit_text.contains("VPN_SSO_SECRET_CANARY_777"));

    // 5. Obsidian probe exit codes (0 -> ok, 2 -> auth_required, 1 -> warn) + ?refresh=1 + 2s rate floor.
    let rc_file = h.dir.join("obsidian-rc.txt");
    let fetch_obs = |refresh: bool| {
        let client_c = client.clone();
        let url = if refresh {
            format!("{}/api/v1/integrations/health?refresh=1", h.dash_base)
        } else {
            format!("{}/api/v1/integrations/health", h.dash_base)
        };
        let cookie_c = cookie.clone();
        async move {
            let v: serde_json::Value = client_c
                .get(url)
                .header("Cookie", cookie_c)
                .send()
                .await
                .unwrap()
                .json()
                .await
                .unwrap();
            v["integrations"]
                .as_array()
                .unwrap()
                .iter()
                .find(|i| i["id"] == "obsidian")
                .unwrap()
                .clone()
        }
    };

    // Exit 0 -> ok ("Vault sync active") + guided_help.
    let obs0 = fetch_obs(false).await;
    assert_eq!(obs0["state"], "ok");
    assert_eq!(obs0["summary"], "Vault sync active");
    assert_eq!(obs0["action_kind"], "guided_help");
    assert!(obs0["guide"]["steps"].as_array().unwrap().len() >= 2);

    // Flip exit code to 2: plain GET still returns cached ok; ?refresh=1 immediately bypasses cache -> auth_required!
    std::fs::write(&rc_file, "2").unwrap();
    let obs_cached = fetch_obs(false).await;
    assert_eq!(obs_cached["state"], "ok");

    let obs_forced = fetch_obs(true).await;
    assert_eq!(obs_forced["state"], "auth_required");
    assert_eq!(obs_forced["summary"], "Obsidian Sync login/setup required");

    // Flip exit code to 1 and call ?refresh=1 immediately -> 2s rate floor holds cached auth_required!
    std::fs::write(&rc_file, "1").unwrap();
    let obs_floored = fetch_obs(true).await;
    assert_eq!(obs_floored["state"], "auth_required");

    // Wait > 2s and call ?refresh=1 -> rate floor expires and returns warn!
    tokio::time::sleep(Duration::from_millis(2100)).await;
    let obs_warn = fetch_obs(true).await;
    assert_eq!(obs_warn["state"], "warn");

    h.stop().await;
}

#[tokio::test]
async fn spotify_health_probe_checks_cli_credentials_and_web_api_token() {
    let spotify_cred_canary = "SPOTIFY_HEALTH_CRED_CANARY_4242";
    let spotify_tok_canary = "SPOTIFY_HEALTH_WEBAPI_CANARY_9191";

    let h = DashboardHarness::start(|cfg, dir| {
        cfg.server.integrations.spotify_credentials_file =
            Some(dir.join("spotify/credentials.json"));
    })
    .await;
    let client = h.client();
    let (_, cookie, csrf) = h.register_and_login(&client).await;

    let fetch_spotify = || {
        let client_c = client.clone();
        let url = format!("{}/api/v1/integrations/health?refresh=1", h.dash_base);
        let cookie_c = cookie.clone();
        let cache = h.handles.health_cache();
        async move {
            cache.invalidate();
            let v: serde_json::Value = client_c
                .get(url)
                .header("Cookie", cookie_c)
                .send()
                .await
                .unwrap()
                .json()
                .await
                .unwrap();
            v["integrations"]
                .as_array()
                .unwrap()
                .iter()
                .find(|i| i["id"] == "spotify")
                .unwrap()
                .clone()
        }
    };

    // 1. CLI missing on PATH -> warn.
    h.handles
        .health_cache()
        .set_spotify_cli_override(Some(false));
    let no_cli = fetch_spotify().await;
    assert_eq!(no_cli["state"], "warn");
    assert_eq!(
        no_cli["summary"],
        "spotify_player CLI not installed on PATH"
    );
    assert_eq!(no_cli["action_kind"], "spotify_credentials");

    // 2. CLI on PATH, missing credentials.json -> auth_required.
    h.handles
        .health_cache()
        .set_spotify_cli_override(Some(true));
    let no_creds = fetch_spotify().await;
    assert_eq!(no_creds["state"], "auth_required");
    assert_eq!(
        no_creds["summary"],
        "Authenticate spotify-player credentials"
    );

    // 3. Upload valid credentials.json via self-service endpoint, but no `*_token.json` yet -> auth_required for Web API token.
    let valid_spotify = serde_json::json!({
        "username": "listener-health",
        "auth_type": 1,
        "auth_data": spotify_cred_canary
    })
    .to_string();
    let upload = client
        .post(format!(
            "{}/api/v1/integrations/spotify/credentials",
            h.dash_base
        ))
        .header("Cookie", &cookie)
        .header("Origin", &h.origin)
        .header(CSRF_HEADER, &csrf)
        .json(&serde_json::json!({ "credentials_json": valid_spotify }))
        .send()
        .await
        .unwrap();
    assert_eq!(upload.status(), StatusCode::OK);

    let no_web_token = fetch_spotify().await;
    assert_eq!(no_web_token["state"], "auth_required");
    assert_eq!(
        no_web_token["summary"],
        "Authenticate spotify-player Web API token (run spotify_player authenticate)"
    );

    // 4. Symlinked `*_token.json` must be rejected (still auth_required, SEC-10 metadata-only).
    let spotify_dir = h.dir.join("spotify");
    let outside_tok = h.dir.join("outside-tok.json");
    std::fs::write(&outside_tok, spotify_tok_canary).unwrap();
    let token_path = spotify_dir.join("client99_token.json");
    symlink(&outside_tok, &token_path).unwrap();

    let sym_token = fetch_spotify().await;
    assert_eq!(sym_token["state"], "auth_required");
    assert_eq!(
        sym_token["summary"],
        "Authenticate spotify-player Web API token (run spotify_player authenticate)"
    );
    std::fs::remove_file(&token_path).unwrap();

    // 5. Regular non-empty `*_token.json` -> ok, zero secret or filename leakage (SEC-10).
    std::fs::write(
        &token_path,
        serde_json::json!({ "access_token": spotify_tok_canary }).to_string(),
    )
    .unwrap();
    let healthy = fetch_spotify().await;
    assert_eq!(healthy["state"], "ok");
    assert_eq!(healthy["summary"], "Authenticated via spotify-player");
    assert_eq!(healthy["action_kind"], "spotify_credentials");

    let serialized = serde_json::to_string(&healthy).unwrap();
    for forbidden in [
        spotify_cred_canary,
        spotify_tok_canary,
        "listener-health",
        "client99_token.json",
        "credentials.json",
    ] {
        assert!(
            !serialized.contains(forbidden),
            "SEC-10 violation: {forbidden} leaked in Spotify health response"
        );
    }

    h.stop().await;
}
