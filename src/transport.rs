//! Unified client transport supporting either a local Unix daemon socket or a
//! remote `hey-computer` server over mandatory-mTLS HTTPS REST + WSS.

use std::fs::{self, OpenOptions};
use std::io::{BufReader, Write};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use futures_util::StreamExt;
use rustls::RootCertStore;
use rustls::pki_types::{CertificateDer, PrivateKeyDer};
use serde::{Deserialize, Serialize};
use tokio::net::TcpStream;
use tokio_tungstenite::tungstenite::Message as WsMessage;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::protocol::WebSocketConfig;
use tokio_tungstenite::{Connector, MaybeTlsStream, WebSocketStream};
use url::Url;
use uuid::Uuid;

use crate::config::Config;
use crate::ipc;
use crate::liveness::{Activity, LinkTiming, Metered, Pulse, SendError, Watch, send_watched};
use crate::protocol::{
    MAX_REQUEST_LINE, OriginContext, Reply, Request, WsClientFrame, WsServerFrame,
};
use crate::server::ca::{self, generate_client_csr};
use crate::store::DeviceRecord;

const CLIENT_KEY_FILE: &str = "client.key";
const CLIENT_CERT_FILE: &str = "client.crt";
const CA_CERT_FILE: &str = "ca.crt";
const DEVICE_META_FILE: &str = "device.json";

const REMOTE_HTTP_TIMEOUT: Duration = Duration::from_secs(300);
const REMOTE_CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
/// The server went silent. What it was asked to do may have been done.
const LOST_CONNECTION: &str = "lost the connection to the server";

/// Limits for every `/v1/ws` connection. Each JSON message is one frame,
/// and tungstenite's default frame limit of 16 MiB is below what a request may
/// have.
pub(crate) fn ws_config() -> WebSocketConfig {
    WebSocketConfig::default()
        .max_message_size(Some(MAX_REQUEST_LINE))
        .max_frame_size(Some(MAX_REQUEST_LINE))
}

/// A connection to `/v1/ws` whose signs of life are counted.
pub(crate) type WsLink = WebSocketStream<MaybeTlsStream<Metered<TcpStream>>>;

/// Metadata persisted beside client mTLS credentials in `client-pki/device.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EnrolledCredentials {
    pub device_id: String,
    pub ca_fingerprint: String,
    pub expires_at_ms: i64,
}

#[derive(Debug, Deserialize)]
struct EnrollApiResponse {
    device_id: String,
    cert_pem: String,
    ca_cert_pem: String,
    ca_fingerprint: String,
    expires_at_ms: i64,
}

/// Enroll this client using a single-use bootstrap token and a locally
/// generated ECDSA P-256 keypair + CSR. The private key never leaves disk.
pub async fn enroll_device(
    dashboard_url: &str,
    token: &str,
    platform: &str,
    cert_dir: &Path,
    server_ca_cert: Option<&Path>,
) -> Result<EnrolledCredentials> {
    let base = normalize_base_url(dashboard_url)?;
    let trimmed_token = token.trim();
    if trimmed_token.is_empty() {
        bail!("enrollment token must not be empty");
    }

    let (key_pem, csr_pem) = generate_client_csr("client")?;
    let tls_cfg = build_client_tls_config(server_ca_cert, None, None)?;
    let http = reqwest::Client::builder()
        .use_preconfigured_tls((*tls_cfg).clone())
        .connect_timeout(REMOTE_CONNECT_TIMEOUT)
        .timeout(Duration::from_secs(30))
        .build()
        .context("building HTTP client for enrollment")?;

    let url = format!("{base}/api/v1/enroll");
    let resp = http
        .post(&url)
        .json(&serde_json::json!({
            "token": trimmed_token,
            "csr_pem": csr_pem,
            "platform": platform.trim(),
        }))
        .send()
        .await
        .with_context(|| format!("connecting to enrollment endpoint {url}"))?;

    if !resp.status().is_success() {
        let status = resp.status();
        let body = resp.text().await.unwrap_or_default();
        bail!(
            "enrollment rejected ({status}): {}",
            extract_error_message(&body)
        );
    }

    let enrolled: EnrollApiResponse = resp.json().await.context("decoding enrollment response")?;
    let creds = EnrolledCredentials {
        device_id: enrolled.device_id,
        ca_fingerprint: enrolled.ca_fingerprint,
        expires_at_ms: enrolled.expires_at_ms,
    };
    persist_credentials(
        cert_dir,
        &key_pem,
        &enrolled.cert_pem,
        &enrolled.ca_cert_pem,
        &creds,
    )?;
    Ok(creds)
}

/// Authenticated remote client communicating with a centralized `hey-computer`
/// server via mandatory-mTLS HTTPS REST and multiplexed WSS.
#[derive(Clone)]
pub struct RemoteClient {
    api_base: String,
    ws_url: String,
    cert_dir: PathBuf,
    server_ca_cert: Option<PathBuf>,
    http: reqwest::Client,
    tls_config: Arc<rustls::ClientConfig>,
    link_timing: LinkTiming,
}

impl std::fmt::Debug for RemoteClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RemoteClient")
            .field("api_base", &self.api_base)
            .field("cert_dir", &self.cert_dir)
            .finish_non_exhaustive()
    }
}

impl RemoteClient {
    /// Build a [`RemoteClient`] from `[client]` settings (with `HEY_COMPUTER_API_URL` override).
    pub fn from_config(config: &Config) -> Result<Self> {
        let api_url = effective_api_url(config);
        if api_url.is_empty() {
            bail!("remote client requires [client].api_url or HEY_COMPUTER_API_URL");
        }
        let state_dir = config.state_dir()?;
        let cert_dir = config.client.effective_cert_dir(&state_dir);
        Self::new(&api_url, &cert_dir, config.client.server_ca_cert.as_deref())
    }

    /// Build a [`RemoteClient`] from explicit API URL, cert directory, and optional CA cert.
    pub fn new(api_url: &str, cert_dir: &Path, server_ca_cert: Option<&Path>) -> Result<Self> {
        let api_base = normalize_base_url(api_url)?;
        let ws_url = derive_ws_url(&api_base)?;

        let cert_path = cert_dir.join(CLIENT_CERT_FILE);
        let key_path = cert_dir.join(CLIENT_KEY_FILE);
        if !cert_path.exists() || !key_path.exists() {
            bail!(
                "missing client mTLS credentials in {} — run `hey-computer enroll` first",
                cert_dir.display()
            );
        }
        let client_cert_pem = fs::read_to_string(&cert_path)
            .with_context(|| format!("reading {}", cert_path.display()))?;
        let client_key_pem = fs::read_to_string(&key_path)
            .with_context(|| format!("reading {}", key_path.display()))?;
        let ca_path = server_ca_cert.map(Path::to_path_buf).filter(|p| p.exists());

        let tls_config = build_client_tls_config(
            ca_path.as_deref(),
            Some(&client_cert_pem),
            Some(&client_key_pem),
        )?;
        let http = reqwest::Client::builder()
            .use_preconfigured_tls((*tls_config).clone())
            .connect_timeout(REMOTE_CONNECT_TIMEOUT)
            .timeout(REMOTE_HTTP_TIMEOUT)
            .build()
            .context("building mTLS HTTP client")?;

        Ok(Self {
            api_base,
            ws_url,
            cert_dir: cert_dir.to_path_buf(),
            server_ca_cert: server_ca_cert.map(Path::to_path_buf),
            http,
            tls_config,
            link_timing: LinkTiming::default(),
        })
    }

    /// Give up on a silent server sooner (for deterministic tests).
    #[doc(hidden)]
    pub fn with_link_timing(mut self, timing: LinkTiming) -> Self {
        self.link_timing = timing;
        self
    }

    pub fn api_base(&self) -> &str {
        &self.api_base
    }

    pub fn ws_url(&self) -> &str {
        &self.ws_url
    }

    /// Derive the mandatory-mTLS interactive PTY WebSocket URL
    /// (`wss://<api>/v1/coding/{id}/pty?cols=..&rows=..`) for a managed coding session.
    pub fn coding_pty_ws_url(&self, session_id: &str, cols: u16, rows: u16) -> Result<String> {
        crate::coding::validate_managed_session_id(session_id)?;
        let (c, r) = crate::coding::pty::clamp_pty_size(cols, rows);
        let mut url = Url::parse(&self.api_base)
            .with_context(|| format!("invalid API URL `{}`", self.api_base))?;
        let ws_scheme = match url.scheme() {
            "https" => "wss",
            "http" => "ws",
            other => bail!("unsupported API URL scheme `{other}`"),
        };
        url.set_scheme(ws_scheme)
            .map_err(|_| anyhow::anyhow!("cannot convert API URL scheme to {ws_scheme}"))?;
        let base_path = url.path().trim_end_matches('/');
        url.set_path(&format!("{base_path}/v1/coding/{session_id}/pty"));
        url.set_query(Some(&format!("cols={c}&rows={r}")));
        Ok(url.to_string())
    }

    pub fn tls_config(&self) -> Arc<rustls::ClientConfig> {
        Arc::clone(&self.tls_config)
    }

    pub fn cert_dir(&self) -> &Path {
        &self.cert_dir
    }

    /// Execute a single non-streaming RPC over `POST /v1/rpc`.
    pub async fn request(&self, req: &Request) -> Result<Reply> {
        let url = format!("{}/v1/rpc", self.api_base);
        let resp = self
            .http
            .post(&url)
            .json(req)
            .send()
            .await
            .with_context(|| format!("sending remote RPC to {url}"))?;
        let status = resp.status();
        if !status.is_success() {
            let body = resp.text().await.unwrap_or_default();
            bail!(
                "remote RPC failed ({status}): {}",
                extract_error_message(&body)
            );
        }
        resp.json::<Reply>()
            .await
            .context("decoding remote RPC reply")
    }

    /// Connect to `/v1/ws` over a stream that counts the server's signs of
    /// life (`liveness`). The host node and direct clients both use it.
    pub(crate) async fn connect_ws(&self) -> Result<(WsLink, Activity)> {
        let ws_req = self
            .ws_url
            .as_str()
            .into_client_request()
            .with_context(|| format!("building WebSocket request for {}", self.ws_url))?;
        let uri = ws_req.uri();
        let host = uri
            .host()
            .with_context(|| format!("no host in {}", self.ws_url))?
            .trim_matches(['[', ']'])
            .to_string();
        let default_port = if uri.scheme_str() == Some("ws") {
            80
        } else {
            443
        };
        let port = uri.port_u16().unwrap_or(default_port);
        let connect = async {
            let stream = Metered::new(TcpStream::connect((host.as_str(), port)).await?);
            let activity = stream.activity();
            let (ws, _) = tokio_tungstenite::client_async_tls_with_config(
                ws_req,
                stream,
                Some(ws_config()),
                Some(Connector::Rustls(self.tls_config())),
            )
            .await?;
            anyhow::Ok((ws, activity))
        };
        tokio::time::timeout(REMOTE_CONNECT_TIMEOUT, connect)
            .await
            .with_context(|| format!("timed out connecting WebSocket {}", self.ws_url))?
            .with_context(|| format!("connecting WebSocket {}", self.ws_url))
    }

    /// Open a WebSocket stream to `/v1/ws` and send one request frame.
    pub async fn send_stream(&self, req: &Request) -> Result<RemoteStream> {
        let (mut ws, activity) = self.connect_ws().await?;

        // Expect Hello frame first.
        match tokio::time::timeout(REMOTE_CONNECT_TIMEOUT, ws.next())
            .await
            .context("timed out waiting for server Hello frame")?
        {
            Some(Ok(WsMessage::Text(text))) => {
                let frame: WsServerFrame =
                    serde_json::from_str(&text).context("decoding server Hello frame")?;
                if !matches!(frame, WsServerFrame::Hello { .. }) {
                    bail!("unexpected initial WebSocket frame: {frame:?}");
                }
            }
            Some(Ok(other)) => bail!("unexpected initial WebSocket message: {other:?}"),
            Some(Err(e)) => return Err(e).context("reading server Hello frame"),
            None => bail!("server closed WebSocket before Hello frame"),
        }

        let req_id = Uuid::new_v4().to_string();
        let frame = WsClientFrame::Request {
            req_id: req_id.clone(),
            request: Box::new(req.clone()),
        };
        let encoded = serde_json::to_string(&frame).context("encoding WebSocket request frame")?;
        let mut watch = Watch::new(activity, self.link_timing);
        send_watched(&mut ws, WsMessage::Text(encoded.into()), &mut watch)
            .await
            .map_err(|e| match e {
                SendError::Silent => anyhow::anyhow!(LOST_CONNECTION),
                SendError::Failed(e) => {
                    anyhow::Error::new(e).context("sending WebSocket request frame")
                }
            })?;

        Ok(RemoteStream {
            ws,
            watch,
            req_id,
            done: false,
        })
    }

    /// Fetch this device's server-side registration record (`GET /v1/whoami`).
    pub async fn whoami(&self) -> Result<DeviceRecord> {
        let url = format!("{}/v1/whoami", self.api_base);
        let resp = self
            .http
            .get(&url)
            .send()
            .await
            .with_context(|| format!("GET {url}"))?;
        if !resp.status().is_success() {
            let status = resp.status();
            let body = resp.text().await.unwrap_or_default();
            bail!("whoami failed ({status}): {}", extract_error_message(&body));
        }
        resp.json().await.context("decoding whoami response")
    }

    /// Rotate this device's client certificate over its active mTLS session.
    pub async fn renew_cert(&self) -> Result<EnrolledCredentials> {
        let (key_pem, csr_pem) = generate_client_csr("client")?;
        let url = format!("{}/v1/cert/renew", self.api_base);
        let resp = self
            .http
            .post(&url)
            .json(&serde_json::json!({ "csr_pem": csr_pem }))
            .send()
            .await
            .with_context(|| format!("POST {url}"))?;
        if !resp.status().is_success() {
            let status = resp.status();
            let body = resp.text().await.unwrap_or_default();
            bail!(
                "certificate renewal failed ({status}): {}",
                extract_error_message(&body)
            );
        }
        let renewed: EnrollApiResponse = resp
            .json()
            .await
            .context("decoding certificate renewal response")?;
        let creds = EnrolledCredentials {
            device_id: renewed.device_id,
            ca_fingerprint: renewed.ca_fingerprint,
            expires_at_ms: renewed.expires_at_ms,
        };
        persist_credentials(
            &self.cert_dir,
            &key_pem,
            &renewed.cert_pem,
            &renewed.ca_cert_pem,
            &creds,
        )?;
        let _ = &self.server_ca_cert;
        Ok(creds)
    }
}

/// Active remote WebSocket stream bound to one `req_id`.
pub struct RemoteStream {
    ws: WsLink,
    watch: Watch,
    req_id: String,
    done: bool,
}

impl RemoteStream {
    /// Read the next [`Reply`] frame for this request. `timeout` runs until
    /// the reply is there, whatever else arrives before it.
    pub async fn next(&mut self, timeout: Option<Duration>) -> Result<Reply> {
        if self.done {
            bail!("remote stream already closed");
        }
        match timeout {
            Some(t) => tokio::time::timeout(t, self.next_reply())
                .await
                .with_context(|| format!("the remote server did not answer within {t:?}"))?,
            None => self.next_reply().await,
        }
    }

    /// A turn can say nothing for minutes, and a server that is gone says
    /// nothing either. The pings tell them apart.
    async fn next_reply(&mut self) -> Result<Reply> {
        loop {
            let maybe_msg = tokio::select! {
                msg = self.ws.next() => msg,
                pulse = self.watch.tick() => {
                    match pulse {
                        Pulse::Ping => self.send(WsMessage::Ping(Vec::new().into())).await?,
                        Pulse::Silent => return Err(self.lost()),
                    }
                    continue;
                }
            };
            let msg = match maybe_msg {
                Some(Ok(m)) => m,
                Some(Err(e)) => return Err(e).context("reading remote WebSocket frame"),
                None => {
                    self.done = true;
                    bail!("remote server closed the WebSocket connection");
                }
            };
            match msg {
                WsMessage::Text(text) => {
                    let frame: WsServerFrame =
                        serde_json::from_str(&text).context("decoding remote WebSocket frame")?;
                    match frame {
                        WsServerFrame::Reply { req_id, reply } if req_id == self.req_id => {
                            return Ok(*reply);
                        }
                        WsServerFrame::Done { req_id } if req_id == self.req_id => {
                            self.done = true;
                            bail!("remote server finished stream without a further reply");
                        }
                        WsServerFrame::Error { req_id, message }
                            if req_id.is_none()
                                || req_id.as_deref() == Some(self.req_id.as_str()) =>
                        {
                            self.done = true;
                            return Ok(Reply::Error { message });
                        }
                        WsServerFrame::Pong { .. } | WsServerFrame::Hello { .. } => continue,
                        _ => continue,
                    }
                }
                WsMessage::Ping(payload) => {
                    self.send(WsMessage::Pong(payload)).await?;
                }
                WsMessage::Pong(_) => continue,
                WsMessage::Close(_) => {
                    self.done = true;
                    bail!("remote server closed the WebSocket connection");
                }
                WsMessage::Binary(_) | WsMessage::Frame(_) => continue,
            }
        }
    }

    async fn send(&mut self, message: WsMessage) -> Result<()> {
        match send_watched(&mut self.ws, message, &mut self.watch).await {
            Err(SendError::Silent) => Err(self.lost()),
            // The next read says what became of the connection, after the
            // replies that had still arrived.
            Ok(()) | Err(SendError::Failed(_)) => Ok(()),
        }
    }

    fn lost(&mut self) -> anyhow::Error {
        self.done = true;
        anyhow::anyhow!(LOST_CONNECTION)
    }
}

/// Unified client transport targeting either a local Unix daemon socket, a
/// Host Node local compatibility proxy socket, or a remote mTLS HTTPS/WSS server.
#[derive(Clone, Debug)]
pub enum Transport {
    LocalSocket(PathBuf),
    /// Local compatibility Unix socket exposed by `hey-computer node`, which
    /// proxies all RPCs over mTLS WSS to the centralized remote server.
    /// Unlike `LocalSocket`, authoritative state lives remotely (`is_remote() == true`),
    /// so callers must never fall back to a stale local `<state_dir>/history.db`.
    NodeProxySocket(PathBuf),
    Remote(Arc<RemoteClient>),
}

/// Unified streaming handle returned by [`Transport::send`],
/// [`Transport::ask_request`], and [`Transport::attach_request`].
pub enum TransportStream {
    Local(ipc::Client),
    Remote(Box<RemoteStream>),
}

impl TransportStream {
    pub async fn next(&mut self, timeout: Option<Duration>) -> Result<Reply> {
        match self {
            Self::Local(client) => client.next(timeout).await,
            Self::Remote(stream) => stream.next(timeout).await,
        }
    }
}

fn resolve_node_compat_socket(config: &Config) -> Result<PathBuf> {
    if std::env::var_os("HEY_COMPUTER_SOCKET").is_some_and(|v| !v.is_empty()) {
        return ipc::socket_path(None);
    }
    if !config.node.socket.as_os_str().is_empty() {
        return Ok(config.node.socket.clone());
    }
    ipc::socket_path(None)
}

impl Transport {
    /// Resolve the transport for CLI or viewer calls:
    /// - Explicit `--socket` (unless `--remote`) uses `NodeProxySocket` when
    ///   remote/Host Node mode is configured, else `LocalSocket`.
    /// - When `[client].api_url`, `$HEY_COMPUTER_API_URL`, or `[node].enabled`
    ///   is configured: uses `NodeProxySocket` if `!force_remote && prefer_local_socket`
    ///   and the compat socket is connectable, else connects directly via mTLS `Remote`.
    /// - Otherwise falls back to standalone `LocalSocket`.
    pub fn resolve(
        config: &Config,
        explicit_socket: Option<&Path>,
        force_remote: bool,
    ) -> Result<Self> {
        let api_url = effective_api_url(config);
        let remote_configured = !api_url.is_empty() || config.node.enabled;
        if let Some(sock) = explicit_socket
            && !force_remote
        {
            return Ok(if remote_configured {
                Self::NodeProxySocket(sock.to_path_buf())
            } else {
                Self::LocalSocket(sock.to_path_buf())
            });
        }
        if remote_configured {
            if !force_remote && let Some(node) = Self::through_node(config) {
                return Ok(node);
            }
            if !api_url.is_empty() {
                return Ok(Self::Remote(Arc::new(RemoteClient::from_config(config)?)));
            }
            return Ok(Self::NodeProxySocket(resolve_node_compat_socket(config)?));
        }
        if force_remote {
            bail!("--remote requires [client].api_url or HEY_COMPUTER_API_URL");
        }
        Ok(Self::LocalSocket(ipc::socket_path(None)?))
    }

    /// The way through this machine's host node, if it listens.
    ///
    /// Whoever keeps a transport has to ask again before each request: the node may have started
    /// later. A direct connection carries the certificate of the node, so the server takes it for
    /// the node come back and drops the other one, and the node does the same to it in return.
    pub fn through_node(config: &Config) -> Option<Self> {
        if !config.client.prefer_local_socket {
            return None;
        }
        let sock = resolve_node_compat_socket(config).ok()?;
        std::os::unix::net::UnixStream::connect(&sock).ok()?;
        Some(Self::NodeProxySocket(sock))
    }

    /// Returns `true` whenever authoritative state lives on a remote server
    /// (both direct mTLS `Remote` and Host Node `NodeProxySocket`).
    pub fn is_remote(&self) -> bool {
        matches!(self, Self::Remote(_) | Self::NodeProxySocket(_))
    }

    /// Returns `true` only for direct HTTPS/WSS connections (not routed through
    /// the local Host Node compatibility proxy, which enriches `OriginContext`
    /// and attachments itself).
    pub fn is_direct_remote(&self) -> bool {
        matches!(self, Self::Remote(_))
    }

    pub fn local_socket(&self) -> Option<&Path> {
        match self {
            Self::LocalSocket(p) | Self::NodeProxySocket(p) => Some(p.as_path()),
            Self::Remote(_) => None,
        }
    }

    /// Execute a single request/reply RPC.
    pub async fn request(&self, req: &Request) -> Result<Reply> {
        match self {
            Self::LocalSocket(path) | Self::NodeProxySocket(path) => ipc::request(path, req).await,
            Self::Remote(remote) => remote.request(req).await,
        }
    }

    /// Send a request and return a live streaming reply handle.
    pub async fn send(&self, req: &Request) -> Result<TransportStream> {
        match self {
            Self::LocalSocket(path) | Self::NodeProxySocket(path) => {
                Ok(TransportStream::Local(ipc::Client::send(path, req).await?))
            }
            Self::Remote(remote) => Ok(TransportStream::Remote(Box::new(
                remote.send_stream(req).await?,
            ))),
        }
    }

    /// Submit `Request::Ask` and wait for `Reply::Accepted`. An error is [`ipc::Unanswered`] if the
    /// daemon may have the request all the same.
    pub async fn ask_request(&self, req: &Request) -> Result<(u64, TransportStream)> {
        self.ask_request_within(req, Duration::from_secs(10)).await
    }

    /// [`Self::ask_request`] for a caller that waits longer or shorter for the reply.
    pub async fn ask_request_within(
        &self,
        req: &Request,
        limit: Duration,
    ) -> Result<(u64, TransportStream)> {
        let mut stream = self.send(req).await?;
        let reply = stream
            .next(Some(limit))
            .await
            .map_err(|err| ipc::Unanswered(format!("{err:#}")))?;
        match reply {
            Reply::Accepted { id } => Ok((id, stream)),
            Reply::Error { message } if message == crate::node::LOST_IN_FLIGHT => {
                Err(ipc::Unanswered(message).into())
            }
            Reply::Error { message } => bail!("{message}"),
            other => bail!("unexpected reply: {other:?}"),
        }
    }

    /// Attach a streaming observer to a live conversation.
    pub async fn attach_request(&self, conversation_id: u64) -> Result<(Reply, TransportStream)> {
        let mut stream = self.send(&Request::Attach { conversation_id }).await?;
        match stream.next(Some(Duration::from_secs(10))).await? {
            snap @ Reply::ThreadSnapshot { .. } => Ok((snap, stream)),
            Reply::Error { message } => bail!("{message}"),
            other => bail!("unexpected reply: {other:?}"),
        }
    }
}

/// Build an [`OriginContext`] describing this client host for remote requests.
pub fn build_origin_context(config: &Config, ambient_context: Option<String>) -> OriginContext {
    let host = if !config.client.host_name.trim().is_empty() {
        Some(config.client.host_name.trim().to_string())
    } else {
        os_hostname()
    };
    let location = (!config.client.location.trim().is_empty())
        .then(|| config.client.location.trim().to_string());
    OriginContext {
        device_id: None,
        host,
        platform: Some(std::env::consts::OS.to_string()),
        location,
        ambient_context,
    }
}

pub fn effective_api_url_from_client(client: &crate::config::ClientConfig) -> String {
    if let Ok(env_url) = std::env::var("HEY_COMPUTER_API_URL") {
        let trimmed = env_url.trim();
        if !trimmed.is_empty() {
            return trimmed.to_string();
        }
    }
    client.api_url.trim().to_string()
}

pub fn effective_api_url(config: &Config) -> String {
    effective_api_url_from_client(&config.client)
}

pub(crate) fn normalize_base_url(raw: &str) -> Result<String> {
    let trimmed = raw.trim().trim_end_matches('/');
    let parsed = Url::parse(trimmed).with_context(|| format!("invalid URL `{raw}`"))?;
    match parsed.scheme() {
        "https" => {}
        "http" if matches!(parsed.host_str(), Some("localhost" | "127.0.0.1" | "::1")) => {}
        other => bail!("URL must use https (http only allowed for loopback), got `{other}`"),
    }
    Ok(trimmed.to_string())
}

pub(crate) fn derive_ws_url(api_base: &str) -> Result<String> {
    let mut url = Url::parse(api_base).with_context(|| format!("invalid API URL `{api_base}`"))?;
    let ws_scheme = match url.scheme() {
        "https" => "wss",
        "http" => "ws",
        other => bail!("unsupported API URL scheme `{other}`"),
    };
    url.set_scheme(ws_scheme)
        .map_err(|_| anyhow::anyhow!("cannot convert API URL scheme to {ws_scheme}"))?;
    let path = url.path().trim_end_matches('/');
    url.set_path(&format!("{path}/v1/ws"));
    Ok(url.to_string())
}

pub(crate) fn build_client_tls_config(
    extra_ca_path: Option<&Path>,
    client_cert_pem: Option<&str>,
    client_key_pem: Option<&str>,
) -> Result<Arc<rustls::ClientConfig>> {
    ca::ensure_rustls_crypto_provider();
    let mut roots = RootCertStore::empty();
    roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    if let Some(ca_path) = extra_ca_path {
        let pem = fs::read_to_string(ca_path)
            .with_context(|| format!("reading CA certificate {}", ca_path.display()))?;
        let mut reader = BufReader::new(pem.as_bytes());
        for cert in rustls_pemfile::certs(&mut reader) {
            roots
                .add(cert.with_context(|| format!("parsing cert in {}", ca_path.display()))?)
                .with_context(|| format!("adding cert from {} to root store", ca_path.display()))?;
        }
    }

    #[allow(deprecated)]
    let builder = rustls::ClientConfig::builder_with_protocol_versions(&[&rustls::version::TLS13])
        .with_root_certificates(roots);

    let cfg = match (client_cert_pem, client_key_pem) {
        (Some(cert_pem), Some(key_pem)) => {
            let mut cr = BufReader::new(cert_pem.as_bytes());
            let certs: Vec<CertificateDer<'static>> = rustls_pemfile::certs(&mut cr)
                .collect::<std::result::Result<Vec<_>, _>>()
                .context("parsing client certificate PEM")?;
            let mut kr = BufReader::new(key_pem.as_bytes());
            let key: PrivateKeyDer<'static> = rustls_pemfile::private_key(&mut kr)
                .context("parsing client private key PEM")?
                .context("client key PEM contains no private key")?;
            builder
                .with_client_auth_cert(certs, key)
                .context("configuring client mTLS certificate")?
        }
        _ => builder.with_no_client_auth(),
    };
    Ok(Arc::new(cfg))
}

pub(crate) fn load_enrolled_credentials(cert_dir: &Path) -> Result<EnrolledCredentials> {
    let path = cert_dir.join(DEVICE_META_FILE);
    let data = fs::read(&path).with_context(|| format!("reading {}", path.display()))?;
    serde_json::from_slice(&data).with_context(|| format!("parsing {}", path.display()))
}

pub(crate) fn persist_credentials(
    cert_dir: &Path,
    key_pem: &str,
    cert_pem: &str,
    ca_cert_pem: &str,
    creds: &EnrolledCredentials,
) -> Result<()> {
    fs::create_dir_all(cert_dir).with_context(|| format!("creating {}", cert_dir.display()))?;
    fs::set_permissions(cert_dir, fs::Permissions::from_mode(0o700))
        .with_context(|| format!("setting 0700 on {}", cert_dir.display()))?;

    atomic_write(&cert_dir.join(CLIENT_KEY_FILE), key_pem.as_bytes(), 0o600)?;
    atomic_write(&cert_dir.join(CLIENT_CERT_FILE), cert_pem.as_bytes(), 0o644)?;
    atomic_write(&cert_dir.join(CA_CERT_FILE), ca_cert_pem.as_bytes(), 0o644)?;
    let meta = serde_json::to_vec_pretty(creds).context("serializing device.json")?;
    atomic_write(&cert_dir.join(DEVICE_META_FILE), &meta, 0o600)?;
    Ok(())
}

fn atomic_write(path: &Path, data: &[u8], mode: u32) -> Result<()> {
    let parent = path.parent().context("path has no parent directory")?;
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("client-file");
    let tmp = parent.join(format!(".{name}.tmp-{}", std::process::id()));
    let mut file = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(mode)
        .open(&tmp)
        .with_context(|| format!("creating {}", tmp.display()))?;
    file.write_all(data)
        .with_context(|| format!("writing {}", tmp.display()))?;
    file.sync_all()
        .with_context(|| format!("fsyncing {}", tmp.display()))?;
    drop(file);
    fs::set_permissions(&tmp, fs::Permissions::from_mode(mode))
        .with_context(|| format!("chmod {mode:o} {}", tmp.display()))?;
    fs::rename(&tmp, path)
        .with_context(|| format!("renaming {} to {}", tmp.display(), path.display()))?;
    Ok(())
}

fn extract_error_message(body: &str) -> String {
    if let Ok(v) = serde_json::from_str::<serde_json::Value>(body)
        && let Some(msg) = v.get("message").and_then(serde_json::Value::as_str)
    {
        return msg.to_string();
    }
    body.trim().chars().take(240).collect()
}

pub(crate) fn os_hostname() -> Option<String> {
    let mut buf = [0u8; 256];
    // SAFETY: valid writable buffer and exact length passed to POSIX gethostname.
    let rc = unsafe { libc::gethostname(buf.as_mut_ptr() as *mut libc::c_char, buf.len()) };
    if rc != 0 {
        return None;
    }
    let nul = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
    let s = std::str::from_utf8(&buf[..nul]).ok()?.trim();
    (!s.is_empty()).then(|| s.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn derives_ws_urls_and_builds_origin_context() {
        assert_eq!(
            derive_ws_url("https://api.hc.example.com").unwrap(),
            "wss://api.hc.example.com/v1/ws"
        );
        assert_eq!(
            derive_ws_url("http://127.0.0.1:8443").unwrap(),
            "ws://127.0.0.1:8443/v1/ws"
        );

        let mut cfg = Config::default();
        cfg.client.host_name = "my-laptop".to_string();
        cfg.client.location = "office".to_string();
        let origin = build_origin_context(&cfg, Some("active_window_title: editor".to_string()));
        assert_eq!(origin.host.as_deref(), Some("my-laptop"));
        assert_eq!(origin.platform.as_deref(), Some(std::env::consts::OS));
        assert_eq!(origin.location.as_deref(), Some("office"));
        assert_eq!(
            origin.ambient_context.as_deref(),
            Some("active_window_title: editor")
        );
    }

    #[test]
    fn persists_credentials_with_strict_modes() {
        let dir = std::env::temp_dir().join(format!(
            "hc-transport-creds-{}-{}",
            std::process::id(),
            rand::random::<u32>()
        ));
        let _ = fs::remove_dir_all(&dir);
        let creds = EnrolledCredentials {
            device_id: "dev-1".to_string(),
            ca_fingerprint: "abcd".to_string(),
            expires_at_ms: 123_456,
        };
        persist_credentials(&dir, "KEY", "CERT", "CA", &creds).unwrap();
        assert_eq!(
            fs::metadata(&dir).unwrap().permissions().mode() & 0o777,
            0o700
        );
        assert_eq!(
            fs::metadata(dir.join(CLIENT_KEY_FILE))
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o600
        );
        assert_eq!(
            fs::metadata(dir.join(DEVICE_META_FILE))
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o600
        );
        let loaded: EnrolledCredentials =
            serde_json::from_slice(&fs::read(dir.join(DEVICE_META_FILE)).unwrap()).unwrap();
        assert_eq!(loaded, creds);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn resolve_returns_node_proxy_socket_when_compat_socket_is_live() {
        let dir = std::env::temp_dir().join(format!(
            "hc-transport-proxy-{}-{}",
            std::process::id(),
            rand::random::<u32>()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let sock = dir.join("node-compat.sock");
        let _listener = std::os::unix::net::UnixListener::bind(&sock).unwrap();

        let mut cfg = Config::default();
        cfg.client.api_url = "https://api.hc.example.com".to_string();
        cfg.client.prefer_local_socket = true;
        cfg.node.enabled = true;
        cfg.node.socket = sock.clone();

        let resolved = Transport::resolve(&cfg, None, false).unwrap();
        assert!(matches!(resolved, Transport::NodeProxySocket(ref p) if p == &sock));
        assert!(resolved.is_remote());
        assert!(!resolved.is_direct_remote());
        assert_eq!(resolved.local_socket(), Some(sock.as_path()));

        // Explicit --socket in remote mode also resolves as NodeProxySocket.
        let explicit = Transport::resolve(&cfg, Some(&sock), false).unwrap();
        assert!(matches!(explicit, Transport::NodeProxySocket(ref p) if p == &sock));
        assert!(explicit.is_remote());

        // Standalone config with explicit --socket stays LocalSocket.
        let standalone_cfg = Config::default();
        let standalone = Transport::resolve(&standalone_cfg, Some(&sock), false).unwrap();
        assert!(matches!(standalone, Transport::LocalSocket(ref p) if p == &sock));
        assert!(!standalone.is_remote());

        let _ = fs::remove_dir_all(&dir);
    }
}
