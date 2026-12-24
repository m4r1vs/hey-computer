//! Central server mode (`daemon` with `[server].enabled`): `spawn` starts the
//! listeners next to the daemon's Unix socket; they share `DaemonServices`
//! with it, and requests the API accepts go through the same
//! `daemon::dispatch_request` as the socket's, as `CallerTrust::MtlsDevice`.
//!
//! - Device API (`server.api_listen`, `http::api_router`): mandatory mTLS with
//!   client certificates from the private CA (`ca`), checked per handler by
//!   `auth::authenticate_mtls_request`, either on the TLS session or, behind a
//!   loopback reverse proxy, from its client-certificate headers. Serves
//!   `/v1/rpc`, `/v1/rpc/ndjson`, the device WebSocket `/v1/ws` (`ws`, host
//!   nodes in `nodes`, the tasks given to their agents in `host_agent`), the
//!   sandbox terminal `/v1/coding/{id}/pty` (`pty_ws`), `/v1/cert/renew` and
//!   `/v1/whoami`. Both ways to listen count the bytes of each connection
//!   (`liveness::Metered`), so that `ws` can tell a silent host node.
//! - Dashboard (`server.dashboard_listen`, `http::dashboard_router`): passkey
//!   (WebAuthn) login with a session cookie, Origin + CSRF checks and step-up
//!   (`auth`), serving the embedded Svelte connections hub (`assets`), device
//!   and audit endpoints, integration health (`health`), pairing and logins
//!   (`pairing`), OAuth flows (`oauth`, outbound endpoints checked by `ssrf`),
//!   and the token-gated `POST /api/v1/enroll`. It has no path to the agent.
//! - Sandbox caller socket (`coding.sandbox.caller_socket`, `caller_auth`):
//!   per-session bearer tokens for coding sandboxes calling back.
//!
//! `routing` decides which host node receives a presentation (unrelated to
//! the crate's profile `routing`); `openapi` generates `docs/openapi.json`.
//!
//! The `SEC-n` ids in comments and tests across the crate name these
//! requirements:
//!
//! - `SEC-1`: nothing on the device API without a valid, unrevoked client
//!   certificate from the private CA.
//! - `SEC-2`: the dashboard needs a passkey session; OAuth callbacks need the
//!   session, a single-use `state`, PKCE and a 5 minute limit; enrolling and
//!   revoking devices need a fresh step-up.
//! - `SEC-3`: only 443 is public; SSH is not (a deployment matter).
//! - `SEC-4`: automated and restricted turns cannot reach a host node's
//!   `exec`, files, desktop mutations or local coding start. Checked on the server
//!   and again on the node.
//! - `SEC-5`: a host node refuses `sudo` and its kind whatever the configured
//!   deny list says, and audits metadata only, on both sides.
//! - `SEC-6`: a sandbox reaches the VPN Git host and nothing else on the VPN.
//! - `SEC-7`: a sandbox cannot see the server's state, secrets, user homes or
//!   other sandboxes; its caller token cannot reach `exec` or admin requests.
//! - `SEC-8`: the API-key agent has no keyring, and neither agent nor sandbox
//!   can read the raw API key.
//! - `SEC-9`: the messenger bridge stays read-only, also while pairing.
//! - `SEC-10`: no token, key, cookie, prompt or answer text, memory content or
//!   payload in the Nix store, the logs or `audit_log`.
//!
//! Other ids in older comments (`AC-n`, `B2-1`, `C2-3`) name acceptance
//! criteria and work items of design documents that now exist only in the git
//! history.

pub mod assets;
pub mod auth;
pub mod ca;
pub mod caller_auth;
pub mod health;
pub mod host_agent;
pub mod http;
pub mod nodes;
pub mod oauth;
pub mod openapi;
pub mod pairing;
pub mod pty_ws;
pub mod routing;
pub mod ssrf;
pub mod ws;

use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;

use anyhow::{Context, Result};
use axum::extract::ConnectInfo;
use axum::extract::connect_info::Connected;
use axum::serve::IncomingStream;
use hyper_util::rt::{TokioExecutor, TokioIo};
use hyper_util::server::conn::auto::Builder as HyperAutoBuilder;
use hyper_util::service::TowerToHyperService;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::watch;
use tokio_rustls::TlsAcceptor;
use tower::Service;

use crate::daemon::DaemonServices;
use crate::liveness::{Activity, Metered};
use crate::server::auth::{PeerClientCertDer, RateLimiter, WebAuthnState};
use crate::server::ca::PrivateCa;
use crate::server::http::{ApiState, DashboardState, api_router, dashboard_router};

/// Ephemeral/configured addresses reported once server listeners are bound.
#[derive(Clone)]
pub struct ServerHandles {
    pub api_addr: Option<SocketAddr>,
    pub dashboard_addr: Option<SocketAddr>,
    pub caller_socket: Option<PathBuf>,
    pub ca: Arc<PrivateCa>,
    nodes: Arc<nodes::NodeRegistry>,
    caller_tokens: Arc<caller_auth::CallerTokenRegistry>,
    oauth: Arc<oauth::PendingOAuthStore>,
    pairing: Arc<pairing::PairingManager>,
    health_cache: Arc<health::HealthCache>,
    host_agents: Arc<host_agent::HostAgentManager>,
    conductor: crate::conductor::Handle,
}

impl std::fmt::Debug for ServerHandles {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ServerHandles")
            .field("api_addr", &self.api_addr)
            .field("dashboard_addr", &self.dashboard_addr)
            .field("caller_socket", &self.caller_socket)
            .finish_non_exhaustive()
    }
}

impl ServerHandles {
    /// Access the live server-side [`nodes::NodeRegistry`] for integration tests.
    #[doc(hidden)]
    pub fn node_registry(&self) -> Arc<nodes::NodeRegistry> {
        Arc::clone(&self.nodes)
    }

    /// Access the live server-side [`caller_auth::CallerTokenRegistry`].
    pub fn caller_tokens(&self) -> Arc<caller_auth::CallerTokenRegistry> {
        Arc::clone(&self.caller_tokens)
    }

    /// Access the pending OAuth state store for deterministic expiration tests.
    #[doc(hidden)]
    pub fn oauth_store(&self) -> Arc<oauth::PendingOAuthStore> {
        Arc::clone(&self.oauth)
    }

    /// Access the pairing manager for deterministic timeout tests.
    #[doc(hidden)]
    pub fn pairing_manager(&self) -> Arc<pairing::PairingManager> {
        Arc::clone(&self.pairing)
    }

    /// Access the integration health cache for deterministic integration tests.
    #[doc(hidden)]
    pub fn health_cache(&self) -> Arc<health::HealthCache> {
        Arc::clone(&self.health_cache)
    }

    /// Access the owner of the `host_ask` tasks, for tests that shorten its
    /// durations.
    #[doc(hidden)]
    pub fn host_agents(&self) -> Arc<host_agent::HostAgentManager> {
        Arc::clone(&self.host_agents)
    }

    /// For tests of the stage of the `hosts` argument comparison that is not
    /// in force.
    #[doc(hidden)]
    pub fn set_hosts_argument_check(&self, check: crate::conductor::HostsArgumentCheck) {
        self.conductor.set_hosts_argument_check(check);
    }
}

/// Bind and spawn the configured HTTPS/WSS API and dashboard listeners.
/// Returns bound addresses immediately so callers and tests never need to poll.
pub(crate) async fn spawn(
    svc: DaemonServices,
    shutdown: watch::Receiver<bool>,
) -> Result<(ServerHandles, tokio::task::JoinHandle<()>)> {
    let cfg = &svc.config.server;
    let ca = svc.get_or_init_ca().await?;

    let mut tasks = tokio::task::JoinSet::new();
    let mut api_addr = None;
    let mut dashboard_addr = None;
    let mut caller_socket = None;

    let api_listen = cfg.api_listen.trim();
    if !api_listen.is_empty() {
        let listener = TcpListener::bind(api_listen)
            .await
            .with_context(|| format!("binding server.api_listen `{api_listen}`"))?;
        let local_addr = listener.local_addr()?;
        api_addr = Some(local_addr);
        let router = api_router(ApiState {
            svc: svc.clone(),
            ca: Arc::clone(&ca),
        });
        if let (Some(cert_path), Some(key_path)) = (&cfg.api_tls_cert, &cfg.api_tls_key) {
            let tls_cfg = ca.build_mtls_server_config(cert_path, key_path)?;
            let acceptor = TlsAcceptor::from(tls_cfg);
            let sd = shutdown.clone();
            tracing::info!(addr = %local_addr, "API server listening (TLS 1.3 mandatory mTLS)");
            tasks.spawn(serve_tls(listener, acceptor, router, true, sd));
        } else {
            let sd = shutdown.clone();
            tracing::info!(addr = %local_addr, "API server listening (loopback proxy mTLS)");
            tasks.spawn(serve_plain(listener, router, sd));
        }
    }

    let dash_listen = cfg.dashboard_listen.trim();
    if !dash_listen.is_empty() {
        let webauthn = Arc::new(WebAuthnState::new(
            &cfg.rp_id,
            &cfg.rp_origin,
            &cfg.rp_name,
        )?);
        let rate_limiter = Arc::new(RateLimiter::new(cfg.auth_rate_limit_per_min));
        let listener = TcpListener::bind(dash_listen)
            .await
            .with_context(|| format!("binding server.dashboard_listen `{dash_listen}`"))?;
        let local_addr = listener.local_addr()?;
        dashboard_addr = Some(local_addr);
        let router = dashboard_router(DashboardState {
            svc: svc.clone(),
            ca: Arc::clone(&ca),
            webauthn,
            rate_limiter,
        });
        if let (Some(cert_path), Some(key_path)) = (&cfg.dashboard_tls_cert, &cfg.dashboard_tls_key)
        {
            let tls_cfg = PrivateCa::build_tls_server_config(cert_path, key_path)?;
            let acceptor = TlsAcceptor::from(tls_cfg);
            let sd = shutdown.clone();
            tracing::info!(addr = %local_addr, "dashboard server listening (TLS 1.3)");
            tasks.spawn(serve_tls(listener, acceptor, router, false, sd));
        } else {
            let sd = shutdown.clone();
            tracing::info!(addr = %local_addr, "dashboard server listening (loopback proxy)");
            tasks.spawn(serve_plain(listener, router, sd));
        }
    }

    if svc.config.coding.sandbox.enabled {
        let sock_path = svc.config.coding.sandbox.caller_socket.clone();
        let (bound_path, caller_task) =
            caller_auth::spawn_caller_socket_server(sock_path, svc.clone(), shutdown.clone())
                .await?;
        caller_socket = Some(bound_path);
        tasks.spawn(async move {
            let _ = caller_task.await;
        });
    }

    let supervisor = tokio::spawn(async move {
        while let Some(res) = tasks.join_next().await {
            if let Err(e) = res {
                tracing::error!("server listener task panicked: {e}");
            }
        }
    });

    Ok((
        ServerHandles {
            api_addr,
            dashboard_addr,
            caller_socket,
            ca,
            nodes: Arc::clone(&svc.nodes),
            caller_tokens: Arc::clone(&svc.caller_tokens),
            oauth: Arc::clone(&svc.oauth),
            pairing: Arc::clone(&svc.pairing),
            health_cache: Arc::clone(&svc.health_cache),
            host_agents: Arc::clone(&svc.host_agents),
            conductor: svc.handle.clone(),
        },
        supervisor,
    ))
}

async fn wait_shutdown(rx: &mut watch::Receiver<bool>) {
    loop {
        if *rx.borrow() {
            return;
        }
        if rx.changed().await.is_err() {
            return;
        }
    }
}

/// A listener whose connections count their peer's signs of life.
struct MeteredListener(TcpListener);

impl axum::serve::Listener for MeteredListener {
    type Io = Metered<TcpStream>;
    type Addr = SocketAddr;

    async fn accept(&mut self) -> (Self::Io, Self::Addr) {
        // The one of axum, which logs and retries.
        let (stream, addr) = axum::serve::Listener::accept(&mut self.0).await;
        (Metered::new(stream), addr)
    }

    fn local_addr(&self) -> std::io::Result<Self::Addr> {
        self.0.local_addr()
    }
}

/// What a handler can know about the connection of its request.
#[derive(Clone)]
struct Connection {
    addr: SocketAddr,
    activity: Activity,
}

impl Connected<IncomingStream<'_, MeteredListener>> for Connection {
    fn connect_info(stream: IncomingStream<'_, MeteredListener>) -> Self {
        Self {
            addr: *stream.remote_addr(),
            activity: stream.io().activity(),
        }
    }
}

impl Connection {
    fn describe<B>(&self, req: &mut axum::http::Request<B>) {
        req.extensions_mut().insert(ConnectInfo(self.addr));
        req.extensions_mut().insert(self.activity.clone());
    }
}

async fn serve_plain(
    listener: TcpListener,
    router: axum::Router,
    mut shutdown: watch::Receiver<bool>,
) {
    let svc =
        router
            .layer(axum::middleware::map_request(
                |ConnectInfo(connection): ConnectInfo<Connection>,
                 mut req: axum::extract::Request| async move {
                    connection.describe(&mut req);
                    req
                },
            ))
            .into_make_service_with_connect_info::<Connection>();
    let result = axum::serve(MeteredListener(listener), svc)
        .with_graceful_shutdown(async move {
            wait_shutdown(&mut shutdown).await;
        })
        .await;
    if let Err(e) = result {
        tracing::error!("HTTP server exited with error: {e}");
    }
}

async fn serve_tls(
    listener: TcpListener,
    acceptor: TlsAcceptor,
    router: axum::Router,
    capture_client_cert: bool,
    mut shutdown: watch::Receiver<bool>,
) {
    let mut conns = tokio::task::JoinSet::new();
    loop {
        tokio::select! {
            accepted = listener.accept() => {
                let (tcp, peer_addr) = match accepted {
                    Ok(pair) => pair,
                    Err(e) => {
                        tracing::warn!("TLS accept failed: {e}");
                        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
                        continue;
                    }
                };
                let acceptor = acceptor.clone();
                let router = router.clone();
                conns.spawn(async move {
                    // Below TLS: a peer that sends anything at all is alive.
                    let tcp = Metered::new(tcp);
                    let connection = Connection {
                        addr: peer_addr,
                        activity: tcp.activity(),
                    };
                    let tls_stream = match acceptor.accept(tcp).await {
                        Ok(s) => s,
                        Err(e) => {
                            tracing::debug!(peer = %peer_addr, "TLS handshake rejected: {e}");
                            return;
                        }
                    };
                    let peer_cert_der = if capture_client_cert {
                        tls_stream
                            .get_ref()
                            .1
                            .peer_certificates()
                            .and_then(|certs| certs.first())
                            .map(|c| PeerClientCertDer(c.as_ref().to_vec()))
                    } else {
                        None
                    };
                    let svc = tower::service_fn(
                        move |req: axum::http::Request<hyper::body::Incoming>| {
                            let mut req = req.map(axum::body::Body::new);
                            connection.describe(&mut req);
                            if let Some(ref cert) = peer_cert_der {
                                req.extensions_mut().insert(cert.clone());
                            }
                            let mut r = router.clone();
                            async move { r.call(req).await }
                        },
                    );
                    let hyper_svc = TowerToHyperService::new(svc);
                    let io = TokioIo::new(tls_stream);
                    let builder = HyperAutoBuilder::new(TokioExecutor::new());
                    if let Err(e) = builder.serve_connection_with_upgrades(io, hyper_svc).await {
                        tracing::debug!(peer = %peer_addr, "TLS HTTP connection ended: {e}");
                    }
                });
            }
            _ = wait_shutdown(&mut shutdown) => break,
            Some(_) = conns.join_next(), if !conns.is_empty() => {}
        }
    }
    let _ = tokio::time::timeout(std::time::Duration::from_secs(2), async {
        while conns.join_next().await.is_some() {}
    })
    .await;
}
