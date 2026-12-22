//! Server-side coding sandbox engine (`bwrap` isolation, worktree & mirror
//! containment, scoped Git/VPN-GitLab credentials, `RunnerSocket` client +
//! server protocol, and in-memory `FakeSandboxBackend` for offline tests).
//!
//! A prototype. The tests run on `FakeSandboxBackend` (a real PTY, no
//! `bwrap`, no runner), so `cargo test` does not exercise the isolation below.
//!
//! Security invariants enforced here:
//! - `SEC-6`: VPN GitLab proxy socket is mounted ONLY for `CredentialScope::VpnGitlab`
//!   and host allowlisting blocks unallowlisted / non-VPN targets.
//! - `SEC-7`: Strict `--unshare-all` + `--unshare-net`, explicit allowlisted
//!   `ro_binds` and environment variables, no symlink/traversal escapes, zero
//!   access to `/var/lib/hey-computer`, `/run/hey-computer`, `/run/user`, D-Bus,
//!   or host `~/.ssh` / `~/.claude` / `~/.gemini`.
//! - `SEC-8`: `GEMINI_API_KEY`, `GOOGLE_API_KEY`, `GOOGLE_GEMINI_BASE_URL`,
//!   `DBUS_SESSION_BUS_ADDRESS`, `GNOME_KEYRING_CONTROL`, `XDG_RUNTIME_DIR`,
//!   and `SSH_AUTH_SOCK` are never inherited or passed into sandboxes.
//! - `SEC-10`: Tokens, keys, and secret env vars are redacted from `Debug` and
//!   never logged or passed via `bwrap` command-line `--setenv` arguments.

use std::collections::{BTreeMap, HashMap};
use std::ffi::OsStr;
use std::fmt;
use std::future::Future;
use std::io;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::fs::{DirBuilderExt, FileTypeExt, OpenOptionsExt, PermissionsExt};
use std::os::unix::net::UnixStream as StdUnixStream;
use std::os::unix::process::CommandExt;
use std::path::{Component, Path, PathBuf};
use std::pin::Pin;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use anyhow::{Context, Result, anyhow, bail};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::{oneshot, watch};
use url::Url;
use uuid::Uuid;

use crate::coding::driver::CodingCli;
use crate::coding::pty::{PtySession, open_local_pty};
use crate::config::{CodingConfig, CredentialScope, SandboxConfig, normalize_lexical};

/// Boxed `Send` future alias used by [`SandboxBackend`].
pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// Maximum framed JSON payload size on the `hc-sandbox-runner` Unix socket (1 MiB).
pub const MAX_RUNNER_FRAME_BYTES: usize = 1024 * 1024;
/// Maximum allowed size in bytes for a Claude OAuth token file (`SEC-7`, `SEC-10`).
pub const MAX_CLAUDE_OAUTH_TOKEN_FILE_BYTES: usize = 8192;
/// Default RPC timeout for `hc-sandbox-runner` control calls.
pub const RUNNER_RPC_TIMEOUT: Duration = Duration::from_secs(30);

/// Path where the sandboxed process sees the dedicated `Caller`-lane socket.
pub const SANDBOX_CALLER_SOCKET_PATH: &str = "/run/hc-sandbox/caller.sock";
/// Path where `VpnGitlab` sandboxes see the SNI/SSH VPN Git forwarder socket.
pub const SANDBOX_VPN_GIT_SOCKET_PATH: &str = "/run/hc-sandbox/vpn-git.sock";
/// Read-only directory inside the sandbox for scoped SSH key + pinned `known_hosts`.
pub const SANDBOX_SECRETS_DIR: &str = "/run/hc-sandbox/secrets";

/// Sensitive host environment variables explicitly unset inside every sandbox
/// (in addition to constructing the child environment from an explicit allowlist).
pub const SANDBOX_FORBIDDEN_ENV: &[&str] = &[
    "GEMINI_API_KEY",
    "GOOGLE_API_KEY",
    "GOOGLE_GEMINI_BASE_URL",
    "HEY_COMPUTER_AGENT_TURN",
    "HEY_COMPUTER_SCHEDULE_ID",
    "DBUS_SESSION_BUS_ADDRESS",
    "GNOME_KEYRING_CONTROL",
    "XDG_RUNTIME_DIR",
    "SSH_AUTH_SOCK",
];

const SANDBOX_DEFAULT_PATH: &str =
    "/run/current-system/sw/bin:/nix/var/nix/profiles/default/bin:/usr/bin:/bin";

const FORBIDDEN_MOUNT_PREFIXES: &[&str] = &[
    "/var/lib/hey-computer",
    "/run/hey-computer",
    "/run/user",
    "/run/dbus",
    "/root",
    "/home",
];

const FORBIDDEN_PATH_COMPONENTS: &[&str] = &[
    ".ssh",
    ".claude",
    ".gemini",
    ".gnupg",
    "gnome-keyring",
    "dbus",
];

/// Parameters describing one server-side coding sandbox instance.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SandboxSpec {
    pub sandbox_id: String,
    pub session_id: String,
    pub cli: CodingCli,
    pub repo_url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    pub credential_scope: CredentialScope,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_slug: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// Scoped `Caller`-lane token (`hc_ct_...`). Never logged.
    pub caller_token: String,
    /// Optional runtime Claude OAuth token override (never logged).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub claude_oauth_token: Option<String>,
    /// Optional CLI conversation UUID to resume on interactive PTY takeover.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resume_conv_id: Option<String>,
}

impl fmt::Debug for SandboxSpec {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SandboxSpec")
            .field("sandbox_id", &self.sandbox_id)
            .field("session_id", &self.session_id)
            .field("cli", &self.cli)
            .field("repo_url", &self.repo_url)
            .field("branch", &self.branch)
            .field("credential_scope", &self.credential_scope)
            .field("project_slug", &self.project_slug)
            .field("model", &self.model)
            .field("resume_conv_id", &self.resume_conv_id)
            .field(
                "caller_token",
                &if self.caller_token.is_empty() {
                    "<empty>"
                } else {
                    "[REDACTED]"
                },
            )
            .field(
                "claude_oauth_token",
                &self.claude_oauth_token.as_ref().map(|_| "[REDACTED]"),
            )
            .finish()
    }
}

/// Prepared sandbox worktree and runtime secret paths returned by `prepare_worktree`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SandboxHandle {
    pub sandbox_id: String,
    pub session_id: String,
    pub worktree_path: PathBuf,
    pub secret_dir: PathBuf,
    pub credential_scope: CredentialScope,
}

/// Concrete command + isolated environment plan for launching a sandboxed CLI.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SandboxSpawnPlan {
    pub program: String,
    pub args: Vec<String>,
    pub env: BTreeMap<String, String>,
}

fn is_sensitive_env_key(key: &str) -> bool {
    let upper = key.to_ascii_uppercase();
    upper.contains("TOKEN")
        || upper.contains("SECRET")
        || upper.contains("KEY")
        || upper.contains("PASSWORD")
        || upper.contains("COOKIE")
        || upper.contains("AUTH")
}

impl fmt::Debug for SandboxSpawnPlan {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let redacted_env: BTreeMap<&str, &str> = self
            .env
            .iter()
            .map(|(k, v)| {
                let val = if is_sensitive_env_key(k) {
                    "[REDACTED]"
                } else {
                    v.as_str()
                };
                (k.as_str(), val)
            })
            .collect();
        f.debug_struct("SandboxSpawnPlan")
            .field("program", &self.program)
            .field("args", &self.args)
            .field("env", &redacted_env)
            .finish()
    }
}

/// Live cgroup v2 resource counters for an active sandbox.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SandboxResourceUsage {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub memory_current_bytes: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pids_current: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cpu_usage_usec: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cgroup_path: Option<String>,
}

/// How a [`SandboxBackend`] delivers an ACP subprocess connection to [`crate::coding::CodingManager`].
pub enum SandboxAcpTransport {
    /// Local command plan spawned directly (used by `BwrapSandboxBackend` and `FakeSandboxBackend`).
    LocalPlan(SandboxSpawnPlan),
    /// Sandboxed ACP process already spawned inside `hc-sandbox-runner`, communicating over
    /// dedicated `SCM_RIGHTS` stdin/stdout Unix streams (`SEC-7`).
    RunnerStreams {
        stdin: UnixStream,
        stdout: UnixStream,
        cancel: Box<dyn FnOnce() + Send>,
    },
}

/// Abstract server-side sandbox execution backend.
pub trait SandboxBackend: Send + Sync {
    fn prepare_worktree<'a>(
        &'a self,
        spec: &'a SandboxSpec,
    ) -> BoxFuture<'a, Result<SandboxHandle>>;

    fn build_spawn_plan<'a>(
        &'a self,
        spec: &'a SandboxSpec,
        handle: &'a SandboxHandle,
    ) -> BoxFuture<'a, Result<SandboxSpawnPlan>>;

    /// Open a sandboxed ACP session. Defaults to [`Self::build_spawn_plan`] wrapped in
    /// [`SandboxAcpTransport::LocalPlan`]; [`RunnerSocketSandboxBackend`] overrides this
    /// to execute the ACP child strictly inside `hc-sandbox-runner` (`SEC-7`).
    fn open_acp<'a>(
        &'a self,
        spec: &'a SandboxSpec,
        handle: &'a SandboxHandle,
    ) -> BoxFuture<'a, Result<SandboxAcpTransport>> {
        Box::pin(async move {
            let plan = self.build_spawn_plan(spec, handle).await?;
            Ok(SandboxAcpTransport::LocalPlan(plan))
        })
    }

    fn open_pty<'a>(
        &'a self,
        spec: &'a SandboxSpec,
        handle: &'a SandboxHandle,
        cols: u16,
        rows: u16,
    ) -> BoxFuture<'a, Result<PtySession>>;

    fn teardown<'a>(&'a self, sandbox_id: &'a str) -> BoxFuture<'a, Result<()>>;

    fn inspect_cgroup<'a>(
        &'a self,
        sandbox_id: &'a str,
    ) -> BoxFuture<'a, Result<SandboxResourceUsage>>;
}

// ---------------------------------------------------------------------------
// Pure validated helpers
// ---------------------------------------------------------------------------

/// Validate a sandbox identifier (`^[a-zA-Z0-9_][a-zA-Z0-9_-]{0,63}$`; no `..`, `/`, leading `.` or `-`).
pub fn validate_sandbox_id(id: &str) -> Result<()> {
    let len = id.len();
    if !(1..=64).contains(&len) {
        bail!("invalid sandbox id `{id}`: length must be between 1 and 64");
    }
    let bytes = id.as_bytes();
    if !(bytes[0].is_ascii_alphanumeric() || bytes[0] == b'_') {
        bail!("invalid sandbox id `{id}`: must start with ASCII alphanumeric or `_`");
    }
    if !bytes
        .iter()
        .all(|b| b.is_ascii_alphanumeric() || *b == b'_' || *b == b'-')
    {
        bail!("invalid sandbox id `{id}`: must contain only ASCII [a-zA-Z0-9_-]");
    }
    Ok(())
}

/// Validate a Git repository URL against `allowed_hosts` and classify its [`CredentialScope`].
///
/// Permits ONLY `https://`, `ssh://`, or SCP-style `git@host:path` URLs.
/// Rejects `file://`, `ext::`, control chars, whitespace, leading `-` option injection,
/// path traversal segments, embedded URL passwords, and unallowlisted hosts.
///
/// Returns `(normalized_host, credential_scope)`.
pub fn validate_repo_url(
    url: &str,
    allowed_hosts: &[String],
    vpn_host: &str,
) -> Result<(String, CredentialScope)> {
    if url.is_empty() {
        bail!("repository URL must not be empty");
    }
    if url.starts_with('-') {
        bail!("repository URL must not start with `-` (git option injection rejected)");
    }
    if url.chars().any(|c| c.is_control() || c.is_whitespace()) {
        bail!("repository URL must not contain whitespace or control characters");
    }
    let lower = url.to_ascii_lowercase();
    if lower.starts_with("file:")
        || lower.starts_with("ext::")
        || lower.contains("ext::")
        || lower.starts_with("fd::")
        || lower.starts_with("git://")
        || lower.starts_with("http://")
    {
        bail!("unsupported or forbidden repository URL scheme");
    }

    let (raw_host, repo_path) = if lower.starts_with("https://") || lower.starts_with("ssh://") {
        // Check raw URL BEFORE `Url::parse` normalizes dot-segments (`/../` -> `/`).
        if lower.contains("/../")
            || lower.ends_with("/..")
            || lower.contains("/./")
            || lower.ends_with("/.")
            || lower.contains("%2e")
            || lower.contains("%2f")
            || url.contains('\\')
        {
            bail!("repository URL contains forbidden dot-segment, encoded traversal, or backslash");
        }
        let parsed = Url::parse(url).context("invalid repository URL")?;
        let scheme = parsed.scheme();
        if scheme != "https" && scheme != "ssh" {
            bail!("unsupported repository URL scheme `{scheme}`");
        }
        if parsed.password().is_some() {
            bail!("repository URL must not embed passwords");
        }
        if scheme == "https" && !parsed.username().is_empty() {
            bail!("HTTPS repository URL must not embed userinfo");
        }
        if scheme == "ssh"
            && !parsed.username().is_empty()
            && (parsed.username().starts_with('-')
                || !parsed
                    .username()
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.')))
        {
            bail!("SSH repository URL contains invalid username");
        }
        if parsed.query().is_some() || parsed.fragment().is_some() {
            bail!("repository URL must not contain query parameters or fragments");
        }
        let host = parsed
            .host_str()
            .ok_or_else(|| anyhow!("repository URL missing host"))?
            .to_string();
        let path = parsed.path().trim_start_matches('/').to_string();
        (host, path)
    } else if let Some((user_host, path)) = url.split_once(':') {
        // Strict SCP-style syntax: `<user>@<host>:<path>` (no `://`).
        if url.contains("://") || url.contains("::") {
            bail!("unsupported repository URL syntax");
        }
        if url.contains('\\') || lower.contains("%2e") || lower.contains("%2f") {
            bail!("SCP-style repository URL contains forbidden backslash or encoded traversal");
        }
        let (user, host) = user_host
            .split_once('@')
            .ok_or_else(|| anyhow!("SCP-style repository URL must have the form git@host:path"))?;
        if user.is_empty()
            || user.starts_with('-')
            || !user
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
        {
            bail!("invalid SSH username in SCP-style repository URL");
        }
        if path.starts_with('/')
            || path.starts_with('-')
            || path.contains('?')
            || path.contains('#')
        {
            bail!("invalid repository path in SCP-style URL");
        }
        (host.to_string(), path.to_string())
    } else {
        bail!("repository URL must use https://, ssh://, or git@host:path syntax");
    };

    if repo_path.is_empty()
        || repo_path
            .split('/')
            .any(|seg| seg.is_empty() || seg == "." || seg == "..")
    {
        bail!("repository URL contains empty or traversal path segments");
    }
    if repo_path.contains("::") || repo_path.starts_with('-') {
        bail!("repository URL path contains forbidden syntax");
    }

    let host = raw_host.to_ascii_lowercase();
    if host.is_empty()
        || host.len() > 253
        || host.starts_with('.')
        || host.ends_with('.')
        || host.starts_with('-')
        || host.ends_with('-')
        || host.contains("..")
        || !host
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-'))
    {
        bail!("repository URL has invalid host `{raw_host}`");
    }

    let allowed = allowed_hosts
        .iter()
        .any(|h| h.trim().eq_ignore_ascii_case(&host));
    if !allowed {
        bail!("repository host `{host}` is not in coding.sandbox.allowed_repo_hosts");
    }

    let vpn_norm = vpn_host.trim().to_ascii_lowercase();
    let scope = if !vpn_norm.is_empty() && host == vpn_norm {
        CredentialScope::VpnGitlab
    } else if host == "github.com" {
        CredentialScope::Github
    } else {
        CredentialScope::None
    };

    Ok((host, scope))
}

fn ensure_not_symlink_dir(path: &Path, label: &str) -> Result<()> {
    match std::fs::symlink_metadata(path) {
        Ok(meta) => {
            if meta.file_type().is_symlink() {
                bail!("refusing symlink for {label}: {}", path.display());
            }
            if !meta.is_dir() {
                bail!("{label} exists and is not a directory: {}", path.display());
            }
            Ok(())
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e).with_context(|| format!("inspecting {label} at {}", path.display())),
    }
}

fn ensure_not_symlink_any(path: &Path, label: &str) -> Result<()> {
    match std::fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_symlink() => {
            bail!("refusing symlink for {label}: {}", path.display());
        }
        Ok(_) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e).with_context(|| format!("inspecting {label} at {}", path.display())),
    }
}

/// Resolve and validate `<state_root>/worktrees/<sandbox_id>`.
///
/// Validates `sandbox_id` and guarantees `state_root`, `mirrors/`, `worktrees/`,
/// and the target path contain zero symlinks or `..` traversal components.
pub fn resolve_worktree_path(state_root: &Path, sandbox_id: &str) -> Result<PathBuf> {
    validate_sandbox_id(sandbox_id)?;
    if state_root.as_os_str().is_empty() || !state_root.is_absolute() {
        bail!("sandbox state_root must be an absolute path");
    }
    if state_root
        .components()
        .any(|c| matches!(c, Component::ParentDir))
    {
        bail!("sandbox state_root must not contain `..` traversal");
    }

    ensure_not_symlink_dir(state_root, "sandbox state_root")?;
    let mirrors_dir = state_root.join("mirrors");
    let worktrees_dir = state_root.join("worktrees");
    ensure_not_symlink_dir(&mirrors_dir, "sandbox mirrors directory")?;
    ensure_not_symlink_dir(&worktrees_dir, "sandbox worktrees directory")?;

    let target = worktrees_dir.join(sandbox_id);
    ensure_not_symlink_dir(&target, "sandbox worktree target")?;

    let norm_root = normalize_lexical(state_root);
    let norm_worktrees = norm_root.join("worktrees");
    let norm_target = normalize_lexical(&target);
    if !norm_target.starts_with(&norm_worktrees)
        || norm_target.file_name() != Some(OsStr::new(sandbox_id))
    {
        bail!("resolved sandbox worktree escaped state_root");
    }

    // If both state_root and target already exist, verify canonicalized containment too.
    if let (Ok(canon_root), Ok(canon_target)) = (
        std::fs::canonicalize(state_root),
        std::fs::canonicalize(&target),
    ) {
        let expected_parent = canon_root.join("worktrees");
        if !canon_target.starts_with(&expected_parent)
            || canon_target.file_name() != Some(OsStr::new(sandbox_id))
        {
            bail!("canonicalized sandbox worktree escaped state_root");
        }
    }

    Ok(target)
}

/// Deterministic per-sandbox `$HOME` directory alongside the worktree (`<worktree>.home`).
pub fn resolve_worktree_home_path(worktree: &Path, sandbox_id: &str) -> Result<PathBuf> {
    validate_sandbox_id(sandbox_id)?;
    let parent = worktree
        .parent()
        .ok_or_else(|| anyhow!("worktree path has no parent directory"))?;
    let home = parent.join(format!("{sandbox_id}.home"));
    ensure_not_symlink_dir(&home, "sandbox home directory")?;
    Ok(home)
}

fn resolve_secret_dir_path(state_root: &Path, sandbox_id: &str) -> Result<PathBuf> {
    validate_sandbox_id(sandbox_id)?;
    ensure_not_symlink_dir(state_root, "sandbox state_root")?;
    let secrets_root = state_root.join("secrets");
    ensure_not_symlink_dir(&secrets_root, "sandbox secrets root")?;
    let dir = secrets_root.join(sandbox_id);
    ensure_not_symlink_dir(&dir, "sandbox secret directory")?;
    Ok(dir)
}

fn paths_overlap(a: &Path, b: &Path) -> bool {
    a.starts_with(b) || b.starts_with(a)
}

fn reject_sensitive_bind_path(path: &Path, state_root: &Path) -> Result<()> {
    if path.as_os_str().is_empty() || !path.is_absolute() {
        bail!("sandbox bind path must be absolute: {}", path.display());
    }
    if path.components().any(|c| matches!(c, Component::ParentDir)) {
        bail!(
            "sandbox bind path must not contain `..`: {}",
            path.display()
        );
    }
    let norm = normalize_lexical(path);
    if norm == Path::new("/") {
        bail!("refusing to bind-mount `/` into sandbox");
    }
    for prefix in FORBIDDEN_MOUNT_PREFIXES {
        if paths_overlap(&norm, Path::new(prefix)) {
            bail!(
                "refusing sensitive sandbox mount `{}` (overlaps `{prefix}`)",
                norm.display()
            );
        }
    }
    if !state_root.as_os_str().is_empty() && paths_overlap(&norm, &normalize_lexical(state_root)) {
        bail!(
            "refusing sandbox ro_bind `{}` overlapping state_root",
            norm.display()
        );
    }
    for comp in norm.components() {
        if let Component::Normal(seg) = comp
            && let Some(s) = seg.to_str()
            && FORBIDDEN_PATH_COMPONENTS
                .iter()
                .any(|f| s.eq_ignore_ascii_case(f))
        {
            bail!(
                "refusing sensitive sandbox mount `{}` (forbidden path segment `{s}`)",
                norm.display()
            );
        }
    }
    Ok(())
}

fn enforce_agy_state_dir(cfg: &SandboxConfig) -> Result<&Path> {
    let dir = cfg.agy_state_dir.as_deref().ok_or_else(|| {
        anyhow!(
            "CodingCli::Agy in sandbox fails closed without dedicated coding.sandbox.agy_state_dir"
        )
    })?;
    if dir.as_os_str().is_empty() || !dir.is_absolute() {
        bail!("coding.sandbox.agy_state_dir must be an absolute path");
    }
    if dir.components().any(|c| matches!(c, Component::ParentDir)) {
        bail!("coding.sandbox.agy_state_dir must not contain `..`");
    }
    let norm = normalize_lexical(dir);
    if paths_overlap(&norm, Path::new("/var/lib/hey-computer")) {
        bail!("coding.sandbox.agy_state_dir must not overlap /var/lib/hey-computer");
    }
    if norm
        .components()
        .any(|c| matches!(c, Component::Normal(s) if s == OsStr::new(".gemini")))
        && (norm.starts_with("/home") || norm.starts_with("/root"))
    {
        bail!("coding.sandbox.agy_state_dir must not point to host ~/.gemini");
    }
    ensure_not_symlink_dir(dir, "coding.sandbox.agy_state_dir")?;
    Ok(dir)
}

fn validate_caller_socket_for_bind(caller_socket: &Path) -> Result<()> {
    if caller_socket.as_os_str().is_empty() || !caller_socket.is_absolute() {
        bail!("coding.sandbox.caller_socket must be an absolute path");
    }
    if caller_socket
        .components()
        .any(|c| matches!(c, Component::ParentDir))
    {
        bail!("coding.sandbox.caller_socket must not contain `..`");
    }
    let norm = normalize_lexical(caller_socket);
    if norm == Path::new("/run/hey-computer")
        || norm.file_name() == Some(OsStr::new("hey-computer.sock"))
    {
        bail!(
            "refusing to mount privileged daemon socket or /run/hey-computer directory into sandbox"
        );
    }
    ensure_not_symlink_any(caller_socket, "coding.sandbox.caller_socket")?;
    Ok(())
}

fn validate_vpn_gitlab_proxy_socket(proxy: &Path) -> Result<String> {
    if proxy.as_os_str().is_empty()
        || !proxy.is_absolute()
        || proxy
            .components()
            .any(|c| matches!(c, Component::ParentDir))
    {
        bail!("coding.sandbox.vpn_gitlab_proxy_socket must be a clean absolute path");
    }
    ensure_not_symlink_any(proxy, "coding.sandbox.vpn_gitlab_proxy_socket")?;
    let proxy_str = proxy.display().to_string();
    if proxy_str.chars().any(|c| {
        c.is_control()
            || c.is_whitespace()
            || matches!(
                c,
                '\'' | '"' | '`' | '$' | ';' | '&' | '|' | '<' | '>' | '\\' | ',' | ':'
            )
    }) {
        bail!("coding.sandbox.vpn_gitlab_proxy_socket contains unsafe characters");
    }
    Ok(proxy_str)
}

/// Build validated `bwrap` arguments enforcing `SEC-6`, `SEC-7`, `SEC-8`, and D2.
///
/// Secrets are NEVER placed into `bwrap` argv (`--setenv` is not used for secrets);
/// instead [`build_sandbox_env`] constructs the allowlisted environment and callers
/// pass it via `Command::env_clear().envs(&env)`, while `--unsetenv` provides
/// defense-in-depth inside `bwrap`.
pub fn build_bwrap_args(
    cfg: &SandboxConfig,
    spec: &SandboxSpec,
    worktree: &Path,
    secret_dir: &Path,
) -> Result<Vec<String>> {
    validate_sandbox_id(&spec.sandbox_id)?;
    crate::coding::validate_managed_session_id(&spec.session_id)?;
    let (_host, inferred_scope) = validate_repo_url(
        &spec.repo_url,
        &cfg.allowed_repo_hosts,
        &cfg.vpn_gitlab_host,
    )?;
    if spec.credential_scope == CredentialScope::VpnGitlab
        && inferred_scope != CredentialScope::VpnGitlab
    {
        bail!("VpnGitlab credential scope requested for non-VPN repository host");
    }
    if worktree.as_os_str().is_empty() || !worktree.is_absolute() {
        bail!("sandbox worktree path must be absolute");
    }
    if worktree
        .components()
        .any(|c| matches!(c, Component::ParentDir))
    {
        bail!("sandbox worktree path must not contain `..`");
    }
    ensure_not_symlink_dir(worktree, "sandbox worktree")?;
    ensure_not_symlink_dir(secret_dir, "sandbox secret_dir")?;

    let worktree_home = resolve_worktree_home_path(worktree, &spec.sandbox_id)?;
    let agy_dir = if spec.cli == CodingCli::Agy {
        Some(enforce_agy_state_dir(cfg)?)
    } else {
        None
    };

    validate_caller_socket_for_bind(&cfg.caller_socket)?;

    let mut args: Vec<String> = vec![
        "--unshare-all".to_string(),
        "--unshare-net".to_string(),
        "--die-with-parent".to_string(),
        "--new-session".to_string(),
    ];

    for key in SANDBOX_FORBIDDEN_ENV {
        args.push("--unsetenv".to_string());
        args.push((*key).to_string());
    }

    args.extend([
        "--proc".to_string(),
        "/proc".to_string(),
        "--dev".to_string(),
        "/dev".to_string(),
        "--tmpfs".to_string(),
        "/tmp".to_string(),
        "--dir".to_string(),
        "/run/hc-sandbox".to_string(),
    ]);

    for bind in &cfg.ro_binds {
        reject_sensitive_bind_path(bind, &cfg.state_root)?;
        let s = bind.display().to_string();
        args.push("--ro-bind".to_string());
        args.push(s.clone());
        args.push(s);
    }

    args.extend([
        "--bind".to_string(),
        worktree.display().to_string(),
        "/workspace".to_string(),
        "--bind".to_string(),
        worktree_home.display().to_string(),
        "/home/sandbox".to_string(),
    ]);

    if let Some(agy_state) = agy_dir {
        args.extend([
            "--bind".to_string(),
            agy_state.display().to_string(),
            "/home/sandbox/.gemini".to_string(),
        ]);
    }

    if spec.credential_scope != CredentialScope::None {
        args.extend([
            "--ro-bind".to_string(),
            secret_dir.display().to_string(),
            SANDBOX_SECRETS_DIR.to_string(),
        ]);
    }

    // Narrow caller socket file only (never `/run/hey-computer` directory).
    args.extend([
        "--bind".to_string(),
        cfg.caller_socket.display().to_string(),
        SANDBOX_CALLER_SOCKET_PATH.to_string(),
    ]);

    // Narrow VPN GitLab proxy socket strictly for VpnGitlab repos (SEC-6).
    if spec.credential_scope == CredentialScope::VpnGitlab {
        let proxy_sock = cfg.vpn_gitlab_proxy_socket.as_deref().ok_or_else(|| {
            anyhow!(
                "VpnGitlab sandbox requires coding.sandbox.vpn_gitlab_proxy_socket to be configured"
            )
        })?;
        let _ = validate_vpn_gitlab_proxy_socket(proxy_sock)?;
        args.extend([
            "--bind".to_string(),
            proxy_sock.display().to_string(),
            SANDBOX_VPN_GIT_SOCKET_PATH.to_string(),
        ]);
    }

    args.extend(["--chdir".to_string(), "/workspace".to_string()]);
    Ok(args)
}

/// Read and validate a Claude OAuth token file (`SEC-7`, `SEC-10`).
///
/// Refuses symlinks and non-regular files via `symlink_metadata` + `O_NOFOLLOW`,
/// bounds reads to [`MAX_CLAUDE_OAUTH_TOKEN_FILE_BYTES`] (8192 bytes), trims
/// trailing `\r\n`, and rejects empty or control-character values without ever
/// including token contents in errors or logs.
pub fn read_claude_oauth_token_file(path: &Path) -> Result<String> {
    read_secret_file_trimmed(path, "coding.sandbox.claude_oauth_token_file")
}

fn read_secret_file_trimmed(path: &Path, label: &str) -> Result<String> {
    let meta = std::fs::symlink_metadata(path)
        .with_context(|| format!("inspecting {label} at {}", path.display()))?;
    if meta.file_type().is_symlink() {
        bail!("refusing symlink for {label}: {}", path.display());
    }
    if !meta.file_type().is_file() {
        bail!("{label} at {} is not a regular file", path.display());
    }
    if meta.len() > MAX_CLAUDE_OAUTH_TOKEN_FILE_BYTES as u64 {
        bail!(
            "{label} at {} exceeds maximum size ({MAX_CLAUDE_OAUTH_TOKEN_FILE_BYTES} bytes)",
            path.display()
        );
    }
    let file = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW)
        .open(path)
        .with_context(|| format!("opening {label} at {}", path.display()))?;
    let mut buf = Vec::new();
    io::Read::read_to_end(
        &mut io::Read::take(file, (MAX_CLAUDE_OAUTH_TOKEN_FILE_BYTES + 1) as u64),
        &mut buf,
    )
    .with_context(|| format!("reading {label} at {}", path.display()))?;
    if buf.len() > MAX_CLAUDE_OAUTH_TOKEN_FILE_BYTES {
        bail!(
            "{label} at {} exceeds maximum size ({MAX_CLAUDE_OAUTH_TOKEN_FILE_BYTES} bytes)",
            path.display()
        );
    }
    let raw = String::from_utf8(buf)
        .map_err(|_| anyhow!("{label} at {} is not valid UTF-8", path.display()))?;
    let trimmed = raw.trim_end_matches(['\r', '\n']);
    if trimmed.is_empty() || trimmed.trim().is_empty() {
        bail!("{label} at {} is empty", path.display());
    }
    if trimmed.chars().any(char::is_control) {
        bail!("{label} at {} contains control characters", path.display());
    }
    Ok(trimmed.to_string())
}

/// Build the sandbox child environment strictly from an explicit allowlist.
///
/// Never inherits the host/daemon environment so `GEMINI_API_KEY`, `GOOGLE_API_KEY`,
/// `GOOGLE_GEMINI_BASE_URL`, `HEY_COMPUTER_AGENT_TURN`, `HEY_COMPUTER_SCHEDULE_ID`,
/// `DBUS_SESSION_BUS_ADDRESS`, `GNOME_KEYRING_CONTROL`, `XDG_RUNTIME_DIR`, and
/// `SSH_AUTH_SOCK` are guaranteed absent (`SEC-7`, `SEC-8`).
pub fn build_sandbox_env(
    cfg: &SandboxConfig,
    spec: &SandboxSpec,
    _secret_dir: &Path,
) -> Result<BTreeMap<String, String>> {
    validate_sandbox_id(&spec.sandbox_id)?;
    crate::coding::validate_managed_session_id(&spec.session_id)?;

    if spec.cli == CodingCli::Agy {
        let _ = enforce_agy_state_dir(cfg)?;
    }

    let mut env = BTreeMap::new();
    env.insert("HOME".to_string(), "/home/sandbox".to_string());
    env.insert("USER".to_string(), cfg.uid_name.clone());
    env.insert("LOGNAME".to_string(), cfg.uid_name.clone());
    env.insert("PATH".to_string(), SANDBOX_DEFAULT_PATH.to_string());
    env.insert("TERM".to_string(), "xterm-256color".to_string());
    env.insert("LANG".to_string(), "C.UTF-8".to_string());
    env.insert("TMPDIR".to_string(), "/tmp".to_string());
    env.insert("HEY_COMPUTER_DEPTH".to_string(), "1".to_string());
    env.insert(
        "HEY_COMPUTER_ORCHESTRATED_SESSION_ID".to_string(),
        spec.session_id.clone(),
    );
    env.insert(
        "HEY_COMPUTER_SANDBOX_ID".to_string(),
        spec.sandbox_id.clone(),
    );
    env.insert(
        "HEY_COMPUTER_CALLER_TOKEN".to_string(),
        spec.caller_token.clone(),
    );
    env.insert(
        "HEY_COMPUTER_CALLER_SOCKET".to_string(),
        SANDBOX_CALLER_SOCKET_PATH.to_string(),
    );
    env.insert("CLAUDE_AGENT_ACP_PROTOCOL".to_string(), "v1".to_string());
    env.insert("GIT_TERMINAL_PROMPT".to_string(), "0".to_string());

    if spec.cli == CodingCli::Claude {
        let oauth_token = if let Some(ref tok) = spec.claude_oauth_token {
            let trimmed = tok.trim_end_matches(['\r', '\n']);
            if trimmed.is_empty() || trimmed.trim().is_empty() {
                bail!("SandboxSpec.claude_oauth_token must not be empty");
            }
            if trimmed.len() > MAX_CLAUDE_OAUTH_TOKEN_FILE_BYTES
                || trimmed.chars().any(char::is_control)
            {
                bail!("SandboxSpec.claude_oauth_token is invalid or exceeds maximum size");
            }
            Some(trimmed.to_string())
        } else if let Some(ref file) = cfg.claude_oauth_token_file {
            Some(read_claude_oauth_token_file(file)?)
        } else {
            None
        };
        if let Some(tok) = oauth_token {
            env.insert("CLAUDE_CODE_OAUTH_TOKEN".to_string(), tok);
        }
    }

    let git_ssh_cmd = match spec.credential_scope {
        CredentialScope::None => {
            "ssh -F /dev/null -o IdentitiesOnly=yes -o StrictHostKeyChecking=yes -o BatchMode=yes"
                .to_string()
        }
        CredentialScope::Github => format!(
            "ssh -F /dev/null -i {SANDBOX_SECRETS_DIR}/id_github -o IdentitiesOnly=yes -o StrictHostKeyChecking=yes -o UserKnownHostsFile={SANDBOX_SECRETS_DIR}/known_hosts -o BatchMode=yes"
        ),
        CredentialScope::VpnGitlab => {
            if cfg.vpn_gitlab_host.trim().is_empty() {
                bail!("VpnGitlab sandbox requires non-empty coding.sandbox.vpn_gitlab_host");
            }
            let proxy_sock = cfg.vpn_gitlab_proxy_socket.as_deref().ok_or_else(|| {
                anyhow!("VpnGitlab sandbox requires coding.sandbox.vpn_gitlab_proxy_socket")
            })?;
            let _ = validate_vpn_gitlab_proxy_socket(proxy_sock)?;
            format!(
                "ssh -F /dev/null -i {SANDBOX_SECRETS_DIR}/id_vpn_gitlab -o IdentitiesOnly=yes -o StrictHostKeyChecking=yes -o UserKnownHostsFile={SANDBOX_SECRETS_DIR}/known_hosts -o BatchMode=yes -o \"ProxyCommand=socat - UNIX-CONNECT:{SANDBOX_VPN_GIT_SOCKET_PATH}\""
            )
        }
    };
    env.insert("GIT_SSH_COMMAND".to_string(), git_ssh_cmd);

    // Belt-and-suspenders: guarantee none of the forbidden keys can ever appear.
    for forbidden in SANDBOX_FORBIDDEN_ENV {
        env.remove(*forbidden);
    }

    Ok(env)
}

/// Build `systemd-run --scope` prefix arguments applying cgroup v2 resource limits.
pub fn build_cgroup_systemd_run_args(cfg: &SandboxConfig, sandbox_id: &str) -> Result<Vec<String>> {
    validate_sandbox_id(sandbox_id)?;
    Ok(vec![
        "--scope".to_string(),
        "--quiet".to_string(),
        "--unit".to_string(),
        format!("hc-sandbox-{sandbox_id}"),
        "-p".to_string(),
        format!("MemoryHigh={}", cfg.memory_high),
        "-p".to_string(),
        format!("MemoryMax={}", cfg.memory_max),
        "-p".to_string(),
        format!("CPUQuota={}%", cfg.cpu_quota_percent),
        "-p".to_string(),
        format!("TasksMax={}", cfg.tasks_max),
        "--".to_string(),
    ])
}

/// Build a [`SandboxSpawnPlan`] for ACP orchestration inside `bwrap`.
pub fn build_acp_spawn_plan(
    sandbox_cfg: &SandboxConfig,
    coding_cfg: &CodingConfig,
    spec: &SandboxSpec,
    handle: &SandboxHandle,
) -> Result<SandboxSpawnPlan> {
    let mut args = build_bwrap_args(sandbox_cfg, spec, &handle.worktree_path, &handle.secret_dir)?;
    let env = build_sandbox_env(sandbox_cfg, spec, &handle.secret_dir)?;
    args.push("--".to_string());
    match spec.cli {
        CodingCli::Claude => {
            let bin = if coding_cfg.claude_acp_bin.trim().is_empty() {
                "claude-agent-acp"
            } else {
                coding_cfg.claude_acp_bin.trim()
            };
            args.push(bin.to_string());
        }
        CodingCli::Agy => {
            let bin = if coding_cfg.agy_bin.trim().is_empty() {
                "agy"
            } else {
                coding_cfg.agy_bin.trim()
            };
            args.push(bin.to_string());
            args.push("acp".to_string());
            args.push("--process-per-session".to_string());
        }
    }
    Ok(SandboxSpawnPlan {
        program: sandbox_cfg.bwrap_bin.clone(),
        args,
        env,
    })
}

/// Build a [`SandboxSpawnPlan`] for interactive PTY takeover inside `bwrap`.
pub fn build_pty_spawn_plan(
    sandbox_cfg: &SandboxConfig,
    coding_cfg: &CodingConfig,
    spec: &SandboxSpec,
    handle: &SandboxHandle,
) -> Result<SandboxSpawnPlan> {
    let mut args = build_bwrap_args(sandbox_cfg, spec, &handle.worktree_path, &handle.secret_dir)?;
    let env = build_sandbox_env(sandbox_cfg, spec, &handle.secret_dir)?;
    args.push("--".to_string());
    match spec.cli {
        CodingCli::Claude => {
            let bin = if coding_cfg.claude_bin.trim().is_empty() {
                "claude"
            } else {
                coding_cfg.claude_bin.trim()
            };
            args.push(bin.to_string());
        }
        CodingCli::Agy => {
            let bin = if coding_cfg.agy_bin.trim().is_empty() {
                "agy"
            } else {
                coding_cfg.agy_bin.trim()
            };
            args.push(bin.to_string());
        }
    }
    if let Some(ref conv_id) = spec.resume_conv_id {
        crate::coding::jump::validate_session_id(conv_id)?;
        args.push("--resume".to_string());
        args.push(conv_id.clone());
    }
    Ok(SandboxSpawnPlan {
        program: sandbox_cfg.bwrap_bin.clone(),
        args,
        env,
    })
}

// ---------------------------------------------------------------------------
// Local filesystem helpers (mirrors, worktrees, 0400 secrets, cgroup inspection)
// ---------------------------------------------------------------------------

fn create_dir_mode(path: &Path, mode: u32) -> Result<()> {
    ensure_not_symlink_dir(path, &path.display().to_string())?;
    if !path.exists() {
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(mode)
            .create(path)
            .with_context(|| format!("creating directory {}", path.display()))?;
    }
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode))
        .with_context(|| format!("setting permissions {:o} on {}", mode, path.display()))?;
    Ok(())
}

fn write_secret_file_0400(dest: &Path, contents: &[u8]) -> Result<()> {
    ensure_not_symlink_any(dest, "sandbox secret file")?;
    if dest.exists() {
        let _ = std::fs::set_permissions(dest, std::fs::Permissions::from_mode(0o600));
        let _ = std::fs::remove_file(dest);
    }
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(dest)
        .with_context(|| format!("creating secret file {}", dest.display()))?;
    io::Write::write_all(&mut file, contents)
        .with_context(|| format!("writing secret file {}", dest.display()))?;
    file.sync_all()?;
    drop(file);
    std::fs::set_permissions(dest, std::fs::Permissions::from_mode(0o400))
        .with_context(|| format!("locking secret file {} to 0400", dest.display()))?;
    Ok(())
}

/// Securely wipe and remove a sandbox's secret directory (`0400` files overwritten before unlink).
pub fn wipe_secret_dir(secret_dir: &Path) -> Result<()> {
    if !secret_dir.exists() {
        return Ok(());
    }
    ensure_not_symlink_dir(secret_dir, "sandbox secret directory")?;
    for entry in std::fs::read_dir(secret_dir)
        .with_context(|| format!("reading secret dir {}", secret_dir.display()))?
    {
        let entry = entry?;
        let path = entry.path();
        let meta = std::fs::symlink_metadata(&path)?;
        if meta.file_type().is_file() {
            let len = meta.len() as usize;
            let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
            if len > 0
                && let Ok(mut f) = std::fs::OpenOptions::new().write(true).open(&path)
            {
                let zeros = vec![0u8; len.min(64 * 1024)];
                let mut remaining = len;
                while remaining > 0 {
                    let chunk = remaining.min(zeros.len());
                    if io::Write::write_all(&mut f, &zeros[..chunk]).is_err() {
                        break;
                    }
                    remaining -= chunk;
                }
                let _ = f.sync_all();
            }
            let _ = std::fs::remove_file(&path);
        } else if !meta.file_type().is_symlink() && meta.is_dir() {
            let _ = std::fs::remove_dir_all(&path);
        } else {
            let _ = std::fs::remove_file(&path);
        }
    }
    let _ = std::fs::remove_dir(secret_dir);
    Ok(())
}

/// RAII guard that zeroes and wipes `secret_dir` (and optionally partial
/// `worktree`/`worktree_home` directories) on any error path during sandbox
/// preparation (`SEC-7`), disarming strictly on `Ok(...)`.
struct SecretCleanupGuard {
    secret_dir: PathBuf,
    worktree: Option<PathBuf>,
    worktree_home: Option<PathBuf>,
    armed: bool,
}

impl SecretCleanupGuard {
    fn new(secret_dir: PathBuf, worktree: Option<PathBuf>, worktree_home: Option<PathBuf>) -> Self {
        Self {
            secret_dir,
            worktree,
            worktree_home,
            armed: true,
        }
    }

    fn disarm(&mut self) {
        self.armed = false;
    }
}

impl Drop for SecretCleanupGuard {
    fn drop(&mut self) {
        if !self.armed {
            return;
        }
        let _ = wipe_secret_dir(&self.secret_dir);
        if let Some(ref home) = self.worktree_home
            && home.exists()
            && ensure_not_symlink_dir(home, "sandbox home directory").is_ok()
        {
            let _ = std::fs::remove_dir_all(home);
        }
        if let Some(ref wt) = self.worktree
            && wt.exists()
            && ensure_not_symlink_dir(wt, "sandbox worktree").is_ok()
        {
            let _ = std::fs::remove_dir_all(wt);
        }
    }
}

fn prepare_scoped_secrets(
    cfg: &SandboxConfig,
    spec: &SandboxSpec,
    secret_dir: &Path,
) -> Result<()> {
    let mut guard = SecretCleanupGuard::new(secret_dir.to_path_buf(), None, None);
    create_dir_mode(secret_dir, 0o700)?;
    match spec.credential_scope {
        CredentialScope::None => {}
        CredentialScope::Github => {
            if let Some(ref key_file) = cfg.github_key_file {
                ensure_not_symlink_any(key_file, "coding.sandbox.github_key_file")?;
                let data = std::fs::read(key_file).with_context(|| {
                    format!("reading github_key_file at {}", key_file.display())
                })?;
                write_secret_file_0400(&secret_dir.join("id_github"), &data)?;
                let kh_src = key_file.with_file_name("known_hosts");
                ensure_not_symlink_any(&kh_src, "sandbox known_hosts")?;
                if kh_src.is_file() {
                    let kh = std::fs::read(&kh_src)?;
                    write_secret_file_0400(&secret_dir.join("known_hosts"), &kh)?;
                }
            }
        }
        CredentialScope::VpnGitlab => {
            if let Some(ref key_file) = cfg.vpn_gitlab_key_file {
                ensure_not_symlink_any(key_file, "coding.sandbox.vpn_gitlab_key_file")?;
                let data = std::fs::read(key_file).with_context(|| {
                    format!("reading vpn_gitlab_key_file at {}", key_file.display())
                })?;
                write_secret_file_0400(&secret_dir.join("id_vpn_gitlab"), &data)?;
                let kh_src = key_file.with_file_name("known_hosts");
                ensure_not_symlink_any(&kh_src, "sandbox known_hosts")?;
                if kh_src.is_file() {
                    let kh = std::fs::read(&kh_src)?;
                    write_secret_file_0400(&secret_dir.join("known_hosts"), &kh)?;
                }
            }
        }
    }
    guard.disarm();
    Ok(())
}

fn shell_single_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

fn host_git_ssh_command(
    cfg: &SandboxConfig,
    spec: &SandboxSpec,
    secret_dir: &Path,
) -> Result<String> {
    let kh = secret_dir.join("known_hosts");
    let kh_q = shell_single_quote(&kh.display().to_string());
    match spec.credential_scope {
        CredentialScope::None => Ok(
            "ssh -F /dev/null -o IdentitiesOnly=yes -o StrictHostKeyChecking=yes -o BatchMode=yes"
                .to_string(),
        ),
        CredentialScope::Github => {
            let key_q = shell_single_quote(&secret_dir.join("id_github").display().to_string());
            Ok(format!(
                "ssh -F /dev/null -i {key_q} -o IdentitiesOnly=yes -o StrictHostKeyChecking=yes -o UserKnownHostsFile={kh_q} -o BatchMode=yes"
            ))
        }
        CredentialScope::VpnGitlab => {
            let proxy = cfg.vpn_gitlab_proxy_socket.as_deref().ok_or_else(|| {
                anyhow!("VpnGitlab worktree requires coding.sandbox.vpn_gitlab_proxy_socket")
            })?;
            let proxy_str = validate_vpn_gitlab_proxy_socket(proxy)?;
            let key_q = shell_single_quote(&secret_dir.join("id_vpn_gitlab").display().to_string());
            let proxy_opt =
                shell_single_quote(&format!("ProxyCommand=socat - UNIX-CONNECT:{proxy_str}"));
            Ok(format!(
                "ssh -F /dev/null -i {key_q} -o IdentitiesOnly=yes -o StrictHostKeyChecking=yes -o UserKnownHostsFile={kh_q} -o BatchMode=yes -o {proxy_opt}"
            ))
        }
    }
}

fn prepare_local_worktree_sync(cfg: &SandboxConfig, spec: &SandboxSpec) -> Result<SandboxHandle> {
    validate_sandbox_id(&spec.sandbox_id)?;
    crate::coding::validate_managed_session_id(&spec.session_id)?;
    let (_host, inferred_scope) = validate_repo_url(
        &spec.repo_url,
        &cfg.allowed_repo_hosts,
        &cfg.vpn_gitlab_host,
    )?;
    if spec.credential_scope == CredentialScope::VpnGitlab
        && inferred_scope != CredentialScope::VpnGitlab
    {
        bail!("VpnGitlab credential scope requested for non-VPN repository host");
    }

    create_dir_mode(&cfg.state_root, 0o700)?;
    create_dir_mode(&cfg.state_root.join("mirrors"), 0o750)?;
    create_dir_mode(&cfg.state_root.join("worktrees"), 0o750)?;
    create_dir_mode(&cfg.state_root.join("secrets"), 0o700)?;

    let worktree = resolve_worktree_path(&cfg.state_root, &spec.sandbox_id)?;
    let worktree_home = resolve_worktree_home_path(&worktree, &spec.sandbox_id)?;
    let secret_dir = resolve_secret_dir_path(&cfg.state_root, &spec.sandbox_id)?;

    // Ensure any failure after writing 0400 deploy keys zeroes & removes secret_dir
    // and cleans up partial worktree/home directories (SEC-7).
    let mut cleanup_guard = SecretCleanupGuard::new(
        secret_dir.clone(),
        (!worktree.exists()).then(|| worktree.clone()),
        (!worktree_home.exists()).then(|| worktree_home.clone()),
    );

    create_dir_mode(&worktree_home, 0o700)?;
    prepare_scoped_secrets(cfg, spec, &secret_dir)?;

    let repo_hash = hex::encode(Sha256::digest(spec.repo_url.as_bytes()));
    let mirror_path = cfg
        .state_root
        .join("mirrors")
        .join(format!("{}.git", &repo_hash[..24]));
    ensure_not_symlink_dir(&mirror_path, "sandbox git mirror")?;

    let ssh_cmd = host_git_ssh_command(cfg, spec, &secret_dir)?;
    if !mirror_path.exists() {
        let status = Command::new("git")
            .args(["clone", "--mirror", "--", &spec.repo_url])
            .arg(&mirror_path)
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_SSH_COMMAND", &ssh_cmd)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .output()
            .context("spawning git clone --mirror")?;
        if !status.status.success() {
            bail!(
                "git clone --mirror failed with status {}",
                status.status.code().unwrap_or(-1)
            );
        }
    } else {
        let status = Command::new("git")
            .arg("--git-dir")
            .arg(&mirror_path)
            .args(["remote", "update", "--prune"])
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_SSH_COMMAND", &ssh_cmd)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .output()
            .context("spawning git remote update")?;
        if !status.status.success() {
            bail!(
                "git remote update failed with status {}",
                status.status.code().unwrap_or(-1)
            );
        }
    }

    if !worktree.exists() {
        // Clone standalone (`--local --no-hardlinks`) from the host mirror so `.git` inside
        // `/workspace` is completely self-contained and `git status`/`diff`/`commit` work
        // inside `--unshare-net` sandboxes without mounting `<state_root>/mirrors`.
        let mut clone_cmd = Command::new("git");
        clone_cmd.args(["clone", "--local", "--no-hardlinks"]);
        if let Some(ref branch) = spec.branch {
            if branch.trim().is_empty()
                || branch.starts_with('-')
                || branch.starts_with('/')
                || branch.contains("..")
                || branch.contains("@{")
                || branch.chars().any(|c| c.is_control() || c.is_whitespace())
            {
                bail!("invalid branch name");
            }
            clone_cmd.args(["--branch", branch]);
        }
        clone_cmd.arg("--").arg(&mirror_path).arg(&worktree);
        let status = clone_cmd
            .env("GIT_TERMINAL_PROMPT", "0")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .output()
            .context("spawning standalone git clone from mirror")?;
        if !status.status.success() {
            bail!(
                "git clone --local --no-hardlinks failed with status {}",
                status.status.code().unwrap_or(-1)
            );
        }
        // Rewrite `origin` away from the host mirror path to the validated remote URL.
        let _ = Command::new("git")
            .arg("-C")
            .arg(&worktree)
            .args(["remote", "set-url", "origin", "--", &spec.repo_url])
            .env("GIT_TERMINAL_PROMPT", "0")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }

    cleanup_guard.disarm();
    Ok(SandboxHandle {
        sandbox_id: spec.sandbox_id.clone(),
        session_id: spec.session_id.clone(),
        worktree_path: worktree,
        secret_dir,
        credential_scope: spec.credential_scope,
    })
}

/// Tear down a sandbox's secrets, home dir, and worktree on local disk.
pub fn teardown_local_sandbox(state_root: &Path, sandbox_id: &str) -> Result<()> {
    validate_sandbox_id(sandbox_id)?;
    let secret_dir = resolve_secret_dir_path(state_root, sandbox_id)?;
    wipe_secret_dir(&secret_dir)?;

    let worktree = resolve_worktree_path(state_root, sandbox_id)?;
    let worktree_home = resolve_worktree_home_path(&worktree, sandbox_id)?;
    if worktree_home.exists() {
        ensure_not_symlink_dir(&worktree_home, "sandbox home directory")?;
        let _ = std::fs::remove_dir_all(&worktree_home);
    }
    if worktree.exists() {
        ensure_not_symlink_dir(&worktree, "sandbox worktree")?;
        let _ = std::fs::remove_dir_all(&worktree);
    }
    remove_delegated_cgroup(sandbox_id);
    Ok(())
}

/// Parse a cgroup memory spec (e.g. `"3G"`, `"4.5G"`, `"512M"`, `"1048576"`) into exact bytes.
/// Returns `None` for percentage specs (`"50%"`) or invalid strings.
pub fn parse_cgroup_memory_bytes(raw: &str) -> Option<u64> {
    let s = raw.trim();
    if s.is_empty() || s.ends_with('%') {
        return None;
    }
    let (num_str, mult): (&str, f64) = match s.as_bytes().last().copied() {
        Some(b'K' | b'k') => (&s[..s.len() - 1], 1024.0),
        Some(b'M' | b'm') => (&s[..s.len() - 1], 1024.0 * 1024.0),
        Some(b'G' | b'g') => (&s[..s.len() - 1], 1024.0 * 1024.0 * 1024.0),
        Some(b'T' | b't') => (&s[..s.len() - 1], 1024.0 * 1024.0 * 1024.0 * 1024.0),
        _ => (s, 1.0),
    };
    let val: f64 = num_str.parse().ok()?;
    if !val.is_finite() || val <= 0.0 {
        return None;
    }
    let bytes = (val * mult).round();
    if !bytes.is_finite() || bytes < 1.0 || bytes > (u64::MAX as f64) {
        return None;
    }
    Some(bytes as u64)
}

/// Resolve the runner's unified cgroup v2 directory from `/proc/self/cgroup`.
/// Strips a trailing `/runner` component if `prepare_delegated_cgroup_root` moved
/// the runner itself into a leaf sub-cgroup to satisfy the cgroup v2 no-internal-processes rule.
fn delegated_cgroup_base() -> Option<PathBuf> {
    let raw = std::fs::read_to_string("/proc/self/cgroup").ok()?;
    let rel = raw.lines().find_map(|line| line.strip_prefix("0::"))?;
    let trimmed = rel.trim().trim_start_matches('/');
    if trimmed.is_empty() {
        return None;
    }
    let full = Path::new("/sys/fs/cgroup").join(trimmed);
    let base = if full.file_name() == Some(OsStr::new("runner")) {
        full.parent()?.to_path_buf()
    } else {
        full
    };
    (base.is_dir() && base != Path::new("/sys/fs/cgroup")).then_some(base)
}

/// Best-effort preparation of a systemd `Delegate=yes` cgroup v2 root for `hc-sandbox-runner`.
/// Returns `Some(base)` when sub-cgroups under `base` are writable by this process.
fn prepare_delegated_cgroup_root() -> Option<PathBuf> {
    let base = delegated_cgroup_base()?;
    // Probe writability by checking `cgroup.subtree_control`; if EBUSY because our own
    // PID lives directly in `base`, move ourselves into `base/runner` first.
    let subtree = base.join("cgroup.subtree_control");
    if std::fs::write(&subtree, "+memory +cpu +pids\n").is_err() {
        let runner_leaf = base.join("runner");
        if std::fs::create_dir_all(&runner_leaf).is_ok() {
            let _ = std::fs::write(
                runner_leaf.join("cgroup.procs"),
                format!("{}\n", std::process::id()),
            );
        }
        for ctrl in ["+memory", "+cpu", "+pids"] {
            let _ = std::fs::write(&subtree, format!("{ctrl}\n"));
        }
    }
    // Verify we can create and remove a probe sub-cgroup (or that `base` is writable).
    let probe = base.join(format!(".hc-probe-{}", std::process::id()));
    match std::fs::create_dir(&probe) {
        Ok(()) => {
            let _ = std::fs::remove_dir(&probe);
            Some(base)
        }
        Err(_) => None,
    }
}

/// Write cgroup v2 `memory.high`, `memory.max`, `cpu.max`, `pids.max`, and optional
/// `cgroup.procs` into `dir` (best-effort per controller so missing controllers never break).
pub fn write_cgroup_v2_limits(dir: &Path, cfg: &SandboxConfig, pid: Option<u32>) -> Result<()> {
    ensure_not_symlink_dir(dir, "sandbox cgroup directory")?;
    if !dir.exists() {
        std::fs::create_dir_all(dir)
            .with_context(|| format!("creating cgroup dir {}", dir.display()))?;
    }
    if let Some(high) = parse_cgroup_memory_bytes(&cfg.memory_high) {
        let _ = std::fs::write(dir.join("memory.high"), format!("{high}\n"));
    }
    if let Some(max) = parse_cgroup_memory_bytes(&cfg.memory_max) {
        let _ = std::fs::write(dir.join("memory.max"), format!("{max}\n"));
    }
    // `cpu.max` format: `<quota_usec> <period_usec>` (100ms period = 100_000 usec).
    let quota_usec = u64::from(cfg.cpu_quota_percent).saturating_mul(1000);
    if quota_usec > 0 {
        let _ = std::fs::write(dir.join("cpu.max"), format!("{quota_usec} 100000\n"));
    }
    let _ = std::fs::write(dir.join("pids.max"), format!("{}\n", cfg.tasks_max));
    if let Some(pid) = pid {
        std::fs::write(dir.join("cgroup.procs"), format!("{pid}\n"))
            .with_context(|| format!("moving pid {pid} into {}", dir.display()))?;
    }
    Ok(())
}

fn attach_pid_to_delegated_cgroup(
    delegated_root: Option<&Path>,
    cfg: &SandboxConfig,
    sandbox_id: &str,
    pid: u32,
) -> Option<PathBuf> {
    let base = delegated_root?;
    if validate_sandbox_id(sandbox_id).is_err() || pid <= 1 {
        return None;
    }
    let sub = base.join(format!("hc-sandbox-{sandbox_id}"));
    if write_cgroup_v2_limits(&sub, cfg, Some(pid)).is_ok() {
        Some(sub)
    } else {
        None
    }
}

fn remove_delegated_cgroup(sandbox_id: &str) {
    if validate_sandbox_id(sandbox_id).is_err() {
        return;
    }
    if let Some(base) = delegated_cgroup_base() {
        let sub = base.join(format!("hc-sandbox-{sandbox_id}"));
        let _ = std::fs::remove_dir(&sub);
    }
}

/// Build `systemd-run --user --scope` arguments for unprivileged user-session cgroup v2 enforcement.
pub fn build_user_cgroup_systemd_run_args(
    cfg: &SandboxConfig,
    sandbox_id: &str,
    suffix: &str,
) -> Result<Vec<String>> {
    validate_sandbox_id(sandbox_id)?;
    Ok(vec![
        "--user".to_string(),
        "--scope".to_string(),
        "--collect".to_string(),
        "--quiet".to_string(),
        "--unit".to_string(),
        format!("hc-sandbox-{sandbox_id}-{suffix}"),
        "-p".to_string(),
        format!("MemoryHigh={}", cfg.memory_high),
        "-p".to_string(),
        format!("MemoryMax={}", cfg.memory_max),
        "-p".to_string(),
        format!("CPUQuota={}%", cfg.cpu_quota_percent),
        "-p".to_string(),
        format!("TasksMax={}", cfg.tasks_max),
        "--".to_string(),
    ])
}

/// Check whether `systemd-run --user --scope` is available AND both `XDG_RUNTIME_DIR`
/// and `DBUS_SESSION_BUS_ADDRESS` are present and reachable.
fn usable_user_systemd_env() -> Option<(String, String)> {
    let xdg = std::env::var("XDG_RUNTIME_DIR").ok()?;
    let dbus = std::env::var("DBUS_SESSION_BUS_ADDRESS").ok()?;
    if xdg.trim().is_empty() || dbus.trim().is_empty() {
        return None;
    }
    if let Some(sock_path) = dbus.strip_prefix("unix:path=") {
        let sock_only = sock_path.split(',').next().unwrap_or(sock_path);
        if !Path::new(sock_only).exists() {
            return None;
        }
    }
    let ok = Command::new("systemd-run")
        .args([
            "--user",
            "--scope",
            "--collect",
            "--quiet",
            "--",
            "/bin/true",
        ])
        .env_clear()
        .env("XDG_RUNTIME_DIR", &xdg)
        .env("DBUS_SESSION_BUS_ADDRESS", &dbus)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success());
    ok.then_some((xdg, dbus))
}

/// Prune stale worktrees older than `keep_hours` under `<state_root>/worktrees`.
pub fn prune_local_worktrees(state_root: &Path, keep_hours: u64) -> Result<usize> {
    ensure_not_symlink_dir(state_root, "sandbox state_root")?;
    let worktrees_dir = state_root.join("worktrees");
    if !worktrees_dir.exists() {
        return Ok(0);
    }
    ensure_not_symlink_dir(&worktrees_dir, "sandbox worktrees directory")?;
    let cutoff = SystemTime::now()
        .checked_sub(Duration::from_secs(keep_hours.saturating_mul(3600)))
        .unwrap_or(SystemTime::UNIX_EPOCH);
    let mut removed = 0usize;
    for entry in std::fs::read_dir(&worktrees_dir)? {
        let entry = entry?;
        let path = entry.path();
        let meta = std::fs::symlink_metadata(&path)?;
        if meta.file_type().is_symlink() || !meta.is_dir() {
            continue;
        }
        let modified = meta.modified().unwrap_or(SystemTime::UNIX_EPOCH);
        if modified < cutoff {
            let name = entry.file_name();
            let Some(name_str) = name.to_str() else {
                continue;
            };
            let sandbox_id = name_str.strip_suffix(".home").unwrap_or(name_str);
            if validate_sandbox_id(sandbox_id).is_ok() {
                let _ = teardown_local_sandbox(state_root, sandbox_id);
                removed += 1;
            }
        }
    }
    Ok(removed)
}

/// Inspect cgroup v2 counters for a sandbox (checking the runner's delegated sub-cgroup
/// first, then systemd scope paths).
pub fn inspect_local_cgroup(sandbox_id: &str) -> Result<SandboxResourceUsage> {
    validate_sandbox_id(sandbox_id)?;
    let unit = format!("hc-sandbox-{sandbox_id}.scope");
    let mut candidates = Vec::new();
    if let Some(base) = delegated_cgroup_base() {
        candidates.push(base.join(format!("hc-sandbox-{sandbox_id}")));
    }
    candidates.push(PathBuf::from("/sys/fs/cgroup/system.slice").join(&unit));
    candidates.push(PathBuf::from("/sys/fs/cgroup").join(&unit));
    for dir in candidates {
        if dir.is_dir() {
            let memory_current_bytes = std::fs::read_to_string(dir.join("memory.current"))
                .ok()
                .and_then(|s| s.trim().parse::<u64>().ok());
            let pids_current = std::fs::read_to_string(dir.join("pids.current"))
                .ok()
                .and_then(|s| s.trim().parse::<u64>().ok());
            let cpu_usage_usec = std::fs::read_to_string(dir.join("cpu.stat"))
                .ok()
                .and_then(|s| {
                    s.lines().find_map(|line| {
                        line.strip_prefix("usage_usec ")
                            .and_then(|v| v.trim().parse::<u64>().ok())
                    })
                });
            return Ok(SandboxResourceUsage {
                memory_current_bytes,
                pids_current,
                cpu_usage_usec,
                cgroup_path: Some(dir.display().to_string()),
            });
        }
    }
    Ok(SandboxResourceUsage::default())
}

// ---------------------------------------------------------------------------
// BwrapSandboxBackend (local direct execution fallback)
// ---------------------------------------------------------------------------

/// Direct `bwrap` execution backend (for local dev/fallback without `hc-sandbox-runner`).
#[derive(Debug, Clone)]
pub struct BwrapSandboxBackend {
    pub config: SandboxConfig,
    pub coding_config: CodingConfig,
}

impl BwrapSandboxBackend {
    pub fn new(config: SandboxConfig, coding_config: CodingConfig) -> Self {
        Self {
            config,
            coding_config,
        }
    }
}

impl SandboxBackend for BwrapSandboxBackend {
    fn prepare_worktree<'a>(
        &'a self,
        spec: &'a SandboxSpec,
    ) -> BoxFuture<'a, Result<SandboxHandle>> {
        let cfg = self.config.clone();
        let spec = spec.clone();
        Box::pin(async move {
            tokio::task::spawn_blocking(move || prepare_local_worktree_sync(&cfg, &spec))
                .await
                .context("prepare_worktree task panicked")?
        })
    }

    fn build_spawn_plan<'a>(
        &'a self,
        spec: &'a SandboxSpec,
        handle: &'a SandboxHandle,
    ) -> BoxFuture<'a, Result<SandboxSpawnPlan>> {
        let res = build_acp_spawn_plan(&self.config, &self.coding_config, spec, handle);
        Box::pin(async move { res })
    }

    fn open_pty<'a>(
        &'a self,
        spec: &'a SandboxSpec,
        handle: &'a SandboxHandle,
        cols: u16,
        rows: u16,
    ) -> BoxFuture<'a, Result<PtySession>> {
        let plan_res = build_pty_spawn_plan(&self.config, &self.coding_config, spec, handle);
        Box::pin(async move {
            let plan = plan_res?;
            let mut cmd = Command::new(&plan.program);
            cmd.args(&plan.args);
            cmd.env_clear();
            cmd.envs(&plan.env);
            open_local_pty(&mut cmd, cols, rows)
        })
    }

    fn teardown<'a>(&'a self, sandbox_id: &'a str) -> BoxFuture<'a, Result<()>> {
        let state_root = self.config.state_root.clone();
        let id = sandbox_id.to_string();
        Box::pin(async move {
            tokio::task::spawn_blocking(move || teardown_local_sandbox(&state_root, &id))
                .await
                .context("teardown task panicked")?
        })
    }

    fn inspect_cgroup<'a>(
        &'a self,
        sandbox_id: &'a str,
    ) -> BoxFuture<'a, Result<SandboxResourceUsage>> {
        let id = sandbox_id.to_string();
        Box::pin(async move {
            tokio::task::spawn_blocking(move || inspect_local_cgroup(&id))
                .await
                .context("inspect_cgroup task panicked")?
        })
    }
}

// ---------------------------------------------------------------------------
// RunnerSocketSandboxBackend + typed hc-sandbox-runner protocol
// ---------------------------------------------------------------------------

/// Strictly typed control requests accepted by `hc-sandbox-runner` (zero arbitrary commands).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum RunnerRequest {
    PrepareWorktree {
        spec: SandboxSpec,
    },
    OpenAcp {
        spec: SandboxSpec,
        handle: SandboxHandle,
    },
    CloseAcp {
        handle_id: String,
    },
    OpenPty {
        spec: SandboxSpec,
        handle: SandboxHandle,
        cols: u16,
        rows: u16,
    },
    InspectCgroup {
        sandbox_id: String,
    },
    Teardown {
        sandbox_id: String,
    },
    PruneWorktrees {
        keep_hours: u64,
    },
}

/// Strictly typed responses emitted by `hc-sandbox-runner`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum RunnerResponse {
    WorktreeReady { handle: SandboxHandle },
    AcpOpened { handle_id: String, pid: i32 },
    PtyOpened { pid: i32 },
    PtyExited { code: i32 },
    CgroupUsage { usage: SandboxResourceUsage },
    Ok { removed: Option<usize> },
    Error { message: String },
}

/// Write one length-prefixed (4-byte big-endian) JSON frame, bounded by [`MAX_RUNNER_FRAME_BYTES`].
pub async fn write_framed_json<W, T>(writer: &mut W, value: &T) -> Result<()>
where
    W: tokio::io::AsyncWrite + Unpin,
    T: Serialize,
{
    let bytes = serde_json::to_vec(value).context("serializing runner frame")?;
    if bytes.len() > MAX_RUNNER_FRAME_BYTES {
        bail!(
            "runner frame ({} bytes) exceeds limit ({MAX_RUNNER_FRAME_BYTES})",
            bytes.len()
        );
    }
    let len = (bytes.len() as u32).to_be_bytes();
    writer.write_all(&len).await?;
    writer.write_all(&bytes).await?;
    writer.flush().await?;
    Ok(())
}

/// Read one length-prefixed (4-byte big-endian) JSON frame, bounded by [`MAX_RUNNER_FRAME_BYTES`].
pub async fn read_framed_json<R, T>(reader: &mut R) -> Result<T>
where
    R: tokio::io::AsyncRead + Unpin,
    T: for<'de> Deserialize<'de>,
{
    let mut len_buf = [0u8; 4];
    reader.read_exact(&mut len_buf).await?;
    let len = u32::from_be_bytes(len_buf) as usize;
    if len == 0 || len > MAX_RUNNER_FRAME_BYTES {
        bail!("invalid runner frame length {len} (max {MAX_RUNNER_FRAME_BYTES})");
    }
    let mut payload = vec![0u8; len];
    reader.read_exact(&mut payload).await?;
    serde_json::from_slice(&payload).context("parsing runner frame JSON")
}

const MAX_SCM_RIGHTS_FDS: usize = 4;
const CMSG_BUF_BYTES: usize = 128;

#[repr(C)]
union CmsgSpace {
    bytes: [u8; CMSG_BUF_BYTES],
    _align: libc::cmsghdr,
}

/// Send 1..=4 file descriptors over a connected Unix domain socket using `SCM_RIGHTS`.
pub async fn send_fds_over_unix(stream: &UnixStream, fds: &[libc::c_int]) -> Result<()> {
    if fds.is_empty() || fds.len() > MAX_SCM_RIGHTS_FDS {
        bail!(
            "send_fds_over_unix requires 1..={MAX_SCM_RIGHTS_FDS} FDs, got {}",
            fds.len()
        );
    }
    if fds.iter().any(|&fd| fd < 0) {
        bail!("send_fds_over_unix refuses negative file descriptors");
    }
    let payload_len = std::mem::size_of_val(fds);
    let mut dummy = [0x42u8; 1];
    loop {
        stream.writable().await?;
        let res = stream.try_io(tokio::io::Interest::WRITABLE, || {
            let mut iov = libc::iovec {
                iov_base: dummy.as_mut_ptr().cast(),
                iov_len: dummy.len(),
            };
            let mut cmsg_buf = CmsgSpace {
                bytes: [0u8; CMSG_BUF_BYTES],
            };
            // SAFETY: `payload_len <= 4 * 4 = 16` bytes, so `CMSG_SPACE` fits inside `CMSG_BUF_BYTES`.
            let space = unsafe { libc::CMSG_SPACE(payload_len as u32) };
            assert!((space as usize) <= CMSG_BUF_BYTES);

            // SAFETY: Zeroed `msghdr` initializes all platform padding fields safely.
            let mut msg: libc::msghdr = unsafe { std::mem::zeroed() };
            msg.msg_iov = &mut iov;
            msg.msg_iovlen = 1;
            // SAFETY: Accessing `bytes` of `CmsgSpace` union with proper alignment.
            msg.msg_control = unsafe { cmsg_buf.bytes.as_mut_ptr().cast() };
            msg.msg_controllen = space as _;

            // SAFETY: `msg_control` is properly aligned and sized via `CMSG_SPACE`.
            unsafe {
                let cmsg = libc::CMSG_FIRSTHDR(&msg);
                if cmsg.is_null() {
                    return Err(io::Error::other("CMSG_FIRSTHDR returned null"));
                }
                (*cmsg).cmsg_level = libc::SOL_SOCKET;
                (*cmsg).cmsg_type = libc::SCM_RIGHTS;
                (*cmsg).cmsg_len = libc::CMSG_LEN(payload_len as u32) as _;
                std::ptr::copy_nonoverlapping(
                    fds.as_ptr().cast::<u8>(),
                    libc::CMSG_DATA(cmsg),
                    payload_len,
                );
            }

            #[cfg(target_os = "linux")]
            let flags = libc::MSG_NOSIGNAL;
            #[cfg(not(target_os = "linux"))]
            let flags = 0;

            // SAFETY: `stream` FD and `msg` pointers are valid for the duration of `sendmsg`.
            let n = unsafe { libc::sendmsg(stream.as_raw_fd(), &msg, flags) };
            if n < 0 {
                Err(io::Error::last_os_error())
            } else {
                Ok(())
            }
        });
        match res {
            Ok(()) => return Ok(()),
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => continue,
            Err(e) => return Err(e).context("sendmsg(SCM_RIGHTS) failed"),
        }
    }
}

/// Receive exactly `expected_count` file descriptors sent via `SCM_RIGHTS` over a connected
/// Unix domain socket.
///
/// Fails closed on `MSG_CTRUNC`, malformed `cmsg_len`, negative FDs, or FD count mismatch,
/// and wraps EVERY received valid FD immediately in [`OwnedFd`] so zero descriptors can leak
/// on any error path.
pub async fn recv_fds_over_unix(
    stream: &UnixStream,
    expected_count: usize,
) -> Result<Vec<OwnedFd>> {
    if expected_count == 0 || expected_count > MAX_SCM_RIGHTS_FDS {
        bail!("recv_fds_over_unix expects 1..={MAX_SCM_RIGHTS_FDS} FDs, got {expected_count}");
    }
    let mut dummy = [0u8; 1];
    loop {
        stream.readable().await?;
        let res = stream.try_io(tokio::io::Interest::READABLE, || {
            let mut iov = libc::iovec {
                iov_base: dummy.as_mut_ptr().cast(),
                iov_len: dummy.len(),
            };
            let mut cmsg_buf = CmsgSpace {
                bytes: [0u8; CMSG_BUF_BYTES],
            };
            // SAFETY: Zeroed `msghdr` initializes all platform padding fields safely.
            let mut msg: libc::msghdr = unsafe { std::mem::zeroed() };
            msg.msg_iov = &mut iov;
            msg.msg_iovlen = 1;
            // SAFETY: Properly aligned cmsg buffer.
            msg.msg_control = unsafe { cmsg_buf.bytes.as_mut_ptr().cast() };
            msg.msg_controllen = CMSG_BUF_BYTES as _;

            #[cfg(target_os = "linux")]
            let flags = libc::MSG_CMSG_CLOEXEC;
            #[cfg(not(target_os = "linux"))]
            let flags = 0;

            // SAFETY: `stream` FD and `msg` pointers are valid for `recvmsg`.
            let n = unsafe { libc::recvmsg(stream.as_raw_fd(), &mut msg, flags) };
            if n < 0 {
                return Err(io::Error::last_os_error());
            }
            if n == 0 {
                return Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "peer closed socket before passing SCM_RIGHTS FDs",
                ));
            }

            let truncated = (msg.msg_flags & libc::MSG_CTRUNC) != 0;
            let fd_size = std::mem::size_of::<libc::c_int>();
            let mut fds: Vec<OwnedFd> = Vec::new();
            let mut malformed = false;
            let mut saw_invalid_fd = false;

            // SAFETY: Walk ALL control headers returned by kernel in `msg`, wrapping every
            // valid descriptor immediately in `OwnedFd` so no FD can leak on error/mismatch.
            unsafe {
                let hdr_len = libc::CMSG_LEN(0) as usize;
                let mut cmsg = libc::CMSG_FIRSTHDR(&msg);
                while !cmsg.is_null() {
                    if (*cmsg).cmsg_level == libc::SOL_SOCKET
                        && (*cmsg).cmsg_type == libc::SCM_RIGHTS
                    {
                        let cmsg_len = (*cmsg).cmsg_len as usize;
                        if cmsg_len < hdr_len {
                            malformed = true;
                        } else {
                            let data_len = cmsg_len - hdr_len;
                            if !data_len.is_multiple_of(fd_size) {
                                malformed = true;
                            }
                            let count = data_len / fd_size;
                            let data_ptr = libc::CMSG_DATA(cmsg);
                            for i in 0..count {
                                let mut raw_fd: libc::c_int = -1;
                                std::ptr::copy_nonoverlapping(
                                    data_ptr.add(i * fd_size),
                                    (&mut raw_fd as *mut libc::c_int).cast::<u8>(),
                                    fd_size,
                                );
                                if raw_fd < 0 {
                                    saw_invalid_fd = true;
                                } else {
                                    fds.push(OwnedFd::from_raw_fd(raw_fd));
                                }
                            }
                        }
                    }
                    cmsg = libc::CMSG_NXTHDR(&msg, cmsg);
                }
            }

            if truncated {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "SCM_RIGHTS control message truncated (MSG_CTRUNC)",
                ));
            }
            if malformed || saw_invalid_fd {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "malformed SCM_RIGHTS control payload or negative FD",
                ));
            }
            if fds.len() != expected_count {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!(
                        "SCM_RIGHTS FD count mismatch: expected {expected_count}, received {}",
                        fds.len()
                    ),
                ));
            }
            Ok(fds)
        });
        match res {
            Ok(fds) => return Ok(fds),
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => continue,
            Err(e) => return Err(e).context("recvmsg(SCM_RIGHTS) failed"),
        }
    }
}

/// Send one file descriptor over a connected Unix domain socket using `SCM_RIGHTS`.
pub async fn send_fd_over_unix(stream: &UnixStream, fd: libc::c_int) -> Result<()> {
    send_fds_over_unix(stream, &[fd]).await
}

/// Receive one file descriptor sent via `SCM_RIGHTS` over a connected Unix domain socket.
pub async fn recv_fd_over_unix(stream: &UnixStream) -> Result<OwnedFd> {
    let mut fds = recv_fds_over_unix(stream, 1).await?;
    fds.pop()
        .ok_or_else(|| anyhow!("SCM_RIGHTS returned empty FD list"))
}

struct AbortOnDrop(tokio::task::JoinHandle<()>);
impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// Client implementation of [`SandboxBackend`] communicating with `hc-sandbox-runner`
/// over a typed length-prefixed JSON Unix socket protocol.
#[derive(Debug, Clone)]
pub struct RunnerSocketSandboxBackend {
    pub config: SandboxConfig,
    pub coding_config: CodingConfig,
    pub rpc_timeout: Duration,
}

impl RunnerSocketSandboxBackend {
    pub fn new(config: SandboxConfig, coding_config: CodingConfig) -> Self {
        Self {
            config,
            coding_config,
            rpc_timeout: RUNNER_RPC_TIMEOUT,
        }
    }

    async fn call_runner(&self, req: &RunnerRequest) -> Result<RunnerResponse> {
        let sock_path = self.config.runner_socket.clone();
        tokio::time::timeout(self.rpc_timeout, async move {
            let mut stream = UnixStream::connect(&sock_path).await.with_context(|| {
                format!("connecting to hc-sandbox-runner at {}", sock_path.display())
            })?;
            write_framed_json(&mut stream, req).await?;
            read_framed_json(&mut stream).await
        })
        .await
        .context("hc-sandbox-runner RPC timed out")?
    }
}

impl SandboxBackend for RunnerSocketSandboxBackend {
    fn prepare_worktree<'a>(
        &'a self,
        spec: &'a SandboxSpec,
    ) -> BoxFuture<'a, Result<SandboxHandle>> {
        let req = RunnerRequest::PrepareWorktree { spec: spec.clone() };
        Box::pin(async move {
            match self.call_runner(&req).await? {
                RunnerResponse::WorktreeReady { handle } => Ok(handle),
                RunnerResponse::Error { message } => {
                    bail!("runner prepare_worktree failed: {message}")
                }
                other => bail!("unexpected runner response to prepare_worktree: {other:?}"),
            }
        })
    }

    fn build_spawn_plan<'a>(
        &'a self,
        spec: &'a SandboxSpec,
        handle: &'a SandboxHandle,
    ) -> BoxFuture<'a, Result<SandboxSpawnPlan>> {
        let res = build_acp_spawn_plan(&self.config, &self.coding_config, spec, handle);
        Box::pin(async move { res })
    }

    fn open_acp<'a>(
        &'a self,
        spec: &'a SandboxSpec,
        handle: &'a SandboxHandle,
    ) -> BoxFuture<'a, Result<SandboxAcpTransport>> {
        let sock_path = self.config.runner_socket.clone();
        let timeout = self.rpc_timeout;
        let req = RunnerRequest::OpenAcp {
            spec: spec.clone(),
            handle: handle.clone(),
        };
        Box::pin(async move {
            let (handle_id, stdin_fd, stdout_fd) = tokio::time::timeout(timeout, async move {
                let mut stream = UnixStream::connect(&sock_path).await.with_context(|| {
                    format!("connecting to hc-sandbox-runner at {}", sock_path.display())
                })?;
                write_framed_json(&mut stream, &req).await?;
                let resp: RunnerResponse = read_framed_json(&mut stream).await?;
                let handle_id = match resp {
                    RunnerResponse::AcpOpened { handle_id, .. } => handle_id,
                    RunnerResponse::Error { message } => {
                        bail!("runner open_acp failed: {message}")
                    }
                    other => bail!("unexpected runner response to open_acp: {other:?}"),
                };
                let mut fds = recv_fds_over_unix(&stream, 2).await?;
                let stdout_fd = fds.pop().expect("checked len == 2");
                let stdin_fd = fds.pop().expect("checked len == 2");
                Ok::<_, anyhow::Error>((handle_id, stdin_fd, stdout_fd))
            })
            .await
            .context("hc-sandbox-runner open_acp timed out")??;

            let std_stdin = StdUnixStream::from(stdin_fd);
            std_stdin
                .set_nonblocking(true)
                .context("setting nonblocking on runner ACP stdin stream")?;
            let std_stdout = StdUnixStream::from(stdout_fd);
            std_stdout
                .set_nonblocking(true)
                .context("setting nonblocking on runner ACP stdout stream")?;

            let stdin = UnixStream::from_std(std_stdin)
                .context("registering runner ACP stdin stream with Tokio")?;
            let stdout = UnixStream::from_std(std_stdout)
                .context("registering runner ACP stdout stream with Tokio")?;

            let close_sock = self.config.runner_socket.clone();
            let close_id = handle_id;
            let cancel: Box<dyn FnOnce() + Send> = Box::new(move || {
                let req = RunnerRequest::CloseAcp {
                    handle_id: close_id,
                };
                if let Ok(rt) = tokio::runtime::Handle::try_current() {
                    rt.spawn(async move {
                        let _ = tokio::time::timeout(Duration::from_secs(5), async {
                            if let Ok(mut s) = UnixStream::connect(&close_sock).await {
                                let _ = write_framed_json(&mut s, &req).await;
                                let _ = read_framed_json::<_, RunnerResponse>(&mut s).await;
                            }
                        })
                        .await;
                    });
                } else if let Ok(mut s) = StdUnixStream::connect(&close_sock)
                    && let Ok(bytes) = serde_json::to_vec(&req)
                {
                    let len = (bytes.len() as u32).to_be_bytes();
                    let _ = io::Write::write_all(&mut s, &len);
                    let _ = io::Write::write_all(&mut s, &bytes);
                    let _ = io::Write::flush(&mut s);
                }
            });

            Ok(SandboxAcpTransport::RunnerStreams {
                stdin,
                stdout,
                cancel,
            })
        })
    }

    fn open_pty<'a>(
        &'a self,
        spec: &'a SandboxSpec,
        handle: &'a SandboxHandle,
        cols: u16,
        rows: u16,
    ) -> BoxFuture<'a, Result<PtySession>> {
        let sock_path = self.config.runner_socket.clone();
        let timeout = self.rpc_timeout;
        let req = RunnerRequest::OpenPty {
            spec: spec.clone(),
            handle: handle.clone(),
            cols,
            rows,
        };
        Box::pin(async move {
            let (stream, pid, master_fd) = tokio::time::timeout(timeout, async move {
                let mut stream = UnixStream::connect(&sock_path).await.with_context(|| {
                    format!("connecting to hc-sandbox-runner at {}", sock_path.display())
                })?;
                write_framed_json(&mut stream, &req).await?;
                let resp: RunnerResponse = read_framed_json(&mut stream).await?;
                let pid = match resp {
                    RunnerResponse::PtyOpened { pid } => pid,
                    RunnerResponse::Error { message } => {
                        bail!("runner open_pty failed: {message}")
                    }
                    other => bail!("unexpected runner response to open_pty: {other:?}"),
                };
                let master_fd = recv_fd_over_unix(&stream).await?;
                Ok::<_, anyhow::Error>((stream, pid, master_fd))
            })
            .await
            .context("hc-sandbox-runner open_pty timed out")??;

            let (exit_tx, exit_rx) = watch::channel::<Option<i32>>(None);
            let (term_tx, mut term_rx) = oneshot::channel::<()>();
            let watcher = tokio::spawn(async move {
                let mut stream = stream;
                let code = tokio::select! {
                    res = read_framed_json::<_, RunnerResponse>(&mut stream) => {
                        match res {
                            Ok(RunnerResponse::PtyExited { code }) => code,
                            _ => -1,
                        }
                    }
                    _ = &mut term_rx => {
                        // Shut down our write half immediately so `hc-sandbox-runner` observes
                        // EOF and calls `pty.terminate().await` on the sandboxed child right away.
                        let _ = stream.shutdown().await;
                        match tokio::time::timeout(
                            Duration::from_secs(2),
                            read_framed_json::<_, RunnerResponse>(&mut stream),
                        )
                        .await
                        {
                            Ok(Ok(RunnerResponse::PtyExited { code })) => code,
                            _ => -1,
                        }
                    }
                };
                let _ = exit_tx.send(Some(code));
            });

            let on_terminate: Box<dyn FnOnce() + Send> = Box::new(move || {
                let _ = term_tx.send(());
            });

            PtySession::from_adopted_master_fd(
                master_fd,
                pid,
                exit_rx,
                Some(on_terminate),
                Some(Box::new(AbortOnDrop(watcher))),
            )
        })
    }

    fn teardown<'a>(&'a self, sandbox_id: &'a str) -> BoxFuture<'a, Result<()>> {
        let req = RunnerRequest::Teardown {
            sandbox_id: sandbox_id.to_string(),
        };
        Box::pin(async move {
            match self.call_runner(&req).await? {
                RunnerResponse::Ok { .. } => Ok(()),
                RunnerResponse::Error { message } => bail!("runner teardown failed: {message}"),
                other => bail!("unexpected runner response to teardown: {other:?}"),
            }
        })
    }

    fn inspect_cgroup<'a>(
        &'a self,
        sandbox_id: &'a str,
    ) -> BoxFuture<'a, Result<SandboxResourceUsage>> {
        let req = RunnerRequest::InspectCgroup {
            sandbox_id: sandbox_id.to_string(),
        };
        Box::pin(async move {
            match self.call_runner(&req).await? {
                RunnerResponse::CgroupUsage { usage } => Ok(usage),
                RunnerResponse::Error { message } => {
                    bail!("runner inspect_cgroup failed: {message}")
                }
                other => bail!("unexpected runner response to inspect_cgroup: {other:?}"),
            }
        })
    }
}

/// Bind the `hc-sandbox-runner` control Unix socket (`0660`, refusing symlinks and live conflicts).
pub async fn bind_runner_socket(socket_path: &Path) -> Result<UnixListener> {
    if socket_path.as_os_str().is_empty() || !socket_path.is_absolute() {
        bail!("runner socket path must be absolute");
    }
    if socket_path
        .components()
        .any(|c| matches!(c, Component::ParentDir))
    {
        bail!("runner socket path must not contain `..`");
    }
    if let Some(parent) = socket_path.parent() {
        create_dir_mode(parent, 0o750)?;
    }
    match std::fs::symlink_metadata(socket_path) {
        Ok(meta) if meta.file_type().is_symlink() => {
            bail!(
                "refusing to bind runner socket over symlink {}",
                socket_path.display()
            );
        }
        Ok(meta) if meta.file_type().is_socket() => {
            if UnixStream::connect(socket_path).await.is_ok() {
                bail!(
                    "another hc-sandbox-runner is already listening on {}",
                    socket_path.display()
                );
            }
            std::fs::remove_file(socket_path)
                .with_context(|| format!("removing stale socket {}", socket_path.display()))?;
        }
        Ok(_) => {
            bail!(
                "{} exists and is not a socket; refusing to replace it",
                socket_path.display()
            );
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(e).with_context(|| format!("checking {}", socket_path.display())),
    }
    let listener = UnixListener::bind(socket_path)
        .with_context(|| format!("binding runner socket {}", socket_path.display()))?;
    std::fs::set_permissions(socket_path, std::fs::Permissions::from_mode(0o660))
        .with_context(|| format!("setting 0660 on {}", socket_path.display()))?;
    Ok(listener)
}

static RUNNER_UNIT_SEQ: AtomicU64 = AtomicU64::new(1);

struct RunnerAcpEntry {
    sandbox_id: String,
    cancel_tx: Option<oneshot::Sender<()>>,
}

struct RunnerRuntime {
    delegated_cgroup: Option<PathBuf>,
    user_systemd_env: Option<(String, String)>,
    acp_handles: Mutex<HashMap<String, RunnerAcpEntry>>,
}

impl RunnerRuntime {
    fn new() -> Self {
        let delegated_cgroup = prepare_delegated_cgroup_root();
        let user_systemd_env = if delegated_cgroup.is_none() {
            usable_user_systemd_env()
        } else {
            None
        };
        Self {
            delegated_cgroup,
            user_systemd_env,
            acp_handles: Mutex::new(HashMap::new()),
        }
    }

    fn close_handle(&self, handle_id: &str) -> bool {
        let entry = self
            .acp_handles
            .lock()
            .ok()
            .and_then(|mut map| map.remove(handle_id));
        if let Some(mut entry) = entry {
            if let Some(tx) = entry.cancel_tx.take() {
                let _ = tx.send(());
            }
            true
        } else {
            false
        }
    }

    fn close_for_sandbox(&self, sandbox_id: &str) {
        let entries: Vec<RunnerAcpEntry> = {
            let Ok(mut map) = self.acp_handles.lock() else {
                return;
            };
            let keys: Vec<String> = map
                .iter()
                .filter(|(_, e)| e.sandbox_id == sandbox_id)
                .map(|(k, _)| k.clone())
                .collect();
            keys.into_iter().filter_map(|k| map.remove(&k)).collect()
        };
        for mut entry in entries {
            if let Some(tx) = entry.cancel_tx.take() {
                let _ = tx.send(());
            }
        }
    }

    fn close_all(&self) {
        let entries: Vec<RunnerAcpEntry> = {
            let Ok(mut map) = self.acp_handles.lock() else {
                return;
            };
            map.drain().map(|(_, v)| v).collect()
        };
        for mut entry in entries {
            if let Some(tx) = entry.cancel_tx.take() {
                let _ = tx.send(());
            }
        }
    }
}

fn build_runner_sandbox_command(
    plan: &SandboxSpawnPlan,
    sandbox_cfg: &SandboxConfig,
    sandbox_id: &str,
    runtime: &RunnerRuntime,
) -> Result<Command> {
    // Prefer direct delegated cgroup v2 (`Delegate=yes`, attached after spawn) so zero
    // host D-Bus/runtime vars are ever present. Otherwise wrap with `systemd-run --user --scope`
    // ONLY when both `XDG_RUNTIME_DIR` and `DBUS_SESSION_BUS_ADDRESS` are available and verified,
    // preserving strictly those two vars for `systemd-run` itself while `bwrap --unsetenv` strips
    // them before executing the sandboxed CLI. Fall back cleanly in unprivileged environments.
    let cmd = if runtime.delegated_cgroup.is_none()
        && let Some((ref xdg, ref dbus)) = runtime.user_systemd_env
    {
        let seq = RUNNER_UNIT_SEQ.fetch_add(1, Ordering::Relaxed);
        let mut c = Command::new("systemd-run");
        c.args(build_user_cgroup_systemd_run_args(
            sandbox_cfg,
            sandbox_id,
            &seq.to_string(),
        )?);
        c.arg(&plan.program);
        c.args(&plan.args);
        c.env_clear();
        c.envs(&plan.env);
        c.env("XDG_RUNTIME_DIR", xdg);
        c.env("DBUS_SESSION_BUS_ADDRESS", dbus);
        c
    } else {
        let mut c = Command::new(&plan.program);
        c.args(&plan.args);
        c.env_clear();
        c.envs(&plan.env);
        c
    };
    Ok(cmd)
}

/// Serve the typed `hc-sandbox-runner` Unix socket protocol until `shutdown` fires.
pub async fn serve_runner(
    socket_path: PathBuf,
    sandbox_cfg: SandboxConfig,
    coding_cfg: CodingConfig,
    mut shutdown: watch::Receiver<bool>,
) -> Result<()> {
    ensure_not_symlink_dir(&sandbox_cfg.state_root, "runner state_root")?;
    let listener = bind_runner_socket(&socket_path).await?;
    let runtime = Arc::new(RunnerRuntime::new());
    tracing::info!(
        socket = %socket_path.display(),
        state_root = %sandbox_cfg.state_root.display(),
        delegated_cgroup = runtime.delegated_cgroup.is_some(),
        user_systemd = runtime.user_systemd_env.is_some(),
        "hc-sandbox-runner listening"
    );

    let cfg = Arc::new(sandbox_cfg);
    let coding = Arc::new(coding_cfg);
    let mut conns = tokio::task::JoinSet::new();

    loop {
        tokio::select! {
            accepted = listener.accept() => {
                let (stream, _) = match accepted {
                    Ok(pair) => pair,
                    Err(e) => {
                        tracing::warn!("runner socket accept failed: {e}");
                        tokio::time::sleep(Duration::from_millis(50)).await;
                        continue;
                    }
                };
                let cfg_c = Arc::clone(&cfg);
                let coding_c = Arc::clone(&coding);
                let rt_c = Arc::clone(&runtime);
                conns.spawn(async move {
                    if let Err(e) = handle_runner_connection(stream, cfg_c, coding_c, rt_c).await {
                        tracing::debug!("runner connection ended: {e:#}");
                    }
                });
            }
            changed = shutdown.changed() => {
                if changed.is_err() || *shutdown.borrow() {
                    break;
                }
            }
            Some(_) = conns.join_next(), if !conns.is_empty() => {}
        }
    }

    runtime.close_all();
    drop(listener);
    let _ = std::fs::remove_file(&socket_path);
    let _ = tokio::time::timeout(Duration::from_secs(2), async {
        while conns.join_next().await.is_some() {}
    })
    .await;
    Ok(())
}

fn validate_runner_handle(
    sandbox_cfg: &SandboxConfig,
    spec: &SandboxSpec,
    handle: &SandboxHandle,
) -> Result<()> {
    let expected_wt = resolve_worktree_path(&sandbox_cfg.state_root, &spec.sandbox_id)?;
    let expected_secrets = resolve_secret_dir_path(&sandbox_cfg.state_root, &spec.sandbox_id)?;
    if handle.sandbox_id != spec.sandbox_id
        || handle.worktree_path != expected_wt
        || handle.secret_dir != expected_secrets
    {
        bail!("handle paths do not match validated sandbox_id");
    }
    Ok(())
}

async fn handle_runner_connection(
    mut stream: UnixStream,
    sandbox_cfg: Arc<SandboxConfig>,
    coding_cfg: Arc<CodingConfig>,
    runtime: Arc<RunnerRuntime>,
) -> Result<()> {
    let req: RunnerRequest =
        tokio::time::timeout(RUNNER_RPC_TIMEOUT, read_framed_json(&mut stream))
            .await
            .context("reading runner request timed out")??;

    match req {
        RunnerRequest::PrepareWorktree { spec } => {
            let cfg_c = Arc::clone(&sandbox_cfg);
            let res =
                tokio::task::spawn_blocking(move || prepare_local_worktree_sync(&cfg_c, &spec))
                    .await
                    .context("prepare_worktree panicked")?;
            let resp = match res {
                Ok(handle) => RunnerResponse::WorktreeReady { handle },
                Err(e) => RunnerResponse::Error {
                    message: format!("{e:#}"),
                },
            };
            write_framed_json(&mut stream, &resp).await
        }
        RunnerRequest::OpenAcp { spec, handle } => {
            if let Err(e) = validate_runner_handle(&sandbox_cfg, &spec, &handle) {
                return write_framed_json(
                    &mut stream,
                    &RunnerResponse::Error {
                        message: format!("{e:#}"),
                    },
                )
                .await;
            }
            let plan = match build_acp_spawn_plan(&sandbox_cfg, &coding_cfg, &spec, &handle) {
                Ok(p) => p,
                Err(e) => {
                    return write_framed_json(
                        &mut stream,
                        &RunnerResponse::Error {
                            message: format!("{e:#}"),
                        },
                    )
                    .await;
                }
            };
            let mut cmd =
                match build_runner_sandbox_command(&plan, &sandbox_cfg, &spec.sandbox_id, &runtime)
                {
                    Ok(c) => c,
                    Err(e) => {
                        return write_framed_json(
                            &mut stream,
                            &RunnerResponse::Error {
                                message: format!("{e:#}"),
                            },
                        )
                        .await;
                    }
                };
            let (parent_stdin, child_stdin) = match StdUnixStream::pair() {
                Ok(p) => p,
                Err(e) => {
                    return write_framed_json(
                        &mut stream,
                        &RunnerResponse::Error {
                            message: format!("creating ACP stdin socket pair: {e}"),
                        },
                    )
                    .await;
                }
            };
            let (parent_stdout, child_stdout) = match StdUnixStream::pair() {
                Ok(p) => p,
                Err(e) => {
                    return write_framed_json(
                        &mut stream,
                        &RunnerResponse::Error {
                            message: format!("creating ACP stdout socket pair: {e}"),
                        },
                    )
                    .await;
                }
            };
            let _ = parent_stdin.set_nonblocking(true);
            let _ = parent_stdout.set_nonblocking(true);

            // Child reads from `child_stdin`, writes to `child_stdout`; stderr discarded (SEC-10).
            cmd.stdin(Stdio::from(OwnedFd::from(child_stdin)))
                .stdout(Stdio::from(OwnedFd::from(child_stdout)))
                .stderr(Stdio::null())
                .process_group(0);
            #[cfg(target_os = "linux")]
            // SAFETY: `apply_no_new_privs` only invokes async-signal-safe `prctl`.
            unsafe {
                cmd.pre_exec(crate::node::exec::apply_no_new_privs);
            }

            let mut tokio_cmd = tokio::process::Command::from(cmd);
            tokio_cmd.kill_on_drop(true);
            let mut child = match tokio_cmd.spawn() {
                Ok(c) => c,
                Err(e) => {
                    return write_framed_json(
                        &mut stream,
                        &RunnerResponse::Error {
                            message: format!("spawning sandboxed ACP process: {e}"),
                        },
                    )
                    .await;
                }
            };
            drop(tokio_cmd);
            let pid = child.id().unwrap_or(0);
            let _ = attach_pid_to_delegated_cgroup(
                runtime.delegated_cgroup.as_deref(),
                &sandbox_cfg,
                &spec.sandbox_id,
                pid,
            );

            let handle_id = format!("acp-{}", Uuid::new_v4().simple());
            let (cancel_tx, mut cancel_rx) = oneshot::channel::<()>();
            if let Ok(mut map) = runtime.acp_handles.lock() {
                map.insert(
                    handle_id.clone(),
                    RunnerAcpEntry {
                        sandbox_id: spec.sandbox_id.clone(),
                        cancel_tx: Some(cancel_tx),
                    },
                );
            }

            // Spawn background reaper handling both natural exit and explicit CloseAcp/Teardown.
            let rt_reap = Arc::clone(&runtime);
            let hid_reap = handle_id.clone();
            let sbid_reap = spec.sandbox_id.clone();
            let pgid = i32::try_from(pid).ok().filter(|&p| p > 1);
            tokio::spawn(async move {
                tokio::select! {
                    _ = child.wait() => {}
                    _ = &mut cancel_rx => {
                        if let Some(p) = pgid {
                            // SAFETY: `p > 1` is the child's dedicated process group.
                            unsafe { let _ = libc::kill(-p, libc::SIGTERM); }
                        }
                        if tokio::time::timeout(Duration::from_secs(2), child.wait()).await.is_err() {
                            if let Some(p) = pgid {
                                // SAFETY: Escalate to SIGKILL on the child's process group.
                                unsafe { let _ = libc::kill(-p, libc::SIGKILL); }
                            }
                            let _ = child.wait().await;
                        }
                    }
                }
                if let Ok(mut map) = rt_reap.acp_handles.lock() {
                    map.remove(&hid_reap);
                }
                remove_delegated_cgroup(&sbid_reap);
            });

            if let Err(e) = write_framed_json(
                &mut stream,
                &RunnerResponse::AcpOpened {
                    handle_id: handle_id.clone(),
                    pid: pid as i32,
                },
            )
            .await
            {
                let _ = runtime.close_handle(&handle_id);
                return Err(e);
            }
            if let Err(e) = send_fds_over_unix(
                &stream,
                &[parent_stdin.as_raw_fd(), parent_stdout.as_raw_fd()],
            )
            .await
            {
                let _ = runtime.close_handle(&handle_id);
                return Err(e);
            }
            // Wait for the client to finish `recvmsg(SCM_RIGHTS)` and close `stream`
            // (bounded by a short timeout) before dropping the runner's copies of
            // `parent_stdin`/`parent_stdout`. On macOS/XNU, closing the last local FD
            // of an in-flight AF_UNIX socket before `recvmsg` can trigger `unp_gc` ->
            // `sorflush()`, marking the adopted socket `SS_CANTRCVMORE` (immediate EOF).
            let mut ack_eof = [0u8; 1];
            let _ = tokio::time::timeout(Duration::from_secs(2), stream.read(&mut ack_eof)).await;
            drop(parent_stdin);
            drop(parent_stdout);
            Ok(())
        }
        RunnerRequest::CloseAcp { handle_id } => {
            let _ = runtime.close_handle(&handle_id);
            write_framed_json(&mut stream, &RunnerResponse::Ok { removed: None }).await
        }
        RunnerRequest::OpenPty {
            spec,
            handle,
            cols,
            rows,
        } => {
            // Re-validate sandbox_id & worktree locally; never trust client-supplied paths.
            if let Err(e) = validate_runner_handle(&sandbox_cfg, &spec, &handle) {
                return write_framed_json(
                    &mut stream,
                    &RunnerResponse::Error {
                        message: format!("{e:#}"),
                    },
                )
                .await;
            }
            let plan = match build_pty_spawn_plan(&sandbox_cfg, &coding_cfg, &spec, &handle) {
                Ok(p) => p,
                Err(e) => {
                    return write_framed_json(
                        &mut stream,
                        &RunnerResponse::Error {
                            message: format!("{e:#}"),
                        },
                    )
                    .await;
                }
            };
            let mut cmd =
                match build_runner_sandbox_command(&plan, &sandbox_cfg, &spec.sandbox_id, &runtime)
                {
                    Ok(c) => c,
                    Err(e) => {
                        return write_framed_json(
                            &mut stream,
                            &RunnerResponse::Error {
                                message: format!("{e:#}"),
                            },
                        )
                        .await;
                    }
                };
            let mut pty = match open_local_pty(&mut cmd, cols, rows) {
                Ok(p) => p,
                Err(e) => {
                    return write_framed_json(
                        &mut stream,
                        &RunnerResponse::Error {
                            message: format!("{e:#}"),
                        },
                    )
                    .await;
                }
            };
            let pid = pty.pid();
            let _ = attach_pid_to_delegated_cgroup(
                runtime.delegated_cgroup.as_deref(),
                &sandbox_cfg,
                &spec.sandbox_id,
                pid,
            );
            write_framed_json(&mut stream, &RunnerResponse::PtyOpened { pid: pid as i32 }).await?;
            send_fd_over_unix(&stream, pty.master_raw_fd()).await?;

            // Wait for either the sandbox child to exit (forwarding its exit code) or
            // the server peer to disconnect/shutdown (immediately terminating and reaping the child).
            let mut eof_buf = [0u8; 16];
            tokio::select! {
                code = pty.wait_exit() => {
                    let _ = write_framed_json(&mut stream, &RunnerResponse::PtyExited { code }).await;
                }
                _ = stream.read(&mut eof_buf) => {
                    pty.terminate().await;
                    let code = pty.try_exit_code().unwrap_or(-1);
                    let _ = write_framed_json(&mut stream, &RunnerResponse::PtyExited { code }).await;
                }
            }
            Ok(())
        }
        RunnerRequest::InspectCgroup { sandbox_id } => {
            let res = tokio::task::spawn_blocking(move || inspect_local_cgroup(&sandbox_id))
                .await
                .context("inspect_cgroup panicked")?;
            let resp = match res {
                Ok(usage) => RunnerResponse::CgroupUsage { usage },
                Err(e) => RunnerResponse::Error {
                    message: format!("{e:#}"),
                },
            };
            write_framed_json(&mut stream, &resp).await
        }
        RunnerRequest::Teardown { sandbox_id } => {
            // Immediately terminate any live ACP children belonging to `sandbox_id` first.
            runtime.close_for_sandbox(&sandbox_id);
            let root = sandbox_cfg.state_root.clone();
            let res =
                tokio::task::spawn_blocking(move || teardown_local_sandbox(&root, &sandbox_id))
                    .await
                    .context("teardown panicked")?;
            let resp = match res {
                Ok(()) => RunnerResponse::Ok { removed: None },
                Err(e) => RunnerResponse::Error {
                    message: format!("{e:#}"),
                },
            };
            write_framed_json(&mut stream, &resp).await
        }
        RunnerRequest::PruneWorktrees { keep_hours } => {
            let root = sandbox_cfg.state_root.clone();
            let res = tokio::task::spawn_blocking(move || prune_local_worktrees(&root, keep_hours))
                .await
                .context("prune_worktrees panicked")?;
            let resp = match res {
                Ok(removed) => RunnerResponse::Ok {
                    removed: Some(removed),
                },
                Err(e) => RunnerResponse::Error {
                    message: format!("{e:#}"),
                },
            };
            write_framed_json(&mut stream, &resp).await
        }
    }
}

// ---------------------------------------------------------------------------
// FakeSandboxBackend (in-memory mock + real local PTY for offline tests)
// ---------------------------------------------------------------------------

/// Recorded calls and state inside [`FakeSandboxBackend`] for offline test assertions.
#[derive(Debug, Default)]
pub struct FakeSandboxState {
    pub prepared: Vec<SandboxHandle>,
    pub prepared_specs: Vec<SandboxSpec>,
    pub acp_specs: Vec<SandboxSpec>,
    pub pty_specs: Vec<SandboxSpec>,
    pub spawn_plans: Vec<SandboxSpawnPlan>,
    pub torn_down: Vec<String>,
    pub cgroup_queries: Vec<String>,
    pub pty_opens: Vec<(String, u16, u16)>,
    pub usage: HashMap<String, SandboxResourceUsage>,
}

/// In-memory [`SandboxBackend`] for offline unit and integration tests.
///
/// Spawns a real local PTY (configurable command, defaulting to an interactive shell)
/// so WSS PTY endpoints can be tested end-to-end without `bwrap` or root.
pub struct FakeSandboxBackend {
    pub config: SandboxConfig,
    pub coding_config: CodingConfig,
    pub state: Arc<Mutex<FakeSandboxState>>,
    pty_command: Vec<String>,
    acp_command: Option<Vec<String>>,
}

impl FakeSandboxBackend {
    /// Create a mock sandbox backend using `/bin/sh` for local PTY tests.
    pub fn new(config: SandboxConfig) -> Self {
        Self {
            config,
            coding_config: CodingConfig::default(),
            state: Arc::new(Mutex::new(FakeSandboxState::default())),
            pty_command: vec!["/bin/sh".to_string()],
            acp_command: None,
        }
    }

    /// Override the command spawned by [`FakeSandboxBackend::open_pty`] and [`Self::spawn_test_pty`].
    pub fn with_pty_command(mut self, cmd: Vec<String>) -> Self {
        self.pty_command = cmd;
        self
    }

    /// Override the ACP driver command returned by [`FakeSandboxBackend::build_spawn_plan`]
    /// so offline integration tests can run a real mock ACP subprocess without `bwrap`
    /// while still validating `SEC-6`/`SEC-7`/`SEC-8` arguments and environment.
    pub fn with_acp_command(mut self, cmd: Vec<String>) -> Self {
        self.acp_command = Some(cmd);
        self
    }

    /// Override [`CodingConfig`] used by [`FakeSandboxBackend::build_spawn_plan`].
    pub fn with_coding_config(mut self, cfg: CodingConfig) -> Self {
        self.coding_config = cfg;
        self
    }

    /// Spawn a real local PTY running this backend's configured test command.
    pub fn spawn_test_pty(&self, session_id: &str, cols: u16, rows: u16) -> Result<PtySession> {
        crate::coding::validate_managed_session_id(session_id)?;
        let (prog, args) = self
            .pty_command
            .split_first()
            .ok_or_else(|| anyhow!("FakeSandboxBackend pty_command is empty"))?;
        let mut cmd = Command::new(prog);
        cmd.args(args);
        let session = open_local_pty(&mut cmd, cols, rows)?;
        if let Ok(mut st) = self.state.lock() {
            st.pty_opens.push((session_id.to_string(), cols, rows));
        }
        Ok(session)
    }
}

impl SandboxBackend for FakeSandboxBackend {
    fn prepare_worktree<'a>(
        &'a self,
        spec: &'a SandboxSpec,
    ) -> BoxFuture<'a, Result<SandboxHandle>> {
        let cfg = self.config.clone();
        let spec = spec.clone();
        let state = Arc::clone(&self.state);
        let materialize_dirs = self.acp_command.is_some();
        Box::pin(async move {
            validate_sandbox_id(&spec.sandbox_id)?;
            crate::coding::validate_managed_session_id(&spec.session_id)?;
            let _ = validate_repo_url(
                &spec.repo_url,
                &cfg.allowed_repo_hosts,
                &cfg.vpn_gitlab_host,
            )?;
            let worktree = resolve_worktree_path(&cfg.state_root, &spec.sandbox_id)?;
            let secret_dir = resolve_secret_dir_path(&cfg.state_root, &spec.sandbox_id)?;
            if materialize_dirs {
                let worktree_home = resolve_worktree_home_path(&worktree, &spec.sandbox_id)?;
                create_dir_mode(&worktree, 0o750)?;
                create_dir_mode(&worktree_home, 0o700)?;
                create_dir_mode(&secret_dir, 0o700)?;
            }
            let handle = SandboxHandle {
                sandbox_id: spec.sandbox_id.clone(),
                session_id: spec.session_id.clone(),
                worktree_path: worktree,
                secret_dir,
                credential_scope: spec.credential_scope,
            };
            if let Ok(mut st) = state.lock() {
                st.prepared.push(handle.clone());
                st.prepared_specs.push(spec);
            }
            Ok(handle)
        })
    }

    fn build_spawn_plan<'a>(
        &'a self,
        spec: &'a SandboxSpec,
        handle: &'a SandboxHandle,
    ) -> BoxFuture<'a, Result<SandboxSpawnPlan>> {
        let state = Arc::clone(&self.state);
        let spec_clone = spec.clone();
        let validated = build_acp_spawn_plan(&self.config, &self.coding_config, spec, handle);
        let override_cmd = self.acp_command.clone();
        Box::pin(async move {
            let mut plan = validated?;
            if let Some(cmd) = override_cmd {
                let (program, args) = cmd
                    .split_first()
                    .ok_or_else(|| anyhow!("FakeSandboxBackend acp_command is empty"))?;
                plan.program = program.clone();
                plan.args = args.to_vec();
            }
            if let Ok(mut st) = state.lock() {
                st.acp_specs.push(spec_clone);
                st.spawn_plans.push(plan.clone());
            }
            Ok(plan)
        })
    }

    fn open_pty<'a>(
        &'a self,
        spec: &'a SandboxSpec,
        _handle: &'a SandboxHandle,
        cols: u16,
        rows: u16,
    ) -> BoxFuture<'a, Result<PtySession>> {
        let state = Arc::clone(&self.state);
        let spec_clone = spec.clone();
        let res = self.spawn_test_pty(&spec.session_id, cols, rows);
        Box::pin(async move {
            let session = res?;
            if let Ok(mut st) = state.lock() {
                st.pty_specs.push(spec_clone);
            }
            Ok(session)
        })
    }

    fn teardown<'a>(&'a self, sandbox_id: &'a str) -> BoxFuture<'a, Result<()>> {
        let id = sandbox_id.to_string();
        let state = Arc::clone(&self.state);
        Box::pin(async move {
            validate_sandbox_id(&id)?;
            if let Ok(mut st) = state.lock() {
                st.torn_down.push(id);
            }
            Ok(())
        })
    }

    fn inspect_cgroup<'a>(
        &'a self,
        sandbox_id: &'a str,
    ) -> BoxFuture<'a, Result<SandboxResourceUsage>> {
        let id = sandbox_id.to_string();
        let state = Arc::clone(&self.state);
        Box::pin(async move {
            validate_sandbox_id(&id)?;
            let usage = if let Ok(mut st) = state.lock() {
                st.cgroup_queries.push(id.clone());
                st.usage.get(&id).cloned().unwrap_or_default()
            } else {
                SandboxResourceUsage::default()
            };
            Ok(usage)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    fn sample_cfg(root: &Path) -> SandboxConfig {
        SandboxConfig {
            enabled: true,
            state_root: root.join("sandboxes"),
            caller_socket: root.join("run/caller.sock"),
            runner_socket: root.join("run/runner.sock"),
            vpn_gitlab_host: "git.internal.example".to_string(),
            vpn_gitlab_proxy_socket: Some(root.join("run/vpn-git.sock")),
            allowed_repo_hosts: vec!["github.com".to_string(), "git.internal.example".to_string()],
            ..SandboxConfig::default()
        }
    }

    fn sample_spec(cli: CodingCli, url: &str, scope: CredentialScope) -> SandboxSpec {
        SandboxSpec {
            sandbox_id: "sb_demo-01".to_string(),
            session_id: "sess-demo-01".to_string(),
            cli,
            repo_url: url.to_string(),
            branch: Some("main".to_string()),
            credential_scope: scope,
            project_slug: Some("demo".to_string()),
            model: None,
            caller_token: "hc_ct_secret_caller_token_value".to_string(),
            claude_oauth_token: Some("sk-ant-oat01-secret-value".to_string()),
            resume_conv_id: None,
        }
    }

    #[test]
    fn repo_url_and_vpn_proxy_validation() {
        let allowed = vec![
            "github.com".to_string(),
            "git.internal.example".to_string(),
            "code.example.com".to_string(),
        ];
        let vpn = "git.internal.example";

        assert_eq!(
            validate_repo_url("https://github.com/org/repo.git", &allowed, vpn).unwrap(),
            ("github.com".to_string(), CredentialScope::Github)
        );
        assert_eq!(
            validate_repo_url("ssh://git@github.com/org/repo.git", &allowed, vpn).unwrap(),
            ("github.com".to_string(), CredentialScope::Github)
        );
        assert_eq!(
            validate_repo_url("git@github.com:org/repo.git", &allowed, vpn).unwrap(),
            ("github.com".to_string(), CredentialScope::Github)
        );
        assert_eq!(
            validate_repo_url("git@git.internal.example:team/app.git", &allowed, vpn).unwrap(),
            (
                "git.internal.example".to_string(),
                CredentialScope::VpnGitlab
            )
        );
        assert_eq!(
            validate_repo_url("https://code.example.com/org/repo.git", &allowed, vpn).unwrap(),
            ("code.example.com".to_string(), CredentialScope::None)
        );

        for bad in [
            "",
            "file:///etc/passwd",
            "ext::sh -c id% /dev/null",
            "https://github.com/org/repo.git ext::id",
            "-u/tmp/pwn",
            "--upload-pack=evil",
            "http://github.com/org/repo.git",
            "git://github.com/org/repo.git",
            "https://user:pass@github.com/org/repo.git",
            "https://evil.example.com/org/repo.git",
            "git@10.0.0.1:team/repo.git",
            "https://github.com/org/../secret.git",
            "git@github.com:-flag/repo.git",
            "https://github.com/org/repo.git\nid",
            // Regression #9: SSH username option injection and SCP backslash/encoded traversal.
            "ssh://-Ffoo@github.com/org/repo.git",
            "-Ffoo@github.com:org/repo.git",
            "git@github.com:org\\repo.git",
            "git@github.com:org/%2e%2e/secret.git",
            "git@github.com:org/%2E%2E/secret.git",
            "git@github.com:org%2frepo.git",
            "git@github.com:org%2Frepo.git",
        ] {
            assert!(
                validate_repo_url(bad, &allowed, vpn).is_err(),
                "expected `{bad}` to be rejected"
            );
        }

        // Quick Win #2: reject `,` and `:` in `vpn_gitlab_proxy_socket`.
        for bad_sock in ["/run/vpn,evil.sock", "/run/vpn:evil.sock"] {
            assert!(
                validate_vpn_gitlab_proxy_socket(Path::new(bad_sock)).is_err(),
                "expected `{bad_sock}` to be rejected"
            );
        }

        // VPN proxy socket mounted ONLY for VpnGitlab scope and fails closed when missing.
        let dir = std::env::temp_dir().join(format!("hc-sb-vpn-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut cfg = sample_cfg(&dir);
        let wt = cfg.state_root.join("worktrees/sb_demo-01");
        let sec = cfg.state_root.join("secrets/sb_demo-01");

        let gh_spec = sample_spec(
            CodingCli::Claude,
            "git@github.com:org/repo.git",
            CredentialScope::Github,
        );
        let gh_args = build_bwrap_args(&cfg, &gh_spec, &wt, &sec).unwrap();
        assert!(!gh_args.iter().any(|a| a.contains("vpn-git.sock")));

        let vpn_spec = sample_spec(
            CodingCli::Claude,
            "git@git.internal.example:team/app.git",
            CredentialScope::VpnGitlab,
        );
        let vpn_args = build_bwrap_args(&cfg, &vpn_spec, &wt, &sec).unwrap();
        assert!(vpn_args.iter().any(|a| a == SANDBOX_VPN_GIT_SOCKET_PATH));
        let vpn_env = build_sandbox_env(&cfg, &vpn_spec, &sec).unwrap();
        assert!(
            vpn_env
                .get("GIT_SSH_COMMAND")
                .unwrap()
                .contains(SANDBOX_VPN_GIT_SOCKET_PATH)
        );

        // Missing proxy socket fails closed for VpnGitlab.
        cfg.vpn_gitlab_proxy_socket = None;
        assert!(build_bwrap_args(&cfg, &vpn_spec, &wt, &sec).is_err());
        assert!(build_sandbox_env(&cfg, &vpn_spec, &sec).is_err());
    }

    #[test]
    fn bwrap_args_exclude_sensitive_mounts_and_env() {
        let dir = std::env::temp_dir().join(format!("hc-sb-args-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let cfg = sample_cfg(&dir);
        let wt = cfg.state_root.join("worktrees/sb_demo-01");
        let sec = cfg.state_root.join("secrets/sb_demo-01");
        let spec = sample_spec(
            CodingCli::Claude,
            "git@github.com:org/repo.git",
            CredentialScope::Github,
        );

        let args = build_bwrap_args(&cfg, &spec, &wt, &sec).unwrap();
        assert!(args.contains(&"--unshare-all".to_string()));
        assert!(args.contains(&"--unshare-net".to_string()));
        assert!(args.contains(&"--die-with-parent".to_string()));
        assert!(args.contains(&"--new-session".to_string()));
        assert!(args.contains(&SANDBOX_CALLER_SOCKET_PATH.to_string()));
        assert!(args.contains(&"/workspace".to_string()));
        assert!(args.contains(&"/home/sandbox".to_string()));

        // Secrets must never appear in bwrap argv (SEC-10).
        let joined = args.join(" ");
        assert!(!joined.contains("hc_ct_secret_caller_token_value"));
        assert!(!joined.contains("sk-ant-oat01-secret-value"));
        for forbidden in [
            "/var/lib/hey-computer",
            "/run/hey-computer",
            "/run/user",
            "/run/dbus",
            ".ssh",
            ".claude",
            ".gemini",
        ] {
            assert!(
                !joined.contains(forbidden),
                "bwrap args unexpectedly referenced `{forbidden}`: {joined}"
            );
        }

        // Custom Debug must redact tokens (SEC-10).
        let spec_dbg = format!("{spec:?}");
        assert!(!spec_dbg.contains("hc_ct_secret_caller_token_value"));
        assert!(!spec_dbg.contains("sk-ant-oat01-secret-value"));

        // Sensitive ro_bind entries must be rejected.
        for bad_bind in [
            "/var/lib/hey-computer",
            "/run/hey-computer",
            "/run/user/1000",
            "/home/user/.ssh",
            "/root",
        ] {
            let mut bad_cfg = cfg.clone();
            bad_cfg.ro_binds.push(PathBuf::from(bad_bind));
            assert!(
                build_bwrap_args(&bad_cfg, &spec, &wt, &sec).is_err(),
                "expected sensitive ro_bind `{bad_bind}` to be rejected"
            );
        }
    }

    #[test]
    fn worktree_rejects_traversal_and_symlinks() {
        let dir = std::env::temp_dir().join(format!("hc-sb-wt-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let root = dir.join("sandboxes");
        std::fs::create_dir_all(root.join("mirrors")).unwrap();
        std::fs::create_dir_all(root.join("worktrees")).unwrap();

        assert!(resolve_worktree_path(&root, "sb-good_1").is_ok());

        for bad_id in [
            "",
            ".",
            "..",
            "../escape",
            "a/b",
            ".hidden",
            "-flag",
            "space id",
            &"a".repeat(65),
        ] {
            assert!(
                resolve_worktree_path(&root, bad_id).is_err(),
                "expected sandbox_id `{bad_id}` to fail"
            );
        }

        // Symlinked target worktree must be rejected.
        let outside = dir.join("outside");
        std::fs::create_dir_all(&outside).unwrap();
        symlink(&outside, root.join("worktrees/sb-sym")).unwrap();
        assert!(resolve_worktree_path(&root, "sb-sym").is_err());

        // Symlinked mirrors directory must be rejected.
        let sym_root = dir.join("sym-root");
        std::fs::create_dir_all(sym_root.join("worktrees")).unwrap();
        symlink(&outside, sym_root.join("mirrors")).unwrap();
        assert!(resolve_worktree_path(&sym_root, "sb-ok").is_err());

        // Symlinked state_root itself must be rejected.
        let link_root = dir.join("link-root");
        symlink(&root, &link_root).unwrap();
        assert!(resolve_worktree_path(&link_root, "sb-ok").is_err());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn sandbox_strips_api_key_and_keyring_env() {
        let dir = std::env::temp_dir().join(format!("hc-sb-env-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let token_file = dir.join("claude.token");
        std::fs::write(&token_file, "sk-ant-from-file-12345\n").unwrap();

        let mut cfg = sample_cfg(&dir);
        cfg.claude_oauth_token_file = Some(token_file);

        let mut spec = sample_spec(
            CodingCli::Claude,
            "git@github.com:org/repo.git",
            CredentialScope::Github,
        );
        spec.claude_oauth_token = None;

        let sec = cfg.state_root.join("secrets/sb_demo-01");
        let env = build_sandbox_env(&cfg, &spec, &sec).unwrap();

        assert_eq!(env.get("HOME").map(String::as_str), Some("/home/sandbox"));
        assert_eq!(env.get("HEY_COMPUTER_DEPTH").map(String::as_str), Some("1"));
        assert_eq!(
            env.get("HEY_COMPUTER_ORCHESTRATED_SESSION_ID")
                .map(String::as_str),
            Some("sess-demo-01")
        );
        assert_eq!(
            env.get("HEY_COMPUTER_CALLER_SOCKET").map(String::as_str),
            Some(SANDBOX_CALLER_SOCKET_PATH)
        );
        assert_eq!(
            env.get("CLAUDE_AGENT_ACP_PROTOCOL").map(String::as_str),
            Some("v1")
        );
        assert_eq!(
            env.get("CLAUDE_CODE_OAUTH_TOKEN").map(String::as_str),
            Some("sk-ant-from-file-12345")
        );
        assert!(
            env.get("GIT_SSH_COMMAND")
                .unwrap()
                .contains("IdentitiesOnly=yes")
        );
        assert!(
            env.get("GIT_SSH_COMMAND")
                .unwrap()
                .contains("StrictHostKeyChecking=yes")
        );

        for forbidden in SANDBOX_FORBIDDEN_ENV {
            assert!(
                !env.contains_key(*forbidden),
                "forbidden env `{forbidden}` must not exist in sandbox env"
            );
        }

        let plan = SandboxSpawnPlan {
            program: cfg.bwrap_bin.clone(),
            args: Vec::new(),
            env,
        };
        let plan_dbg = format!("{plan:?}");
        assert!(!plan_dbg.contains("sk-ant-from-file-12345"));
        assert!(!plan_dbg.contains("hc_ct_secret_caller_token_value"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn agy_fails_closed_without_dedicated_state_dir() {
        let dir = std::env::temp_dir().join(format!("hc-sb-agy-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut cfg = sample_cfg(&dir);
        cfg.agy_state_dir = None;

        let wt = cfg.state_root.join("worktrees/sb_demo-01");
        let sec = cfg.state_root.join("secrets/sb_demo-01");
        let spec = sample_spec(
            CodingCli::Agy,
            "git@github.com:org/repo.git",
            CredentialScope::Github,
        );

        assert!(build_bwrap_args(&cfg, &spec, &wt, &sec).is_err());
        assert!(build_sandbox_env(&cfg, &spec, &sec).is_err());

        // Host ~/.gemini and /var/lib/hey-computer are also rejected.
        cfg.agy_state_dir = Some(PathBuf::from("/home/alice/.gemini"));
        assert!(build_bwrap_args(&cfg, &spec, &wt, &sec).is_err());
        cfg.agy_state_dir = Some(PathBuf::from("/var/lib/hey-computer/agy"));
        assert!(build_bwrap_args(&cfg, &spec, &wt, &sec).is_err());

        // Dedicated non-overlapping state dir succeeds and mounts at /home/sandbox/.gemini.
        let dedicated = dir.join("agy-sandbox-state");
        std::fs::create_dir_all(&dedicated).unwrap();
        cfg.agy_state_dir = Some(dedicated.clone());
        let args = build_bwrap_args(&cfg, &spec, &wt, &sec).unwrap();
        assert!(args.contains(&dedicated.display().to_string()));
        assert!(args.contains(&"/home/sandbox/.gemini".to_string()));
        assert!(build_sandbox_env(&cfg, &spec, &sec).is_ok());

        let _ = std::fs::remove_dir_all(&dir);
    }

    struct ShortSocketDir {
        path: PathBuf,
    }

    impl ShortSocketDir {
        fn new(tag: &str) -> Self {
            let short_id = &Uuid::new_v4().simple().to_string()[..8];
            let name = format!("hc-{tag}-{short_id}");
            let tmp = std::env::temp_dir();
            // Keep Unix domain socket paths well below macOS's 104-byte sun_path limit
            // even under long Nix build TMPDIR paths, while falling back to TMPDIR if
            // `/tmp` is unavailable inside a strict sandbox.
            let path = if tmp.as_os_str().len() + name.len() + 24 > 96 {
                let short_tmp = PathBuf::from("/tmp").join(&name);
                if std::fs::create_dir_all(&short_tmp).is_ok() {
                    short_tmp
                } else {
                    let fallback = tmp.join(&name);
                    let _ = std::fs::remove_dir_all(&fallback);
                    std::fs::create_dir_all(&fallback).unwrap();
                    fallback
                }
            } else {
                let candidate = tmp.join(&name);
                let _ = std::fs::remove_dir_all(&candidate);
                std::fs::create_dir_all(&candidate).unwrap();
                candidate
            };
            Self { path }
        }

        fn path(&self) -> &Path {
            &self.path
        }
    }

    impl Drop for ShortSocketDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.path);
        }
    }

    #[tokio::test]
    async fn runner_socket_protocol_and_fd_passing_roundtrip() {
        let dir_guard = ShortSocketDir::new("run");
        let dir = dir_guard.path().to_path_buf();
        let state_root = dir.join("sandboxes");
        std::fs::create_dir_all(state_root.join("secrets/sb-wipe")).unwrap();
        std::fs::create_dir_all(state_root.join("worktrees/sb-wipe")).unwrap();
        std::fs::create_dir_all(state_root.join("worktrees/sb-wipe.home")).unwrap();
        write_secret_file_0400(
            &state_root.join("secrets/sb-wipe/id_github"),
            b"secret-key-bytes",
        )
        .unwrap();

        let sock = dir.join("runner.sock");
        let mut cfg = sample_cfg(&dir);
        cfg.state_root = state_root.clone();
        cfg.runner_socket = sock.clone();

        let (sd_tx, sd_rx) = watch::channel(false);
        let server_task = tokio::spawn(serve_runner(
            sock.clone(),
            cfg.clone(),
            CodingConfig::default(),
            sd_rx,
        ));

        // Wait briefly for socket bind.
        let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
        while !sock.exists() {
            assert!(tokio::time::Instant::now() < deadline);
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        let mode = std::fs::metadata(&sock).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o660);

        let backend = RunnerSocketSandboxBackend::new(cfg.clone(), CodingConfig::default());
        let usage = backend.inspect_cgroup("sb-wipe").await.unwrap();
        assert!(usage.cgroup_path.is_none());

        // Teardown wipes 0400 secret dir + worktree + worktree.home.
        backend.teardown("sb-wipe").await.unwrap();
        assert!(!state_root.join("secrets/sb-wipe").exists());
        assert!(!state_root.join("worktrees/sb-wipe").exists());
        assert!(!state_root.join("worktrees/sb-wipe.home").exists());

        // Verify SCM_RIGHTS fd passing helper directly over UnixStream::pair.
        let (tx_sock, rx_sock) = UnixStream::pair().unwrap();
        let (r_fd, w_fd) = {
            let mut fds = [0 as libc::c_int; 2];
            // SAFETY: `fds` is a valid 2-element array for `pipe`.
            assert_eq!(unsafe { libc::pipe(fds.as_mut_ptr()) }, 0);
            // SAFETY: Both descriptors were freshly created by `pipe`.
            unsafe { (OwnedFd::from_raw_fd(fds[0]), OwnedFd::from_raw_fd(fds[1])) }
        };
        let send_fut = send_fd_over_unix(&tx_sock, r_fd.as_raw_fd());
        let recv_fut = recv_fd_over_unix(&rx_sock);
        let (send_res, recv_res) = tokio::join!(send_fut, recv_fut);
        send_res.unwrap();
        let adopted_r = recv_res.unwrap();
        let msg = b"scm-ok";
        // SAFETY: Valid pipe write end and buffer.
        assert_eq!(
            unsafe { libc::write(w_fd.as_raw_fd(), msg.as_ptr().cast(), msg.len()) },
            msg.len() as isize
        );
        let mut out = [0u8; 6];
        // SAFETY: Valid received pipe read end and buffer.
        assert_eq!(
            unsafe { libc::read(adopted_r.as_raw_fd(), out.as_mut_ptr().cast(), out.len()) },
            out.len() as isize
        );
        assert_eq!(&out, msg);

        // Verify cgroup systemd-run args reflect configured limits.
        let cg_args = build_cgroup_systemd_run_args(&cfg, "sb-demo").unwrap();
        assert!(cg_args.contains(&"MemoryHigh=3G".to_string()));
        assert!(cg_args.contains(&"MemoryMax=4.5G".to_string()));
        assert!(cg_args.contains(&"CPUQuota=150%".to_string()));
        assert!(cg_args.contains(&"TasksMax=512".to_string()));

        let _ = sd_tx.send(true);
        server_task.await.unwrap().unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn scm_rights_multi_fd_handoff_and_mismatch_rejection() {
        let (tx_sock, rx_sock) = UnixStream::pair().unwrap();
        let mk_pipe = || {
            let mut fds = [0 as libc::c_int; 2];
            // SAFETY: Valid 2-element array for `pipe`.
            assert_eq!(unsafe { libc::pipe(fds.as_mut_ptr()) }, 0);
            // SAFETY: Both descriptors freshly created by `pipe`.
            unsafe { (OwnedFd::from_raw_fd(fds[0]), OwnedFd::from_raw_fd(fds[1])) }
        };

        // 1. Exact 2-FD handoff succeeds.
        let (r1, w1) = mk_pipe();
        let (r2, w2) = mk_pipe();
        let pair_1 = [r1.as_raw_fd(), r2.as_raw_fd()];
        let (s_res, r_res) = tokio::join!(
            send_fds_over_unix(&tx_sock, &pair_1),
            recv_fds_over_unix(&rx_sock, 2)
        );
        s_res.unwrap();
        let adopted = r_res.unwrap();
        assert_eq!(adopted.len(), 2);
        // SAFETY: Valid write/read buffers on freshly received pipe ends.
        unsafe {
            assert_eq!(libc::write(w1.as_raw_fd(), b"AA".as_ptr().cast(), 2), 2);
            assert_eq!(libc::write(w2.as_raw_fd(), b"BB".as_ptr().cast(), 2), 2);
            let mut b1 = [0u8; 2];
            let mut b2 = [0u8; 2];
            assert_eq!(
                libc::read(adopted[0].as_raw_fd(), b1.as_mut_ptr().cast(), 2),
                2
            );
            assert_eq!(
                libc::read(adopted[1].as_raw_fd(), b2.as_mut_ptr().cast(), 2),
                2
            );
            assert_eq!(&b1, b"AA");
            assert_eq!(&b2, b"BB");
        }

        // 2. Sending 2 FDs when receiver expects 1 fails closed and closes both without leak.
        let (r3, _w3) = mk_pipe();
        let (r4, _w4) = mk_pipe();
        let pair_2 = [r3.as_raw_fd(), r4.as_raw_fd()];
        let (s2, r2) = tokio::join!(
            send_fds_over_unix(&tx_sock, &pair_2),
            recv_fds_over_unix(&rx_sock, 1)
        );
        s2.unwrap();
        let err = r2.unwrap_err();
        assert!(
            format!("{err:#}").contains("count mismatch"),
            "unexpected error: {err:#}"
        );
    }

    #[test]
    fn prepare_worktree_error_wipes_secret_dir_and_rejects_symlink_known_hosts() {
        let dir = std::env::temp_dir().join(format!(
            "hc-sb-wipe-err-{}-{}",
            std::process::id(),
            Uuid::new_v4().simple()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let key_dir = dir.join("keys");
        std::fs::create_dir_all(&key_dir).unwrap();
        let key_file = key_dir.join("id_github");
        std::fs::write(&key_file, b"SECRET_DEPLOY_KEY_MATERIAL_9999").unwrap();

        let mut cfg = sample_cfg(&dir);
        cfg.github_key_file = Some(key_file.clone());
        let spec = sample_spec(
            CodingCli::Claude,
            "git@github.com:nonexistent-org-zzz/nonexistent-repo-zzz.git",
            CredentialScope::Github,
        );

        // Case A: Symlinked sibling `known_hosts` must fail closed AND wipe `id_github` already written.
        let outside = dir.join("outside_known_hosts");
        std::fs::write(&outside, b"github.com ssh-ed25519 AAAA\n").unwrap();
        symlink(&outside, key_dir.join("known_hosts")).unwrap();

        let secret_dir = cfg.state_root.join("secrets").join(&spec.sandbox_id);
        let res = prepare_scoped_secrets(&cfg, &spec, &secret_dir);
        assert!(res.is_err(), "symlinked known_hosts must be rejected");
        assert!(
            !secret_dir.exists(),
            "secret_dir must be wiped when prepare_scoped_secrets fails"
        );

        // Remove symlinked known_hosts; replace with regular known_hosts (empty -> ssh fails host check).
        std::fs::remove_file(key_dir.join("known_hosts")).unwrap();
        std::fs::write(key_dir.join("known_hosts"), b"").unwrap();

        // Case B: `prepare_local_worktree_sync` fails on `git clone --mirror` -> RAII guard wipes
        // `0400` `secret_dir` and partial worktree/home directories (zero leftover deploy keys!).
        let wt_res = prepare_local_worktree_sync(&cfg, &spec);
        assert!(wt_res.is_err(), "unreachable mirror clone must fail");
        assert!(
            !secret_dir.exists(),
            "0400 secret_dir must be zeroed and wiped on prepare_worktree error"
        );
        assert!(
            !cfg.state_root
                .join("worktrees")
                .join(&spec.sandbox_id)
                .exists(),
            "partial worktree must be cleaned on prepare_worktree error"
        );

        // Case C: Standalone `git clone --local --no-hardlinks` from an existing mirror creates
        // a self-contained `.git` directory inside `<worktree>` (usable without mounting mirrors).
        let seed_src = dir.join("seed-src");
        std::fs::create_dir_all(&seed_src).unwrap();
        assert!(
            Command::new("git")
                .args(["init", "-b", "main"])
                .current_dir(&seed_src)
                .status()
                .unwrap()
                .success()
        );
        std::fs::write(seed_src.join("README.md"), "hello standalone\n").unwrap();
        assert!(
            Command::new("git")
                .args(["add", "README.md"])
                .current_dir(&seed_src)
                .status()
                .unwrap()
                .success()
        );
        assert!(
            Command::new("git")
                .args([
                    "-c",
                    "user.name=Test",
                    "-c",
                    "user.email=test@example.com",
                    "commit",
                    "-m",
                    "init",
                ])
                .current_dir(&seed_src)
                .status()
                .unwrap()
                .success()
        );

        let local_spec = sample_spec(
            CodingCli::Claude,
            "https://github.com/example/standalone.git",
            CredentialScope::None,
        );
        let repo_hash = hex::encode(Sha256::digest(local_spec.repo_url.as_bytes()));
        let mirror_path = cfg
            .state_root
            .join("mirrors")
            .join(format!("{}.git", &repo_hash[..24]));
        std::fs::create_dir_all(cfg.state_root.join("mirrors")).unwrap();
        assert!(
            Command::new("git")
                .args(["clone", "--mirror"])
                .arg(&seed_src)
                .arg(&mirror_path)
                .status()
                .unwrap()
                .success()
        );
        // Point mirror's origin to our local seed_src so `git remote update` succeeds offline!
        assert!(
            Command::new("git")
                .arg("--git-dir")
                .arg(&mirror_path)
                .args(["remote", "set-url", "origin"])
                .arg(&seed_src)
                .status()
                .unwrap()
                .success()
        );

        let handle = prepare_local_worktree_sync(&cfg, &local_spec).unwrap();
        // `.git` must be a real standalone directory (NOT a gitdir file pointing at the host mirror).
        assert!(handle.worktree_path.join(".git").is_dir());
        assert!(handle.worktree_path.join("README.md").is_file());
        let origin_out = Command::new("git")
            .arg("-C")
            .arg(&handle.worktree_path)
            .args(["remote", "get-url", "origin"])
            .output()
            .unwrap();
        assert_eq!(
            String::from_utf8_lossy(&origin_out.stdout).trim(),
            local_spec.repo_url
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn cgroup_v2_memory_parser_and_limit_writer() {
        assert_eq!(
            parse_cgroup_memory_bytes("3G"),
            Some(3 * 1024 * 1024 * 1024)
        );
        assert_eq!(
            parse_cgroup_memory_bytes("4.5G"),
            Some((4.5 * 1024.0 * 1024.0 * 1024.0) as u64)
        );
        assert_eq!(parse_cgroup_memory_bytes("512M"), Some(512 * 1024 * 1024));
        assert_eq!(parse_cgroup_memory_bytes("50%"), None);
        assert_eq!(parse_cgroup_memory_bytes("0"), None);

        let dir = std::env::temp_dir().join(format!(
            "hc-sb-cgwrite-{}-{}",
            std::process::id(),
            Uuid::new_v4().simple()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let cfg = sample_cfg(&dir);
        let mock_cg = dir.join("mock-cgroup");
        write_cgroup_v2_limits(&mock_cg, &cfg, Some(12345)).unwrap();
        assert_eq!(
            std::fs::read_to_string(mock_cg.join("memory.high"))
                .unwrap()
                .trim(),
            format!("{}", 3u64 * 1024 * 1024 * 1024)
        );
        assert_eq!(
            std::fs::read_to_string(mock_cg.join("cpu.max"))
                .unwrap()
                .trim(),
            "150000 100000"
        );
        assert_eq!(
            std::fs::read_to_string(mock_cg.join("pids.max"))
                .unwrap()
                .trim(),
            "512"
        );
        assert_eq!(
            std::fs::read_to_string(mock_cg.join("cgroup.procs"))
                .unwrap()
                .trim(),
            "12345"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn runner_socket_open_acp_scm_rights_and_cleanup() {
        let dir_guard = ShortSocketDir::new("acp");
        let dir = dir_guard.path().to_path_buf();
        let state_root = dir.join("sandboxes");
        let sock = dir.join("run/r.sock");
        let worktree = state_root.join("worktrees/sb-acp-1");
        let worktree_home = state_root.join("worktrees/sb-acp-1.home");
        let secret_dir = state_root.join("secrets/sb-acp-1");
        std::fs::create_dir_all(&worktree).unwrap();
        std::fs::create_dir_all(&worktree_home).unwrap();
        std::fs::create_dir_all(&secret_dir).unwrap();

        // Wrapper acting as mock `bwrap`: skips all bwrap args up to `--`, then execs the CLI.
        let mock_bwrap = dir.join("mock-bwrap.sh");
        std::fs::write(
            &mock_bwrap,
            "#!/bin/sh\nwhile [ \"$#\" -gt 0 ]; do\n  arg=\"$1\"; shift\n  if [ \"$arg\" = \"--\" ]; then break; fi\ndone\nexec \"$@\"\n",
        )
        .unwrap();
        std::fs::set_permissions(&mock_bwrap, std::fs::Permissions::from_mode(0o755)).unwrap();

        // Minimal mock ACP script speaking JSON-RPC 2.0 over stdin/stdout Unix streams
        // using strictly POSIX `/bin/sh` built-ins (works under minimal sandbox PATH).
        let mock_acp = dir.join("mock-acp.sh");
        std::fs::write(
            &mock_acp,
            r#"#!/bin/sh
while IFS= read -r line; do
  rest="${line#*\"id\":}"
  id="${rest%%[!0-9]*}"
  case "$line" in
    *'"method":"initialize"'*)
      printf '{"jsonrpc":"2.0","id":%s,"result":{"protocolVersion":1}}\n' "$id"
      ;;
    *'"method":"session/new"'*)
      printf '{"jsonrpc":"2.0","id":%s,"result":{"sessionId":"11111111-2222-3333-4444-555555555555"}}\n' "$id"
      ;;
    *'"method":"session/prompt"'*)
      printf '{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"11111111-2222-3333-4444-555555555555","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"RUNNER_ACP_OK"}}}}\n'
      printf '{"jsonrpc":"2.0","id":%s,"result":{"stopReason":"end_turn"}}\n' "$id"
      ;;
    *'"method":"session/close"'*)
      printf '{"jsonrpc":"2.0","id":%s,"result":{}}\n' "$id"
      exit 0
      ;;
  esac
done
"#,
        )
        .unwrap();
        std::fs::set_permissions(&mock_acp, std::fs::Permissions::from_mode(0o755)).unwrap();

        let mut cfg = sample_cfg(&dir);
        cfg.state_root = state_root.clone();
        cfg.runner_socket = sock.clone();
        cfg.bwrap_bin = mock_bwrap.to_string_lossy().into_owned();
        let coding_cfg = CodingConfig {
            claude_acp_bin: mock_acp.to_string_lossy().into_owned(),
            claude_permission_mode: String::new(),
            ..CodingConfig::default()
        };

        let (sd_tx, sd_rx) = watch::channel(false);
        let server_task = tokio::spawn(serve_runner(
            sock.clone(),
            cfg.clone(),
            coding_cfg.clone(),
            sd_rx,
        ));
        let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
        while !sock.exists() {
            assert!(tokio::time::Instant::now() < deadline);
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        // Quick Win #3: parent directory must be chmod 0750.
        let parent_mode = std::fs::metadata(sock.parent().unwrap())
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(parent_mode, 0o750);

        let backend = RunnerSocketSandboxBackend::new(cfg.clone(), coding_cfg.clone());
        let spec = SandboxSpec {
            sandbox_id: "sb-acp-1".to_string(),
            session_id: "sess-acp-1".to_string(),
            cli: CodingCli::Claude,
            repo_url: "https://github.com/example/demo.git".to_string(),
            branch: Some("main".to_string()),
            credential_scope: CredentialScope::None,
            project_slug: Some("demo".to_string()),
            model: None,
            caller_token: "hc_ct_runner_acp_secret".to_string(),
            claude_oauth_token: None,
            resume_conv_id: None,
        };
        let handle = SandboxHandle {
            sandbox_id: "sb-acp-1".to_string(),
            session_id: "sess-acp-1".to_string(),
            worktree_path: worktree.clone(),
            secret_dir: secret_dir.clone(),
            credential_scope: CredentialScope::None,
        };

        let transport = backend.open_acp(&spec, &handle).await.unwrap();
        let (stdin, stdout, cancel) = match transport {
            SandboxAcpTransport::RunnerStreams {
                stdin,
                stdout,
                cancel,
            } => (stdin, stdout, cancel),
            SandboxAcpTransport::LocalPlan(_) => {
                panic!("RunnerSocketSandboxBackend must return RunnerStreams")
            }
        };

        let spawn_cfg = crate::coding::driver::DriverSpawnConfig {
            session_id: spec.session_id.clone(),
            cwd: worktree.clone(),
            model: None,
            resume_conv_id: None,
            coding_config: coding_cfg,
            deny_policy: crate::policy::Policy::new(&[]),
        };
        let mut driver = crate::coding::driver::CodingDriver::spawn_from_streams(
            CodingCli::Claude,
            stdin,
            stdout,
            cancel,
            spawn_cfg,
        )
        .await
        .unwrap();
        assert_eq!(
            driver.conv_id(),
            Some("11111111-2222-3333-4444-555555555555")
        );

        let turn = driver
            .send_turn("ping runner acp", None, None)
            .await
            .unwrap();
        assert!(turn.final_text.contains("RUNNER_ACP_OK"), "{turn:?}");

        // Closing the driver triggers CloseAcp, and Teardown cleans up the sandbox dir.
        driver.close().await;
        backend.teardown("sb-acp-1").await.unwrap();
        assert!(!worktree.exists());
        assert!(!secret_dir.exists());

        let _ = sd_tx.send(true);
        server_task.await.unwrap().unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn claude_oauth_token_file_validation_and_state_root_0700() {
        let dir = std::env::temp_dir().join(format!(
            "hc-sb-tok-mode-{}-{}",
            std::process::id(),
            Uuid::new_v4().simple()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        // 1. Valid token trims trailing \r\n without touching body.
        let tok_file = dir.join("claude-oauth.token");
        std::fs::write(&tok_file, "sk-ant-oat01-valid-secret\r\n").unwrap();
        assert_eq!(
            read_claude_oauth_token_file(&tok_file).unwrap(),
            "sk-ant-oat01-valid-secret"
        );

        // 2. Symlink to valid token file is refused without leaking secret contents.
        let sym_file = dir.join("claude-oauth.symlink");
        symlink(&tok_file, &sym_file).unwrap();
        let sym_err = read_claude_oauth_token_file(&sym_file).unwrap_err();
        let sym_msg = format!("{sym_err:#}");
        assert!(sym_msg.contains("symlink"), "{sym_msg}");
        assert!(!sym_msg.contains("sk-ant-oat01-valid-secret"), "{sym_msg}");

        // 3. Directory (non-regular file) is refused.
        let sub_dir = dir.join("token-dir");
        std::fs::create_dir_all(&sub_dir).unwrap();
        assert!(read_claude_oauth_token_file(&sub_dir).is_err());

        // 4. Empty / whitespace-only / control-character values are rejected without leaking secret.
        let bad_file = dir.join("bad.token");
        for bad in [
            "",
            "\r\n",
            "   \n",
            "sk-ant-secret-part1\npart2\n",
            "sk-ant-secret\0null",
            "sk-ant-secret\ttab",
        ] {
            std::fs::write(&bad_file, bad).unwrap();
            let err = read_claude_oauth_token_file(&bad_file).unwrap_err();
            let msg = format!("{err:#}");
            assert!(
                !msg.contains("sk-ant-secret"),
                "error leaked token bytes: {msg}"
            );
        }

        // 5. Hard 8192-byte size bound: 8192 passes, 8193 fails.
        let exact_max = "a".repeat(MAX_CLAUDE_OAUTH_TOKEN_FILE_BYTES);
        std::fs::write(&bad_file, &exact_max).unwrap();
        assert_eq!(read_claude_oauth_token_file(&bad_file).unwrap(), exact_max);

        let over_max = "b".repeat(MAX_CLAUDE_OAUTH_TOKEN_FILE_BYTES + 1);
        std::fs::write(&bad_file, &over_max).unwrap();
        let over_err = read_claude_oauth_token_file(&bad_file).unwrap_err();
        assert!(
            format!("{over_err:#}").contains("exceeds maximum size"),
            "{over_err:#}"
        );

        // 6. `prepare_local_worktree_sync` enforces mode 0700 on `state_root` (SEC-7).
        let seed_src = dir.join("seed-src");
        std::fs::create_dir_all(&seed_src).unwrap();
        assert!(
            Command::new("git")
                .args(["init", "-b", "main"])
                .current_dir(&seed_src)
                .status()
                .unwrap()
                .success()
        );
        std::fs::write(seed_src.join("README.md"), "mode check\n").unwrap();
        assert!(
            Command::new("git")
                .args(["add", "README.md"])
                .current_dir(&seed_src)
                .status()
                .unwrap()
                .success()
        );
        assert!(
            Command::new("git")
                .args([
                    "-c",
                    "user.name=Test",
                    "-c",
                    "user.email=test@example.com",
                    "commit",
                    "-m",
                    "init",
                ])
                .current_dir(&seed_src)
                .status()
                .unwrap()
                .success()
        );

        let cfg = sample_cfg(&dir);
        let spec = sample_spec(
            CodingCli::Claude,
            "https://github.com/example/mode-check.git",
            CredentialScope::None,
        );
        let repo_hash = hex::encode(Sha256::digest(spec.repo_url.as_bytes()));
        let mirror_path = cfg
            .state_root
            .join("mirrors")
            .join(format!("{}.git", &repo_hash[..24]));
        std::fs::create_dir_all(cfg.state_root.join("mirrors")).unwrap();
        // Deliberately pre-widen state_root to 0755 to prove prepare_local_worktree_sync tightens it to 0700.
        std::fs::set_permissions(&cfg.state_root, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(
            Command::new("git")
                .args(["clone", "--mirror"])
                .arg(&seed_src)
                .arg(&mirror_path)
                .status()
                .unwrap()
                .success()
        );
        assert!(
            Command::new("git")
                .arg("--git-dir")
                .arg(&mirror_path)
                .args(["remote", "set-url", "origin"])
                .arg(&seed_src)
                .status()
                .unwrap()
                .success()
        );

        let _handle = prepare_local_worktree_sync(&cfg, &spec).unwrap();
        let state_root_mode = std::fs::metadata(&cfg.state_root)
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(
            state_root_mode, 0o700,
            "state_root must be 0700 (SEC-7), got {:o}",
            state_root_mode
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn runner_socket_delivers_ephemeral_claude_token_without_reading_host_file() {
        let dir_guard = ShortSocketDir::new("tok");
        let dir = dir_guard.path().to_path_buf();
        let state_root = dir.join("sandboxes");
        let sock = dir.join("run/r.sock");
        let worktree = state_root.join("worktrees/sb-tok-1");
        let worktree_home = state_root.join("worktrees/sb-tok-1.home");
        let secret_dir = state_root.join("secrets/sb-tok-1");
        std::fs::create_dir_all(&worktree).unwrap();
        std::fs::create_dir_all(&worktree_home).unwrap();
        std::fs::create_dir_all(&secret_dir).unwrap();

        let mock_bwrap = dir.join("mock-bwrap.sh");
        std::fs::write(
            &mock_bwrap,
            "#!/bin/sh\nwhile [ \"$#\" -gt 0 ]; do\n  arg=\"$1\"; shift\n  if [ \"$arg\" = \"--\" ]; then break; fi\ndone\nexec \"$@\"\n",
        )
        .unwrap();
        std::fs::set_permissions(&mock_bwrap, std::fs::Permissions::from_mode(0o755)).unwrap();

        let secret_token = "sk-ant-ephemeral-runner-sock-secret";
        let mock_acp = dir.join("mock-acp-token-check.sh");
        std::fs::write(
            &mock_acp,
            format!(
                r#"#!/bin/sh
while IFS= read -r line; do
  rest="${{line#*\"id\":}}"
  id="${{rest%%[!0-9]*}}"
  case "$line" in
    *'"method":"initialize"'*)
      printf '{{"jsonrpc":"2.0","id":%s,"result":{{"protocolVersion":1}}}}\n' "$id"
      ;;
    *'"method":"session/new"'*)
      printf '{{"jsonrpc":"2.0","id":%s,"result":{{"sessionId":"22222222-3333-4444-5555-666666666666"}}}}\n' "$id"
      ;;
    *'"method":"session/prompt"'*)
      if [ "$CLAUDE_CODE_OAUTH_TOKEN" = "{secret_token}" ]; then
        msg="CLAUDE_TOKEN_VERIFIED"
      else
        msg="CLAUDE_TOKEN_MISSING"
      fi
      printf '{{"jsonrpc":"2.0","method":"session/update","params":{{"sessionId":"22222222-3333-4444-5555-666666666666","update":{{"sessionUpdate":"agent_message_chunk","content":{{"type":"text","text":"%s"}}}}}}}}\n' "$msg"
      printf '{{"jsonrpc":"2.0","id":%s,"result":{{"stopReason":"end_turn"}}}}\n' "$id"
      ;;
    *'"method":"session/close"'*)
      printf '{{"jsonrpc":"2.0","id":%s,"result":{{}}}}\n' "$id"
      exit 0
      ;;
  esac
done
"#
            ),
        )
        .unwrap();
        std::fs::set_permissions(&mock_acp, std::fs::Permissions::from_mode(0o755)).unwrap();

        // Runner's own config points to a non-existent/inaccessible host file, proving
        // the runner uses `spec.claude_oauth_token` delivered over runner.sock instead.
        let mut runner_cfg = sample_cfg(&dir);
        runner_cfg.state_root = state_root.clone();
        runner_cfg.runner_socket = sock.clone();
        runner_cfg.bwrap_bin = mock_bwrap.to_string_lossy().into_owned();
        runner_cfg.claude_oauth_token_file = Some(dir.join("inaccessible-daemon-secret"));
        let coding_cfg = CodingConfig {
            claude_acp_bin: mock_acp.to_string_lossy().into_owned(),
            claude_permission_mode: String::new(),
            ..CodingConfig::default()
        };

        let (sd_tx, sd_rx) = watch::channel(false);
        let server_task = tokio::spawn(serve_runner(
            sock.clone(),
            runner_cfg.clone(),
            coding_cfg.clone(),
            sd_rx,
        ));
        let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
        while !sock.exists() {
            assert!(tokio::time::Instant::now() < deadline);
            tokio::time::sleep(Duration::from_millis(10)).await;
        }

        let backend = RunnerSocketSandboxBackend::new(runner_cfg, coding_cfg.clone());
        let spec = SandboxSpec {
            sandbox_id: "sb-tok-1".to_string(),
            session_id: "sess-tok-1".to_string(),
            cli: CodingCli::Claude,
            repo_url: "https://github.com/example/demo.git".to_string(),
            branch: Some("main".to_string()),
            credential_scope: CredentialScope::None,
            project_slug: Some("demo".to_string()),
            model: None,
            caller_token: "hc_ct_runner_tok_secret".to_string(),
            claude_oauth_token: Some(secret_token.to_string()),
            resume_conv_id: None,
        };
        // Custom Debug on SandboxSpec & RunnerRequest must redact the token (SEC-10).
        assert!(!format!("{spec:?}").contains(secret_token));
        let req_dbg = format!(
            "{:?}",
            RunnerRequest::PrepareWorktree { spec: spec.clone() }
        );
        assert!(!req_dbg.contains(secret_token));

        let handle = SandboxHandle {
            sandbox_id: "sb-tok-1".to_string(),
            session_id: "sess-tok-1".to_string(),
            worktree_path: worktree.clone(),
            secret_dir: secret_dir.clone(),
            credential_scope: CredentialScope::None,
        };
        let transport = backend.open_acp(&spec, &handle).await.unwrap();
        let (stdin, stdout, cancel) = match transport {
            SandboxAcpTransport::RunnerStreams {
                stdin,
                stdout,
                cancel,
            } => (stdin, stdout, cancel),
            SandboxAcpTransport::LocalPlan(_) => {
                panic!("RunnerSocketSandboxBackend must return RunnerStreams")
            }
        };

        let spawn_cfg = crate::coding::driver::DriverSpawnConfig {
            session_id: spec.session_id.clone(),
            cwd: worktree,
            model: None,
            resume_conv_id: None,
            coding_config: coding_cfg,
            deny_policy: crate::policy::Policy::new(&[]),
        };
        let mut driver = crate::coding::driver::CodingDriver::spawn_from_streams(
            CodingCli::Claude,
            stdin,
            stdout,
            cancel,
            spawn_cfg,
        )
        .await
        .unwrap();
        let turn = driver
            .send_turn("verify claude token", None, None)
            .await
            .unwrap();
        assert!(
            turn.final_text.contains("CLAUDE_TOKEN_VERIFIED"),
            "{turn:?}"
        );

        driver.close().await;
        backend.teardown("sb-tok-1").await.unwrap();
        let _ = sd_tx.send(true);
        server_task.await.unwrap().unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }
}
