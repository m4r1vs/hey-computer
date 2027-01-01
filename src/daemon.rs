//! The long-lived half: the socket, and the conductor behind it.
//!
//! The socket is bound before the agent directory is prepared, so a second
//! daemon started by mistake is refused without touching the first one's
//! files.
//!
//! Every `Request`, from every surface (the Unix socket, the server's API and
//! WebSocket, the sandbox caller socket), goes through `dispatch_request` with
//! the `CallerTrust` its surface established. `CallerTrust::SandboxCaller` is
//! a fail-closed allowlist at the top of `dispatch_request_inner`: an `Ask`
//! with forced fields and `CodingStatus` for its own session, nothing else.
//! Admin requests (enrollment tokens, revocation, passkey bootstrap) are
//! `is_admin_authorized`, which is the local socket only.
//!
//! A trust decision matches every `CallerTrust` variant by name
//! (`is_admin_authorized`, `actor_label`, `authorize_coding_request`): no
//! `_ =>` arm, so adding a variant makes the compiler list every place that
//! has to decide.
//!
//! `turns.asked_by_person` decides what a button of a card may do by itself
//! (`crate::widget`, automated turns). It is set where an `Ask` comes in, if
//! the caller `can_be_a_person` and nothing in the request says otherwise.
//! Whatever enters the turn later can only end it (`crate::conductor`).
//! One limit is known and left: `hey-computer ask` from the shell of
//! Computer's own agent comes over the local socket like a person's request
//! and counts as one. A mark in the request would not close that, since the
//! agent can leave it out. The effect is that a button on such a card sends
//! its text at once instead of putting it into the composer. The text is the
//! one the card shows, and a person has to press the button.
//!
//! A client that goes away cancels its turn when it was waiting for the
//! answer (`wait` without `stream`, or any `caller` request). An interactive
//! stream (the viewer) only detaches: the turn finishes and is presented in
//! the background.

use std::future::Future;
use std::os::unix::fs::{FileTypeExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use futures_util::future::BoxFuture;
use tokio::io::{AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::oneshot;

use crate::attachments;
use crate::coding::sandbox::{BwrapSandboxBackend, RunnerSocketSandboxBackend, SandboxBackend};
use crate::coding::{CodingCli, CodingManager, StartCodingSessionParams, StartRoutingContext};
use crate::conductor::{self, Handle, Sink};
use crate::config::{Config, SandboxBackendKind};
use crate::context::{ContextProvider, SystemContext};
use crate::keyring::{DbusKeyringWatcher, KeyringWatcher};
use crate::lines::{self, Line};
use crate::messenger::{self, MessengerHandle};
use crate::notify_filter::{
    self, EnrichmentResult, FilterDecision, IncomingNotification, NotificationFilter,
};
use crate::present::{self, Desktop, Presentation, Presenter};
use crate::protocol::{
    self, Actor, DraftAction, FailReason, InputSource, MAX_PROMPT_TEXT_BYTES, MAX_REQUEST_LINE,
    NotifyReleaseAction, Reply, Request,
};
use crate::scheduler::{self, SchedulerHandle};
use crate::store::{self, CheckpointClaim, DraftStatus, NewDraftCheckpoint, Store};
use crate::{environment, ipc};

/// A client gets this long to send its request line.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);
/// At shutdown, queued notifications get this long to be shown.
const PRESENT_GRACE: Duration = Duration::from_secs(5);
/// At shutdown, waiting clients get this long to be sent their outcome.
const REPLY_GRACE: Duration = Duration::from_secs(1);

/// Run the daemon with the desktop presenter until SIGTERM or SIGINT.
pub async fn run(config: Config, socket: &Path) -> Result<()> {
    let answers = ipc::runtime_dir()?.join("hey-computer");
    let desktop = Desktop::spawn_with_socket(&config.present, answers, Some(socket.to_path_buf()));
    let presenter: Arc<dyn Presenter> = desktop.clone();
    let result = serve(config, socket, presenter, termination()).await;
    // The last popup replaces "Thinking…"; without it that one would stay up
    // until it expires.
    if tokio::time::timeout(PRESENT_GRACE, desktop.finish())
        .await
        .is_err()
    {
        tracing::warn!("gave up on the last notifications after {PRESENT_GRACE:?}");
    }
    result
}

/// Serve on `socket` until `shutdown` completes.
pub async fn serve(
    config: Config,
    socket: &Path,
    presenter: Arc<dyn Presenter>,
    shutdown: impl Future<Output = ()> + Send,
) -> Result<()> {
    serve_with_context(config, socket, presenter, Arc::new(SystemContext), shutdown).await
}

/// Serve on `socket` with a custom ambient context provider (for tests).
pub async fn serve_with_context(
    config: Config,
    socket: &Path,
    presenter: Arc<dyn Presenter>,
    context: Arc<dyn ContextProvider>,
    shutdown: impl Future<Output = ()> + Send,
) -> Result<()> {
    serve_with_deps(
        config,
        socket,
        presenter,
        context,
        Arc::new(DbusKeyringWatcher),
        shutdown,
    )
    .await
}

#[derive(Clone)]
pub(crate) struct DaemonServices {
    pub(crate) config: Arc<Config>,
    pub(crate) state_dir: PathBuf,
    pub(crate) handle: Handle,
    pub(crate) scheduler: SchedulerHandle,
    pub(crate) store: Store,
    pub(crate) coding: Arc<CodingManager>,
    pub(crate) host_agents: Arc<crate::server::host_agent::HostAgentManager>,
    pub(crate) notify_filter: Arc<NotificationFilter>,
    pub(crate) messenger: MessengerHandle,
    pub(crate) presenter: Arc<dyn Presenter>,
    pub(crate) nodes: Arc<crate::server::nodes::NodeRegistry>,
    pub(crate) caller_tokens: Arc<crate::server::caller_auth::CallerTokenRegistry>,
    pub pty_backend: Option<Arc<dyn crate::server::pty_ws::PtyAttachBackend>>,
    pub(crate) revoked_device_tx: tokio::sync::broadcast::Sender<String>,
    pub(crate) health_cache: Arc<crate::server::health::HealthCache>,
    pub(crate) pairing: Arc<crate::server::pairing::PairingManager>,
    pub(crate) oauth: Arc<crate::server::oauth::PendingOAuthStore>,
    pub(crate) ca: Arc<tokio::sync::OnceCell<Arc<crate::server::ca::PrivateCa>>>,
    pub(crate) card_memory: Arc<crate::card_actions::Memory>,
    pub(crate) card_pictures: Arc<crate::card_pictures::Pictures>,
}

impl DaemonServices {
    pub(crate) async fn get_or_init_ca(&self) -> Result<Arc<crate::server::ca::PrivateCa>> {
        let pki_dir = self.config.server.effective_pki_dir(&self.state_dir);
        self.ca
            .get_or_try_init(|| async move {
                tokio::task::spawn_blocking(move || {
                    crate::server::ca::PrivateCa::load_or_init(&pki_dir)
                })
                .await
                .context("CA initialization task panicked")?
                .map(Arc::new)
            })
            .await
            .cloned()
    }
}

/// Trust level established for an incoming RPC request.
#[derive(Clone)]
pub(crate) enum CallerTrust {
    LocalUnix,
    MtlsDevice(crate::server::auth::AuthenticatedDevice),
    SandboxCaller {
        session_id: String,
        sandbox_id: String,
        project_slug: Option<String>,
    },
}

impl std::fmt::Debug for CallerTrust {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::LocalUnix => f.write_str("CallerTrust::LocalUnix"),
            Self::MtlsDevice(dev) => f.debug_tuple("CallerTrust::MtlsDevice").field(dev).finish(),
            Self::SandboxCaller {
                session_id,
                sandbox_id,
                project_slug,
            } => f
                .debug_struct("CallerTrust::SandboxCaller")
                .field("session_id", session_id)
                .field("sandbox_id", sandbox_id)
                .field("project_slug", project_slug)
                .finish(),
        }
    }
}

impl CallerTrust {
    fn is_admin_authorized(&self) -> bool {
        match self {
            Self::LocalUnix => true,
            Self::MtlsDevice(_) | Self::SandboxCaller { .. } => false,
        }
    }

    /// Whether a person sits at who sends this, so that an ask can be theirs.
    /// What the ask says about itself (automated, a schedule, …) is checked
    /// apart from this. A program that a person runs, and a command that
    /// Computer runs, use the local socket too and look like the person.
    pub(crate) fn can_be_a_person(&self) -> bool {
        match self {
            Self::LocalUnix => true,
            Self::MtlsDevice(dev) => match dev.role {
                store::DeviceRole::HostNode
                | store::DeviceRole::Mobile
                | store::DeviceRole::Cli => true,
                store::DeviceRole::Web => false,
            },
            Self::SandboxCaller { .. } => false,
        }
    }

    /// Whether the controls of cards work for this caller. They act for the
    /// person who reads the card, so not for a dashboard session, which must
    /// not reach the agent, and not for a program in a sandbox.
    pub(crate) fn may_use_cards(&self) -> bool {
        match self {
            Self::LocalUnix => true,
            Self::MtlsDevice(dev) => match dev.role {
                store::DeviceRole::HostNode
                | store::DeviceRole::Mobile
                | store::DeviceRole::Cli => true,
                store::DeviceRole::Web => false,
            },
            Self::SandboxCaller { .. } => false,
        }
    }

    /// Whether the caller may read what was said (`turn_get`), of any turn,
    /// hidden ones too. A sandbox gets the answers to its own asks only.
    pub(crate) fn may_read_turns(&self) -> bool {
        match self {
            Self::LocalUnix | Self::MtlsDevice(_) => true,
            Self::SandboxCaller { .. } => false,
        }
    }

    pub(crate) fn device_id(&self) -> Option<String> {
        match self {
            Self::MtlsDevice(dev) => Some(dev.id.clone()),
            Self::LocalUnix | Self::SandboxCaller { .. } => None,
        }
    }

    /// Where a request comes from, given what it says of itself. Which device
    /// it is, a request does not decide.
    pub(crate) fn origin_of(
        &self,
        said: Option<protocol::OriginContext>,
    ) -> Option<protocol::OriginContext> {
        match self {
            Self::MtlsDevice(dev) => {
                let mut ctx = said.unwrap_or_default();
                ctx.device_id = Some(dev.id.clone());
                if ctx.host.is_none() && !dev.name.is_empty() {
                    ctx.host = Some(dev.name.clone());
                }
                if ctx.platform.is_none() && !dev.platform.is_empty() {
                    ctx.platform = Some(dev.platform.clone());
                }
                Some(ctx)
            }
            Self::SandboxCaller { .. } => None,
            Self::LocalUnix => said,
        }
    }

    pub(crate) fn actor_label(&self) -> &'static str {
        match self {
            Self::LocalUnix => "local_unix",
            Self::MtlsDevice(_) => "mtls",
            Self::SandboxCaller { .. } => "sandbox_caller",
        }
    }
}

/// Serve on `socket` with injectable ambient context provider and keyring
/// watcher (for integration tests).
pub async fn serve_with_deps(
    config: Config,
    socket: &Path,
    presenter: Arc<dyn Presenter>,
    context: Arc<dyn ContextProvider>,
    keyring: Arc<dyn KeyringWatcher>,
    shutdown: impl Future<Output = ()> + Send,
) -> Result<()> {
    serve_with_full_deps(
        config,
        socket,
        presenter,
        context,
        keyring,
        Arc::new(conductor::SystemConnectivityProbe),
        shutdown,
    )
    .await
}

/// Serve on `socket` with injectable ambient context provider, keyring watcher,
/// and connectivity probe (for integration tests).
pub async fn serve_with_full_deps(
    config: Config,
    socket: &Path,
    presenter: Arc<dyn Presenter>,
    context: Arc<dyn ContextProvider>,
    keyring: Arc<dyn KeyringWatcher>,
    connectivity: Arc<dyn conductor::ConnectivityProbe>,
    shutdown: impl Future<Output = ()> + Send,
) -> Result<()> {
    serve_with_full_deps_and_ready(
        config,
        socket,
        presenter,
        context,
        keyring,
        connectivity,
        shutdown,
        None,
    )
    .await
}

/// Like [`serve_with_full_deps`], optionally reporting bound HTTPS/WSS server
/// addresses once listeners are ready.
#[allow(clippy::too_many_arguments)]
pub async fn serve_with_full_deps_and_ready(
    config: Config,
    socket: &Path,
    presenter: Arc<dyn Presenter>,
    context: Arc<dyn ContextProvider>,
    keyring: Arc<dyn KeyringWatcher>,
    connectivity: Arc<dyn conductor::ConnectivityProbe>,
    shutdown: impl Future<Output = ()> + Send,
    ready_tx: Option<oneshot::Sender<Option<crate::server::ServerHandles>>>,
) -> Result<()> {
    serve_with_full_deps_ready_and_pty(
        config,
        socket,
        presenter,
        context,
        keyring,
        connectivity,
        shutdown,
        ready_tx,
        None,
    )
    .await
}

/// Like [`serve_with_full_deps_and_ready`], allowing callers and integration
/// tests to inject a [`crate::server::pty_ws::PtyAttachBackend`].
#[allow(clippy::too_many_arguments)]
pub async fn serve_with_full_deps_ready_and_pty(
    config: Config,
    socket: &Path,
    presenter: Arc<dyn Presenter>,
    context: Arc<dyn ContextProvider>,
    keyring: Arc<dyn KeyringWatcher>,
    connectivity: Arc<dyn conductor::ConnectivityProbe>,
    shutdown: impl Future<Output = ()> + Send,
    ready_tx: Option<oneshot::Sender<Option<crate::server::ServerHandles>>>,
    pty_backend: Option<Arc<dyn crate::server::pty_ws::PtyAttachBackend>>,
) -> Result<()> {
    serve_with_full_deps_ready_and_backends(
        config,
        socket,
        presenter,
        context,
        keyring,
        connectivity,
        shutdown,
        ready_tx,
        pty_backend,
        None,
    )
    .await
}

/// Like [`serve_with_full_deps_ready_and_pty`], also allowing callers and
/// offline integration tests to inject a [`SandboxBackend`].
///
/// Boxes the future here, so that the daemon is compiled once, in this crate. The body of an
/// `async fn` is otherwise compiled again in every crate that awaits it, which is each integration
/// test.
#[allow(clippy::too_many_arguments)]
pub fn serve_with_full_deps_ready_and_backends<'a>(
    config: Config,
    socket: &'a Path,
    presenter: Arc<dyn Presenter>,
    context: Arc<dyn ContextProvider>,
    keyring: Arc<dyn KeyringWatcher>,
    connectivity: Arc<dyn conductor::ConnectivityProbe>,
    shutdown: impl Future<Output = ()> + Send + 'a,
    ready_tx: Option<oneshot::Sender<Option<crate::server::ServerHandles>>>,
    pty_backend: Option<Arc<dyn crate::server::pty_ws::PtyAttachBackend>>,
    sandbox_backend: Option<Arc<dyn SandboxBackend>>,
) -> BoxFuture<'a, Result<()>> {
    serve_boxed(
        config,
        socket,
        presenter,
        context,
        keyring,
        connectivity,
        Box::pin(shutdown),
        ready_tx,
        pty_backend,
        sandbox_backend,
    )
}

#[allow(clippy::too_many_arguments)]
fn serve_boxed<'a>(
    config: Config,
    socket: &'a Path,
    presenter: Arc<dyn Presenter>,
    context: Arc<dyn ContextProvider>,
    keyring: Arc<dyn KeyringWatcher>,
    connectivity: Arc<dyn conductor::ConnectivityProbe>,
    shutdown: BoxFuture<'a, ()>,
    ready_tx: Option<oneshot::Sender<Option<crate::server::ServerHandles>>>,
    pty_backend: Option<Arc<dyn crate::server::pty_ws::PtyAttachBackend>>,
    sandbox_backend: Option<Arc<dyn SandboxBackend>>,
) -> BoxFuture<'a, Result<()>> {
    Box::pin(serve_until(
        config,
        socket,
        presenter,
        context,
        keyring,
        connectivity,
        shutdown,
        ready_tx,
        pty_backend,
        sandbox_backend,
    ))
}

#[allow(clippy::too_many_arguments)]
async fn serve_until(
    config: Config,
    socket: &Path,
    presenter: Arc<dyn Presenter>,
    context: Arc<dyn ContextProvider>,
    keyring: Arc<dyn KeyringWatcher>,
    connectivity: Arc<dyn conductor::ConnectivityProbe>,
    shutdown: BoxFuture<'_, ()>,
    ready_tx: Option<oneshot::Sender<Option<crate::server::ServerHandles>>>,
    pty_backend: Option<Arc<dyn crate::server::pty_ws::PtyAttachBackend>>,
    sandbox_backend: Option<Arc<dyn SandboxBackend>>,
) -> Result<()> {
    // `Config::load` validates too, but a config built in code (the tests,
    // another front end) comes here directly.
    config.validate()?;
    // The socket first: a second daemon started by mistake must be refused
    // before it touches the running one's agent directory.
    let listener = bind(socket).await?;
    // Prepared once here, so that a skill directory that does not exist
    // stops the daemon at start instead of failing every agent start after
    // it. The conductor prepares it again before each start.
    let paths = match environment::prepare_with_socket(&config, Some(socket)) {
        Ok(paths) => paths,
        Err(e) => {
            let _ = std::fs::remove_file(socket);
            return Err(e.context("preparing the agent's directory"));
        }
    };
    let (store, initial_last_id) = match Store::open(&paths.state_dir, &config.history) {
        Ok(opened) => opened,
        Err(e) => {
            let _ = std::fs::remove_file(socket);
            return Err(e.context("opening the history database"));
        }
    };
    if let Err(e) = crate::store::sync_managed_schedules(
        &paths.state_dir,
        &config.scheduler.jobs,
        crate::store::unix_timestamp_ms(),
    ) {
        let _ = std::fs::remove_file(socket);
        return Err(e.context("reconciling declarative [scheduler.jobs]"));
    }
    tracing::info!("agent directory {}", paths.agent_dir.display());
    tracing::info!("listening on {}", socket.display());

    let config = Arc::new(config);
    let nodes = Arc::new(crate::server::nodes::NodeRegistry::new(
        store.clone(),
        crate::policy::Policy::new(&config.permissions.deny),
    ));
    let multi_presenter = crate::server::routing::MultiHostPresenter::new(
        Arc::clone(&presenter),
        Arc::clone(&nodes),
        crate::server::routing::Options {
            tool_icons: config.present.tool_icons.clone(),
            has_own_desktop: !config.server.enabled,
        },
    );
    let presenter: Arc<dyn Presenter> = Arc::new(multi_presenter);
    let health_cache = Arc::new(crate::server::health::HealthCache::new());
    let (handle, mut conductor) = conductor::spawn_with_full_deps(
        Arc::clone(&config),
        Arc::clone(&presenter),
        context,
        Some((store.clone(), initial_last_id)),
        keyring,
        Some(socket.to_path_buf()),
        connectivity,
    );
    {
        let health_cache = Arc::clone(&health_cache);
        handle.set_agent_state_callback(Arc::new(move |_| {
            health_cache.invalidate();
        }));
    }
    let (sched_handle, sched_task) = scheduler::spawn(
        Arc::clone(&config),
        paths.state_dir.clone(),
        handle.clone(),
        Arc::clone(&presenter),
    );
    let (messenger_handle, messenger_task) = messenger::spawn(
        Arc::clone(&config),
        handle.clone(),
        store.clone(),
        Arc::clone(&presenter),
    );
    let caller_tokens = Arc::new(crate::server::caller_auth::CallerTokenRegistry::new());
    let effective_sandbox: Option<Arc<dyn SandboxBackend>> = match sandbox_backend {
        Some(sb) => Some(sb),
        None if config.coding.sandbox.enabled => match config.coding.sandbox.backend {
            SandboxBackendKind::RunnerSocket => Some(Arc::new(RunnerSocketSandboxBackend::new(
                config.coding.sandbox.clone(),
                config.coding.clone(),
            ))),
            SandboxBackendKind::Bwrap => Some(Arc::new(BwrapSandboxBackend::new(
                config.coding.sandbox.clone(),
                config.coding.clone(),
            ))),
        },
        None => None,
    };
    let mut coding_mgr = CodingManager::new(
        store.clone(),
        config.coding.clone(),
        paths.state_dir.clone(),
        config.instructions.vault.clone(),
        config.projects.memory_max_chars,
        crate::policy::Policy::new(&config.permissions.deny),
    )
    .with_nodes(Arc::clone(&nodes))
    .with_server_mode(config.server.enabled);
    if let Some(sb) = effective_sandbox {
        coding_mgr = coding_mgr.with_sandbox(sb, Arc::clone(&caller_tokens));
    }
    let coding = Arc::new(coding_mgr);
    {
        let coding_for_events = Arc::clone(&coding);
        nodes.set_coding_event_sink(Arc::new(move |device_id, session_id, event| {
            let coding_c = Arc::clone(&coding_for_events);
            Box::pin(async move {
                coding_c
                    .handle_node_coding_event(&device_id, &session_id, event)
                    .await;
            })
        }));
    }
    handle.set_coding_manager(Arc::clone(&coding));
    handle.set_node_registry(Arc::clone(&nodes));
    let host_agents = crate::server::host_agent::HostAgentManager::new(
        Arc::clone(&nodes),
        paths.state_dir.clone(),
    );
    nodes.set_host_agent_event_sink(host_agents.event_sink());
    nodes.set_host_link_sink(host_agents.link_sink());
    host_agents.set_progress_sink(handle.host_progress_sink());
    handle.set_host_agent_manager(Arc::clone(&host_agents));
    let effective_pty_backend: Option<Arc<dyn crate::server::pty_ws::PtyAttachBackend>> =
        pty_backend.or_else(|| {
            Some(Arc::clone(&coding) as Arc<dyn crate::server::pty_ws::PtyAttachBackend>)
        });
    let (revoked_device_tx, _) = tokio::sync::broadcast::channel(64);
    let pairing = Arc::new(crate::server::pairing::PairingManager::new());
    let services = DaemonServices {
        config: Arc::clone(&config),
        state_dir: paths.state_dir.clone(),
        handle: handle.clone(),
        scheduler: sched_handle.clone(),
        store: store.clone(),
        coding: Arc::clone(&coding),
        host_agents: Arc::clone(&host_agents),
        notify_filter: Arc::new(NotificationFilter::new(config.notifications.clone())),
        messenger: messenger_handle.clone(),
        presenter,
        nodes,
        caller_tokens,
        pty_backend: effective_pty_backend,
        revoked_device_tx,
        health_cache,
        pairing: Arc::clone(&pairing),
        oauth: Arc::new(crate::server::oauth::PendingOAuthStore::new()),
        ca: Arc::new(tokio::sync::OnceCell::new()),
        card_memory: Arc::default(),
        card_pictures: Arc::default(),
    };
    let (server_shutdown_tx, server_shutdown_rx) = tokio::sync::watch::channel(false);
    let server_task = if config.server.enabled {
        match crate::server::spawn(services.clone(), server_shutdown_rx).await {
            Ok((handles, task)) => {
                if let Some(tx) = ready_tx {
                    let _ = tx.send(Some(handles));
                }
                Some(task)
            }
            Err(e) => {
                coding.shutdown_all().await;
                messenger_handle.shutdown();
                let _ = messenger_task.await;
                sched_handle.shutdown();
                let _ = sched_task.await;
                handle.shutdown();
                let _ = conductor.await;
                store.shutdown().await;
                let _ = std::fs::remove_file(socket);
                return Err(e.context("starting HTTPS/WSS server listeners"));
            }
        }
    } else {
        if let Some(tx) = ready_tx {
            let _ = tx.send(None);
        }
        None
    };
    tokio::pin!(shutdown);
    let mut connections = tokio::task::JoinSet::new();
    loop {
        tokio::select! {
            accepted = listener.accept() => match accepted {
                Ok((stream, _)) => {
                    let svc = services.clone();
                    connections.spawn(async move {
                        if let Err(e) = connection(&svc, stream).await {
                            tracing::debug!("client connection: {e:#}");
                        }
                    });
                }
                Err(e) => {
                    tracing::warn!("accept failed: {e}");
                    tokio::time::sleep(Duration::from_millis(100)).await;
                }
            },
            () = &mut shutdown => break,
            // Finished connections are collected as they end.
            Some(_) = connections.join_next(), if !connections.is_empty() => {}
            // The conductor only ends when told to. If it ended on its own
            // (a panic), the daemon would accept requests and answer none;
            // exiting with an error lets systemd restart it instead.
            ended = &mut conductor => {
                host_agents.shutdown().await;
                let _ = server_shutdown_tx.send(true);
                if let Some(task) = server_task {
                    let _ = tokio::time::timeout(Duration::from_secs(3), task).await;
                }
                coding.shutdown_all().await;
                messenger_handle.shutdown();
                let _ = messenger_task.await;
                sched_handle.shutdown();
                let _ = sched_task.await;
                let _ = std::fs::remove_file(socket);
                return Err(match ended {
                    Err(e) if e.is_panic() => anyhow::anyhow!("the conductor panicked"),
                    _ => anyhow::anyhow!("the conductor stopped unexpectedly"),
                });
            }
        }
    }

    tracing::info!("shutting down");
    // Closed at once, so a client that comes now is told the daemon is not
    // running instead of waiting on a socket nobody accepts from.
    drop(listener);
    // Before the server stops: the nodes' connections carry the cancels. No
    // turn wakes by them. The conductor ends the turns below.
    host_agents.shutdown().await;
    let _ = server_shutdown_tx.send(true);
    if let Some(task) = server_task {
        let _ = tokio::time::timeout(Duration::from_secs(3), task).await;
    }
    if let Err(e) = std::fs::remove_file(socket) {
        tracing::warn!("cannot remove {}: {e}", socket.display());
    }
    pairing.cancel_all().await;
    coding.shutdown_all().await;
    messenger_handle.shutdown();
    let _ = messenger_task.await;
    sched_handle.shutdown();
    let _ = sched_task.await;
    // Cancels the running request too: with an agent that keeps working,
    // waiting for the turn would hold up a restart until systemd kills us.
    handle.shutdown();
    let _ = conductor.await;
    store.shutdown().await;
    // Every request has its outcome now; let the clients waiting for one
    // get it before the process ends. A client that never sent a line is
    // not waited for.
    let _ = tokio::time::timeout(REPLY_GRACE, async {
        while connections.join_next().await.is_some() {}
    })
    .await;
    Ok(())
}

async fn termination() {
    let mut sigterm = match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
    {
        Ok(signal) => signal,
        Err(e) => {
            tracing::error!("cannot watch for SIGTERM: {e}");
            std::future::pending::<()>().await;
            return;
        }
    };
    tokio::select! {
        _ = sigterm.recv() => tracing::info!("got SIGTERM"),
        result = tokio::signal::ctrl_c() => match result {
            Ok(()) => tracing::info!("got SIGINT"),
            Err(e) => {
                tracing::error!("cannot watch for SIGINT: {e}");
                std::future::pending::<()>().await;
            }
        },
    }
}

/// Take over the socket, refusing to displace a daemon that is running.
pub(crate) async fn bind(path: &Path) -> Result<UnixListener> {
    if UnixStream::connect(path).await.is_ok() {
        bail!(
            "another hey-computer daemon is already listening on {}",
            path.display()
        );
    }
    // Nothing answered, so a socket here is stale. Anything else is not
    // ours to delete: a mistyped --socket must not cost the user a file.
    match std::fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_socket() => {
            std::fs::remove_file(path)
                .with_context(|| format!("removing the stale socket {}", path.display()))?;
            tracing::debug!("removed the stale socket at {}", path.display());
        }
        Ok(_) => bail!(
            "{} exists and is not a socket; refusing to replace it",
            path.display()
        ),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(e).with_context(|| format!("checking {}", path.display())),
    }
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("creating {}", parent.display()))?;
    }
    let listener =
        UnixListener::bind(path).with_context(|| format!("binding {}", path.display()))?;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))
        .with_context(|| format!("restricting {} to 0600", path.display()))?;
    Ok(listener)
}

/// One request in, one or more replies out over the local Unix socket.
async fn connection(svc: &DaemonServices, stream: UnixStream) -> Result<()> {
    let (read, mut write) = stream.into_split();
    let mut reader = BufReader::new(read);

    let line = tokio::time::timeout(REQUEST_TIMEOUT, lines::read(&mut reader, MAX_REQUEST_LINE))
        .await
        .context("the client sent no request")??;
    let request = match line {
        Line::Eof => return Ok(()),
        Line::Text(line) => {
            serde_json::from_str::<Request>(&line).map_err(|e| format!("not a request: {e}"))
        }
        Line::TooLong(n) => Err(format!(
            "the request is {n} bytes, more than the {MAX_REQUEST_LINE} allowed"
        )),
        Line::NotUtf8 => Err("the request is not UTF-8".to_string()),
    };
    let request = match request {
        Ok(request) => request,
        Err(message) => {
            tracing::warn!("refused a malformed request");
            return send(&mut write, &Reply::Error { message }).await;
        }
    };

    let (reply_tx, mut reply_rx) = tokio::sync::mpsc::channel(32);
    let svc_c = svc.clone();
    let task = tokio::spawn(async move {
        dispatch_request(&svc_c, request, CallerTrust::LocalUnix, reply_tx).await;
    });

    loop {
        tokio::select! {
            item = reply_rx.recv() => {
                match item {
                    Some(reply) => {
                        if let Err(err) = send(&mut write, &reply).await {
                            drop(reply_rx);
                            let _ = task.await;
                            return Err(err);
                        }
                    }
                    None => break,
                }
            }
            () = hung_up(&mut reader) => {
                drop(reply_rx);
                let _ = task.await;
                return Ok(());
            }
        }
    }
    let _ = task.await;
    Ok(())
}

/// Dispatch one parsed [`Request`] through the daemon and stream replies on `reply_tx`.
/// Dropping the receiving end signals client disconnect (detaching interactive
/// streams or cancelling waiters).
pub(crate) async fn dispatch_request(
    svc: &DaemonServices,
    request: Request,
    trust: CallerTrust,
    reply_tx: tokio::sync::mpsc::Sender<Reply>,
) {
    let _ = dispatch_request_inner(svc, request, trust, reply_tx).await;
}

async fn dispatch_request_inner(
    svc: &DaemonServices,
    request: Request,
    trust: CallerTrust,
    reply_tx: tokio::sync::mpsc::Sender<Reply>,
) -> Result<()> {
    // Fail-closed allowlist for sandbox `Caller`-lane bearer tokens (`SEC-7`).
    let request = match &trust {
        CallerTrust::SandboxCaller {
            session_id,
            sandbox_id,
            project_slug,
        } => match request {
            Request::Ask {
                text,
                wait,
                new,
                profile: _,
                suppress_token: _,
                attachments,
                source,
                reply_to,
                interrupt: _,
                thread_hop: _,
                stream,
                distill: _,
                schedule_id: _,
                automated: _,
                project: _,
                caller,
                caller_cwd: _,
                depth: _,
                orchestrated_session_id: _,
                origin: _,
            } => {
                // Never allow a sandbox to trigger host-filesystem attachment reads.
                if attachments.iter().any(|a| !a.path.as_os_str().is_empty()) {
                    let _ = svc
                        .store
                        .append_audit_event(store::NewAuditEvent {
                            created_at: store::unix_timestamp_ms(),
                            actor: "sandbox_caller".to_string(),
                            device_id: None,
                            turn_id: None,
                            event_type: "sandbox_caller_denied".to_string(),
                            summary: "sandbox caller denied host-path attachment".to_string(),
                            outcome: store::AuditOutcome::Denied,
                            meta: serde_json::json!({
                                "sandbox_id": sandbox_id,
                                "session_id": session_id,
                                "request": "ask",
                                "reason": "host_path_attachment",
                            }),
                        })
                        .await;
                    return send_reply(
                        &reply_tx,
                        Reply::Error {
                            message: "sandbox caller cannot attach host file paths".to_string(),
                        },
                    )
                    .await;
                }
                // Enforce strict per-session `reply_to` ownership (SEC-7): a sandbox may only
                // continue turns it previously created itself, preventing cross-session exfiltration.
                if let Some(tid) = reply_to
                    && !svc.caller_tokens.owns_turn_id(session_id, tid)
                {
                    let _ = svc
                        .store
                        .append_audit_event(store::NewAuditEvent {
                            created_at: store::unix_timestamp_ms(),
                            actor: "sandbox_caller".to_string(),
                            device_id: None,
                            turn_id: None,
                            event_type: "sandbox_caller_denied".to_string(),
                            summary: "sandbox caller denied unowned reply_to turn".to_string(),
                            outcome: store::AuditOutcome::Denied,
                            meta: serde_json::json!({
                                "sandbox_id": sandbox_id,
                                "session_id": session_id,
                                "request": "ask",
                                "reason": "reply_to_not_owned",
                                "reply_to": tid,
                            }),
                        })
                        .await;
                    return send_reply(
                        &reply_tx,
                        Reply::Error {
                            message: format!(
                                "sandbox caller is not permitted to reply_to turn #{tid}"
                            ),
                        },
                    )
                    .await;
                }
                Request::Ask {
                    text,
                    wait,
                    new,
                    profile: None,
                    suppress_token: None,
                    attachments,
                    source,
                    reply_to,
                    interrupt: false,
                    thread_hop: 0,
                    stream,
                    distill: false,
                    schedule_id: None,
                    automated: false,
                    project: project_slug.clone(),
                    caller: Some(caller.unwrap_or(protocol::CallerKind::Claude)),
                    caller_cwd: Some(PathBuf::from("/workspace")),
                    depth: 1,
                    orchestrated_session_id: Some(session_id.clone()),
                    origin: None,
                }
            }
            Request::CodingStatus { id: Some(ref sid) } if sid == session_id => request,
            other => {
                let req_name = other.kind_name();
                let _ = svc
                    .store
                    .append_audit_event(store::NewAuditEvent {
                        created_at: store::unix_timestamp_ms(),
                        actor: "sandbox_caller".to_string(),
                        device_id: None,
                        turn_id: None,
                        event_type: "sandbox_caller_denied".to_string(),
                        summary: format!("sandbox caller denied request {req_name}"),
                        outcome: store::AuditOutcome::Denied,
                        meta: serde_json::json!({
                            "sandbox_id": sandbox_id,
                            "session_id": session_id,
                            "request": req_name,
                        }),
                    })
                    .await;
                return send_reply(
                    &reply_tx,
                    Reply::Error {
                        message: format!(
                            "sandbox caller token is not permitted to invoke `{req_name}`"
                        ),
                    },
                )
                .await;
            }
        },
        CallerTrust::LocalUnix | CallerTrust::MtlsDevice(_) => request,
    };

    let handle = &svc.handle;
    let scheduler = &svc.scheduler;
    // What a request of `mcp-hosts` says, in the form in which the call that
    // the agent announced is compared with it. Taken here, before any arm
    // clamps or defaults a field.
    let (request, hosts_call) = match &trust {
        CallerTrust::LocalUnix => match hosts_call_of(request).await {
            Ok(keyed) => keyed,
            Err(e) => {
                let message = format!("reading the request failed: {e}");
                return send_reply(&reply_tx, Reply::Error { message }).await;
            }
        },
        // Refused by every arm that would ask for it, so a pushed file is
        // not decoded and hashed for them.
        CallerTrust::MtlsDevice(_) | CallerTrust::SandboxCaller { .. } => (request, None),
    };
    match request {
        Request::Status => {
            let mut status = handle.status();
            status.running_schedules = scheduler.running_ids();
            status.mcp_oauth_warnings =
                crate::mcp::inspect_mcp_oauth_warnings(&svc.config, &svc.state_dir);
            send_reply(&reply_tx, Reply::Status(status)).await
        }
        Request::Speak { action } => {
            let (enabled, speaking) = handle.control_speak(action);
            send_reply(&reply_tx, Reply::SpeakStatus { enabled, speaking }).await
        }
        Request::ReadAloud { text } => {
            if text.trim().is_empty() {
                return send_reply(
                    &reply_tx,
                    Reply::Error {
                        message: "the text to read aloud is empty".to_string(),
                    },
                )
                .await;
            }
            let (id, finished_rx) = match handle.read_aloud(text) {
                Ok(pair) => pair,
                Err(message) => return send_reply(&reply_tx, Reply::Error { message }).await,
            };
            send_reply(&reply_tx, Reply::SpeakStarted { id }).await?;
            tokio::select! {
                _ = finished_rx => {
                    send_reply(&reply_tx, Reply::SpeakFinished { id }).await
                }
                () = reply_tx.closed() => {
                    tracing::debug!("read_aloud client for speech {id} left");
                    handle.stop_speech(Some(id));
                    Ok(())
                }
            }
        }
        Request::ScheduleReload => {
            scheduler.reload();
            send_reply(
                &reply_tx,
                Reply::Ok {
                    message: "scheduler reloaded".to_string(),
                },
            )
            .await
        }
        Request::ScheduleRun { target } => match scheduler.run_now(target).await {
            Ok(message) => send_reply(&reply_tx, Reply::Ok { message }).await,
            Err(message) => send_reply(&reply_tx, Reply::Error { message }).await,
        },
        Request::MemoryReload => {
            handle.reload_memory().await;
            send_reply(
                &reply_tx,
                Reply::Ok {
                    message: "memory reloaded".to_string(),
                },
            )
            .await
        }
        Request::Cancel { id, keep_coding } => {
            let (cancelled_id, cancelled_turns) =
                handle.cancel_with_turn_ids(id, FailReason::Cancelled);
            if !keep_coding && !cancelled_turns.is_empty() {
                let _ = svc.coding.stop_for_parent_turns(&cancelled_turns).await;
            }
            send_reply(&reply_tx, Reply::Cancelled { id: cancelled_id }).await
        }
        Request::Ask {
            text, attachments, ..
        } if text.trim().is_empty() && attachments.is_empty() => {
            send_reply(
                &reply_tx,
                Reply::Error {
                    message: "the request is empty".to_string(),
                },
            )
            .await
        }
        Request::Ask {
            text,
            wait,
            new,
            profile,
            suppress_token,
            attachments,
            source,
            reply_to,
            interrupt,
            thread_hop,
            stream,
            distill,
            schedule_id,
            automated,
            project,
            caller,
            caller_cwd,
            depth,
            orchestrated_session_id,
            origin,
        } => {
            let encoded_text_len = serde_json::to_string(&text)
                .map(|s| s.len())
                .unwrap_or(text.len());
            if encoded_text_len > MAX_PROMPT_TEXT_BYTES {
                return send_reply(&reply_tx, Reply::Error {
                        message: format!(
                            "the request text is {encoded_text_len} bytes, more than the {MAX_PROMPT_TEXT_BYTES} allowed"
                        ),
                    },)
                .await;
            }
            if caller.is_some() && !wait && !stream {
                return send_reply(
                    &reply_tx,
                    Reply::Error {
                        message: "caller requests require `wait: true` or `stream: true`"
                            .to_string(),
                    },
                )
                .await;
            }
            if depth >= 2 && !wait && !stream {
                return send_reply(
                    &reply_tx,
                    Reply::Error {
                        message: format!("recursion depth limit exceeded (depth {depth} >= 2)"),
                    },
                )
                .await;
            }
            if let Some(slug) = project.as_deref().map(str::trim).filter(|s| !s.is_empty())
                && let Err(e) = crate::projects::validate_slug(slug)
            {
                return send_reply(
                    &reply_tx,
                    Reply::Error {
                        message: format!("{e:#}"),
                    },
                )
                .await;
            }
            if new && reply_to.is_some() {
                return send_reply(
                    &reply_tx,
                    Reply::Error {
                        message: "cannot combine `new` and `reply_to`".to_string(),
                    },
                )
                .await;
            }
            if let Some(tok) = &suppress_token
                && tok.trim().is_empty()
            {
                return send_reply(
                    &reply_tx,
                    Reply::Error {
                        message: "suppress_token must not be empty".to_string(),
                    },
                )
                .await;
            }
            if let Err(message) = handle.validate_profile(profile.as_deref()) {
                return send_reply(&reply_tx, Reply::Error { message }).await;
            }
            let loaded_attachments = if attachments.is_empty() {
                Vec::new()
            } else {
                match tokio::task::spawn_blocking(move || attachments::load_all(&attachments)).await
                {
                    Ok(Ok(loaded)) => loaded,
                    Ok(Err(e)) => {
                        return send_reply(
                            &reply_tx,
                            Reply::Error {
                                message: format!("{e:#}"),
                            },
                        )
                        .await;
                    }
                    Err(e) => {
                        return send_reply(
                            &reply_tx,
                            Reply::Error {
                                message: format!("failed to load attachments: {e}"),
                            },
                        )
                        .await;
                    }
                }
            };
            let is_sandbox_caller = match &trust {
                CallerTrust::SandboxCaller { .. } => true,
                CallerTrust::LocalUnix | CallerTrust::MtlsDevice(_) => false,
            };
            let asked_by_person = trust.can_be_a_person()
                && !automated
                && !distill
                && schedule_id.is_none()
                && caller.is_none()
                && orchestrated_session_id.is_none()
                && depth == 0
                && thread_hop == 0;
            let params = conductor::AskParams {
                text,
                new,
                profile,
                restricted: false,
                suppress_token,
                attachments: loaded_attachments,
                source,
                reply_to,
                distill,
                schedule_id,
                schedule_has_script: false,
                initial_icons: Vec::new(),
                // Scheduled and distill turns are automated whoever sends them.
                // Caller turns always run on the OAuth agent's isolated caller lane.
                actor: if caller.is_some() {
                    Actor::Human
                } else {
                    Actor::from_automated(automated || distill || schedule_id.is_some())
                },
                project,
                caller,
                caller_cwd,
                depth,
                orchestrated_session_id,
                interrupt,
                thread_hop,
                origin: trust.origin_of(origin),
                sandbox_caller: is_sandbox_caller,
                asked_by_person,
            };
            if stream {
                // Interactive streaming clients (such as `hey-computer-viewer`)
                // detach passively on close/disconnect and transition to normal
                // background desktop presentation instead of cancelling work.
                // Hidden `--caller` streams have no desktop presentation and
                // still cancel if the caller disappears.
                let detach_to_present = caller.is_none();
                let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
                let id = match handle.ask(
                    params,
                    Sink::Stream {
                        tx,
                        detach_to_present,
                    },
                ) {
                    Ok(id) => id,
                    Err(message) => return send_reply(&reply_tx, Reply::Error { message }).await,
                };
                if let CallerTrust::SandboxCaller { ref session_id, .. } = trust {
                    svc.caller_tokens.record_turn_id(session_id, id);
                }
                if let Err(err) = send_reply(&reply_tx, Reply::Accepted { id }).await {
                    if detach_to_present {
                        detach_stream_rx(&mut rx);
                        return Ok(());
                    }
                    handle.cancel(Some(id), FailReason::Cancelled);
                    return Err(err);
                }
                return forward_stream(svc, &reply_tx, id, &mut rx, detach_to_present, None).await;
            }
            if !wait {
                return match handle.ask(params, Sink::Present) {
                    Ok(id) => {
                        if let CallerTrust::SandboxCaller { ref session_id, .. } = trust {
                            svc.caller_tokens.record_turn_id(session_id, id);
                        }
                        send_reply(&reply_tx, Reply::Accepted { id }).await
                    }
                    Err(message) => send_reply(&reply_tx, Reply::Error { message }).await,
                };
            }
            let (tx, rx) = oneshot::channel();
            let id = match handle.ask(params, Sink::Client(tx)) {
                Ok(id) => id,
                Err(message) => return send_reply(&reply_tx, Reply::Error { message }).await,
            };
            if let CallerTrust::SandboxCaller { ref session_id, .. } = trust {
                svc.caller_tokens.record_turn_id(session_id, id);
            }
            send_reply(&reply_tx, Reply::Accepted { id }).await?;
            // The client waits for the answer; if it hangs up first, the
            // request is cancelled, since nobody would see the answer.
            let reply = tokio::select! {
                reply = rx => reply,
                () = reply_tx.closed() => {
                    tracing::debug!("the client of request {id} left");
                    let (_, cancelled_turns) =
                        handle.cancel_with_turn_ids(Some(id), FailReason::Cancelled);
                    if !cancelled_turns.is_empty() {
                        let _ = svc.coding.stop_for_parent_turns(&cancelled_turns).await;
                    }
                    return Ok(());
                }
            };
            match reply {
                Ok(reply) => {
                    send_reply(&reply_tx, reply).await?;
                    // A client that waits prints the answer and ends. It
                    // would have to ask once more to say so itself.
                    if asked_by_person && let Err(e) = svc.store.mark_seen(id).await {
                        tracing::warn!("cannot mark turn {id} as seen: {e:#}");
                    }
                    Ok(())
                }
                Err(_) => {
                    send_reply(
                        &reply_tx,
                        Reply::Failed {
                            id,
                            reason: FailReason::AgentDown,
                            message: "the daemon is shutting down".to_string(),
                        },
                    )
                    .await
                }
            }
        }
        Request::WidgetAction {
            turn_id,
            widget_id,
            rev,
            control,
            values,
            action_id,
        } => {
            let press = crate::card_actions::Press {
                turn_id,
                widget_id,
                rev,
                control,
                values,
                action_id,
            };
            crate::card_actions::serve(svc, press, trust, reply_tx).await
        }
        Request::Attach { conversation_id } => match handle.attach(conversation_id).await {
            Ok((snapshot, mut rx)) => {
                send_reply(&reply_tx, snapshot.clone()).await?;
                loop {
                    let next = tokio::select! {
                        item = rx.recv() => item,
                        () = reply_tx.closed() => {
                            // Viewer detaches passively without cancelling the live thread.
                            tracing::debug!(
                                "viewer detached from live conversation {conversation_id}"
                            );
                            return Ok(());
                        }
                    };
                    match next {
                        Some(reply) => {
                            let terminal = matches!(
                                reply,
                                Reply::Answer { .. }
                                    | Reply::Failed { .. }
                                    | Reply::Cancelled { .. }
                            );
                            send_reply(&reply_tx, reply.clone()).await?;
                            if terminal {
                                return Ok(());
                            }
                        }
                        None => return Ok(()),
                    }
                }
            }
            Err(message) => send_reply(&reply_tx, Reply::Error { message }).await,
        },
        Request::AnswerQuestion {
            conversation_id,
            answer,
        } => match handle
            // Whoever cannot be a person does not get here today: the sandbox
            // caller is held to its allowlist, and the web role, which is for
            // a passkey, is refused where devices enroll.
            .answer_question(conversation_id, answer, trust.can_be_a_person())
            .await
        {
            Ok(message) => send_reply(&reply_tx, Reply::Ok { message }).await,
            Err(message) => send_reply(&reply_tx, Reply::Error { message }).await,
        },
        Request::ThreadNotify {
            kind,
            message,
            question_kind,
            caller_turn_id,
        } => {
            let (cancel_tx, cancel_rx) = oneshot::channel();
            let reply = tokio::select! {
                reply = handle.thread_notify(kind, message, question_kind, caller_turn_id, cancel_rx) => reply,
                () = reply_tx.closed() => {
                    let _ = cancel_tx.send(());
                    tracing::debug!("thread_notify client disconnected while waiting");
                    return Ok(());
                }
            };
            match reply {
                Ok(reply) => send_reply(&reply_tx, reply.clone()).await,
                Err(message) => send_reply(&reply_tx, Reply::Error { message }).await,
            }
        }
        Request::ThreadList {
            include_recent,
            caller_turn_id,
        } => match handle.thread_list(include_recent, caller_turn_id).await {
            Ok(reply) => send_reply(&reply_tx, reply.clone()).await,
            Err(message) => send_reply(&reply_tx, Reply::Error { message }).await,
        },
        Request::ThreadRead {
            conversation_id,
            caller_turn_id,
        } => match handle.thread_read(conversation_id, caller_turn_id).await {
            Ok(reply) => send_reply(&reply_tx, reply.clone()).await,
            Err(message) => send_reply(&reply_tx, Reply::Error { message }).await,
        },
        Request::ThreadAttach {
            target_conversation_id,
            caller_turn_id,
        } => match handle
            .thread_attach(target_conversation_id, caller_turn_id)
            .await
        {
            Ok(message) => send_reply(&reply_tx, Reply::Ok { message }).await,
            Err(message) => send_reply(&reply_tx, Reply::Error { message }).await,
        },
        Request::ThreadSendMessage {
            target_conversation_id,
            message,
            wake_if_idle,
            caller_turn_id,
        } => match handle
            .thread_send_message(
                target_conversation_id,
                message,
                wake_if_idle,
                caller_turn_id,
            )
            .await
        {
            Ok(message) => send_reply(&reply_tx, Reply::Ok { message }).await,
            Err(message) => send_reply(&reply_tx, Reply::Error { message }).await,
        },
        Request::ThreadCheckInbox { caller_turn_id } => {
            match handle.thread_check_inbox(caller_turn_id).await {
                Ok(messages) => send_reply(&reply_tx, Reply::ThreadInbox { messages }).await,
                Err(message) => send_reply(&reply_tx, Reply::Error { message }).await,
            }
        }
        Request::ThreadCancel {
            target_conversation_id,
            reason,
            caller_turn_id,
        } => match handle
            .thread_cancel(target_conversation_id, reason, caller_turn_id)
            .await
        {
            Ok((id, cancelled_turns)) => {
                if !cancelled_turns.is_empty() {
                    let _ = svc.coding.stop_for_parent_turns(&cancelled_turns).await;
                }
                send_reply(&reply_tx, Reply::Cancelled { id }).await
            }
            Err(message) => send_reply(&reply_tx, Reply::Error { message }).await,
        },
        Request::ThreadWaitCoding {
            ids,
            timeout_ms,
            caller_turn_id,
        } => {
            let (cancel_tx, cancel_rx) = oneshot::channel();
            let reply = tokio::select! {
                reply = handle.thread_wait_coding(ids, timeout_ms, caller_turn_id, cancel_rx) => reply,
                () = reply_tx.closed() => {
                    let _ = cancel_tx.send(());
                    tracing::debug!("thread_wait_coding client disconnected while waiting");
                    return Ok(());
                }
            };
            match reply {
                Ok(payload) => send_reply(&reply_tx, Reply::CodingResult { payload }).await,
                Err(message) => send_reply(&reply_tx, Reply::Error { message }).await,
            }
        }
        Request::NotifyHold {
            noti_id,
            replaces_id: _,
            app_name,
            desktop_entry,
            summary,
            body,
            category,
            urgency,
            has_default_action: _,
            dnd,
        } => {
            handle_notify_hold(
                svc,
                &reply_tx,
                IncomingNotification {
                    app_name,
                    desktop_entry: (!desktop_entry.trim().is_empty()).then_some(desktop_entry),
                    summary,
                    body,
                    category: (!category.trim().is_empty()).then_some(category),
                    urgency: (!urgency.trim().is_empty()).then_some(urgency),
                    dnd,
                    source_notif_id: (noti_id > 0).then_some(noti_id),
                    ..IncomingNotification::default()
                },
            )
            .await
        }
        Request::DraftResume { token, action } => {
            handle_draft_resume(svc, &reply_tx, token, action).await
        }
        Request::TagConversationProject {
            conversation_id,
            project_slug,
        } => {
            match handle
                .tag_conversation_project(conversation_id, project_slug.clone())
                .await
            {
                Ok((resolved_cid, n)) => {
                    let message = match project_slug
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                    {
                        Some(slug) => format!(
                            "tagged conversation #{resolved_cid} with project `{slug}` ({n} turn(s))"
                        ),
                        None => format!(
                            "cleared project tag on conversation #{resolved_cid} ({n} turn(s))"
                        ),
                    };
                    send_reply(&reply_tx, Reply::Ok { message }).await
                }
                Err(e) => {
                    send_reply(
                        &reply_tx,
                        Reply::Error {
                            message: format!("{e:#}"),
                        },
                    )
                    .await
                }
            }
        }
        Request::ProjectsReload => {
            let cfg = Arc::clone(&svc.config);
            let sd = svc.state_dir.clone();
            match tokio::task::spawn_blocking(move || crate::projects::list_projects(&cfg, &sd))
                .await
            {
                Ok(Ok(list)) => {
                    send_reply(
                        &reply_tx,
                        Reply::Ok {
                            message: format!("reloaded {} project(s)", list.len()),
                        },
                    )
                    .await
                }
                Ok(Err(e)) => {
                    send_reply(
                        &reply_tx,
                        Reply::Error {
                            message: format!("{e:#}"),
                        },
                    )
                    .await
                }
                Err(e) => {
                    send_reply(
                        &reply_tx,
                        Reply::Error {
                            message: format!("projects reload failed: {e}"),
                        },
                    )
                    .await
                }
            }
        }
        Request::CodingStart {
            cli,
            cwd,
            prompt,
            project_slug,
            title,
            model,
            target,
            repo,
            parent_turn_id,
            from_agent_turn,
        } => {
            let explicit_cli =
                match cli.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                    Some(raw) => match CodingCli::parse(raw) {
                        Some(parsed) => Some(parsed),
                        None => {
                            return send_reply(&reply_tx, Reply::Error {
                                message: format!(
                                    "unsupported coding CLI `{raw}` (expected `agy` or `claude`)"
                                ),
                            },)
                        .await;
                        }
                    },
                    None => None,
                };
            let explicit_project = project_slug
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToOwned::to_owned);
            if let Some(slug) = explicit_project.as_deref()
                && let Err(e) = crate::projects::validate_slug(slug)
            {
                return send_reply(
                    &reply_tx,
                    Reply::Error {
                        message: format!("{e:#}"),
                    },
                )
                .await;
            }
            let cfg_clone = Arc::clone(&svc.config);
            let sd_clone = svc.state_dir.clone();
            let cwd_clone = cwd.clone();
            let proj_clone = explicit_project.clone();
            let (resolved_cli, resolved_project, workflow_instructions, project_repos) =
                tokio::task::spawn_blocking(move || {
                    resolve_coding_start_defaults(
                        &cfg_clone,
                        &sd_clone,
                        explicit_cli,
                        proj_clone,
                        cwd_clone.as_deref(),
                    )
                })
                .await
                .unwrap_or_else(|_| {
                    let fallback = explicit_cli.unwrap_or_else(|| {
                        CodingCli::parse(&svc.config.coding.default_cli).unwrap_or(CodingCli::Agy)
                    });
                    (fallback, explicit_project, String::new(), Vec::new())
                });
            let skip_workflow = resolved_cli == CodingCli::Claude
                && cwd
                    .as_deref()
                    .is_some_and(|p| is_legacy_claude_md_boilerplate(&workflow_instructions, p));
            let effective_prompt = if workflow_instructions.trim().is_empty() || skip_workflow {
                prompt
            } else {
                format!(
                    "<project_workflow_instructions>\n{}\n</project_workflow_instructions>\n\n{}",
                    workflow_instructions.trim(),
                    prompt.trim()
                )
            };
            // The turn the session is tied to comes out of the authorization,
            // which found it under the lock that decided. A second look at the
            // running turns here could see others.
            let granted = match authorize_coding_request(
                svc,
                &trust,
                parent_turn_id,
                from_agent_turn,
                CodingAuthScope::Start {
                    target: target.as_deref(),
                },
            ) {
                Ok(granted) => granted,
                Err(denied) => {
                    audit_coding_auth_denied(svc, &trust, parent_turn_id, "coding_start", &denied)
                        .await;
                    return send_reply(
                        &reply_tx,
                        Reply::Error {
                            message: denied.message,
                        },
                    )
                    .await;
                }
            };
            let effective_parent_turn_id = granted.parent_turn_id();
            let parent_turn_warning = granted.warning;
            let auth = granted.auth;

            let origin_device_id = match &trust {
                CallerTrust::MtlsDevice(dev) => Some(dev.id.clone()),
                CallerTrust::SandboxCaller { .. } => None,
                CallerTrust::LocalUnix => effective_parent_turn_id.and_then(|tid| {
                    handle.turn_origin_device_id(tid).or_else(|| {
                        store::get_turn(&svc.state_dir, tid)
                            .ok()
                            .flatten()
                            .and_then(|t| t.origin_device_id)
                    })
                }),
            };
            let restrict_host_device_id = match &trust {
                CallerTrust::MtlsDevice(dev) if dev.role == store::DeviceRole::HostNode => {
                    Some(dev.id.clone())
                }
                // `None` is unrestricted. A sandbox caller never gets here:
                // `authorize_coding_request` refused it above.
                CallerTrust::MtlsDevice(_)
                | CallerTrust::LocalUnix
                | CallerTrust::SandboxCaller { .. } => None,
            };

            match svc
                .coding
                .start_session_with_routing(
                    StartCodingSessionParams {
                        cli: Some(resolved_cli),
                        cwd: cwd.unwrap_or_default(),
                        prompt: effective_prompt,
                        project_slug: resolved_project,
                        title,
                        model,
                        parent_turn_id: effective_parent_turn_id,
                    },
                    StartRoutingContext {
                        target,
                        repo,
                        origin_device_id,
                        auth: Some(auth),
                        project_repos,
                        restrict_host_device_id,
                    },
                )
                .await
            {
                Ok(rec) => match serde_json::to_value(rec) {
                    Ok(mut payload) => {
                        if let Some(warning) = parent_turn_warning
                            && let Some(obj) = payload.as_object_mut()
                        {
                            obj.insert("warning".to_string(), serde_json::Value::String(warning));
                        }
                        send_reply(&reply_tx, Reply::CodingResult { payload }).await
                    }
                    Err(e) => {
                        send_reply(
                            &reply_tx,
                            Reply::Error {
                                message: format!("serializing coding session: {e}"),
                            },
                        )
                        .await
                    }
                },
                Err(e) => {
                    send_reply(
                        &reply_tx,
                        Reply::Error {
                            message: format!("{e:#}"),
                        },
                    )
                    .await
                }
            }
        }
        Request::CodingList {
            limit,
            query,
            include_terminal,
            target,
        } => {
            let capped = limit.unwrap_or(30).clamp(1, 200);
            match svc
                .coding
                .list_unified(
                    capped,
                    query.as_deref(),
                    include_terminal,
                    target.as_deref(),
                )
                .await
            {
                Ok((sessions, warnings)) => {
                    send_reply(&reply_tx, Reply::CodingList { sessions, warnings }).await
                }
                Err(e) => {
                    send_reply(
                        &reply_tx,
                        Reply::Error {
                            message: format!("{e:#}"),
                        },
                    )
                    .await
                }
            }
        }
        Request::CodingOutput { id, tail } => {
            let auth = match authorize_coding_request(
                svc,
                &trust,
                None,
                false,
                CodingAuthScope::ExistingSession { session_id: &id },
            ) {
                Ok(granted) => granted.auth,
                Err(denied) => {
                    audit_coding_auth_denied(svc, &trust, None, "coding_output", &denied).await;
                    return send_reply(
                        &reply_tx,
                        Reply::Error {
                            message: denied.message,
                        },
                    )
                    .await;
                }
            };
            match svc.coding.read_output(&id, tail, Some(auth)).await {
                Ok((text, last_output_path, truncated)) => {
                    send_reply(
                        &reply_tx,
                        Reply::CodingOutput {
                            text,
                            last_output_path,
                            truncated,
                        },
                    )
                    .await
                }
                Err(e) => {
                    send_reply(
                        &reply_tx,
                        Reply::Error {
                            message: format!("{e:#}"),
                        },
                    )
                    .await
                }
            }
        }
        Request::CodingSend { id, prompt } => {
            let auth = match authorize_coding_request(
                svc,
                &trust,
                None,
                false,
                CodingAuthScope::ExistingSession { session_id: &id },
            ) {
                Ok(granted) => granted.auth,
                Err(denied) => {
                    audit_coding_auth_denied(svc, &trust, None, "coding_send", &denied).await;
                    return send_reply(
                        &reply_tx,
                        Reply::Error {
                            message: denied.message,
                        },
                    )
                    .await;
                }
            };
            match svc
                .coding
                .send_turn_with_auth(&id, prompt, Some(auth))
                .await
            {
                Ok(rec) => match serde_json::to_value(rec) {
                    Ok(payload) => send_reply(&reply_tx, Reply::CodingResult { payload }).await,
                    Err(e) => {
                        send_reply(
                            &reply_tx,
                            Reply::Error {
                                message: format!("serializing coding session: {e}"),
                            },
                        )
                        .await
                    }
                },
                Err(e) => {
                    send_reply(
                        &reply_tx,
                        Reply::Error {
                            message: format!("{e:#}"),
                        },
                    )
                    .await
                }
            }
        }
        Request::CodingAnswer {
            id,
            action,
            answers,
            text,
        } => {
            let auth = match authorize_coding_request(
                svc,
                &trust,
                None,
                false,
                CodingAuthScope::ExistingSession { session_id: &id },
            ) {
                Ok(granted) => granted.auth,
                Err(denied) => {
                    audit_coding_auth_denied(svc, &trust, None, "coding_answer", &denied).await;
                    return send_reply(
                        &reply_tx,
                        Reply::Error {
                            message: denied.message,
                        },
                    )
                    .await;
                }
            };
            match svc
                .coding
                .answer_question_with_auth(&id, &action, answers, text, Some(auth))
                .await
            {
                Ok(rec) => match serde_json::to_value(rec) {
                    Ok(payload) => send_reply(&reply_tx, Reply::CodingResult { payload }).await,
                    Err(e) => {
                        send_reply(
                            &reply_tx,
                            Reply::Error {
                                message: format!("serializing coding session: {e}"),
                            },
                        )
                        .await
                    }
                },
                Err(e) => {
                    send_reply(
                        &reply_tx,
                        Reply::Error {
                            message: format!("{e:#}"),
                        },
                    )
                    .await
                }
            }
        }
        Request::CodingStatus { id } => match svc.coding.status(id.as_deref()).await {
            Ok(payload) => send_reply(&reply_tx, Reply::CodingResult { payload }).await,
            Err(e) => {
                send_reply(
                    &reply_tx,
                    Reply::Error {
                        message: format!("{e:#}"),
                    },
                )
                .await
            }
        },
        Request::CodingWait {
            ids, timeout_ms, ..
        } => {
            let timeout = timeout_ms.filter(|ms| *ms > 0).map(Duration::from_millis);
            let result = tokio::select! {
                res = svc.coding.wait_sessions(&ids, timeout) => res,
                () = reply_tx.closed() => {
                    tracing::debug!("coding_wait client disconnected while waiting");
                    return Ok(());
                }
            };
            match result {
                Ok((sessions, timed_out)) => {
                    let payload = serde_json::json!({
                        "sessions": sessions,
                        "timed_out": timed_out,
                    });
                    send_reply(&reply_tx, Reply::CodingResult { payload }).await
                }
                Err(e) => {
                    send_reply(
                        &reply_tx,
                        Reply::Error {
                            message: format!("{e:#}"),
                        },
                    )
                    .await
                }
            }
        }
        Request::CodingTakeover { id } => {
            let auth = match authorize_coding_request(
                svc,
                &trust,
                None,
                false,
                CodingAuthScope::ExistingSession { session_id: &id },
            ) {
                Ok(granted) => granted.auth,
                Err(denied) => {
                    audit_coding_auth_denied(svc, &trust, None, "coding_takeover", &denied).await;
                    return send_reply(
                        &reply_tx,
                        Reply::Error {
                            message: denied.message,
                        },
                    )
                    .await;
                }
            };
            match svc.coding.takeover_with_auth(&id, Some(auth)).await {
                Ok(outcome) => match serde_json::to_value(outcome) {
                    Ok(payload) => send_reply(&reply_tx, Reply::CodingResult { payload }).await,
                    Err(e) => {
                        send_reply(
                            &reply_tx,
                            Reply::Error {
                                message: format!("serializing takeover outcome: {e}"),
                            },
                        )
                        .await
                    }
                },
                Err(e) => {
                    send_reply(
                        &reply_tx,
                        Reply::Error {
                            message: format!("{e:#}"),
                        },
                    )
                    .await
                }
            }
        }
        Request::CodingHandback { id, prompt } => {
            let auth = match authorize_coding_request(
                svc,
                &trust,
                None,
                false,
                CodingAuthScope::ExistingSession { session_id: &id },
            ) {
                Ok(granted) => granted.auth,
                Err(denied) => {
                    audit_coding_auth_denied(svc, &trust, None, "coding_handback", &denied).await;
                    return send_reply(
                        &reply_tx,
                        Reply::Error {
                            message: denied.message,
                        },
                    )
                    .await;
                }
            };
            match svc.coding.handback_with_auth(&id, prompt, Some(auth)).await {
                Ok(outcome) => match serde_json::to_value(outcome) {
                    Ok(payload) => send_reply(&reply_tx, Reply::CodingResult { payload }).await,
                    Err(e) => {
                        send_reply(
                            &reply_tx,
                            Reply::Error {
                                message: format!("serializing handback outcome: {e}"),
                            },
                        )
                        .await
                    }
                },
                Err(e) => {
                    send_reply(
                        &reply_tx,
                        Reply::Error {
                            message: format!("{e:#}"),
                        },
                    )
                    .await
                }
            }
        }
        Request::CodingStop { id } => {
            let auth = match authorize_coding_request(
                svc,
                &trust,
                None,
                false,
                CodingAuthScope::ExistingSession { session_id: &id },
            ) {
                Ok(granted) => granted.auth,
                Err(denied) => {
                    audit_coding_auth_denied(svc, &trust, None, "coding_stop", &denied).await;
                    return send_reply(
                        &reply_tx,
                        Reply::Error {
                            message: denied.message,
                        },
                    )
                    .await;
                }
            };
            match svc.coding.stop_with_auth(&id, Some(auth)).await {
                Ok(rec) => match serde_json::to_value(rec) {
                    Ok(payload) => send_reply(&reply_tx, Reply::CodingResult { payload }).await,
                    Err(e) => {
                        send_reply(
                            &reply_tx,
                            Reply::Error {
                                message: format!("serializing coding session: {e}"),
                            },
                        )
                        .await
                    }
                },
                Err(e) => {
                    send_reply(
                        &reply_tx,
                        Reply::Error {
                            message: format!("{e:#}"),
                        },
                    )
                    .await
                }
            }
        }
        Request::HistoryFeed {
            limit,
            lane,
            no_threads,
            include_failed,
            include_suppressed,
            include_hidden,
            project_slug,
            since_ms,
            query,
        } => {
            let sd = svc.state_dir.clone();
            let opts = store::HistoryFeedOptions {
                query,
                lane,
                since_ms,
                limit: limit.unwrap_or(60).clamp(1, 200),
                no_threads,
                include_failed,
                include_suppressed,
                include_hidden,
                project: project_slug,
            };
            let reply =
                match tokio::task::spawn_blocking(move || store::history_feed(&sd, &opts)).await {
                    Ok(Ok(feed)) => Reply::HistoryFeed {
                        now_ms: feed.now_ms,
                        items: feed.items,
                        active_threads: feed.active_threads,
                        older_unseen: feed.older_unseen,
                    },
                    Ok(Err(e)) => Reply::Error {
                        message: format!("{e:#}"),
                    },
                    Err(e) => Reply::Error {
                        message: format!("history feed task failed: {e}"),
                    },
                };
            send_reply(&reply_tx, reply.clone()).await
        }
        Request::WidgetPicture {
            turn_id,
            widget_id,
            rev,
            etag,
        } => {
            let wanted = crate::card_pictures::Wanted {
                turn_id,
                widget_id,
                rev,
                etag,
            };
            let reply = crate::card_pictures::serve(svc, wanted, &trust).await;
            send_reply(&reply_tx, reply).await
        }
        Request::TurnGet { id } => {
            // The same question as for the pictures of its cards.
            if !trust.may_read_turns() {
                let message = "this caller may not read turns".to_string();
                return send_reply(&reply_tx, Reply::Error { message }).await;
            }
            let sd = svc.state_dir.clone();
            let reply = match tokio::task::spawn_blocking(move || {
                let mut turn = store::get_turn(&sd, id)?;
                if let Some(turn) = &mut turn {
                    turn.fill_views();
                }
                anyhow::Ok(turn)
            })
            .await
            {
                Ok(Ok(turn)) => Reply::Turn {
                    turn: turn.map(Box::new),
                },
                Ok(Err(e)) => Reply::Error {
                    message: format!("{e:#}"),
                },
                Err(e) => Reply::Error {
                    message: format!("turn lookup task failed: {e}"),
                },
            };
            send_reply(&reply_tx, reply.clone()).await
        }
        Request::TurnSeen { id } => {
            // An agent that reads an answer has not shown it to anybody.
            if !trust.can_be_a_person() {
                let message = "this caller cannot have seen a turn".to_string();
                return send_reply(&reply_tx, Reply::Error { message }).await;
            }
            let reply = match svc.store.mark_seen(id).await {
                Ok(0) => Reply::Ok {
                    message: format!("nothing of turn #{id} was unseen"),
                },
                Ok(_) => Reply::Ok {
                    message: format!("turn #{id} was seen"),
                },
                Err(e) => Reply::Error {
                    message: format!("{e:#}"),
                },
            };
            send_reply(&reply_tx, reply).await
        }
        Request::ConversationGet {
            id,
            include_later,
            before,
            limit,
        } => {
            let sd = svc.state_dir.clone();
            let max_turns = limit.unwrap_or(0);
            let reply = match tokio::task::spawn_blocking(move || {
                let mut page = store::conversation_page(&sd, id, include_later, before, max_turns)?;
                page.turns
                    .iter_mut()
                    .for_each(store::TurnRecord::fill_views);
                // With the trees, which are most of a turn with cards.
                page.cut_to(crate::protocol::MAX_CONVERSATION_BYTES)?;
                anyhow::Ok(page)
            })
            .await
            {
                Ok(Ok(page)) => Reply::Conversation {
                    turns: page.turns,
                    has_more: page.has_more,
                },
                Ok(Err(e)) => Reply::Error {
                    message: format!("{e:#}"),
                },
                Err(e) => Reply::Error {
                    message: format!("conversation lookup task failed: {e}"),
                },
            };
            send_reply(&reply_tx, reply.clone()).await
        }
        Request::LastGet { lane } => {
            let sd = svc.state_dir.clone();
            let reply = match tokio::task::spawn_blocking(move || {
                let turn = store::last_turn_for_lane(&sd, lane)?;
                anyhow::Ok(turn.map(|mut turn| {
                    turn.fill_views();
                    store::LastAnswer::from(turn)
                }))
            })
            .await
            {
                Ok(Ok(answer)) => Reply::LastAnswer { answer },
                Ok(Err(e)) => Reply::Error {
                    message: format!("{e:#}"),
                },
                Err(e) => Reply::Error {
                    message: format!("last answer task failed: {e}"),
                },
            };
            send_reply(&reply_tx, reply.clone()).await
        }
        Request::RecallSearch {
            query,
            since_ms,
            until_ms,
            user_only,
            project_slug,
            lane,
            sort,
            match_any,
            full: _,
            max_chars: _,
            raw_fts,
            limit,
        } => {
            let sd = svc.state_dir.clone();
            let opts = store::RecallOptions {
                query,
                lane,
                since_ms,
                until_ms,
                limit: limit.unwrap_or(5).clamp(1, 50),
                sort: sort.unwrap_or(store::RecallSort::Relevance),
                match_any,
                raw_fts,
                user_only,
                project: project_slug,
            };
            let reply = match tokio::task::spawn_blocking(move || store::recall(&sd, &opts)).await {
                Ok(Ok(hits)) => Reply::RecallHits { hits },
                Ok(Err(e)) => Reply::Error {
                    message: format!("{e:#}"),
                },
                Err(e) => Reply::Error {
                    message: format!("recall search task failed: {e}"),
                },
            };
            send_reply(&reply_tx, reply.clone()).await
        }
        Request::ScheduleList { include_disabled } => {
            let sd = svc.state_dir.clone();
            let reply = match tokio::task::spawn_blocking(move || {
                store::list_schedules(&sd, include_disabled)
            })
            .await
            {
                Ok(Ok(schedules)) => Reply::ScheduleList { schedules },
                Ok(Err(e)) => Reply::Error {
                    message: format!("{e:#}"),
                },
                Err(e) => Reply::Error {
                    message: format!("schedule list task failed: {e}"),
                },
            };
            send_reply(&reply_tx, reply.clone()).await
        }
        Request::ScheduleGet {
            target,
            recent_turns_limit,
        } => {
            let sd = svc.state_dir.clone();
            let limit = recent_turns_limit.unwrap_or(10).clamp(0, 100);
            let reply = match tokio::task::spawn_blocking(move || -> Result<_> {
                let Some(job) = store::get_schedule(&sd, &target)? else {
                    return Ok((None, Vec::new()));
                };
                let mut turns = if limit == 0 {
                    Vec::new()
                } else {
                    store::list_turns_for_schedule_job(&sd, &job, limit)?
                };
                turns.iter_mut().for_each(store::TurnRecord::fill_views);
                Ok((Some(job), turns))
            })
            .await
            {
                Ok(Ok((schedule, recent_turns))) => Reply::ScheduleDetail {
                    schedule,
                    recent_turns,
                },
                Ok(Err(e)) => Reply::Error {
                    message: format!("{e:#}"),
                },
                Err(e) => Reply::Error {
                    message: format!("schedule lookup task failed: {e}"),
                },
            };
            send_reply(&reply_tx, reply.clone()).await
        }
        Request::ScheduleAdd {
            name,
            schedule_spec,
            prompt,
            profile,
            script,
            no_agent,
            suppress_token,
            failure_deliver,
            max_runs,
            expires_at,
        } => {
            let sd = svc.state_dir.clone();
            let deny = svc.config.permissions.deny.clone();
            let max_jobs = svc.config.scheduler.max_jobs;
            let result = tokio::task::spawn_blocking(move || -> Result<store::ScheduleRecord> {
                scheduler::validate_script(&script, &deny)?;
                let parsed = scheduler::ScheduleSpec::parse(&schedule_spec)?;
                let now_ms = store::unix_timestamp_ms();
                let next_run_at = parsed.next_after(now_ms).ok_or_else(|| {
                    anyhow::anyhow!("schedule `{schedule_spec}` has no future run")
                })?;
                store::create_schedule(
                    &sd,
                    &store::NewSchedule {
                        name,
                        schedule_spec,
                        prompt,
                        profile,
                        script,
                        no_agent,
                        suppress_token,
                        failure_deliver,
                        max_runs,
                        expires_at,
                        next_run_at,
                    },
                    max_jobs,
                )
            })
            .await;
            let reply = match result {
                Ok(Ok(schedule)) => {
                    svc.scheduler.reload();
                    Reply::Schedule { schedule }
                }
                Ok(Err(e)) => Reply::Error {
                    message: format!("{e:#}"),
                },
                Err(e) => Reply::Error {
                    message: format!("schedule create task failed: {e}"),
                },
            };
            send_reply(&reply_tx, reply.clone()).await
        }
        Request::ScheduleSetEnabled { target, enabled } => {
            let sd = svc.state_dir.clone();
            let result = tokio::task::spawn_blocking(move || -> Result<store::ScheduleRecord> {
                let next_run_at = if enabled {
                    let Some(existing) = store::get_schedule(&sd, &target)? else {
                        bail!("schedule `{target}` not found");
                    };
                    let parsed = scheduler::ScheduleSpec::parse(&existing.schedule_spec)?;
                    parsed.next_after(store::unix_timestamp_ms())
                } else {
                    None
                };
                store::set_schedule_enabled(&sd, &target, enabled, next_run_at)
            })
            .await;
            let reply = match result {
                Ok(Ok(schedule)) => {
                    svc.scheduler.reload();
                    Reply::Schedule { schedule }
                }
                Ok(Err(e)) => Reply::Error {
                    message: format!("{e:#}"),
                },
                Err(e) => Reply::Error {
                    message: format!("schedule toggle task failed: {e}"),
                },
            };
            send_reply(&reply_tx, reply.clone()).await
        }
        Request::ScheduleRemove { target } => {
            let sd = svc.state_dir.clone();
            let result =
                tokio::task::spawn_blocking(move || store::delete_schedule(&sd, &target)).await;
            let reply = match result {
                Ok(Ok(Some(removed))) => {
                    svc.scheduler.reload();
                    Reply::Ok {
                        message: format!("deleted schedule `{}`", removed.name),
                    }
                }
                Ok(Ok(None)) => Reply::Error {
                    message: "schedule not found".to_string(),
                },
                Ok(Err(e)) => Reply::Error {
                    message: format!("{e:#}"),
                },
                Err(e) => Reply::Error {
                    message: format!("schedule remove task failed: {e}"),
                },
            };
            send_reply(&reply_tx, reply.clone()).await
        }
        Request::DraftList { include_all, limit } => {
            let sd = svc.state_dir.clone();
            let reply = match tokio::task::spawn_blocking(move || {
                store::list_draft_checkpoints(&sd, include_all, limit.unwrap_or(50).clamp(1, 200))
            })
            .await
            {
                Ok(Ok(drafts)) => Reply::DraftList { drafts },
                Ok(Err(e)) => Reply::Error {
                    message: format!("{e:#}"),
                },
                Err(e) => Reply::Error {
                    message: format!("draft list task failed: {e}"),
                },
            };
            send_reply(&reply_tx, reply.clone()).await
        }
        Request::DraftGet { target } => {
            let sd = svc.state_dir.clone();
            let reply = match tokio::task::spawn_blocking(move || {
                store::get_draft_checkpoint(&sd, &target)
            })
            .await
            {
                Ok(Ok(draft)) => Reply::Draft { draft },
                Ok(Err(e)) => Reply::Error {
                    message: format!("{e:#}"),
                },
                Err(e) => Reply::Error {
                    message: format!("draft lookup task failed: {e}"),
                },
            };
            send_reply(&reply_tx, reply.clone()).await
        }
        Request::MemoryInspect => {
            let cfg = Arc::clone(&svc.config);
            let reply = match tokio::task::spawn_blocking(move || {
                crate::memory::inspect_memory(&cfg)
            })
            .await
            {
                Ok(Ok(snapshot)) => Reply::MemorySnapshot { snapshot },
                Ok(Err(e)) => Reply::Error {
                    message: format!("{e:#}"),
                },
                Err(e) => Reply::Error {
                    message: format!("memory inspect task failed: {e}"),
                },
            };
            send_reply(&reply_tx, reply.clone()).await
        }
        Request::MemoryWrite { content } => {
            let cfg = Arc::clone(&svc.config);
            let result = tokio::task::spawn_blocking(move || {
                crate::memory::write_mutable_memory(&cfg, &content, true)
            })
            .await;
            let reply = match result {
                Ok(Ok(outcome)) => {
                    svc.handle.reload_memory().await;
                    Reply::MemoryWritten {
                        bytes_written: outcome.target_content.len(),
                        total_chars: outcome.combined_used_chars,
                        max_chars: outcome.max_chars,
                    }
                }
                Ok(Err(e)) => Reply::Error {
                    message: format!("{e:#}"),
                },
                Err(e) => Reply::Error {
                    message: format!("memory write task failed: {e}"),
                },
            };
            send_reply(&reply_tx, reply.clone()).await
        }
        Request::MemoryAppend { section, text } => {
            let cfg = Arc::clone(&svc.config);
            let result = tokio::task::spawn_blocking(move || {
                crate::memory::append_memory_entry(&cfg, section.as_deref(), &text)
            })
            .await;
            let reply = match result {
                Ok(Ok(outcome)) => {
                    if outcome.changed {
                        svc.handle.reload_memory().await;
                    }
                    Reply::MemoryWritten {
                        bytes_written: outcome.target_content.len(),
                        total_chars: outcome.combined_used_chars,
                        max_chars: outcome.max_chars,
                    }
                }
                Ok(Err(e)) => Reply::Error {
                    message: format!("{e:#}"),
                },
                Err(e) => Reply::Error {
                    message: format!("memory append task failed: {e}"),
                },
            };
            send_reply(&reply_tx, reply.clone()).await
        }
        Request::ProjectsList { include_all } => {
            let cfg = Arc::clone(&svc.config);
            let sd = svc.state_dir.clone();
            let reply = match tokio::task::spawn_blocking(move || {
                let mut list = crate::projects::list_projects(&cfg, &sd)?;
                if !include_all {
                    let today = crate::projects::local_today_ymd();
                    let days = cfg.projects.done_visible_days;
                    list.retain(|p| p.is_visible_in_default_context(&today, days));
                }
                Ok::<_, anyhow::Error>(list)
            })
            .await
            {
                Ok(Ok(projects)) => Reply::ProjectsList { projects },
                Ok(Err(e)) => Reply::Error {
                    message: format!("{e:#}"),
                },
                Err(e) => Reply::Error {
                    message: format!("projects list task failed: {e}"),
                },
            };
            send_reply(&reply_tx, reply.clone()).await
        }
        Request::ProjectGet { slug } => {
            let cfg = Arc::clone(&svc.config);
            let sd = svc.state_dir.clone();
            let reply = match tokio::task::spawn_blocking(move || {
                if crate::projects::get_project(&cfg, &sd, &slug)?.is_none() {
                    return Ok::<_, anyhow::Error>(None);
                }
                crate::projects::load_project_detail(&cfg, &sd, &slug).map(Some)
            })
            .await
            {
                Ok(Ok(detail)) => Reply::ProjectDetail {
                    detail: detail.map(Box::new),
                },
                Ok(Err(e)) => Reply::Error {
                    message: format!("{e:#}"),
                },
                Err(e) => Reply::Error {
                    message: format!("project lookup task failed: {e}"),
                },
            };
            send_reply(&reply_tx, reply.clone()).await
        }
        Request::ProjectMemoryWrite { slug, content } => {
            let cfg = Arc::clone(&svc.config);
            let sd = svc.state_dir.clone();
            let reply = match tokio::task::spawn_blocking(move || {
                crate::projects::write_project_memory(&cfg, &sd, &slug, &content, true)
            })
            .await
            {
                Ok(Ok(outcome)) => Reply::MemoryWritten {
                    bytes_written: outcome.target_content.len(),
                    total_chars: outcome.combined_used_chars,
                    max_chars: outcome.max_chars,
                },
                Ok(Err(e)) => Reply::Error {
                    message: format!("{e:#}"),
                },
                Err(e) => Reply::Error {
                    message: format!("project memory write task failed: {e}"),
                },
            };
            send_reply(&reply_tx, reply.clone()).await
        }
        Request::DeviceList => {
            let sd = svc.state_dir.clone();
            let reply = match tokio::task::spawn_blocking(move || store::list_devices(&sd)).await {
                Ok(Ok(devices)) => Reply::DeviceList { devices },
                Ok(Err(e)) => Reply::Error {
                    message: format!("{e:#}"),
                },
                Err(e) => Reply::Error {
                    message: format!("device list task failed: {e}"),
                },
            };
            send_reply(&reply_tx, reply.clone()).await
        }
        Request::DeviceCreateEnrollToken {
            name,
            role,
            capabilities,
            ttl_secs,
        } => {
            if !trust.is_admin_authorized() {
                let _ = svc
                    .store
                    .append_audit_event(store::NewAuditEvent {
                        created_at: store::unix_timestamp_ms(),
                        actor: trust.actor_label().to_string(),
                        device_id: None,
                        turn_id: None,
                        event_type: "enroll_token_create".to_string(),
                        summary: "denied enroll token creation".to_string(),
                        outcome: store::AuditOutcome::Denied,
                        meta: serde_json::json!({}),
                    })
                    .await;
                return send_reply(
                    &reply_tx,
                    Reply::Error {
                        message:
                            "device enrollment token creation requires the server's local socket"
                                .to_string(),
                    },
                )
                .await;
            }
            let trimmed = name.trim();
            if trimmed.is_empty() || trimmed.len() > 64 {
                return send_reply(
                    &reply_tx,
                    Reply::Error {
                        message: "device name must be 1..=64 bytes".to_string(),
                    },
                )
                .await;
            }
            let ca = match svc.get_or_init_ca().await {
                Ok(ca) => ca,
                Err(e) => {
                    return send_reply(
                        &reply_tx,
                        Reply::Error {
                            message: format!("initializing private CA: {e:#}"),
                        },
                    )
                    .await;
                }
            };
            let ttl = ttl_secs
                .unwrap_or(svc.config.server.enrollment_ttl_secs)
                .clamp(60, 3600);
            let now_ms = store::unix_timestamp_ms();
            let expires_at_ms = now_ms.saturating_add((ttl as i64).saturating_mul(1000));
            let token = crate::server::auth::generate_secret_token();
            let token_hash = crate::server::auth::sha256_hex(token.as_bytes());
            let reply = match svc
                .store
                .create_enrollment_token(store::NewEnrollmentToken {
                    token_hash,
                    device_name: trimmed.to_string(),
                    role,
                    capabilities,
                    created_at: now_ms,
                    expires_at: expires_at_ms,
                })
                .await
            {
                Ok(_) => {
                    let _ = svc
                        .store
                        .append_audit_event(store::NewAuditEvent {
                            created_at: now_ms,
                            actor: trust.actor_label().to_string(),
                            device_id: None,
                            turn_id: None,
                            event_type: "enroll_token_create".to_string(),
                            summary: format!("created enrollment token for {trimmed}"),
                            outcome: store::AuditOutcome::Ok,
                            meta: serde_json::json!({ "role": role.as_str(), "expires_at_ms": expires_at_ms }),
                        })
                        .await;
                    Reply::EnrollToken {
                        token,
                        device_name: trimmed.to_string(),
                        role,
                        expires_at_ms,
                        ca_fingerprint: ca.ca_fingerprint().to_string(),
                    }
                }
                Err(e) => Reply::Error {
                    message: format!("{e:#}"),
                },
            };
            send_reply(&reply_tx, reply).await
        }
        Request::DeviceRevoke { id } => {
            if !trust.is_admin_authorized() {
                let _ = svc
                    .store
                    .append_audit_event(store::NewAuditEvent {
                        created_at: store::unix_timestamp_ms(),
                        actor: trust.actor_label().to_string(),
                        device_id: Some(id),
                        turn_id: None,
                        event_type: "device_revoke".to_string(),
                        summary: "denied device revocation".to_string(),
                        outcome: store::AuditOutcome::Denied,
                        meta: serde_json::json!({}),
                    })
                    .await;
                return send_reply(
                    &reply_tx,
                    Reply::Error {
                        message: "device revocation requires the server's local socket".to_string(),
                    },
                )
                .await;
            }
            let now_ms = store::unix_timestamp_ms();
            let reply = match svc.store.revoke_device(id.clone(), now_ms).await {
                Ok(revoked) => {
                    if revoked {
                        svc.nodes.disconnect_revoked(&id).await;
                        let _ = svc.revoked_device_tx.send(id.clone());
                    }
                    let _ = svc
                        .store
                        .append_audit_event(store::NewAuditEvent {
                            created_at: now_ms,
                            actor: trust.actor_label().to_string(),
                            device_id: Some(id.clone()),
                            turn_id: None,
                            event_type: "device_revoke".to_string(),
                            summary: if revoked {
                                "device revoked".to_string()
                            } else {
                                "device revoke requested for unknown id".to_string()
                            },
                            outcome: if revoked {
                                store::AuditOutcome::Ok
                            } else {
                                store::AuditOutcome::Error
                            },
                            meta: serde_json::json!({ "revoked": revoked }),
                        })
                        .await;
                    Reply::DeviceRevoked { id, revoked }
                }
                Err(e) => Reply::Error {
                    message: format!("{e:#}"),
                },
            };
            send_reply(&reply_tx, reply).await
        }
        Request::PasskeyBootstrapCreate { label, ttl_secs } => {
            if !trust.is_admin_authorized() {
                let _ = svc
                    .store
                    .append_audit_event(store::NewAuditEvent {
                        created_at: store::unix_timestamp_ms(),
                        actor: trust.actor_label().to_string(),
                        device_id: None,
                        turn_id: None,
                        event_type: "passkey_bootstrap_create".to_string(),
                        summary: "denied passkey bootstrap token creation".to_string(),
                        outcome: store::AuditOutcome::Denied,
                        meta: serde_json::json!({}),
                    })
                    .await;
                return send_reply(
                    &reply_tx,
                    Reply::Error {
                        message: "passkey bootstrap creation requires the server's local socket"
                            .to_string(),
                    },
                )
                .await;
            }
            let trimmed = label.trim();
            if trimmed.is_empty() || trimmed.len() > 64 {
                return send_reply(
                    &reply_tx,
                    Reply::Error {
                        message: "passkey label must be 1..=64 bytes".to_string(),
                    },
                )
                .await;
            }
            let ttl = ttl_secs
                .unwrap_or(svc.config.server.enrollment_ttl_secs)
                .clamp(60, 3600);
            let now_ms = store::unix_timestamp_ms();
            let expires_at_ms = now_ms.saturating_add((ttl as i64).saturating_mul(1000));
            let token = crate::server::auth::generate_secret_token();
            let token_hash = crate::server::auth::sha256_hex(token.as_bytes());
            let reply = match svc
                .store
                .create_enrollment_token(store::NewEnrollmentToken {
                    token_hash,
                    device_name: trimmed.to_string(),
                    role: store::DeviceRole::Web,
                    capabilities: Vec::new(),
                    created_at: now_ms,
                    expires_at: expires_at_ms,
                })
                .await
            {
                Ok(_) => {
                    let _ = svc
                        .store
                        .append_audit_event(store::NewAuditEvent {
                            created_at: now_ms,
                            actor: trust.actor_label().to_string(),
                            device_id: None,
                            turn_id: None,
                            event_type: "passkey_bootstrap_create".to_string(),
                            summary: format!("created passkey bootstrap token for {trimmed}"),
                            outcome: store::AuditOutcome::Ok,
                            meta: serde_json::json!({ "expires_at_ms": expires_at_ms }),
                        })
                        .await;
                    Reply::PasskeyBootstrap {
                        token,
                        label: trimmed.to_string(),
                        expires_at_ms,
                    }
                }
                Err(e) => Reply::Error {
                    message: format!("{e:#}"),
                },
            };
            send_reply(&reply_tx, reply).await
        }
        Request::ServerCaInfo => {
            let reply = match svc.get_or_init_ca().await {
                Ok(ca) => Reply::ServerCaInfo {
                    ca_cert_pem: ca.ca_cert_pem().to_string(),
                    ca_fingerprint: ca.ca_fingerprint().to_string(),
                },
                Err(e) => Reply::Error {
                    message: format!("initializing private CA: {e:#}"),
                },
            };
            send_reply(&reply_tx, reply).await
        }
        Request::AuditList { limit } => {
            let sd = svc.state_dir.clone();
            let capped = limit.unwrap_or(100).clamp(1, 500);
            let reply =
                match tokio::task::spawn_blocking(move || store::list_audit_events(&sd, capped))
                    .await
                {
                    Ok(Ok(events)) => Reply::AuditList { events },
                    Ok(Err(e)) => Reply::Error {
                        message: format!("{e:#}"),
                    },
                    Err(e) => Reply::Error {
                        message: format!("audit list task failed: {e}"),
                    },
                };
            send_reply(&reply_tx, reply.clone()).await
        }
        Request::HostList {
            caller_turn_id,
            from_mcp,
        } => {
            let denied = match &trust {
                CallerTrust::LocalUnix => None,
                CallerTrust::MtlsDevice(_) => Some((
                    "mtls_pivot",
                    "host listing is denied for mTLS device callers",
                )),
                CallerTrust::SandboxCaller { .. } => Some((
                    "non_local_caller",
                    "host listing is only permitted via local daemon socket",
                )),
            };
            if let Some((reason, message)) = denied {
                audit_host_denied(svc, &trust, caller_turn_id, "node.list_hosts", reason).await;
                return send_reply(
                    &reply_tx,
                    Reply::Error {
                        message: message.to_string(),
                    },
                )
                .await;
            }
            if (from_mcp || caller_turn_id.is_some())
                && let Err(denied) = svc
                    .handle
                    .authorize_host_rpc("list_hosts", caller_turn_id, hosts_call.as_ref())
                    .await
            {
                audit_host_unauthorized(svc, &trust, caller_turn_id, "node.list_hosts", &denied)
                    .await;
                return send_reply(
                    &reply_tx,
                    Reply::Error {
                        message: denied.message,
                    },
                )
                .await;
            }
            let mut hosts = svc.nodes.list_all_devices();
            if !from_mcp && caller_turn_id.is_none() {
                for host in &mut hosts {
                    host.active_window_hint = None;
                }
            }
            send_reply(&reply_tx, Reply::HostList { hosts }).await
        }
        Request::HostProbeContext {
            host,
            include_browser,
            caller_turn_id,
        } => {
            if !matches!(trust, CallerTrust::LocalUnix) {
                audit_host_denied(
                    svc,
                    &trust,
                    caller_turn_id,
                    "node.gather_context",
                    "non_local_caller",
                )
                .await;
                return send_reply(
                    &reply_tx,
                    Reply::Error {
                        message: "probe_host_context is only permitted via local daemon socket"
                            .to_string(),
                    },
                )
                .await;
            }
            let auth = match svc
                .handle
                .authorize_host_rpc("probe_host_context", caller_turn_id, hosts_call.as_ref())
                .await
            {
                Ok(auth) => auth,
                Err(denied) => {
                    audit_host_unauthorized(
                        svc,
                        &trust,
                        caller_turn_id,
                        "node.gather_context",
                        &denied,
                    )
                    .await;
                    return send_reply(
                        &reply_tx,
                        Reply::Error {
                            message: denied.message,
                        },
                    )
                    .await;
                }
            };
            let target_info = match svc.nodes.resolve_host(&host) {
                Ok(info) => info,
                Err(code) => {
                    return send_reply(
                        &reply_tx,
                        Reply::Error {
                            message: format!("host `{host}` unavailable: {code:?}"),
                        },
                    )
                    .await;
                }
            };
            let reply = match svc
                .nodes
                .call_rpc(
                    &target_info.device_id,
                    crate::protocol::NodeRpc::GatherContext { include_browser },
                    Some(&auth),
                    Duration::from_secs(15),
                )
                .await
            {
                Ok(crate::protocol::NodeRpcResult::Context { ambient_context }) => {
                    Reply::HostContext {
                        host: target_info.name,
                        device_id: target_info.device_id,
                        ambient_context,
                    }
                }
                Ok(crate::protocol::NodeRpcResult::Error { code, message }) => Reply::Error {
                    message: format!("{code:?}: {message}"),
                },
                Ok(other) => Reply::Error {
                    message: format!("unexpected node reply for probe_host_context: {other:?}"),
                },
                Err(code) => Reply::Error {
                    message: format!("host `{host}` probe failed: {code:?}"),
                },
            };
            send_reply(&reply_tx, reply).await
        }
        Request::HostExec {
            host,
            command,
            cwd,
            timeout_secs,
            caller_turn_id,
        } => {
            if !matches!(trust, CallerTrust::LocalUnix) {
                audit_host_denied(svc, &trust, caller_turn_id, "node.exec", "non_local_caller")
                    .await;
                return send_reply(
                    &reply_tx,
                    Reply::Error {
                        message: "host_exec is only permitted via local daemon socket".to_string(),
                    },
                )
                .await;
            }
            let auth = match svc
                .handle
                .authorize_host_rpc("host_exec", caller_turn_id, hosts_call.as_ref())
                .await
            {
                Ok(auth) => auth,
                Err(denied) => {
                    audit_host_unauthorized(svc, &trust, caller_turn_id, "node.exec", &denied)
                        .await;
                    return send_reply(
                        &reply_tx,
                        Reply::Error {
                            message: denied.message,
                        },
                    )
                    .await;
                }
            };
            let target_info = match svc.nodes.resolve_host(&host) {
                Ok(info) => info,
                Err(code) => {
                    return send_reply(
                        &reply_tx,
                        Reply::Error {
                            message: format!("host `{host}` unavailable: {code:?}"),
                        },
                    )
                    .await;
                }
            };
            let clamped_timeout = timeout_secs.unwrap_or(30).clamp(1, 300);
            let rpc_timeout = Duration::from_secs(clamped_timeout.saturating_add(5));
            let reply = match svc
                .nodes
                .call_rpc(
                    &target_info.device_id,
                    crate::protocol::NodeRpc::Exec {
                        command,
                        cwd,
                        timeout_secs: Some(clamped_timeout),
                        auth: auth.clone(),
                    },
                    Some(&auth),
                    rpc_timeout,
                )
                .await
            {
                Ok(crate::protocol::NodeRpcResult::ExecOutput {
                    exit_code,
                    stdout,
                    stderr,
                    truncated,
                    duration_ms,
                }) => Reply::HostExecResult {
                    host: target_info.name,
                    device_id: target_info.device_id,
                    exit_code: exit_code.unwrap_or(-1),
                    stdout,
                    stderr,
                    truncated,
                    duration_ms,
                },
                Ok(crate::protocol::NodeRpcResult::Error { code, message }) => Reply::Error {
                    message: format!("{code:?}: {message}"),
                },
                Ok(other) => Reply::Error {
                    message: format!("unexpected node reply for host_exec: {other:?}"),
                },
                Err(code) => Reply::Error {
                    message: format!("host `{host}` exec failed: {code:?}"),
                },
            };
            send_reply(&reply_tx, reply).await
        }
        Request::HostReadFile {
            host,
            path,
            caller_turn_id,
        } => {
            let result = call_host_file_rpc(
                svc,
                &trust,
                "host_read_file",
                "node.read_file",
                &host,
                caller_turn_id,
                hosts_call.as_ref(),
                |auth| Ok(protocol::NodeRpc::ReadFile { path, auth }),
            )
            .await;
            let reply = match result {
                Ok((
                    target,
                    protocol::NodeRpcResult::FileData {
                        path,
                        size,
                        sha256,
                        data_base64,
                    },
                )) if data_base64.decoded_len() <= protocol::MAX_HOST_FILE_BYTES => {
                    Reply::HostFileData {
                        host: target.name,
                        device_id: target.device_id,
                        path,
                        size,
                        sha256,
                        data_base64,
                    }
                }
                Ok((target, result)) => unexpected_file_result("host_read_file", &target, result),
                Err(message) => Reply::Error { message },
            };
            send_reply(&reply_tx, reply).await
        }
        Request::HostPushFile {
            host,
            path,
            data_base64,
            overwrite,
            create_dirs,
            mode,
            caller_turn_id,
        } => {
            let result = call_host_file_rpc(
                svc,
                &trust,
                "host_push_file",
                "node.write_file",
                &host,
                caller_turn_id,
                hosts_call.as_ref(),
                |auth| {
                    if data_base64.decoded_len() > protocol::MAX_HOST_FILE_BYTES {
                        return Err(format!(
                            "the file is larger than the limit of {} bytes",
                            protocol::MAX_HOST_FILE_BYTES
                        ));
                    }
                    Ok(protocol::NodeRpc::WriteFile {
                        path,
                        data_base64,
                        overwrite,
                        create_dirs,
                        mode,
                        auth,
                    })
                },
            )
            .await;
            let reply = match result {
                Ok((target, protocol::NodeRpcResult::FileWritten { path, size, sha256 })) => {
                    Reply::HostFileWritten {
                        host: target.name,
                        device_id: target.device_id,
                        path,
                        size,
                        sha256,
                    }
                }
                Ok((target, result)) => unexpected_file_result("host_push_file", &target, result),
                Err(message) => Reply::Error { message },
            };
            send_reply(&reply_tx, reply).await
        }
        Request::HostAsk {
            host,
            prompt,
            cwd,
            profile,
            new_session,
            max_wait_secs,
            caller_turn_id,
        } => {
            let ask = HostAsk {
                host,
                prompt,
                cwd,
                profile,
                new_session,
                max_wait_secs,
                caller_turn_id,
            };
            let reply =
                match handle_host_ask(svc, &trust, &reply_tx, ask, hosts_call.as_ref()).await {
                    Some(reply) => reply,
                    // The caller is gone, and the task is cancelled.
                    None => return Ok(()),
                };
            send_reply(&reply_tx, reply).await
        }
        Request::HostPresent {
            host,
            title,
            body,
            speak,
            caller_turn_id,
        } => {
            if !matches!(trust, CallerTrust::LocalUnix) {
                audit_host_denied(
                    svc,
                    &trust,
                    caller_turn_id,
                    "node.present",
                    "non_local_caller",
                )
                .await;
                return send_reply(
                    &reply_tx,
                    Reply::Error {
                        message: "host_present is only permitted via local daemon socket"
                            .to_string(),
                    },
                )
                .await;
            }
            let auth = match svc
                .handle
                .authorize_host_rpc("host_present", caller_turn_id, hosts_call.as_ref())
                .await
            {
                Ok(auth) => auth,
                Err(denied) => {
                    audit_host_unauthorized(svc, &trust, caller_turn_id, "node.present", &denied)
                        .await;
                    return send_reply(
                        &reply_tx,
                        Reply::Error {
                            message: denied.message,
                        },
                    )
                    .await;
                }
            };
            let target_info = match svc.nodes.resolve_host(&host) {
                Ok(info) => info,
                Err(code) => {
                    return send_reply(
                        &reply_tx,
                        Reply::Error {
                            message: format!("host `{host}` unavailable: {code:?}"),
                        },
                    )
                    .await;
                }
            };
            let (conversation_id, turn_id) = (auth.conversation_id, auth.turn_id);
            let item =
                crate::notify::compose::message(title, body, conversation_id, turn_id, speak);
            let reply = match svc
                .nodes
                .call_rpc(
                    &target_info.device_id,
                    crate::protocol::NodeRpc::Present { item },
                    Some(&auth),
                    Duration::from_secs(15),
                )
                .await
            {
                Ok(crate::protocol::NodeRpcResult::Ok) => Reply::Ok {
                    message: format!("presented on `{}`", target_info.name),
                },
                Ok(crate::protocol::NodeRpcResult::Error { code, message }) => Reply::Error {
                    message: format!("{code:?}: {message}"),
                },
                Ok(other) => Reply::Error {
                    message: format!("unexpected node reply for host_present: {other:?}"),
                },
                Err(code) => Reply::Error {
                    message: format!("host `{host}` present failed: {code:?}"),
                },
            };
            send_reply(&reply_tx, reply).await
        }
        Request::HostClipboardCopy {
            host,
            text,
            caller_turn_id,
        } => {
            if !matches!(trust, CallerTrust::LocalUnix) {
                audit_host_denied(
                    svc,
                    &trust,
                    caller_turn_id,
                    "node.clipboard_copy",
                    "non_local_caller",
                )
                .await;
                return send_reply(
                    &reply_tx,
                    Reply::Error {
                        message: "host_clipboard_copy is only permitted via local daemon socket"
                            .to_string(),
                    },
                )
                .await;
            }
            let auth = match svc
                .handle
                .authorize_host_rpc("host_clipboard_copy", caller_turn_id, hosts_call.as_ref())
                .await
            {
                Ok(auth) => auth,
                Err(denied) => {
                    audit_host_unauthorized(
                        svc,
                        &trust,
                        caller_turn_id,
                        "node.clipboard_copy",
                        &denied,
                    )
                    .await;
                    return send_reply(
                        &reply_tx,
                        Reply::Error {
                            message: denied.message,
                        },
                    )
                    .await;
                }
            };
            let target_info = match named_or_origin_device(svc, host.as_deref(), auth.turn_id) {
                Ok(info) => info,
                Err(message) => {
                    return send_reply(&reply_tx, Reply::Error { message }).await;
                }
            };
            let reply = match svc
                .nodes
                .call_rpc(
                    &target_info.device_id,
                    crate::protocol::NodeRpc::ClipboardCopy { text },
                    Some(&auth),
                    Duration::from_secs(15),
                )
                .await
            {
                // A phone answers every request it carries out with `PhoneJson`.
                Ok(
                    crate::protocol::NodeRpcResult::Ok
                    | crate::protocol::NodeRpcResult::PhoneJson { .. },
                ) => Reply::Ok {
                    message: format!("copied to clipboard on `{}`", target_info.name),
                },
                Ok(crate::protocol::NodeRpcResult::Error { code, message }) => Reply::Error {
                    message: format!("{code:?}: {message}"),
                },
                Ok(other) => Reply::Error {
                    message: format!("unexpected node reply for host_clipboard_copy: {other:?}"),
                },
                Err(code) => Reply::Error {
                    message: format!(
                        "host `{}` clipboard copy failed: {code:?}",
                        target_info.name
                    ),
                },
            };
            send_reply(&reply_tx, reply).await
        }
        Request::HostOpenUrl {
            host,
            url,
            caller_turn_id,
        } => {
            if !matches!(trust, CallerTrust::LocalUnix) {
                audit_host_denied(
                    svc,
                    &trust,
                    caller_turn_id,
                    "node.open_url",
                    "non_local_caller",
                )
                .await;
                return send_reply(
                    &reply_tx,
                    Reply::Error {
                        message: "host_open_url is only permitted via local daemon socket"
                            .to_string(),
                    },
                )
                .await;
            }
            let auth = match svc
                .handle
                .authorize_host_rpc("host_open_url", caller_turn_id, hosts_call.as_ref())
                .await
            {
                Ok(auth) => auth,
                Err(denied) => {
                    audit_host_unauthorized(svc, &trust, caller_turn_id, "node.open_url", &denied)
                        .await;
                    return send_reply(
                        &reply_tx,
                        Reply::Error {
                            message: denied.message,
                        },
                    )
                    .await;
                }
            };
            let target_info = match named_or_origin_device(svc, host.as_deref(), auth.turn_id) {
                Ok(info) => info,
                Err(message) => {
                    return send_reply(&reply_tx, Reply::Error { message }).await;
                }
            };
            let reply = match svc
                .nodes
                .call_rpc(
                    &target_info.device_id,
                    crate::protocol::NodeRpc::OpenUrl { url },
                    Some(&auth),
                    Duration::from_secs(15),
                )
                .await
            {
                // A phone answers every request it carries out with `PhoneJson`.
                Ok(
                    crate::protocol::NodeRpcResult::Ok
                    | crate::protocol::NodeRpcResult::PhoneJson { .. },
                ) => Reply::Ok {
                    message: format!("opened URL on `{}`", target_info.name),
                },
                Ok(crate::protocol::NodeRpcResult::Error { code, message }) => Reply::Error {
                    message: format!("{code:?}: {message}"),
                },
                Ok(other) => Reply::Error {
                    message: format!("unexpected node reply for host_open_url: {other:?}"),
                },
                Err(code) => Reply::Error {
                    message: format!("host `{}` open URL failed: {code:?}", target_info.name),
                },
            };
            send_reply(&reply_tx, reply).await
        }
        Request::PhoneClock {
            device,
            action,
            caller_turn_id,
        } => {
            match trust {
                CallerTrust::LocalUnix => {}
                CallerTrust::MtlsDevice(_) | CallerTrust::SandboxCaller { .. } => {
                    audit_host_denied(
                        svc,
                        &trust,
                        caller_turn_id,
                        "node.phone_clock",
                        "non_local_caller",
                    )
                    .await;
                    return send_reply(
                        &reply_tx,
                        Reply::Error {
                            message: "phone_clock is only permitted via local daemon socket"
                                .to_string(),
                        },
                    )
                    .await;
                }
            }
            let reply = dispatch_phone_json_rpc(
                svc,
                &trust,
                "phone_clock",
                "node.phone_clock",
                device.as_deref(),
                caller_turn_id,
                hosts_call.as_ref(),
                Duration::from_secs(20),
                |auth| crate::protocol::NodeRpc::PhoneClock { action, auth },
            )
            .await;
            send_reply(&reply_tx, reply).await
        }
        Request::PhoneDevice {
            device,
            action,
            caller_turn_id,
        } => {
            match trust {
                CallerTrust::LocalUnix => {}
                CallerTrust::MtlsDevice(_) | CallerTrust::SandboxCaller { .. } => {
                    audit_host_denied(
                        svc,
                        &trust,
                        caller_turn_id,
                        "node.phone_device",
                        "non_local_caller",
                    )
                    .await;
                    return send_reply(
                        &reply_tx,
                        Reply::Error {
                            message: "phone_device is only permitted via local daemon socket"
                                .to_string(),
                        },
                    )
                    .await;
                }
            }
            let reply = dispatch_phone_json_rpc(
                svc,
                &trust,
                "phone_device",
                "node.phone_device",
                device.as_deref(),
                caller_turn_id,
                hosts_call.as_ref(),
                Duration::from_secs(20),
                |auth| crate::protocol::NodeRpc::PhoneDevice { action, auth },
            )
            .await;
            send_reply(&reply_tx, reply).await
        }
        Request::PhoneNotifications {
            device,
            action,
            caller_turn_id,
        } => {
            match trust {
                CallerTrust::LocalUnix => {}
                CallerTrust::MtlsDevice(_) | CallerTrust::SandboxCaller { .. } => {
                    audit_host_denied(
                        svc,
                        &trust,
                        caller_turn_id,
                        "node.phone_notifications",
                        "non_local_caller",
                    )
                    .await;
                    return send_reply(
                        &reply_tx,
                        Reply::Error {
                            message:
                                "phone_notifications is only permitted via local daemon socket"
                                    .to_string(),
                        },
                    )
                    .await;
                }
            }
            let reply = dispatch_phone_json_rpc(
                svc,
                &trust,
                "phone_notifications",
                "node.phone_notifications",
                device.as_deref(),
                caller_turn_id,
                hosts_call.as_ref(),
                Duration::from_secs(20),
                |auth| crate::protocol::NodeRpc::PhoneNotifications { action, auth },
            )
            .await;
            send_reply(&reply_tx, reply).await
        }
        Request::PhoneUi {
            device,
            action,
            caller_turn_id,
        } => {
            match trust {
                CallerTrust::LocalUnix => {}
                CallerTrust::MtlsDevice(_) | CallerTrust::SandboxCaller { .. } => {
                    audit_host_denied(
                        svc,
                        &trust,
                        caller_turn_id,
                        "node.phone_ui",
                        "non_local_caller",
                    )
                    .await;
                    return send_reply(
                        &reply_tx,
                        Reply::Error {
                            message: "phone_ui is only permitted via local daemon socket"
                                .to_string(),
                        },
                    )
                    .await;
                }
            }
            let timeout = match &action {
                crate::protocol::PhoneUiAction::ScrollCollect { .. } => Duration::from_secs(120),
                crate::protocol::PhoneUiAction::Batch { .. }
                | crate::protocol::PhoneUiAction::GesturePath { .. } => Duration::from_secs(45),
                _ => Duration::from_secs(25),
            };
            let reply = dispatch_phone_json_rpc(
                svc,
                &trust,
                "phone_ui",
                "node.phone_ui",
                device.as_deref(),
                caller_turn_id,
                hosts_call.as_ref(),
                timeout,
                |auth| crate::protocol::NodeRpc::PhoneUi { action, auth },
            )
            .await;
            send_reply(&reply_tx, reply).await
        }
        Request::PhoneScreenshot {
            device,
            max_width,
            quality,
            caller_turn_id,
        } => {
            match trust {
                CallerTrust::LocalUnix => {}
                CallerTrust::MtlsDevice(_) | CallerTrust::SandboxCaller { .. } => {
                    audit_host_denied(
                        svc,
                        &trust,
                        caller_turn_id,
                        "node.phone_ui",
                        "non_local_caller",
                    )
                    .await;
                    return send_reply(
                        &reply_tx,
                        Reply::Error {
                            message: "phone_screenshot is only permitted via local daemon socket"
                                .to_string(),
                        },
                    )
                    .await;
                }
            }
            let auth = match svc
                .handle
                .authorize_host_rpc("phone_screenshot", caller_turn_id, hosts_call.as_ref())
                .await
            {
                Ok(auth) => auth,
                Err(denied) => {
                    audit_host_unauthorized(svc, &trust, caller_turn_id, "node.phone_ui", &denied)
                        .await;
                    return send_reply(
                        &reply_tx,
                        Reply::Error {
                            message: denied.message,
                        },
                    )
                    .await;
                }
            };
            let origin_dev = svc.handle.turn_origin_device_id(auth.turn_id);
            let target_info = match svc
                .nodes
                .resolve_mobile(device.as_deref(), origin_dev.as_deref())
            {
                Ok(info) => info,
                Err(code) => {
                    return send_reply(
                        &reply_tx,
                        Reply::Error {
                            message: format!("mobile device unavailable: {code:?}"),
                        },
                    )
                    .await;
                }
            };
            let reply = match svc
                .nodes
                .call_rpc(
                    &target_info.device_id,
                    crate::protocol::NodeRpc::PhoneUi {
                        action: crate::protocol::PhoneUiAction::Screenshot { max_width, quality },
                        auth: auth.clone(),
                    },
                    Some(&auth),
                    Duration::from_secs(20),
                )
                .await
            {
                Ok(crate::protocol::NodeRpcResult::PhoneScreenshot {
                    mime_type,
                    data_base64,
                    width,
                    height,
                    screen_width,
                    screen_height,
                    package_name,
                }) => Reply::PhoneScreenshot {
                    device_id: target_info.device_id,
                    device_name: target_info.name,
                    mime_type,
                    data_base64,
                    width,
                    height,
                    screen_width,
                    screen_height,
                    package_name,
                },
                Ok(crate::protocol::NodeRpcResult::Error { code, message }) => Reply::Error {
                    message: format!("{code:?}: {message}"),
                },
                Ok(other) => Reply::Error {
                    message: format!(
                        "unexpected mobile reply for phone_screenshot: {}",
                        other.kind_name()
                    ),
                },
                Err(code) => Reply::Error {
                    message: format!("mobile `{}` screenshot failed: {code:?}", target_info.name),
                },
            };
            send_reply(&reply_tx, reply).await
        }
        Request::PhoneTask {
            device,
            prompt,
            profile,
            new_session,
            max_wait_secs,
            caller_turn_id,
        } => {
            if let Some(reply) = handle_phone_task(
                svc,
                &trust,
                &reply_tx,
                PhoneTaskArgs {
                    device,
                    prompt,
                    profile,
                    new_session,
                    max_wait_secs,
                    caller_turn_id,
                },
                hosts_call.as_ref(),
            )
            .await
            {
                send_reply(&reply_tx, reply).await
            } else {
                Ok(())
            }
        }
    }
}

struct PhoneTaskArgs {
    device: Option<String>,
    prompt: String,
    profile: Option<String>,
    new_session: bool,
    max_wait_secs: Option<u64>,
    caller_turn_id: Option<u64>,
}

async fn handle_phone_task(
    svc: &DaemonServices,
    trust: &CallerTrust,
    reply_tx: &tokio::sync::mpsc::Sender<Reply>,
    args: PhoneTaskArgs,
    hosts_call: Option<&crate::mcp::HostsCallKey>,
) -> Option<Reply> {
    const EVENT: &str = "node.phone_task";
    let error = |message: String| Some(Reply::Error { message });
    match trust {
        CallerTrust::LocalUnix => {}
        CallerTrust::MtlsDevice(_) | CallerTrust::SandboxCaller { .. } => {
            audit_host_denied(svc, trust, args.caller_turn_id, EVENT, "non_local_caller").await;
            return error("phone_task is only permitted via local daemon socket".to_string());
        }
    }
    let auth = match svc
        .handle
        .authorize_host_rpc("phone_task", args.caller_turn_id, hosts_call)
        .await
    {
        Ok(auth) => auth,
        Err(denied) => {
            audit_host_unauthorized(svc, trust, args.caller_turn_id, EVENT, &denied).await;
            return error(denied.message);
        }
    };
    if args.prompt.trim().is_empty() {
        return error("the task for the phone sub-agent is empty".to_string());
    }
    if args.prompt.len() > protocol::MAX_PROMPT_TEXT_BYTES {
        return error(format!(
            "the phone task is longer than {} bytes",
            protocol::MAX_PROMPT_TEXT_BYTES
        ));
    }
    let origin_dev = svc.handle.turn_origin_device_id(auth.turn_id);
    let target = match svc
        .nodes
        .resolve_mobile(args.device.as_deref(), origin_dev.as_deref())
    {
        Ok(target) => target,
        Err(code) => return error(format!("mobile device unavailable: {code:?}")),
    };
    let caps = target.capabilities;
    if !(caps.phone_ui || caps.phone_device || caps.phone_clock || caps.phone_notifications) {
        return error(format!(
            "mobile `{}` has no remote phone-control capabilities enabled",
            target.name
        ));
    }
    let default_wait = svc
        .config
        .phone_agent
        .max_wait_secs
        .clamp(1, protocol::MAX_PHONE_TASK_WAIT_SECS);
    let wait_secs = args
        .max_wait_secs
        .unwrap_or(default_wait)
        .clamp(1, protocol::MAX_PHONE_TASK_WAIT_SECS);
    let (cancel_tx, cancel_rx) = oneshot::channel();
    let spec = conductor::PhoneTaskSpec {
        auth: auth.clone(),
        device_id: target.device_id.clone(),
        device_name: target.name.clone(),
        prompt: args.prompt,
        profile: args.profile,
        new_session: args.new_session,
        timeout: Duration::from_secs(wait_secs),
    };
    let result = tokio::select! {
        res = svc.handle.run_phone_task(spec, cancel_rx) => res,
        () = reply_tx.closed() => {
            let _ = cancel_tx.send(());
            tracing::debug!("phone_task client disconnected while waiting");
            return None;
        }
    };
    match result {
        Ok(outcome) => {
            let _ = svc
                .store
                .append_audit_event(crate::store::NewAuditEvent {
                    created_at: crate::store::unix_timestamp_ms(),
                    actor: "human".to_string(),
                    device_id: Some(target.device_id.clone()),
                    turn_id: Some(auth.turn_id),
                    event_type: EVENT.to_string(),
                    summary: format!("phone_task {:?}", outcome.status),
                    outcome: match outcome.status {
                        protocol::PhoneTaskStatus::Completed => crate::store::AuditOutcome::Ok,
                        _ => crate::store::AuditOutcome::Error,
                    },
                    meta: serde_json::json!({
                        "profile": outcome.profile,
                        "reused_session": outcome.reused_session,
                        "duration_ms": outcome.duration_ms,
                        "steps": outcome.steps,
                    }),
                })
                .await;
            Some(Reply::PhoneTaskResult {
                device_id: target.device_id,
                device_name: target.name,
                profile: outcome.profile,
                reused_session: outcome.reused_session,
                status: outcome.status,
                text: outcome.text,
                duration_ms: outcome.duration_ms,
                steps: outcome.steps,
            })
        }
        Err(message) => error(message),
    }
}

/// The arguments of `Request::HostAsk`.
struct HostAsk {
    host: String,
    prompt: String,
    cwd: Option<String>,
    profile: Option<String>,
    new_session: bool,
    max_wait_secs: Option<u64>,
    caller_turn_id: Option<u64>,
}

/// Cancels a started host task unless the conductor took it over: the
/// request's future can be dropped at any await.
struct HostTaskGuard<'a> {
    hosts: &'a Arc<crate::server::host_agent::HostAgentManager>,
    task_id: Option<String>,
}

impl Drop for HostTaskGuard<'_> {
    fn drop(&mut self) {
        if let Some(task_id) = self.task_id.take() {
            self.hosts.cancel(&task_id);
        }
    }
}

/// `host_ask`: start a task on a host's agent and wait for it, at most
/// `MAX_HOST_ASK_WAIT_SECS` counted from here, because agy gives a tool call
/// 180 s in all. `None` when the caller left meanwhile.
async fn handle_host_ask(
    svc: &DaemonServices,
    trust: &CallerTrust,
    reply_tx: &tokio::sync::mpsc::Sender<Reply>,
    ask: HostAsk,
    hosts_call: Option<&crate::mcp::HostsCallKey>,
) -> Option<Reply> {
    const EVENT: &str = "node.agent_start";
    let received = std::time::Instant::now();
    let error = |message: String| Some(Reply::Error { message });
    match trust {
        CallerTrust::LocalUnix => {}
        CallerTrust::MtlsDevice(_) | CallerTrust::SandboxCaller { .. } => {
            audit_host_denied(svc, trust, ask.caller_turn_id, EVENT, "non_local_caller").await;
            return error("host_ask is only permitted via local daemon socket".to_string());
        }
    }
    let auth = match svc
        .handle
        .authorize_host_rpc("host_ask", ask.caller_turn_id, hosts_call)
        .await
    {
        Ok(auth) => auth,
        Err(denied) => {
            audit_host_unauthorized(svc, trust, ask.caller_turn_id, EVENT, &denied).await;
            return error(denied.message);
        }
    };
    if ask.prompt.trim().is_empty() {
        return error("the task for the host is empty".to_string());
    }
    if ask.prompt.len() > protocol::MAX_PROMPT_TEXT_BYTES {
        return error(format!(
            "the task is longer than {} bytes",
            protocol::MAX_PROMPT_TEXT_BYTES
        ));
    }
    let target = match svc.nodes.resolve_host(&ask.host) {
        Ok(target) => target,
        Err(code) => return error(format!("host `{}` unavailable: {code:?}", ask.host)),
    };
    let grace = Duration::from_secs(
        ask.max_wait_secs
            .unwrap_or(protocol::MAX_HOST_ASK_WAIT_SECS)
            .min(protocol::MAX_HOST_ASK_WAIT_SECS),
    );

    let started = match svc
        .host_agents
        .start(
            &target,
            auth.clone(),
            ask.prompt,
            ask.cwd,
            ask.profile,
            ask.new_session,
        )
        .await
    {
        Ok(started) => started,
        Err(message) => return error(message),
    };
    let mut guard = HostTaskGuard {
        hosts: &svc.host_agents,
        task_id: Some(started.task_id.clone()),
    };

    let (cancel_tx, cancel_rx) = oneshot::channel();
    let waited = tokio::select! {
        waited = svc.handle.host_ask_wait(
            auth.turn_id,
            started.task_id.clone(),
            target.name.clone(),
            grace.saturating_sub(received.elapsed()),
            cancel_rx,
        ) => waited,
        () = reply_tx.closed() => {
            let _ = cancel_tx.send(());
            tracing::debug!("host_ask client disconnected while waiting");
            return None;
        }
    };
    // From here the conductor has decided what becomes of the task.
    guard.task_id = None;
    use crate::server::host_agent::HostTaskEnd;
    let outcome = match waited {
        Ok(Some(end)) => match &*end {
            HostTaskEnd::Completed {
                text,
                artifact_path,
                truncated,
                duration_ms,
            } => protocol::HostAskOutcome::Completed {
                text: text.clone(),
                artifact_path: artifact_path.clone(),
                truncated: *truncated,
                duration_ms: *duration_ms,
            },
            HostTaskEnd::Failed { message } => protocol::HostAskOutcome::Failed {
                message: message.clone(),
            },
            HostTaskEnd::Cancelled => protocol::HostAskOutcome::Cancelled,
        },
        Ok(None) => protocol::HostAskOutcome::Running,
        Err(message) => return error(message),
    };
    Some(Reply::HostAskResult {
        host: target.name,
        device_id: target.device_id,
        task_id: started.task_id,
        reused_session: started.reused_session,
        outcome,
    })
}

/// How long a file may take to cross the connection to a host node. agy cuts
/// an MCP call off after 180 s.
const HOST_FILE_TIMEOUT: Duration = Duration::from_secs(120);

/// The checks and the call that `host_read_file` and `host_push_file` share.
/// Fails with the message for the agent.
#[allow(clippy::too_many_arguments)]
async fn call_host_file_rpc(
    svc: &DaemonServices,
    trust: &CallerTrust,
    tool_name: &str,
    event_type: &str,
    host: &str,
    caller_turn_id: Option<u64>,
    hosts_call: Option<&crate::mcp::HostsCallKey>,
    build_rpc: impl FnOnce(protocol::NodeExecAuth) -> std::result::Result<protocol::NodeRpc, String>,
) -> std::result::Result<(protocol::HostSummary, protocol::NodeRpcResult), String> {
    match trust {
        CallerTrust::LocalUnix => {}
        CallerTrust::MtlsDevice(_) | CallerTrust::SandboxCaller { .. } => {
            audit_host_denied(svc, trust, caller_turn_id, event_type, "non_local_caller").await;
            return Err(format!(
                "{tool_name} is only permitted via local daemon socket"
            ));
        }
    }
    let auth = match svc
        .handle
        .authorize_host_rpc(tool_name, caller_turn_id, hosts_call)
        .await
    {
        Ok(auth) => auth,
        Err(denied) => {
            audit_host_unauthorized(svc, trust, caller_turn_id, event_type, &denied).await;
            return Err(denied.message);
        }
    };
    let target = svc
        .nodes
        .resolve_host(host)
        .map_err(|code| format!("host `{host}` unavailable: {code:?}"))?;
    let result = svc
        .nodes
        .call_rpc(
            &target.device_id,
            build_rpc(auth.clone())?,
            Some(&auth),
            HOST_FILE_TIMEOUT,
        )
        .await
        .map_err(|code| match code {
            protocol::NodeErrorCode::Timeout | protocol::NodeErrorCode::Offline => format!(
                "host `{host}` did not answer {tool_name} ({code:?}). If it was a write, it \
                 may still have happened: look before you repeat it."
            ),
            _ => format!("host `{host}` {tool_name} failed: {code:?}"),
        })?;
    Ok((target, result))
}

/// The reply for a file RPC that brought no file. Never prints `result`: it
/// may hold one.
fn unexpected_file_result(
    tool_name: &str,
    target: &protocol::HostSummary,
    result: protocol::NodeRpcResult,
) -> Reply {
    let message = match result {
        protocol::NodeRpcResult::Error { code, message } => format!("{code:?}: {message}"),
        _ => format!(
            "host `{}` sent an unusable answer to {tool_name}",
            target.name
        ),
    };
    Reply::Error { message }
}

/// The device for a tool whose `host` may be left out, or the error that tells
/// the agent to name one.
fn named_or_origin_device(
    svc: &DaemonServices,
    host: Option<&str>,
    turn_id: u64,
) -> std::result::Result<protocol::HostSummary, String> {
    use crate::protocol::NodeErrorCode;

    let origin = svc.handle.turn_origin_device_id(turn_id);
    svc.nodes
        .resolve_named_or_origin(host, origin.as_deref())
        .map_err(|code| match (host, code) {
            (Some(host), code) => format!("host `{host}` unavailable: {code:?}"),
            (None, NodeErrorCode::InvalidArgument) => {
                "this request came from no connected device: pass `host`".to_string()
            }
            (None, code) => format!(
                "the device this request came from is unavailable ({code:?}): pass another `host`"
            ),
        })
}

#[allow(clippy::too_many_arguments)]
async fn dispatch_phone_json_rpc<F>(
    svc: &DaemonServices,
    trust: &CallerTrust,
    tool_name: &str,
    event_type: &str,
    device: Option<&str>,
    caller_turn_id: Option<u64>,
    hosts_call: Option<&crate::mcp::HostsCallKey>,
    timeout: Duration,
    build_rpc: F,
) -> Reply
where
    F: FnOnce(crate::protocol::NodeExecAuth) -> crate::protocol::NodeRpc,
{
    let auth = match svc
        .handle
        .authorize_host_rpc(tool_name, caller_turn_id, hosts_call)
        .await
    {
        Ok(auth) => auth,
        Err(denied) => {
            audit_host_unauthorized(svc, trust, caller_turn_id, event_type, &denied).await;
            return Reply::Error {
                message: denied.message,
            };
        }
    };
    let origin_dev = svc.handle.turn_origin_device_id(auth.turn_id);
    let target_info = match svc.nodes.resolve_mobile(device, origin_dev.as_deref()) {
        Ok(info) => info,
        Err(code) => {
            return Reply::Error {
                message: format!("mobile device unavailable: {code:?}"),
            };
        }
    };
    match svc
        .nodes
        .call_rpc(
            &target_info.device_id,
            build_rpc(auth.clone()),
            Some(&auth),
            timeout,
        )
        .await
    {
        Ok(crate::protocol::NodeRpcResult::PhoneJson { data }) => Reply::PhoneResult {
            device_id: target_info.device_id,
            device_name: target_info.name,
            data,
        },
        Ok(crate::protocol::NodeRpcResult::Ok) => Reply::PhoneResult {
            device_id: target_info.device_id,
            device_name: target_info.name,
            data: serde_json::json!({ "ok": true }),
        },
        Ok(crate::protocol::NodeRpcResult::Error { code, message }) => Reply::Error {
            message: format!("{code:?}: {message}"),
        },
        Ok(other) => Reply::Error {
            message: format!(
                "unexpected mobile reply for {tool_name}: {}",
                other.kind_name()
            ),
        },
        Err(code) => Reply::Error {
            message: format!("mobile `{}` {tool_name} failed: {code:?}", target_info.name),
        },
    }
}

async fn audit_host_denied(
    svc: &DaemonServices,
    trust: &CallerTrust,
    turn_id: Option<u64>,
    event_type: &str,
    reason: &str,
) {
    let meta = serde_json::json!({ "reason": reason });
    audit_host_refusal(svc, trust, turn_id, event_type, reason, meta).await;
}

/// A pushed file above this is decoded and hashed on a blocking thread. The
/// two take about 2 ms per MiB when optimized, which a worker of the runtime
/// should not spend on one request.
const HASH_ON_WORKER_MAX: usize = 64 * 1024;

/// A request from the local socket with its [`crate::mcp::HostsCallKey`],
/// which only a request of `mcp-hosts` has. The wait for its call starts
/// after the key is made.
async fn hosts_call_of(
    request: Request,
) -> std::result::Result<(Request, Option<crate::mcp::HostsCallKey>), tokio::task::JoinError> {
    let keyed = |request: Request| {
        let key = crate::mcp::HostsCallKey::from_request(&request);
        (request, key)
    };
    match &request {
        Request::HostPushFile { data_base64, .. } if data_base64.0.len() > HASH_ON_WORKER_MAX => {
            tokio::task::spawn_blocking(move || keyed(request)).await
        }
        _ => Ok(keyed(request)),
    }
}

/// A refusal of [`conductor::Handle::authorize_host_rpc`]: `unauthorized_lane`
/// as before, with the typed cause and how long the request waited for its
/// call. Metadata only, like every audit entry: no argument of the request.
async fn audit_host_unauthorized(
    svc: &DaemonServices,
    trust: &CallerTrust,
    turn_id: Option<u64>,
    event_type: &str,
    denied: &conductor::HostAuthDenied,
) {
    let cause = denied.reason.as_str();
    let meta = serde_json::json!({
        "reason": "unauthorized_lane",
        "cause": cause,
        "wait_ms": u64::try_from(denied.waited.as_millis()).unwrap_or(u64::MAX),
    });
    let reason = format!("unauthorized_lane: {cause}");
    audit_host_refusal(svc, trust, turn_id, event_type, &reason, meta).await;
}

async fn audit_host_refusal(
    svc: &DaemonServices,
    trust: &CallerTrust,
    turn_id: Option<u64>,
    event_type: &str,
    reason: &str,
    meta: serde_json::Value,
) {
    let device_id = match trust {
        CallerTrust::MtlsDevice(dev) => Some(dev.id.clone()),
        CallerTrust::LocalUnix | CallerTrust::SandboxCaller { .. } => None,
    };
    let _ = svc
        .store
        .append_audit_event(store::NewAuditEvent {
            created_at: store::unix_timestamp_ms(),
            actor: trust.actor_label().to_string(),
            device_id,
            turn_id: turn_id.filter(|&t| t > 0),
            event_type: event_type.to_string(),
            summary: format!("{event_type} denied ({reason})"),
            outcome: store::AuditOutcome::Denied,
            meta,
        })
        .await;
}

async fn audit_coding_auth_denied(
    svc: &DaemonServices,
    trust: &CallerTrust,
    turn_id: Option<u64>,
    op: &str,
    denied: &CodingAuthDenied,
) {
    let device_id = match trust {
        CallerTrust::MtlsDevice(dev) => Some(dev.id.clone()),
        CallerTrust::LocalUnix | CallerTrust::SandboxCaller { .. } => None,
    };
    let reason = denied.reason;
    let mut meta = serde_json::json!({
        "op": op,
        "reason": reason,
    });
    if let Some(blocking) = denied.blocking_turn_id {
        meta["blocking_turn_id"] = serde_json::json!(blocking);
    }
    let _ = svc
        .store
        .append_audit_event(store::NewAuditEvent {
            created_at: store::unix_timestamp_ms(),
            actor: trust.actor_label().to_string(),
            device_id,
            turn_id: turn_id.filter(|&t| t > 0),
            event_type: "coding_auth_denied".to_string(),
            summary: format!("{op} denied ({reason})"),
            outcome: store::AuditOutcome::Denied,
            meta,
        })
        .await;
}

enum CodingAuthScope<'a> {
    Start { target: Option<&'a str> },
    ExistingSession { session_id: &'a str },
}

/// An authorized coding request.
struct CodingGrant {
    auth: protocol::NodeExecAuth,
    /// For the client: the session starts without a turn whose cancel stops
    /// it, and why.
    warning: Option<String>,
}

impl CodingGrant {
    /// The turn the session is tied to, when the request was authorized in
    /// the name of one.
    fn parent_turn_id(&self) -> Option<u64> {
        (self.auth.turn_id != protocol::DIRECT_HUMAN_CODING_TURN_ID).then_some(self.auth.turn_id)
    }
}

/// A refused coding request: the reason for the audit row, the message for
/// the client and, when one stands in the way, the automated, restricted or
/// caller turn.
struct CodingAuthDenied {
    reason: &'static str,
    message: String,
    blocking_turn_id: Option<u64>,
}

impl CodingAuthDenied {
    fn new(reason: &'static str, message: String) -> Self {
        Self {
            reason,
            message,
            blocking_turn_id: None,
        }
    }

    fn unauthorized_lane(denied: conductor::CodingDenied) -> Self {
        Self {
            reason: "unauthorized_lane",
            message: denied.message,
            blocking_turn_id: denied.blocking_turn_id,
        }
    }
}

/// Authoritatively determine server-side `NodeExecAuth` for a coding RPC (`SEC-4`),
/// enforcing:
/// - `SandboxCaller` is unconditionally denied.
/// - `MtlsDevice` with `DeviceRole::HostNode` is scoped strictly to `sandbox` or its own
///   `local:<device_id>` (forbidding cross-node control).
/// - `LocalUnix` authorizes ONLY from live running interactive human Thread turns in
///   conductor or direct unattributed human CLI, both only while no automated,
///   restricted or caller turn exists, NEVER from historical `turn_meta` or persisted
///   SQLite turns.
///
/// The turn a new session is tied to is part of the result, not an argument: `turn_id`
/// is the one the client named, if it named one.
fn authorize_coding_request(
    svc: &DaemonServices,
    trust: &CallerTrust,
    turn_id: Option<u64>,
    from_agent_turn: bool,
    scope: CodingAuthScope<'_>,
) -> std::result::Result<CodingGrant, CodingAuthDenied> {
    match trust {
        CallerTrust::SandboxCaller { .. } => Err(CodingAuthDenied::new(
            "sandbox_caller_denied",
            "sandbox caller token is not permitted to invoke coding RPCs (SEC-4)".to_string(),
        )),
        CallerTrust::MtlsDevice(dev) => {
            if dev.role == store::DeviceRole::HostNode {
                match scope {
                    CodingAuthScope::Start { target } => {
                        if let Some(raw) = target.map(str::trim).filter(|s| !s.is_empty()) {
                            match protocol::CodingTarget::parse(raw) {
                                Ok(protocol::CodingTarget::Sandbox)
                                | Ok(protocol::CodingTarget::Auto) => {}
                                Ok(protocol::CodingTarget::Local(host)) if host.is_empty() => {}
                                Ok(protocol::CodingTarget::Local(host)) => {
                                    let resolved_id =
                                        svc.nodes.resolve_host(&host).ok().map(|h| h.device_id);
                                    let is_self = match resolved_id {
                                        Some(ref resolved) => resolved == &dev.id,
                                        None => {
                                            host == dev.id || host.eq_ignore_ascii_case(&dev.name)
                                        }
                                    };
                                    if !is_self {
                                        return Err(CodingAuthDenied::new(
                                            "cross_node_denied",
                                            format!(
                                                "host node `{}` is not permitted to target different host `{host}`",
                                                dev.name
                                            ),
                                        ));
                                    }
                                }
                                Err(e) => {
                                    return Err(CodingAuthDenied::new(
                                        "invalid_target",
                                        format!("{e:#}"),
                                    ));
                                }
                            }
                        }
                    }
                    CodingAuthScope::ExistingSession { session_id } => {
                        if let Ok(Some(rec)) = store::get_coding_session(&svc.state_dir, session_id)
                        {
                            let own_target = protocol::CodingTarget::format_local_device(&dev.id);
                            if rec.target_host != "sandbox" && rec.target_host != own_target {
                                return Err(CodingAuthDenied::new(
                                    "cross_node_denied",
                                    format!(
                                        "host node `{}` is not permitted to manage coding session owned by `{}`",
                                        dev.name, rec.target_host
                                    ),
                                ));
                            }
                        }
                    }
                }
            }
            svc.handle
                .authorize_device_coding_turn(turn_id, from_agent_turn)
                .map(|(auth, warning)| CodingGrant { auth, warning })
                .map_err(CodingAuthDenied::unauthorized_lane)
        }
        CallerTrust::LocalUnix => svc
            .handle
            .authorize_coding_turn(turn_id, from_agent_turn)
            .map(|auth| CodingGrant {
                auth,
                warning: None,
            })
            .map_err(CodingAuthDenied::unauthorized_lane),
    }
}

fn resolve_coding_start_defaults(
    config: &Config,
    state_dir: &Path,
    explicit_cli: Option<CodingCli>,
    explicit_project: Option<String>,
    cwd: Option<&Path>,
) -> (CodingCli, Option<String>, String, Vec<String>) {
    let mut matched_work: Option<bool> = None;
    let mut project_repos: Vec<String> = Vec::new();
    let project_slug = if let Some(slug) = explicit_project {
        if config.projects.enabled
            && let Ok(Some(summary)) = crate::projects::get_project(config, state_dir, &slug)
        {
            matched_work = summary.work;
            project_repos = summary.repos;
        }
        Some(slug)
    } else if config.projects.enabled
        && let Some(dir) = cwd.filter(|p| !p.as_os_str().is_empty())
    {
        crate::projects::find_projects_for_cwd(config, state_dir, dir)
            .ok()
            .and_then(|list| {
                list.into_iter()
                    .find(|p| p.status != crate::projects::ProjectStatus::Archived)
            })
            .map(|summary| {
                matched_work = summary.work;
                project_repos = summary.repos;
                summary.slug
            })
    } else {
        None
    };

    let agent_cfg = project_slug
        .as_deref()
        .and_then(|slug| crate::projects::load_agent_config(state_dir, slug).ok())
        .unwrap_or_default();

    let resolved_cli = explicit_cli
        .or_else(|| {
            agent_cfg
                .preferred_cli
                .as_deref()
                .and_then(CodingCli::parse)
        })
        .or_else(|| {
            (matched_work == Some(true))
                .then(|| CodingCli::parse(&config.coding.work_cli))
                .flatten()
        })
        .unwrap_or_else(|| CodingCli::parse(&config.coding.default_cli).unwrap_or(CodingCli::Agy));

    (
        resolved_cli,
        project_slug,
        agent_cfg.workflow_instructions,
        project_repos,
    )
}

/// Returns true when `instructions` consists solely of the legacy auto-generated
/// `"Follow <cwd>/CLAUDE.md (read it before making changes...)"` boilerplate
/// pointing at `<cwd>/CLAUDE.md`, which Claude Code already loads automatically.
fn is_legacy_claude_md_boilerplate(instructions: &str, cwd: &Path) -> bool {
    const LEGACY_SUFFIX_DOT: &str =
        "; do not create git worktrees unless instructed there or requested).";
    const LEGACY_SUFFIX_NO_DOT: &str =
        "; do not create git worktrees unless instructed there or requested)";
    let trimmed = instructions.trim();
    let Some(rest) = trimmed.strip_prefix("Follow ") else {
        return false;
    };
    let Some((raw_path, suffix)) = rest.split_once(" (read it before making changes") else {
        return false;
    };
    if suffix != LEGACY_SUFFIX_DOT && suffix != LEGACY_SUFFIX_NO_DOT {
        return false;
    }
    let path_str = raw_path.trim();
    if path_str.is_empty() {
        return false;
    }
    let target = Path::new(path_str);
    let expected = cwd.join("CLAUDE.md");
    if target == expected {
        return true;
    }
    if let (Ok(a), Ok(b)) = (
        std::fs::canonicalize(target),
        std::fs::canonicalize(&expected),
    ) {
        return a == b;
    }
    false
}

fn show_raw_reply(reason: impl Into<String>) -> Reply {
    Reply::NotifyRelease {
        action: NotifyReleaseAction::ShowRaw,
        turn_id: None,
        token: None,
        context_note: None,
        draft_text: None,
        readonly: None,
        reason: Some(reason.into()),
    }
}

async fn handle_notify_hold(
    svc: &DaemonServices,
    reply_tx: &tokio::sync::mpsc::Sender<Reply>,
    incoming: IncomingNotification,
) -> Result<()> {
    // Immediate < 1 ms fail-open when keyring is locked so lock-screen toasts
    // are never held.
    if svc.handle.is_locked() {
        return send_reply(reply_tx, show_raw_reply("keyring_locked")).await;
    }

    // Tier 2 deterministic AI-less filter (< 50 us).
    let prepared = match svc.notify_filter.evaluate(&incoming) {
        FilterDecision::Drop(reason) => {
            return send_reply(reply_tx, show_raw_reply(reason.as_str())).await;
        }
        FilterDecision::Allow(prepared) => prepared,
    };

    svc.messenger
        .record_notify_hold(&prepared.channel, &prepared.chat_target, &prepared.body);
    if !prepared.chat_target.eq_ignore_ascii_case(&prepared.sender) {
        svc.messenger
            .record_notify_hold(&prepared.channel, &prepared.sender, &prepared.body);
    }

    let max_hold_ms = (svc.config.notifications.max_hold_secs * 1000.0).round() as u64;
    send_reply(reply_tx, Reply::NotifyAccepted { max_hold_ms }).await?;

    // Opportunistically fetch bidirectional recent chat context from the
    // read-only messenger bridge (#36) within 150 ms, failing open to empty.
    let recent_chat = if let Some(platform) = messenger::channel_platform(&prepared.channel)
        && (svc.config.messenger.enabled || !svc.config.messenger.socket.as_os_str().is_empty())
        && let Some(bridge_sock) = messenger::resolve_bridge_socket(&svc.config)
    {
        messenger::fetch_recent_context(&bridge_sock, Some(platform), &prepared.chat_target, 10)
            .await
    } else {
        Vec::new()
    };

    // Stage 1 ultra-fast binary triage (`notifications.triage_profile`): decide
    // quickly whether the notification involves dates, availability, a specific
    // location, or event proposals/cancellations; otherwise release immediately.
    if svc.config.notifications.triage_profile.is_some() {
        let triage_prompt = notify_filter::build_triage_prompt(&prepared, &recent_chat);
        let triage_cancel = Arc::new(conductor::CancelToken::default());
        let triage_rx = svc
            .handle
            .triage_notification(triage_prompt, Arc::clone(&triage_cancel));
        let triage_res = tokio::select! {
            res = triage_rx => res,
            () = reply_tx.closed() => {
                tracing::debug!("notify_hold client disconnected during Stage 1 triage");
                triage_cancel.cancel(FailReason::Cancelled);
                return Ok(());
            }
        };
        match triage_res {
            Ok(Ok(true)) => {}
            Ok(Ok(false)) => {
                return send_reply(reply_tx, show_raw_reply("triage_skip")).await;
            }
            Ok(Err((reason, message))) => {
                if matches!(reason, FailReason::Timeout | FailReason::NetworkError) {
                    tracing::warn!(
                        "Stage 1 {} notification triage skipped ({}): {message}",
                        prepared.channel,
                        reason.headline()
                    );
                } else if !matches!(reason, FailReason::Cancelled | FailReason::KeyringLocked) {
                    svc.presenter.present(Presentation::Error {
                        summary: format!(
                            "{} triage failed ({})",
                            prepared.app_name, prepared.sender
                        ),
                        body: format!("{}: {message}", reason.headline()),
                        replaces_id: None,
                    });
                }
                return send_reply(reply_tx, show_raw_reply("triage_failed")).await;
            }
            Err(_) => {
                return send_reply(reply_tx, show_raw_reply("triage_failed")).await;
            }
        }
    }

    let prompt = notify_filter::build_enrichment_prompt_with_tools(
        &prepared,
        &recent_chat,
        &svc.config.notifications.allowed_mcp_tools,
    );
    let (tx, rx) = oneshot::channel();
    let turn_id = match svc.handle.ask(
        conductor::AskParams {
            text: prompt,
            new: true,
            profile: svc.config.notifications.profile.clone(),
            restricted: true,
            suppress_token: Some("HEARTBEAT_OK".to_string()),
            attachments: Vec::new(),
            source: InputSource::Cli,
            reply_to: None,
            distill: false,
            schedule_id: None,
            schedule_has_script: false,
            initial_icons: Vec::new(),
            actor: Actor::Automated,
            project: None,
            caller: None,
            caller_cwd: None,
            depth: 0,
            orchestrated_session_id: None,
            interrupt: false,
            thread_hop: 0,
            origin: None,
            sandbox_caller: false,
            asked_by_person: false,
        },
        Sink::Client(tx),
    ) {
        Ok(id) => id,
        Err(msg) => {
            tracing::warn!("notify_hold failed to queue restricted turn: {msg}");
            svc.presenter.present(Presentation::Error {
                summary: format!(
                    "{} enrichment failed ({})",
                    prepared.app_name, prepared.sender
                ),
                body: msg,
                replaces_id: None,
            });
            return send_reply(reply_tx, show_raw_reply("queue_full")).await;
        }
    };

    // Cancel the restricted drafting turn immediately if SwayNC closes the
    // socket (notification closed by app, watchdog expired, or SwayNC exited).
    let reply = tokio::select! {
        reply = rx => reply,
        () = reply_tx.closed() => {
            tracing::debug!("notify_hold client disconnected; cancelling restricted turn {turn_id}");
            svc.handle.cancel(Some(turn_id), FailReason::Cancelled);
            return Ok(());
        }
    };

    let text = match reply {
        Ok(Reply::Answer {
            text,
            suppressed: false,
            ..
        }) => text,
        Ok(Reply::Answer {
            suppressed: true, ..
        }) => {
            return send_reply(reply_tx, show_raw_reply("suppressed")).await;
        }
        Ok(Reply::Failed {
            reason, message, ..
        }) => {
            if reason == FailReason::NetworkError {
                tracing::warn!(
                    "{} notification enrichment skipped (network error): {message}",
                    prepared.channel
                );
            } else if !matches!(reason, FailReason::Cancelled | FailReason::KeyringLocked) {
                svc.presenter.present(Presentation::Error {
                    summary: format!(
                        "{} enrichment failed ({})",
                        prepared.app_name, prepared.sender
                    ),
                    body: format!("{}: {message}", reason.headline()),
                    replaces_id: None,
                });
            }
            return send_reply(reply_tx, show_raw_reply("failed")).await;
        }
        Ok(_) | Err(_) => {
            return send_reply(reply_tx, show_raw_reply("suppressed")).await;
        }
    };

    let EnrichmentResult::Enriched {
        context_note,
        draft_text,
    } = notify_filter::parse_enrichment_output(&text)
    else {
        return send_reply(reply_tx, show_raw_reply("suppressed")).await;
    };

    let now_ms = store::unix_timestamp_ms();
    let ttl_ms = (svc.config.notifications.draft_ttl_secs * 1000.0).round() as i64;
    let cp = match svc
        .store
        .create_draft_checkpoint(NewDraftCheckpoint {
            turn_id: Some(turn_id),
            channel: prepared.channel.clone(),
            app_name: prepared.app_name.clone(),
            sender: prepared.sender.clone(),
            chat_target: prepared.chat_target.clone(),
            source_notif_id: prepared.source_notif_id,
            window_class: prepared.window_class.clone(),
            context_note: context_note.clone().unwrap_or_default(),
            draft_text: draft_text.clone().unwrap_or_default(),
            created_at_ms: now_ms,
            expires_at_ms: now_ms.saturating_add(ttl_ms),
        })
        .await
    {
        Ok(cp) => cp,
        Err(e) => {
            tracing::warn!("cannot persist draft checkpoint for turn {turn_id}: {e:#}");
            svc.presenter.present(Presentation::Error {
                summary: format!(
                    "{} draft save failed ({})",
                    prepared.app_name, prepared.sender
                ),
                body: format!("{e:#}"),
                replaces_id: None,
            });
            return send_reply(reply_tx, show_raw_reply("store_error")).await;
        }
    };

    send_reply(
        reply_tx,
        Reply::NotifyRelease {
            action: NotifyReleaseAction::ShowEnriched,
            turn_id: Some(turn_id),
            token: Some(cp.token),
            context_note,
            draft_text,
            readonly: Some(prepared.readonly),
            reason: None,
        },
    )
    .await
}

async fn handle_draft_resume(
    svc: &DaemonServices,
    reply_tx: &tokio::sync::mpsc::Sender<Reply>,
    token: String,
    action: DraftAction,
) -> Result<()> {
    let peeked = match svc.store.get_draft_checkpoint(token.clone()).await {
        Ok(cp) => cp,
        Err(e) => {
            return send_reply(
                reply_tx,
                Reply::Error {
                    message: format!("reading draft checkpoint: {e:#}"),
                },
            )
            .await;
        }
    };

    // Enforce strict WhatsApp/Signal read-only guarantee: Paste always degrades
    // to clipboard-only Copy on read-only channels.
    let effective_action = match (&peeked, action) {
        (Some(cp), DraftAction::Paste) if notify_filter::is_readonly_channel(&cp.channel) => {
            DraftAction::Copy
        }
        _ => action,
    };

    let now_ms = store::unix_timestamp_ms();
    let claim = match svc
        .store
        .claim_draft_checkpoint(token, effective_action, now_ms)
        .await
    {
        Ok(claim) => claim,
        Err(e) => {
            return send_reply(
                reply_tx,
                Reply::Error {
                    message: format!("claiming draft checkpoint: {e:#}"),
                },
            )
            .await;
        }
    };

    match claim {
        CheckpointClaim::NotFound => {
            send_reply(
                reply_tx,
                Reply::Error {
                    message: "draft checkpoint not found".to_string(),
                },
            )
            .await
        }
        CheckpointClaim::Expired(cp) => {
            send_reply(
                reply_tx,
                Reply::DraftResumed {
                    id: cp.id,
                    turn_id: cp.turn_id,
                    action: effective_action,
                    status: "expired".to_string(),
                    message: "draft checkpoint expired".to_string(),
                },
            )
            .await
        }
        CheckpointClaim::AlreadyUsed(cp) => {
            // Allow opening the viewer for `Edit` even after an earlier `Copy`
            // claim (e.g. clicking Copy then Edit on the same SwayNC card),
            // while still reporting `already_used` for single-use token auditing.
            if effective_action == DraftAction::Edit && cp.status != DraftStatus::Dismissed {
                let present_cfg = svc.config.present.clone();
                let turn_id = cp.turn_id;
                let draft_text = cp.draft_text.clone();
                tokio::spawn(async move {
                    if let Err(e) =
                        present::open_draft_editor(&present_cfg, turn_id, &draft_text).await
                    {
                        tracing::debug!("draft edit viewer launch skipped/failed: {e:#}");
                    }
                });
            }
            send_reply(
                reply_tx,
                Reply::DraftResumed {
                    id: cp.id,
                    turn_id: cp.turn_id,
                    action: effective_action,
                    status: "already_used".to_string(),
                    message: format!("draft checkpoint already {}", cp.status),
                },
            )
            .await
        }
        CheckpointClaim::Claimed(cp) => {
            let message = match effective_action {
                DraftAction::Copy | DraftAction::Paste => {
                    if !cp.draft_text.is_empty() && !svc.config.present.clipboard.is_empty() {
                        let present_cfg = svc.config.present.clone();
                        let text = cp.draft_text.clone();
                        tokio::spawn(async move {
                            if let Err(e) = present::copy_to_clipboard(&present_cfg, &text).await {
                                tracing::debug!("draft copy_to_clipboard failed: {e:#}");
                            }
                        });
                    }
                    "copied draft to clipboard".to_string()
                }
                DraftAction::Edit => {
                    let present_cfg = svc.config.present.clone();
                    let turn_id = cp.turn_id;
                    let text = cp.draft_text.clone();
                    tokio::spawn(async move {
                        if !text.is_empty() && !present_cfg.clipboard.is_empty() {
                            let _ = present::copy_to_clipboard(&present_cfg, &text).await;
                        }
                        if let Err(e) =
                            present::open_draft_editor(&present_cfg, turn_id, &text).await
                        {
                            tracing::debug!("draft edit viewer launch skipped/failed: {e:#}");
                        }
                    });
                    "opened draft in Hey Computer".to_string()
                }
                DraftAction::Dismiss => "dismissed draft".to_string(),
            };
            send_reply(
                reply_tx,
                Reply::DraftResumed {
                    id: cp.id,
                    turn_id: cp.turn_id,
                    action: effective_action,
                    status: "claimed".to_string(),
                    message,
                },
            )
            .await
        }
    }
}

/// Send the replies of turn `id` to a streaming client until the turn ends or
/// the client goes away. Then the turn goes on in the background, or is
/// cancelled if it is not one to be shown (`detach_to_present`). `card` is the
/// one that started the turn.
pub(crate) async fn forward_stream(
    svc: &DaemonServices,
    reply_tx: &tokio::sync::mpsc::Sender<Reply>,
    id: u64,
    rx: &mut tokio::sync::mpsc::UnboundedReceiver<conductor::StreamDelivery>,
    detach_to_present: bool,
    card: Option<&crate::card_actions::CardOfTurn>,
) -> Result<()> {
    loop {
        let next = tokio::select! {
            item = rx.recv() => item,
            () = reply_tx.closed() => {
                if detach_to_present {
                    tracing::debug!(
                        "streaming client of request {id} detached; continuing in background"
                    );
                    detach_stream_rx(rx);
                } else {
                    tracing::debug!("the streaming client of request {id} left");
                    let (_, cancelled_turns) =
                        svc.handle.cancel_with_turn_ids(Some(id), FailReason::Cancelled);
                    if !cancelled_turns.is_empty() {
                        let _ = svc.coding.stop_for_parent_turns(&cancelled_turns).await;
                    }
                }
                return Ok(());
            }
        };
        match next {
            Some(mut item) => {
                let terminal = matches!(item.reply, Reply::Answer { .. } | Reply::Failed { .. });
                if let Some(card) = card
                    && let Some(result) = card.result_before(svc, id, &item.reply).await
                {
                    // If the client is gone, the answer finds out.
                    let _ = send_reply(reply_tx, result).await;
                }
                if let Err(err) = send_reply(reply_tx, item.reply.clone()).await {
                    if detach_to_present {
                        tracing::debug!(
                            "streaming client of request {id} write failed ({err:#}); detaching to background"
                        );
                        if let Some(fallback) = item.on_undelivered.take() {
                            fallback();
                        }
                        detach_stream_rx(rx);
                        return Ok(());
                    }
                    let (_, cancelled_turns) = svc
                        .handle
                        .cancel_with_turn_ids(Some(id), FailReason::Cancelled);
                    if !cancelled_turns.is_empty() {
                        let _ = svc.coding.stop_for_parent_turns(&cancelled_turns).await;
                    }
                    return Err(err);
                }
                if terminal {
                    return Ok(());
                }
            }
            None => {
                return send_reply(
                    reply_tx,
                    Reply::Failed {
                        id,
                        reason: FailReason::AgentDown,
                        message: "the daemon is shutting down".to_string(),
                    },
                )
                .await;
            }
        }
    }
}

/// Close a detached streaming receiver and invoke any terminal fallback
/// presentation that raced into the buffer right as the viewer closed.
pub(crate) fn detach_stream_rx(
    rx: &mut tokio::sync::mpsc::UnboundedReceiver<conductor::StreamDelivery>,
) {
    rx.close();
    while let Ok(mut item) = rx.try_recv() {
        if let Some(fallback) = item.on_undelivered.take() {
            fallback();
        }
    }
}

/// Completes when the client closes its side (or sends more, which it
/// should not).
async fn hung_up(reader: &mut BufReader<tokio::net::unix::OwnedReadHalf>) {
    let mut scratch = [0u8; 256];
    loop {
        match reader.read(&mut scratch).await {
            Ok(0) | Err(_) => return,
            Ok(_) => {}
        }
    }
}

pub(crate) async fn send_reply(tx: &tokio::sync::mpsc::Sender<Reply>, reply: Reply) -> Result<()> {
    tx.send(reply)
        .await
        .map_err(|_| anyhow::anyhow!("client disconnected"))
}

async fn send(write: &mut tokio::net::unix::OwnedWriteHalf, reply: &Reply) -> Result<()> {
    let mut line = protocol::encode(reply);
    line.push('\n');
    write.write_all(line.as_bytes()).await.context("replying")?;
    write.flush().await.context("replying")?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::present::{Presentation, Recorder};
    use crate::protocol::{InputSource, SpeakAction};
    use crate::store;
    use tokio::sync::oneshot;

    #[test]
    fn only_a_senders_own_machine_or_device_can_be_a_person() {
        let device = |role| {
            CallerTrust::MtlsDevice(crate::server::auth::AuthenticatedDevice {
                id: "dev-1".to_string(),
                name: "example".to_string(),
                role,
                platform: String::new(),
                capabilities: Vec::new(),
                cert_serial: String::new(),
                cert_fingerprint: String::new(),
            })
        };
        let sandbox = CallerTrust::SandboxCaller {
            session_id: "s".to_string(),
            sandbox_id: "b".to_string(),
            project_slug: None,
        };
        for (trust, expected) in [
            (CallerTrust::LocalUnix, true),
            (device(store::DeviceRole::HostNode), true),
            (device(store::DeviceRole::Mobile), true),
            (device(store::DeviceRole::Cli), true),
            (device(store::DeviceRole::Web), false),
            (sandbox, false),
        ] {
            assert_eq!(trust.can_be_a_person(), expected, "{trust:?}");
            assert_eq!(trust.may_use_cards(), expected, "{trust:?}");
            // As `turn_get`, whose only refusal is that of the sandbox.
            let reads = match trust {
                CallerTrust::LocalUnix | CallerTrust::MtlsDevice(_) => true,
                CallerTrust::SandboxCaller { .. } => false,
            };
            assert_eq!(trust.may_read_turns(), reads, "{trust:?}");
        }
    }

    /// Spawn an in-process daemon backed by a tiny Python ACP script to test
    /// streaming IPC, `mcp-ui` widget capture, voice vs. text modality, and
    /// `reply_to` Path A (live session) + Path B (DB-seeded session) resumption.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn streaming_widget_capture_voice_modality_and_reply_to_resumption() {
        let dir = std::env::temp_dir().join(format!("hc-daemon-p5-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let socket = dir.join("d.sock");
        let agent_script = dir.join("fake-acp.sh");
        let agent_log = dir.join("agent.log");

        std::fs::write(
            &agent_script,
            r#"#!/bin/sh
log_path="$1"
state_dir="$2"
seq=0

while IFS= read -r line; do
  [ -z "$line" ] && continue
  mid=$(printf '%s\n' "$line" | sed -n 's/.*"id":\([0-9][0-9]*\).*/\1/p')
  case "$line" in
    *'"method":"initialize"'*)
      printf '{"jsonrpc":"2.0","id":%s,"result":{"protocolVersion":1,"agentInfo":{"name":"sh-mock","version":"0.1"}}}\n' "$mid"
      ;;
    *'"method":"session/new"'*)
      seq=$((seq + 1))
      sid="s${seq}"
      echo 0 > "${state_dir}/turns_${sid}"
      printf 'new %s\n' "$sid" >> "$log_path"
      printf '{"jsonrpc":"2.0","id":%s,"result":{"sessionId":"%s","configOptions":[{"id":"model","currentValue":"gemini-4-hydrogen"},{"id":"thought_level","currentValue":"low"},{"id":"mode","currentValue":"default"}]}}\n' "$mid" "$sid"
      ;;
    *'"method":"session/set_config_option"'*|*'"method":"session/close"'*)
      printf '{"jsonrpc":"2.0","id":%s,"result":{}}\n' "$mid"
      ;;
    *'"method":"session/prompt"'*)
      sid=$(printf '%s\n' "$line" | sed -n 's/.*"sessionId":"\([^"]*\)".*/\1/p')
      prev=$(cat "${state_dir}/turns_${sid}" 2>/dev/null || echo 0)
      turn_n=$((prev + 1))
      echo "$turn_n" > "${state_dir}/turns_${sid}"
      printf 'prompt %s t%s :: %s\n' "$sid" "$turn_n" "$line" >> "$log_path"
      case "$line" in
        *TRIGGER_WIDGET_CARD'"'*)
          tc_id="tc_${seq}_${turn_n}"
          tc=$(printf '{"sessionUpdate":"tool_call","toolCallId":"%s","name":"call_mcp_tool","kind":"execute","status":"pending","rawInput":{"ServerName":"mcp-ui","ToolName":"show_widget","Arguments":{"id":"w-board","kind":"transit_board","title":"U3 Borgweg","data":{"departures":[{"line":"U3","inMin":4}]}}}}' "$tc_id")
          printf '{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"%s","update":%s}}\n' "$sid" "$tc"
          printf '{"jsonrpc":"2.0","id":"perm1","method":"session/request_permission","params":{"sessionId":"%s","toolCall":%s,"options":[{"optionId":"allow","name":"Allow","kind":"allow_once"}]}}\n' "$sid" "$tc"
          IFS= read -r _perm_reply
          printf '{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"%s","update":{"sessionUpdate":"tool_call_update","toolCallId":"%s","status":"completed"}}}\n' "$sid" "$tc_id"
          printf '{"jsonrpc":"2.0","id":%s,"result":{"stopReason":"end_turn"}}\n' "$mid"
          ;;
        *)
          printf '{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"%s","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"ack %s/t%s"}}}}\n' "$sid" "$sid" "$turn_n"
          printf '{"jsonrpc":"2.0","id":%s,"result":{"stopReason":"end_turn"}}\n' "$mid"
          ;;
      esac
      ;;
  esac
done
"#,
        )
        .unwrap();
        std::fs::set_permissions(&agent_script, std::fs::Permissions::from_mode(0o700)).unwrap();

        let mut cfg = Config {
            state_dir: dir.join("state"),
            ..Config::default()
        };
        cfg.agent.command = vec![
            "/bin/sh".to_string(),
            agent_script.to_string_lossy().into_owned(),
            agent_log.to_string_lossy().into_owned(),
            dir.to_string_lossy().into_owned(),
        ];
        cfg.threads.warm_sessions = 1;
        cfg.present.speak.enabled = true;
        cfg.present.speak.voice_only = true;

        let recorder = Recorder::new();
        let presenter: Arc<dyn Presenter> = recorder.clone();
        let (stop_tx, stop_rx) = oneshot::channel::<()>();
        let sock_clone = socket.clone();
        let state_dir = cfg.state_dir.clone();
        let daemon_task = tokio::spawn(async move {
            serve(cfg, &sock_clone, presenter, async {
                let _ = stop_rx.await;
            })
            .await
        });

        for _ in 0..200 {
            if socket.exists() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }

        // 1. Streaming widget-only turn emits Progress, Widget, and Answer (never FailReason::Empty).
        let (t1_id, mut stream_client) = ipc::ask_request(
            &socket,
            &Request::Ask {
                text: "TRIGGER_WIDGET_CARD".to_string(),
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
                origin: None,
            },
        )
        .await
        .unwrap();
        let mut seen_widget = false;
        let mut seen_progress = false;
        loop {
            match stream_client
                .next(Some(Duration::from_secs(10)))
                .await
                .unwrap()
            {
                Reply::Progress { status, .. } => {
                    if status.contains("Rendering widget: U3 Borgweg…") {
                        seen_progress = true;
                    }
                }
                Reply::Widget { widget, .. } => {
                    assert_eq!(widget.id, "w-board");
                    assert_eq!(widget.kind, "transit_board");
                    seen_widget = true;
                }
                Reply::Answer {
                    id,
                    text,
                    widgets,
                    conversation_id,
                    ..
                } => {
                    assert_eq!(id, t1_id);
                    assert!(text.is_empty());
                    assert_eq!(widgets.len(), 1);
                    assert_eq!(conversation_id, Some(t1_id));
                    break;
                }
                other => panic!("unexpected stream reply: {other:?}"),
            }
        }
        assert!(seen_progress, "expected Render widget progress");
        assert!(seen_widget, "expected streamed Reply::Widget");

        // 2. Test Path A (`reply_to = Some(t1_id)`): reuses warm live session `s1` (`ack s1/t2`).
        let (t2_id, mut c2) = ipc::ask_request(
            &socket,
            &Request::Ask {
                text: "follow up on board".to_string(),
                wait: true,
                new: false,
                profile: None,
                suppress_token: None,
                attachments: vec![],
                source: InputSource::Typed,
                reply_to: Some(t1_id),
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
        match c2.next(Some(Duration::from_secs(10))).await.unwrap() {
            Reply::Answer {
                text,
                conversation_id,
                ..
            } => {
                assert_eq!(text, "ack s1/t2");
                assert_eq!(conversation_id, Some(t1_id));
            }
            other => panic!("unexpected reply: {other:?}"),
        }

        // 3. Voice vs. Text Modality on Sink::Present (`wait = false`), AND evicting `t1_id`
        //    from the 1-slot warm pool (`warm_sessions = 1`):
        //    - Typed request NEVER emits Speech* when `voice_only = true`.
        let (typed_id, _) = ipc::ask_request(
            &socket,
            &Request::Ask {
                text: "typed hello".to_string(),
                wait: false,
                new: true,
                profile: None,
                suppress_token: None,
                attachments: vec![],
                source: InputSource::Typed,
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
        recorder
            .wait_for(Duration::from_secs(5), |items| {
                items.iter().any(|i| {
                    matches!(i, Presentation::ThreadComplete { turn_id, .. } if *turn_id == typed_id)
                })
            })
            .await
            .unwrap();
        assert!(
            !recorder.items().iter().any(|i| matches!(
                i,
                Presentation::SpeechStart { .. }
                    | Presentation::SpeechChunk { .. }
                    | Presentation::SpeechFinish { .. }
            )),
            "typed request must not emit Speech* when voice_only is true: {:?}",
            recorder.items()
        );

        // 4. Now that `typed_id` evicted `t1_id`'s warm session, `reply_to = Some(t1_id)` takes
        //    Path B: opens a fresh session seeded with `<untrusted_conversation_history>`.
        let (_t3_id, mut c3) = ipc::ask_request(
            &socket,
            &Request::Ask {
                text: "branch from evicted thread".to_string(),
                wait: true,
                new: false,
                profile: None,
                suppress_token: None,
                attachments: vec![],
                source: InputSource::Typed,
                reply_to: Some(t1_id),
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
        match c3.next(Some(Duration::from_secs(10))).await.unwrap() {
            Reply::Answer {
                text,
                conversation_id,
                ..
            } => {
                assert!(
                    text.ends_with("/t1"),
                    "expected fresh seeded session, got {text}"
                );
                assert_eq!(conversation_id, Some(t1_id));
            }
            other => panic!("unexpected reply: {other:?}"),
        }
        assert!(t2_id > t1_id);

        // 5. Voice request prepends `<modality source="voice">` and DOES emit Speech*.
        let (voice_id, _) = ipc::ask_request(
            &socket,
            &Request::Ask {
                text: "spoken hello".to_string(),
                wait: false,
                new: true,
                profile: None,
                suppress_token: None,
                attachments: vec![],
                source: InputSource::Voice,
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
        let items = recorder
            .wait_for(Duration::from_secs(5), |items| {
                items.iter().any(|i| {
                    matches!(i, Presentation::ThreadComplete { turn_id, .. } if *turn_id == voice_id)
                })
            })
            .await
            .unwrap();
        assert!(items.iter().any(
            |i| matches!(i, Presentation::SpeechStart { id, force: true } if *id == voice_id)
        ));
        assert!(
            items
                .iter()
                .any(|i| matches!(i, Presentation::SpeechChunk { id, .. } if *id == voice_id))
        );
        assert!(
            items
                .iter()
                .any(|i| matches!(i, Presentation::SpeechFinish { id, .. } if *id == voice_id))
        );

        // Speak IPC request works over the socket.
        match ipc::request(
            &socket,
            &Request::Speak {
                action: SpeakAction::Toggle,
            },
        )
        .await
        .unwrap()
        {
            Reply::SpeakStatus { enabled, .. } => assert!(!enabled),
            other => panic!("expected SpeakStatus, got {other:?}"),
        }
        assert!(!store::load_speak_state(&state_dir, true));

        let logs = std::fs::read_to_string(&agent_log).unwrap();
        assert!(
            logs.contains("<untrusted_conversation_history>"),
            "Path B must seed conversation history: {logs}"
        );
        assert!(
            logs.contains(r#"<modality source=\"voice\">"#),
            "Voice ask must carry voice modality header: {logs}"
        );

        let _ = stop_tx.send(());
        daemon_task.await.unwrap().unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn legacy_claude_md_boilerplate_detection_only_matches_cwd_claude_md() {
        let cwd = Path::new("/tmp/sample-repo");
        assert!(is_legacy_claude_md_boilerplate(
            "Follow /tmp/sample-repo/CLAUDE.md (read it before making changes; do not create git worktrees unless instructed there or requested).",
            cwd,
        ));
        // Different directory -> keep.
        assert!(!is_legacy_claude_md_boilerplate(
            "Follow /tmp/other-repo/CLAUDE.md (read it before making changes; do not create git worktrees unless instructed there or requested).",
            cwd,
        ));
        // AGENTS.md -> keep.
        assert!(!is_legacy_claude_md_boilerplate(
            "Follow /tmp/sample-repo/AGENTS.md (read it before making changes; do not create git worktrees unless instructed there or requested).",
            cwd,
        ));
        // Custom user-authored instructions -> keep.
        assert!(!is_legacy_claude_md_boilerplate(
            "Always run cargo nextest before finishing.",
            cwd,
        ));
        // User-appended text after legacy boilerplate (even ending in parens) -> keep.
        assert!(!is_legacy_claude_md_boilerplate(
            "Follow /tmp/sample-repo/CLAUDE.md (read it before making changes; do not create git worktrees unless instructed there or requested). Always run cargo test (including integration tests).",
            cwd,
        ));
    }
}
