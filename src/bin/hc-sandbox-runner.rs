//! `hc-sandbox-runner`: unprivileged coding-sandbox execution helper listening
//! on a strictly typed Unix domain socket (`0660`, refusing symlinks).
//!
//! Executes strictly validated sandbox operations (`PrepareWorktree`, `OpenPty`,
//! `InspectCgroup`, `Teardown`, `PruneWorktrees`) with zero arbitrary command
//! execution, `0400` per-sandbox runtime secret files wiped on teardown, and
//! cgroup v2 resource caps (`MemoryHigh`, `MemoryMax`, `CPUQuota`, `TasksMax`).

use std::path::PathBuf;

use anyhow::{Context, Result};
use clap::Parser;
use tokio::sync::watch;
use tracing_subscriber::EnvFilter;

use hey_computer::coding::sandbox::serve_runner;
use hey_computer::config::{CodingConfig, Config, SandboxConfig};

#[derive(Debug, Parser)]
#[command(
    name = "hc-sandbox-runner",
    about = "Unprivileged coding-sandbox runner for hey-computer server mode"
)]
struct Cli {
    /// Control Unix socket path (mode 0660, symlinks refused).
    #[arg(long, default_value = "/run/hc-sandbox-runner/runner.sock")]
    socket: PathBuf,
    /// Root directory for sandbox mirrors, worktrees, and ephemeral secrets.
    #[arg(long, default_value = "/var/lib/hc-sandboxes")]
    state_root: PathBuf,
    /// Optional hey-computer config.toml path for `[coding.sandbox]` settings.
    #[arg(long)]
    config: Option<PathBuf>,
}

async fn wait_for_termination(shutdown_tx: watch::Sender<bool>) {
    let mut sigterm = match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
    {
        Ok(sig) => sig,
        Err(e) => {
            tracing::error!("cannot register SIGTERM handler: {e}");
            let _ = tokio::signal::ctrl_c().await;
            let _ = shutdown_tx.send(true);
            return;
        }
    };
    tokio::select! {
        _ = sigterm.recv() => tracing::info!("hc-sandbox-runner received SIGTERM"),
        _ = tokio::signal::ctrl_c() => tracing::info!("hc-sandbox-runner received SIGINT"),
    }
    let _ = shutdown_tx.send(true);
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .with_target(false)
        .init();

    let cli = Cli::parse();
    let (mut sandbox_cfg, coding_cfg, daemon_state) = if let Some(ref cfg_path) = cli.config {
        let raw = std::fs::read_to_string(cfg_path)
            .with_context(|| format!("reading config {}", cfg_path.display()))?;
        let parsed: Config = toml::from_str(&raw)
            .with_context(|| format!("parsing config {}", cfg_path.display()))?;
        let daemon_state = parsed
            .state_dir()
            .unwrap_or_else(|_| parsed.state_dir.clone());
        (parsed.coding.sandbox.clone(), parsed.coding, daemon_state)
    } else {
        (
            SandboxConfig::default(),
            CodingConfig::default(),
            PathBuf::from("/var/lib/hey-computer"),
        )
    };

    // Apply CLI overrides BEFORE validation, and ALWAYS validate even without `--config`.
    sandbox_cfg.runner_socket = cli.socket.clone();
    sandbox_cfg.state_root = cli.state_root.clone();
    sandbox_cfg.validate(&daemon_state)?;

    let (shutdown_tx, shutdown_rx) = watch::channel(false);
    let sig_task = tokio::spawn(wait_for_termination(shutdown_tx));
    let res = serve_runner(cli.socket, sandbox_cfg, coding_cfg, shutdown_rx).await;
    sig_task.abort();
    res
}
