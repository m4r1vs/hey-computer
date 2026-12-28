//! Configuration loaded from `~/.config/hey-computer/config.toml`.
//!
//! Every key has a default, so a missing file is not an error; an unknown key
//! is, so a typo cannot silently leave a setting at its default. Every
//! section therefore carries `#[serde(default, deny_unknown_fields)]`.
//!
//! This file is the reference for the keys: when a key's name does not say
//! what it does, say it on the field.
//! `hey-computer debug config` prints the whole configuration with every
//! default filled in. A new key also gets its option in
//! `nix/home-manager.nix` (and in `nix/nixos-server.nix` for `[server]`).

use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::card_tools::Tools;
use anyhow::{Context as _, Result, bail};
use serde::{Deserialize, Serialize};

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    /// Where the agent's private configuration directory and its workspace
    /// live. Empty means `$XDG_STATE_HOME/hey-computer`.
    pub state_dir: PathBuf,
    pub agent: Agent,
    /// The separate API-key agent for automated work (scheduled jobs,
    /// notification and messenger enrichment, phone self-chat, distill).
    pub automation: Automation,
    /// Named model/effort/budget profiles selectable with `ask --profile <name>`.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub profiles: BTreeMap<String, Profile>,
    /// MCP servers written to `<agent_dir>/config/mcp_config.json` and gated
    /// per turn by `LanePolicy` (using each profile's `mcp_servers` allowlist).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub mcp: BTreeMap<String, McpServer>,
    pub threads: Threads,
    pub scheduler: Scheduler,
    pub routing: Routing,
    pub permissions: Permissions,
    pub instructions: Instructions,
    pub context: Context,
    pub history: History,
    pub present: Present,
    pub notifications: crate::notify_filter::NotificationsConfig,
    pub messenger: MessengerConfig,
    #[serde(default)]
    pub projects: ProjectsConfig,
    #[serde(default)]
    pub caller: CallerConfig,
    /// Configuration for the server-side `phone_task` phone-control sub-agent (`[phone_agent]`).
    #[serde(default)]
    pub phone_agent: PhoneAgentConfig,
    #[serde(default)]
    pub coding: CodingConfig,
    #[serde(default)]
    pub server: ServerConfig,
    #[serde(default)]
    pub client: ClientConfig,
    #[serde(default)]
    pub node: NodeConfig,
    /// Not in the file: [`Config::load`] puts in the real programs, and a
    /// config made in code has none (`card_tools`).
    #[serde(skip)]
    pub card_tools: Tools,
}

/// Capability enable switches advertised by `hey-computer node` (`[node.capabilities]`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct NodeCapabilitiesConfig {
    pub gather_context: bool,
    pub present: bool,
    pub dismiss: bool,
    pub clipboard_copy: bool,
    pub open_url: bool,
    pub open_viewer: bool,
    /// Also needs `node.allow_exec`.
    pub exec: bool,
    pub tts: bool,
    pub coding: bool,
    /// Let the server read files on this node (`host_read_file`), with this
    /// user's rights. Also needs `exec` and `node.allow_exec`: who turned
    /// commands off does not expect the server to read private keys instead.
    pub file_read: bool,
    /// Let the server write files on this node (`host_push_file`), with this
    /// user's rights. Also needs `exec` and `node.allow_exec`: whoever may
    /// write a startup file may run commands.
    pub file_write: bool,
    /// Let the button of an album card start the album here, with
    /// `random-album-of-the-day` if that is on the node's `PATH`. It takes the
    /// id of an album and no command, so it does not need `allow_exec`.
    pub play_album: bool,
    /// Let the controls of a card switch the Hue lights from here, with
    /// `openhue` if that is on the node's `PATH`. It takes rooms and scenes
    /// and no command, so it does not need `allow_exec`.
    pub lights: bool,
}

impl Default for NodeCapabilitiesConfig {
    fn default() -> Self {
        Self {
            gather_context: true,
            present: true,
            dismiss: true,
            clipboard_copy: true,
            open_url: true,
            open_viewer: true,
            exec: true,
            tts: true,
            coding: true,
            file_read: true,
            file_write: true,
            play_album: true,
            lights: true,
        }
    }
}

impl NodeCapabilitiesConfig {
    /// Convert config flags to wire [`crate::protocol::NodeCapabilities`].
    /// When `allow_exec` is `false`, `exec`, `file_read` and `file_write` are
    /// forced disabled; without `exec` the other two are as well. `agent`
    /// stays off here: it also depends on the agent's program being
    /// installed, which `node::agent` finds out. `play_album` and `lights`
    /// need a program too, and `node` takes them back without it.
    pub fn to_wire(&self, allow_exec: bool) -> crate::protocol::NodeCapabilities {
        crate::protocol::NodeCapabilities {
            gather_context: self.gather_context,
            present: self.present,
            dismiss: self.dismiss,
            clipboard_copy: self.clipboard_copy,
            open_url: self.open_url,
            open_viewer: self.open_viewer,
            exec: self.exec && allow_exec,
            tts: self.tts,
            coding: self.coding,
            phone_clock: false,
            phone_device: false,
            phone_notifications: false,
            phone_ui: false,
            phone_notify: false,
            file_read: self.file_read && self.exec && allow_exec,
            file_write: self.file_write && self.exec && allow_exec,
            agent: false,
            play_album: self.play_album,
            lights: self.lights,
        }
    }
}

/// The node's own agent (`[node.agent]`), which runs tasks for the central
/// server. Its command, settings, model and profiles are those of `[agent]` and
/// `[profiles]` in this node's configuration.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct NodeAgentConfig {
    /// Let the server give tasks to an agent on this node. It works with this
    /// user's rights and login. Also needs `node.allow_exec`: the agent runs
    /// commands.
    pub enabled: bool,
    /// Skill directories for this agent, like `instructions.skills`, which it
    /// does not read.
    pub skills: Vec<PathBuf>,
    /// How many sessions stay open, one per conversation on the server
    /// (`1..=64`). Beyond that the idle one unused for longest is closed. Sessions
    /// with a running task count too, so keep this above `max_concurrent`, or a
    /// conversation loses its context as soon as its task ends.
    pub warm_sessions: usize,
    /// Close a session after this many seconds without a task (`1..=86_400`).
    pub warm_ttl_secs: u64,
    /// Stop the agent after this many seconds without a task (`1..=86_400`).
    pub idle_timeout_secs: u64,
    /// How many tasks may run at once (`1..=16`). Another one is refused.
    pub max_concurrent: usize,
    /// Stop a task that takes longer than this many seconds (`1..=86_400`).
    pub max_turn_secs: u64,
}

impl Default for NodeAgentConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            skills: Vec::new(),
            warm_sessions: 6,
            warm_ttl_secs: 1_800,
            idle_timeout_secs: 1_800,
            max_concurrent: 4,
            max_turn_secs: 600,
        }
    }
}

impl NodeAgentConfig {
    fn validate(&self) -> Result<()> {
        const DAY: u64 = 86_400;
        for (key, value, max) in [
            ("warm_sessions", self.warm_sessions as u64, 64),
            ("warm_ttl_secs", self.warm_ttl_secs, DAY),
            ("idle_timeout_secs", self.idle_timeout_secs, DAY),
            ("max_concurrent", self.max_concurrent as u64, 16),
            ("max_turn_secs", self.max_turn_secs, DAY),
        ] {
            if !(1..=max).contains(&value) {
                bail!("node.agent.{key} must be in 1..={max}, got {value}");
            }
        }
        if let Some(path) = self.skills.iter().find(|p| !p.is_absolute()) {
            bail!(
                "node.agent.skills must hold absolute paths, got {}",
                path.display()
            );
        }
        Ok(())
    }
}

/// Configuration for the workstation Host Node daemon (`hey-computer node`, `[node]`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct NodeConfig {
    /// Enable the workstation host node daemon.
    pub enabled: bool,
    /// Local compatibility Unix socket path (empty → `$XDG_RUNTIME_DIR/hey-computer.sock`).
    pub socket: PathBuf,
    /// Interval in seconds between presence heartbeats (`5..=300`).
    pub heartbeat_secs: u64,
    /// Renew the client mTLS certificate when fewer than this many days remain (`1..=60`).
    pub cert_renew_before_days: u32,
    /// Permit non-root `NodeRpc::Exec`, `NodeRpc::ReadFile` and
    /// `NodeRpc::WriteFile` requests on this node.
    pub allow_exec: bool,
    /// Default timeout in seconds for `NodeRpc::Exec` (`1..=600`).
    pub exec_timeout_secs: u64,
    /// Maximum captured bytes per stdout/stderr stream (`4096..=4_194_304`).
    pub exec_max_output_bytes: usize,
    /// Optional static location tag overriding `client.location`.
    pub location_tag: String,
    /// Per-capability enable flags advertised to the server.
    #[serde(default)]
    pub capabilities: NodeCapabilitiesConfig,
    /// The agent that works on this node for the server.
    #[serde(default)]
    pub agent: NodeAgentConfig,
    /// Optional command emitting JSON `{locked, idle_secs, active_window_hint}`.
    pub presence_cmd: Vec<String>,
    /// Initial WebSocket reconnect backoff delay in milliseconds.
    pub reconnect_base_ms: u64,
    /// Maximum WebSocket reconnect backoff delay in milliseconds.
    pub reconnect_max_ms: u64,
}

impl Default for NodeConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            socket: PathBuf::new(),
            heartbeat_secs: 15,
            cert_renew_before_days: 14,
            allow_exec: true,
            exec_timeout_secs: 60,
            exec_max_output_bytes: 262_144,
            location_tag: String::new(),
            capabilities: NodeCapabilitiesConfig::default(),
            agent: NodeAgentConfig::default(),
            presence_cmd: Vec::new(),
            reconnect_base_ms: 500,
            reconnect_max_ms: 30_000,
        }
    }
}

impl NodeConfig {
    /// Validate `[node]` ranges and invariants.
    pub fn validate(&self) -> Result<()> {
        if !(5..=300).contains(&self.heartbeat_secs) {
            bail!(
                "node.heartbeat_secs must be in 5..=300, got {}",
                self.heartbeat_secs
            );
        }
        if !(1..=60).contains(&self.cert_renew_before_days) {
            bail!(
                "node.cert_renew_before_days must be in 1..=60, got {}",
                self.cert_renew_before_days
            );
        }
        if !(1..=600).contains(&self.exec_timeout_secs) {
            bail!(
                "node.exec_timeout_secs must be in 1..=600, got {}",
                self.exec_timeout_secs
            );
        }
        if !(4096..=4_194_304).contains(&self.exec_max_output_bytes) {
            bail!(
                "node.exec_max_output_bytes must be in 4096..=4194304, got {}",
                self.exec_max_output_bytes
            );
        }
        if self.reconnect_base_ms == 0 {
            bail!("node.reconnect_base_ms must be > 0");
        }
        if self.reconnect_max_ms < self.reconnect_base_ms {
            bail!(
                "node.reconnect_max_ms ({}) must be >= node.reconnect_base_ms ({})",
                self.reconnect_max_ms,
                self.reconnect_base_ms
            );
        }
        self.agent.validate()
    }

    /// Resolve effective location tag, falling back to `client.location`.
    pub fn effective_location_tag(&self, client: &ClientConfig) -> String {
        let local = self.location_tag.trim();
        if !local.is_empty() {
            local.to_string()
        } else {
            client.location.trim().to_string()
        }
    }
}

/// Configuration for thin-client remote connectivity (`[client]`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ClientConfig {
    /// Base URL for the mandatory-mTLS API endpoint (e.g. `https://api.hc.example.com`).
    pub api_url: String,
    /// Base URL for the enrollment/dashboard endpoint (e.g. `https://hc.example.com`).
    pub dashboard_url: String,
    /// Directory storing client mTLS credentials (`client.key`, `client.crt`, `ca.crt`, `device.json`).
    /// Empty defaults to `<state_dir>/client-pki`.
    pub cert_dir: PathBuf,
    /// Optional custom server CA or pinned certificate PEM (for self-signed/tests).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub server_ca_cert: Option<PathBuf>,
    /// When a local Unix socket answers, prefer it before dialing `api_url`.
    pub prefer_local_socket: bool,
    /// Friendly host name stamped on remote `OriginContext` (empty falls back to OS hostname).
    pub host_name: String,
    /// Optional static location tag stamped on remote `OriginContext`.
    pub location: String,
}

impl Default for ClientConfig {
    fn default() -> Self {
        Self {
            api_url: String::new(),
            dashboard_url: String::new(),
            cert_dir: PathBuf::new(),
            server_ca_cert: None,
            prefer_local_socket: true,
            host_name: String::new(),
            location: String::new(),
        }
    }
}

impl ClientConfig {
    /// Returns true when a remote server API URL is configured via
    /// `[client].api_url` or the `HEY_COMPUTER_API_URL` environment variable.
    pub fn is_remote(&self) -> bool {
        !crate::transport::effective_api_url_from_client(self).is_empty()
    }

    /// Resolve the effective client PKI directory (`<state_dir>/client-pki` when empty).
    pub fn effective_cert_dir(&self, state_dir: &Path) -> PathBuf {
        if self.cert_dir.as_os_str().is_empty() {
            state_dir.join("client-pki")
        } else {
            self.cert_dir.clone()
        }
    }

    /// Validate configured remote URLs (HTTPS required except loopback HTTP).
    pub fn validate(&self) -> Result<()> {
        for (field, raw) in [
            ("client.api_url", self.api_url.trim()),
            ("client.dashboard_url", self.dashboard_url.trim()),
        ] {
            if raw.is_empty() {
                continue;
            }
            let parsed =
                url::Url::parse(raw).with_context(|| format!("invalid {field} URL `{raw}`"))?;
            match parsed.scheme() {
                "https" => {}
                "http" if matches!(parsed.host_str(), Some("localhost" | "127.0.0.1" | "::1")) => {}
                other => {
                    bail!("{field} must use https (http only allowed for loopback), got `{other}`");
                }
            }
        }
        Ok(())
    }
}

/// Per-provider OAuth2 configuration (`[server.oauth.<provider>]`).
///
/// Inline client secrets or token strings are intentionally omitted and rejected
/// by `deny_unknown_fields`; only absolute filesystem paths (`client_secret_file`,
/// `token_file`) are accepted.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct OAuthProviderConfig {
    pub client_id: String,
    /// An absolute path. A secret is never inline.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_secret_file: Option<PathBuf>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub scopes: Vec<String>,
    /// Where the tokens are kept after a sign-in (an absolute path).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub token_file: Option<PathBuf>,
    /// `https`, or `http` to a loopback address. The same holds for `token_url`.
    pub authorize_url: String,
    pub token_url: String,
}

/// Default Google Workspace OAuth scopes requested when
/// `server.integrations.google_workspace_scopes` is empty.
/// They cover every tool of the services `google-workspace-mcp` starts with by default: a narrower
/// set would take rights away from an account that is reconnected from the dashboard.
pub const DEFAULT_GOOGLE_WORKSPACE_SCOPES: &[&str] = &[
    "openid",
    "https://www.googleapis.com/auth/userinfo.email",
    "https://www.googleapis.com/auth/userinfo.profile",
    "https://www.googleapis.com/auth/gmail.modify",
    "https://www.googleapis.com/auth/gmail.settings.basic",
    "https://www.googleapis.com/auth/calendar",
    "https://www.googleapis.com/auth/contacts",
    "https://www.googleapis.com/auth/drive",
    "https://www.googleapis.com/auth/tasks",
];

/// Default loopback redirect URI used when the Google Workspace client secret
/// JSON is a Desktop (`"installed"`) client.
pub const DEFAULT_GOOGLE_WORKSPACE_REDIRECT_URI: &str = "http://127.0.0.1:18766/oauth2callback";

const MAX_INTEGRATION_GUIDES: usize = 32;
const MAX_INTEGRATION_GUIDE_STEPS: usize = 10;
const MAX_GUIDE_TITLE_CHARS: usize = 120;
const MAX_GUIDE_SUMMARY_CHARS: usize = 512;
const MAX_GUIDE_STEP_DETAIL_CHARS: usize = 1024;
const MAX_GUIDE_STEP_COMMAND_CHARS: usize = 1024;
const MAX_GOOGLE_ACCOUNTS: usize = 32;
const MAX_GOOGLE_SCOPES: usize = 32;

/// One structured step inside a dashboard integration setup/recovery guide.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct IntegrationGuideStepConfig {
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
}

/// Guided instructions shown in a Connections modal (`[server.integrations.guides.<id>]`).
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct IntegrationGuideConfig {
    pub title: String,
    pub summary: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub steps: Vec<IntegrationGuideStepConfig>,
}

/// Server-side integration probes, pairing binaries, and dashboard override (`[server.integrations]`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ServerIntegrationsConfig {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub claude_oauth_token_file: Option<PathBuf>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spotify_credentials_file: Option<PathBuf>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub google_workspace_client_secret_file: Option<PathBuf>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub google_workspace_accounts: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub google_workspace_scopes: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub google_workspace_redirect_uri: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agy_dbus_addr: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub agy_login_cmd: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bridge_socket: Option<PathBuf>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub obsidian_status_cmd: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub obsidian_vault_dir: Option<PathBuf>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vpn_gitlab_health_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vpn_gitlab_login_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vpn_gitlab_auth_socket: Option<PathBuf>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tablet_pairing_status_cmd: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tablet_pairing_cmd: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tablet_register_url: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tablet_register_cmd: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub whatsapp_session_dir: Option<PathBuf>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signal_config_dir: Option<PathBuf>,
    pub signal_device_name: String,
    pub baileys_reader_bin: String,
    pub signal_cli_bin: String,
    pub slack_probe_auth_test: bool,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub guides: BTreeMap<String, IntegrationGuideConfig>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dashboard_dir: Option<PathBuf>,
}

impl Default for ServerIntegrationsConfig {
    fn default() -> Self {
        Self {
            claude_oauth_token_file: None,
            spotify_credentials_file: None,
            google_workspace_client_secret_file: None,
            google_workspace_accounts: Vec::new(),
            google_workspace_scopes: Vec::new(),
            google_workspace_redirect_uri: None,
            agy_dbus_addr: None,
            agy_login_cmd: Vec::new(),
            bridge_socket: None,
            obsidian_status_cmd: Vec::new(),
            obsidian_vault_dir: None,
            vpn_gitlab_health_url: None,
            vpn_gitlab_login_url: None,
            vpn_gitlab_auth_socket: None,
            tablet_pairing_status_cmd: Vec::new(),
            tablet_pairing_cmd: Vec::new(),
            tablet_register_url: None,
            tablet_register_cmd: Vec::new(),
            whatsapp_session_dir: None,
            signal_config_dir: None,
            signal_device_name: crate::copy::shared().brand.app.clone(),
            baileys_reader_bin: "hey-computer-baileys-reader".to_string(),
            signal_cli_bin: "signal-cli".to_string(),
            slack_probe_auth_test: false,
            guides: BTreeMap::new(),
            dashboard_dir: None,
        }
    }
}

impl Config {
    /// Resolve the Google Workspace OAuth client secret file from
    /// `server.integrations.google_workspace_client_secret_file`, falling back to
    /// `mcp["google-workspace"].env["GOOGLE_CLIENT_SECRET_PATH"]` (or `google_workspace`).
    pub fn resolve_google_workspace_client_secret_file(&self) -> Option<PathBuf> {
        if let Some(ref p) = self.server.integrations.google_workspace_client_secret_file {
            return Some(p.clone());
        }
        for key in ["google-workspace", "google_workspace"] {
            if let Some(server) = self.mcp.get(key)
                && server.enabled
                && let Some(raw) = server.env.get("GOOGLE_CLIENT_SECRET_PATH")
            {
                let trimmed = raw.trim();
                if !trimmed.is_empty() {
                    let path = PathBuf::from(trimmed);
                    if validate_absolute_clean_path("GOOGLE_CLIENT_SECRET_PATH", &path).is_ok() {
                        return Some(path);
                    }
                }
            }
        }
        None
    }
}

/// Configuration for the centralized HTTPS/WSS server mode (`[server]`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ServerConfig {
    /// Enable HTTPS/WSS server listeners alongside the local Unix socket.
    pub enabled: bool,
    /// Socket address for the mandatory-mTLS API listener (e.g. `127.0.0.1:8443`).
    pub api_listen: String,
    /// Socket address for the Passkey-gated dashboard listener (e.g. `127.0.0.1:8444`).
    pub dashboard_listen: String,
    /// TLS certificate chain PEM for direct TLS termination on `api_listen`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub api_tls_cert: Option<PathBuf>,
    /// TLS private key PEM for direct TLS termination on `api_listen`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub api_tls_key: Option<PathBuf>,
    /// TLS certificate chain PEM for direct TLS termination on `dashboard_listen`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dashboard_tls_cert: Option<PathBuf>,
    /// TLS private key PEM for direct TLS termination on `dashboard_listen`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dashboard_tls_key: Option<PathBuf>,
    /// Trust `X-SSL-Client-Verify` / `X-SSL-Client-Cert` from a loopback reverse proxy.
    pub trust_proxy_mtls_headers: bool,
    /// Directory storing the private CA (`ca.key` / `ca.crt`). Empty defaults to `<state_dir>/pki`.
    pub pki_dir: PathBuf,
    /// WebAuthn Relying Party ID (domain without scheme/port).
    pub rp_id: String,
    /// WebAuthn Relying Party origin URL (e.g. `https://hc.example.com`).
    pub rp_origin: String,
    /// WebAuthn Relying Party display name.
    pub rp_name: String,
    /// Validity period in days for signed client certificates.
    pub cert_validity_days: u32,
    /// Default TTL in seconds for single-use enrollment and passkey bootstrap tokens.
    pub enrollment_ttl_secs: u64,
    /// Session cookie lifetime in seconds for dashboard Passkey logins.
    pub session_ttl_secs: u64,
    /// Fresh Passkey step-up lifetime in seconds for sensitive dashboard actions.
    pub step_up_ttl_secs: u64,
    /// Emit `Secure` (and `__Host-` prefix) on the dashboard session cookie.
    pub cookie_secure: bool,
    /// Per-IP rate limit (requests per minute) on enrollment and auth endpoints.
    pub auth_rate_limit_per_min: u32,
    /// Per-provider OAuth2 configurations for the dashboard integration hub.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub oauth: BTreeMap<String, OAuthProviderConfig>,
    /// Server-side integration probes, pairing helpers, and dashboard asset dir.
    #[serde(default)]
    pub integrations: ServerIntegrationsConfig,
}

impl Default for ServerConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            api_listen: String::new(),
            dashboard_listen: String::new(),
            api_tls_cert: None,
            api_tls_key: None,
            dashboard_tls_cert: None,
            dashboard_tls_key: None,
            trust_proxy_mtls_headers: false,
            pki_dir: PathBuf::new(),
            rp_id: String::new(),
            rp_origin: String::new(),
            rp_name: crate::copy::shared().brand.app.clone(),
            cert_validity_days: 90,
            enrollment_ttl_secs: 600,
            session_ttl_secs: 86_400,
            step_up_ttl_secs: 300,
            cookie_secure: true,
            auth_rate_limit_per_min: 20,
            oauth: BTreeMap::new(),
            integrations: ServerIntegrationsConfig::default(),
        }
    }
}

fn validate_https_only_url(field: &str, raw: &str) -> Result<()> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.chars().any(char::is_control) {
        bail!("{field} must be a non-empty https URL without control characters");
    }
    let parsed = url::Url::parse(trimmed).with_context(|| format!("invalid {field} URL"))?;
    if !parsed.username().is_empty() || parsed.password().is_some() {
        bail!("{field} must not embed credentials in URL");
    }
    if parsed.scheme() != "https" || parsed.host().is_none() {
        bail!("{field} must use https with a valid host");
    }
    Ok(())
}

fn validate_loopback_http_url(field: &str, raw: &str) -> Result<()> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.chars().any(char::is_control) {
        bail!("{field} must be a non-empty loopback http URL without control characters");
    }
    let parsed = url::Url::parse(trimmed).with_context(|| format!("invalid {field} URL"))?;
    if !parsed.username().is_empty() || parsed.password().is_some() {
        bail!("{field} must not embed credentials in URL");
    }
    if parsed.scheme() != "http" {
        bail!("{field} must use loopback http://");
    }
    let is_loopback = match parsed.host() {
        Some(url::Host::Domain(d)) => d.eq_ignore_ascii_case("localhost"),
        Some(url::Host::Ipv4(v4)) => v4.is_loopback(),
        Some(url::Host::Ipv6(v6)) => v6.is_loopback(),
        None => false,
    };
    if !is_loopback {
        bail!("{field} must target a loopback host (127.0.0.1, ::1, or localhost)");
    }
    Ok(())
}

fn validate_https_or_loopback_url(field: &str, raw: &str) -> Result<()> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.chars().any(char::is_control) {
        bail!("{field} must be a non-empty URL without control characters");
    }
    let parsed = url::Url::parse(trimmed).with_context(|| format!("invalid {field} URL"))?;
    if !parsed.username().is_empty() || parsed.password().is_some() {
        bail!("{field} must not embed credentials in URL");
    }
    match parsed.scheme() {
        "https" => {
            if parsed.host().is_none() {
                bail!("{field} must include a host");
            }
            Ok(())
        }
        "http" => {
            let is_loopback = match parsed.host() {
                Some(url::Host::Domain(d)) => d.eq_ignore_ascii_case("localhost"),
                Some(url::Host::Ipv4(v4)) => v4.is_loopback(),
                Some(url::Host::Ipv6(v6)) => v6.is_loopback(),
                None => false,
            };
            if !is_loopback {
                bail!("{field} must use https (http only allowed for loopback)");
            }
            Ok(())
        }
        other => bail!("{field} must use https (http only allowed for loopback), got `{other}`"),
    }
}

impl ServerConfig {
    /// Resolve the effective PKI directory (`<state_dir>/pki` when empty).
    pub fn effective_pki_dir(&self, state_dir: &Path) -> PathBuf {
        if self.pki_dir.as_os_str().is_empty() {
            state_dir.join("pki")
        } else {
            self.pki_dir.clone()
        }
    }

    /// Fail-closed validation for `[server]`.
    pub fn validate(&self) -> Result<()> {
        // Validate OAuth and integrations whenever configured so misconfigured
        // URLs or relative secret paths fail closed immediately.
        for (provider, cfg) in &self.oauth {
            if !matches!(
                provider.as_str(),
                "google_workspace" | "google-workspace" | "linear" | "spotify"
            ) {
                bail!(
                    "server.oauth.{provider} is not a supported provider (expected google_workspace, linear, or spotify)"
                );
            }
            if cfg.client_id.trim().is_empty() || cfg.client_id.chars().any(char::is_control) {
                bail!("server.oauth.{provider}.client_id must be a non-empty string");
            }
            match &cfg.client_secret_file {
                Some(path) => validate_absolute_clean_path(
                    &format!("server.oauth.{provider}.client_secret_file"),
                    path,
                )?,
                None => bail!(
                    "server.oauth.{provider}.client_secret_file must be set to an absolute path"
                ),
            }
            match &cfg.token_file {
                Some(path) => validate_absolute_clean_path(
                    &format!("server.oauth.{provider}.token_file"),
                    path,
                )?,
                None => bail!("server.oauth.{provider}.token_file must be set to an absolute path"),
            }
            validate_https_or_loopback_url(
                &format!("server.oauth.{provider}.authorize_url"),
                &cfg.authorize_url,
            )?;
            validate_https_or_loopback_url(
                &format!("server.oauth.{provider}.token_url"),
                &cfg.token_url,
            )?;
            for scope in &cfg.scopes {
                if scope.trim().is_empty() || scope.chars().any(char::is_control) {
                    bail!("server.oauth.{provider}.scopes contains an invalid scope entry");
                }
            }
        }

        for (key, maybe_path) in [
            (
                "server.integrations.claude_oauth_token_file",
                &self.integrations.claude_oauth_token_file,
            ),
            (
                "server.integrations.spotify_credentials_file",
                &self.integrations.spotify_credentials_file,
            ),
            (
                "server.integrations.google_workspace_client_secret_file",
                &self.integrations.google_workspace_client_secret_file,
            ),
            (
                "server.integrations.bridge_socket",
                &self.integrations.bridge_socket,
            ),
            (
                "server.integrations.obsidian_vault_dir",
                &self.integrations.obsidian_vault_dir,
            ),
            (
                "server.integrations.vpn_gitlab_auth_socket",
                &self.integrations.vpn_gitlab_auth_socket,
            ),
            (
                "server.integrations.whatsapp_session_dir",
                &self.integrations.whatsapp_session_dir,
            ),
            (
                "server.integrations.signal_config_dir",
                &self.integrations.signal_config_dir,
            ),
            (
                "server.integrations.dashboard_dir",
                &self.integrations.dashboard_dir,
            ),
        ] {
            if let Some(path) = maybe_path {
                validate_absolute_clean_path(key, path)?;
            }
        }
        if self.integrations.google_workspace_accounts.len() > MAX_GOOGLE_ACCOUNTS {
            bail!(
                "server.integrations.google_workspace_accounts exceeds maximum of {MAX_GOOGLE_ACCOUNTS} entries"
            );
        }
        for account in &self.integrations.google_workspace_accounts {
            let trimmed = account.trim();
            if trimmed.is_empty()
                || trimmed.len() > 254
                || trimmed.chars().any(|c| c.is_control() || c.is_whitespace())
            {
                bail!(
                    "server.integrations.google_workspace_accounts contains an invalid account identifier"
                );
            }
        }
        if self.integrations.google_workspace_scopes.len() > MAX_GOOGLE_SCOPES {
            bail!(
                "server.integrations.google_workspace_scopes exceeds maximum of {MAX_GOOGLE_SCOPES} entries"
            );
        }
        for scope in &self.integrations.google_workspace_scopes {
            let trimmed = scope.trim();
            if trimmed.is_empty()
                || trimmed.len() > 256
                || trimmed.chars().any(|c| c.is_control() || c.is_whitespace())
            {
                bail!("server.integrations.google_workspace_scopes contains an invalid scope");
            }
        }
        if let Some(ref uri) = self.integrations.google_workspace_redirect_uri
            && !uri.trim().is_empty()
        {
            validate_loopback_http_url("server.integrations.google_workspace_redirect_uri", uri)?;
        }
        if let Some(ref url) = self.integrations.tablet_register_url
            && !url.trim().is_empty()
        {
            validate_https_only_url("server.integrations.tablet_register_url", url)?;
        }
        if let Some(ref url) = self.integrations.vpn_gitlab_health_url
            && !url.trim().is_empty()
        {
            validate_https_or_loopback_url("server.integrations.vpn_gitlab_health_url", url)?;
        }
        if let Some(ref url) = self.integrations.vpn_gitlab_login_url
            && !url.trim().is_empty()
        {
            validate_https_or_loopback_url("server.integrations.vpn_gitlab_login_url", url)?;
        }
        if let Some(ref addr) = self.integrations.agy_dbus_addr
            && addr.chars().any(char::is_control)
        {
            bail!("server.integrations.agy_dbus_addr must not contain control characters");
        }
        for (key, val) in [
            (
                "server.integrations.signal_device_name",
                &self.integrations.signal_device_name,
            ),
            (
                "server.integrations.baileys_reader_bin",
                &self.integrations.baileys_reader_bin,
            ),
            (
                "server.integrations.signal_cli_bin",
                &self.integrations.signal_cli_bin,
            ),
        ] {
            if val.trim().is_empty() || val.chars().any(char::is_control) {
                bail!("{key} must be a non-empty string without control characters");
            }
        }
        for (key, cmd) in [
            (
                "server.integrations.agy_login_cmd",
                &self.integrations.agy_login_cmd,
            ),
            (
                "server.integrations.obsidian_status_cmd",
                &self.integrations.obsidian_status_cmd,
            ),
            (
                "server.integrations.tablet_pairing_status_cmd",
                &self.integrations.tablet_pairing_status_cmd,
            ),
            (
                "server.integrations.tablet_pairing_cmd",
                &self.integrations.tablet_pairing_cmd,
            ),
            (
                "server.integrations.tablet_register_cmd",
                &self.integrations.tablet_register_cmd,
            ),
        ] {
            if let Some(first) = cmd.first()
                && first.trim().is_empty()
            {
                bail!("{key} executable must not be empty");
            }
            if cmd.iter().any(|arg| arg.chars().any(char::is_control)) {
                bail!("{key} must not contain control characters");
            }
        }

        if self.integrations.guides.len() > MAX_INTEGRATION_GUIDES {
            bail!("server.integrations.guides exceeds maximum of {MAX_INTEGRATION_GUIDES} entries");
        }
        for (guide_id, guide) in &self.integrations.guides {
            if guide_id.is_empty()
                || guide_id.len() > 64
                || !guide_id
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
            {
                bail!("server.integrations.guides key `{guide_id}` is invalid");
            }
            let title = guide.title.trim();
            if title.is_empty()
                || title.chars().count() > MAX_GUIDE_TITLE_CHARS
                || guide.title.chars().any(char::is_control)
            {
                bail!(
                    "server.integrations.guides.{guide_id}.title must be 1..={MAX_GUIDE_TITLE_CHARS} printable characters"
                );
            }
            if guide.summary.chars().count() > MAX_GUIDE_SUMMARY_CHARS
                || guide.summary.chars().any(char::is_control)
            {
                bail!(
                    "server.integrations.guides.{guide_id}.summary must be <= {MAX_GUIDE_SUMMARY_CHARS} printable characters"
                );
            }
            if guide.steps.len() > MAX_INTEGRATION_GUIDE_STEPS {
                bail!(
                    "server.integrations.guides.{guide_id}.steps exceeds maximum of {MAX_INTEGRATION_GUIDE_STEPS} steps"
                );
            }
            for (idx, step) in guide.steps.iter().enumerate() {
                let st = step.title.trim();
                if st.is_empty()
                    || st.chars().count() > MAX_GUIDE_TITLE_CHARS
                    || step.title.chars().any(char::is_control)
                {
                    bail!(
                        "server.integrations.guides.{guide_id}.steps[{idx}].title must be 1..={MAX_GUIDE_TITLE_CHARS} printable characters"
                    );
                }
                if let Some(ref detail) = step.detail
                    && (detail.chars().count() > MAX_GUIDE_STEP_DETAIL_CHARS
                        || detail.chars().any(char::is_control))
                {
                    bail!(
                        "server.integrations.guides.{guide_id}.steps[{idx}].detail must be <= {MAX_GUIDE_STEP_DETAIL_CHARS} printable characters"
                    );
                }
                if let Some(ref command) = step.command
                    && (command.chars().count() > MAX_GUIDE_STEP_COMMAND_CHARS
                        || command.chars().any(char::is_control))
                {
                    bail!(
                        "server.integrations.guides.{guide_id}.steps[{idx}].command must be <= {MAX_GUIDE_STEP_COMMAND_CHARS} printable characters"
                    );
                }
                if let Some(ref url) = step.url {
                    validate_https_or_loopback_url(
                        &format!("server.integrations.guides.{guide_id}.steps[{idx}].url"),
                        url,
                    )?;
                }
            }
        }

        if !self.enabled {
            return Ok(());
        }
        let api_listen = self.api_listen.trim();
        let dashboard_listen = self.dashboard_listen.trim();
        if api_listen.is_empty() && dashboard_listen.is_empty() {
            bail!(
                "server.enabled requires at least one of server.api_listen or server.dashboard_listen"
            );
        }
        if self.api_tls_cert.is_some() != self.api_tls_key.is_some() {
            bail!("server.api_tls_cert and server.api_tls_key must be set together");
        }
        if self.dashboard_tls_cert.is_some() != self.dashboard_tls_key.is_some() {
            bail!("server.dashboard_tls_cert and server.dashboard_tls_key must be set together");
        }
        if !api_listen.is_empty() {
            let addr: std::net::SocketAddr = api_listen
                .parse()
                .with_context(|| format!("invalid server.api_listen address `{api_listen}`"))?;
            if self.api_tls_cert.is_none() {
                if !self.trust_proxy_mtls_headers {
                    bail!(
                        "server.api_listen without TLS cert/key requires server.trust_proxy_mtls_headers = true"
                    );
                }
                if !addr.ip().is_loopback() {
                    bail!(
                        "server.api_listen without TLS cert/key must bind a loopback address, not {addr}"
                    );
                }
            }
        }
        if !dashboard_listen.is_empty() {
            let addr: std::net::SocketAddr = dashboard_listen.parse().with_context(|| {
                format!("invalid server.dashboard_listen address `{dashboard_listen}`")
            })?;
            if self.dashboard_tls_cert.is_none() && !addr.ip().is_loopback() {
                bail!(
                    "server.dashboard_listen without TLS cert/key must bind a loopback address, not {addr}"
                );
            }
            if self.rp_id.trim().is_empty() {
                bail!("server.rp_id must be set when server.dashboard_listen is enabled");
            }
            validate_https_or_loopback_url("server.rp_origin", self.rp_origin.trim())?;
        }
        if !(1..=365).contains(&self.cert_validity_days) {
            bail!(
                "server.cert_validity_days must be between 1 and 365, not {}",
                self.cert_validity_days
            );
        }
        if !(60..=3600).contains(&self.enrollment_ttl_secs) {
            bail!(
                "server.enrollment_ttl_secs must be between 60 and 3600, not {}",
                self.enrollment_ttl_secs
            );
        }
        if !(300..=604_800).contains(&self.session_ttl_secs) {
            bail!(
                "server.session_ttl_secs must be between 300 and 604800, not {}",
                self.session_ttl_secs
            );
        }
        if !(60..=1800).contains(&self.step_up_ttl_secs) {
            bail!(
                "server.step_up_ttl_secs must be between 60 and 1800, not {}",
                self.step_up_ttl_secs
            );
        }
        if !(1..=1000).contains(&self.auth_rate_limit_per_min) {
            bail!(
                "server.auth_rate_limit_per_min must be between 1 and 1000, not {}",
                self.auth_rate_limit_per_min
            );
        }
        Ok(())
    }
}

/// Default character cap for per-project mutable `memory.md`.
pub const DEFAULT_PROJECT_MEMORY_MAX_CHARS: usize = 6_000;

/// Configuration for the Projects dual-store (`[projects]`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ProjectsConfig {
    /// Enable project discovery, context injection, and viewer/CLI project views.
    pub enabled: bool,
    /// Relative subfolder under `instructions.vault` for newly created projects.
    pub vault_dir: String,
    /// Default per-project mutable `memory.md` character budget (`1..=32_768`).
    pub memory_max_chars: usize,
    /// Number of days `done` projects remain visible in the plain unscoped
    /// Active Projects Index (pinned projects remain visible regardless).
    pub done_visible_days: u32,
    /// Character cap for the compact Active Projects Index injected into plain
    /// unscoped turns.
    pub index_max_chars: usize,
    /// Character cap for the Obsidian hub note excerpt injected into project-scoped turns.
    pub hub_excerpt_max_chars: usize,
}

impl Default for ProjectsConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            vault_dir: "Projects".to_string(),
            memory_max_chars: DEFAULT_PROJECT_MEMORY_MAX_CHARS,
            done_visible_days: 30,
            index_max_chars: 1_800,
            hub_excerpt_max_chars: 2_500,
        }
    }
}

/// Configuration for the dedicated coding-CLI `--caller` lane (`[caller]`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct CallerConfig {
    /// Maximum concurrent `--caller` turns (`>= 1`).
    pub max_concurrent: usize,
    /// Maximum queued `--caller` turns (`>= 1`).
    pub max_queued: usize,
    /// Optional named profile for `--caller` turns (`None` falls back to
    /// `"fast"` when configured in `[profiles]`, else base `[agent]`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
}

impl Default for CallerConfig {
    fn default() -> Self {
        Self {
            max_concurrent: 4,
            max_queued: 32,
            profile: None,
        }
    }
}

/// Configuration for the server-side `phone_task` phone-control sub-agent (`[phone_agent]`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct PhoneAgentConfig {
    /// Optional named profile for `phone_task` sessions (`None` falls back to
    /// `routing.fast_profile` when non-default, else `"fast"` when configured
    /// in `[profiles]`, else base `[agent]`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
    /// Default inline wait timeout in seconds (`1..=150`, safely below agy's
    /// 180 s MCP tool call cutoff).
    pub max_wait_secs: u64,
    /// Close an idle warm phone sub-agent session after this many seconds (`1..=86_400`).
    pub warm_ttl_secs: u64,
    /// Maximum warm phone sub-agent sessions cached across conversations (`1..=32`).
    pub warm_sessions: usize,
}

impl Default for PhoneAgentConfig {
    fn default() -> Self {
        Self {
            profile: None,
            max_wait_secs: crate::protocol::DEFAULT_PHONE_TASK_WAIT_SECS,
            warm_ttl_secs: 600,
            warm_sessions: 4,
        }
    }
}

/// Execution backend for server-side coding sandboxes (`[coding.sandbox]`).
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SandboxBackendKind {
    #[default]
    RunnerSocket,
    Bwrap,
}

/// Git credential scope attached to a sandboxed repository.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CredentialScope {
    #[default]
    None,
    Github,
    VpnGitlab,
}

/// Declarative repository entry allowed for server-side coding sandboxes (`[coding.sandbox.repos.<slug>]`).
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SandboxRepoConfig {
    /// The clone URL.
    pub url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_branch: Option<String>,
    /// Which credential the sandbox gets: `none` (the default), `github` or `vpn_gitlab`.
    pub credential_scope: CredentialScope,
}

/// Server-side coding sandbox configuration (`[coding.sandbox]`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SandboxConfig {
    pub enabled: bool,
    /// `runner_socket` (the unprivileged `hc-sandbox-runner`) or `bwrap` (direct).
    pub backend: SandboxBackendKind,
    pub runner_socket: PathBuf,
    /// Where sandboxes call back with their scoped token. Never the mTLS listener.
    pub caller_socket: PathBuf,
    /// A directory of its own: must not overlap `state_dir`.
    pub state_root: PathBuf,
    /// The unprivileged user the sandboxes run as.
    pub uid_name: String,
    pub bwrap_bin: String,
    /// Absolute paths bound read-only. Sensitive ones (a home, the state) are refused.
    pub ro_binds: Vec<PathBuf>,
    /// cgroup limits for each sandbox.
    pub memory_high: String,
    pub memory_max: String,
    pub cpu_quota_percent: u32,
    pub tasks_max: u32,
    pub max_concurrent: usize,
    /// Secret files are absolute paths read at start; a secret is never inline.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub claude_oauth_token_file: Option<PathBuf>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agy_state_dir: Option<PathBuf>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub github_key_file: Option<PathBuf>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vpn_gitlab_key_file: Option<PathBuf>,
    /// The one host a repository with `credential_scope = "vpn_gitlab"` may use.
    pub vpn_gitlab_host: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vpn_gitlab_proxy_socket: Option<PathBuf>,
    /// Hosts a repository URL may name. Must not be empty.
    pub allowed_repo_hosts: Vec<String>,
    /// Declared repositories, named by key in `coding start --repo <key>`.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub repos: BTreeMap<String, SandboxRepoConfig>,
    pub idle_ttl_secs: u64,
    pub worktree_keep_hours: u64,
}

impl Default for SandboxConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            backend: SandboxBackendKind::RunnerSocket,
            runner_socket: PathBuf::from("/run/hc-sandbox-runner/runner.sock"),
            caller_socket: PathBuf::from("/run/hey-computer/caller.sock"),
            state_root: PathBuf::from("/var/lib/hc-sandboxes"),
            uid_name: "hc-sandbox".to_string(),
            bwrap_bin: "bwrap".to_string(),
            ro_binds: vec![
                PathBuf::from("/nix/store"),
                PathBuf::from("/etc/ssl/certs"),
                PathBuf::from("/etc/resolv.conf"),
            ],
            memory_high: "3G".to_string(),
            memory_max: "4.5G".to_string(),
            cpu_quota_percent: 150,
            tasks_max: 512,
            max_concurrent: 1,
            claude_oauth_token_file: None,
            agy_state_dir: None,
            github_key_file: None,
            vpn_gitlab_key_file: None,
            vpn_gitlab_host: String::new(),
            vpn_gitlab_proxy_socket: None,
            allowed_repo_hosts: vec!["github.com".to_string()],
            repos: BTreeMap::new(),
            idle_ttl_secs: 3600,
            worktree_keep_hours: 24,
        }
    }
}

impl SandboxConfig {
    /// Fail-closed validation of `[coding.sandbox]` invariants (`SEC-6`, `SEC-7`, `SEC-8`).
    pub fn validate(&self, daemon_state_dir: &Path) -> Result<()> {
        if self.allowed_repo_hosts.is_empty() {
            bail!("coding.sandbox.allowed_repo_hosts must not be empty");
        }
        for host in &self.allowed_repo_hosts {
            validate_sandbox_hostname("coding.sandbox.allowed_repo_hosts", host)?;
        }
        if !self.vpn_gitlab_host.is_empty() {
            validate_sandbox_hostname("coding.sandbox.vpn_gitlab_host", &self.vpn_gitlab_host)?;
        }
        if self.max_concurrent == 0 || self.max_concurrent > 16 {
            bail!(
                "coding.sandbox.max_concurrent must be between 1 and 16, got {}",
                self.max_concurrent
            );
        }
        if !(10..=1600).contains(&self.cpu_quota_percent) {
            bail!(
                "coding.sandbox.cpu_quota_percent must be between 10 and 1600, got {}",
                self.cpu_quota_percent
            );
        }
        if !(16..=65_536).contains(&self.tasks_max) {
            bail!(
                "coding.sandbox.tasks_max must be between 16 and 65536, got {}",
                self.tasks_max
            );
        }
        for (key, val) in [
            ("coding.sandbox.memory_high", self.memory_high.as_str()),
            ("coding.sandbox.memory_max", self.memory_max.as_str()),
        ] {
            validate_cgroup_memory_spec(key, val)?;
        }
        if self.uid_name.is_empty()
            || !self
                .uid_name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
        {
            bail!("coding.sandbox.uid_name must contain only ASCII [A-Za-z0-9._-]");
        }
        if self.bwrap_bin.trim().is_empty() || self.bwrap_bin.chars().any(char::is_control) {
            bail!("coding.sandbox.bwrap_bin must be a non-empty string without control characters");
        }
        for (key, path) in [
            ("coding.sandbox.runner_socket", &self.runner_socket),
            ("coding.sandbox.caller_socket", &self.caller_socket),
            ("coding.sandbox.state_root", &self.state_root),
        ] {
            validate_absolute_clean_path(key, path)?;
        }
        let norm_state_root = normalize_lexical(&self.state_root);
        if is_forbidden_sandbox_root(&norm_state_root) {
            bail!(
                "coding.sandbox.state_root must be a dedicated directory, not {}",
                norm_state_root.display()
            );
        }
        let norm_daemon_state = if daemon_state_dir.as_os_str().is_empty() {
            None
        } else {
            Some(normalize_lexical(daemon_state_dir))
        };
        if let Some(ref daemon_dir) = norm_daemon_state
            && paths_overlap(&norm_state_root, daemon_dir)
        {
            bail!(
                "coding.sandbox.state_root ({}) must not overlap daemon state_dir ({})",
                norm_state_root.display(),
                daemon_dir.display()
            );
        }
        if paths_overlap(&norm_state_root, Path::new("/var/lib/hey-computer")) {
            bail!("coding.sandbox.state_root must not overlap /var/lib/hey-computer");
        }
        for (key, maybe_path) in [
            (
                "coding.sandbox.claude_oauth_token_file",
                &self.claude_oauth_token_file,
            ),
            ("coding.sandbox.agy_state_dir", &self.agy_state_dir),
            ("coding.sandbox.github_key_file", &self.github_key_file),
            (
                "coding.sandbox.vpn_gitlab_key_file",
                &self.vpn_gitlab_key_file,
            ),
            (
                "coding.sandbox.vpn_gitlab_proxy_socket",
                &self.vpn_gitlab_proxy_socket,
            ),
        ] {
            if let Some(p) = maybe_path {
                validate_absolute_clean_path(key, p)?;
            }
        }
        if let Some(ref agy_dir) = self.agy_state_dir {
            let norm_agy = normalize_lexical(agy_dir);
            if is_forbidden_sandbox_root(&norm_agy) {
                bail!(
                    "coding.sandbox.agy_state_dir must be a dedicated directory, not {}",
                    norm_agy.display()
                );
            }
            if let Some(ref daemon_dir) = norm_daemon_state
                && paths_overlap(&norm_agy, daemon_dir)
            {
                bail!(
                    "coding.sandbox.agy_state_dir ({}) must not overlap daemon state_dir ({})",
                    norm_agy.display(),
                    daemon_dir.display()
                );
            }
            if paths_overlap(&norm_agy, Path::new("/var/lib/hey-computer")) {
                bail!("coding.sandbox.agy_state_dir must not overlap /var/lib/hey-computer");
            }
        }
        for bind in &self.ro_binds {
            validate_absolute_clean_path("coding.sandbox.ro_binds", bind)?;
            let norm_bind = normalize_lexical(bind);
            if norm_bind == Path::new("/") {
                bail!("coding.sandbox.ro_binds must not mount /");
            }
            if let Some(ref daemon_dir) = norm_daemon_state
                && paths_overlap(&norm_bind, daemon_dir)
            {
                bail!(
                    "coding.sandbox.ro_binds entry {} must not overlap daemon state_dir",
                    norm_bind.display()
                );
            }
            if paths_overlap(&norm_bind, &norm_state_root) {
                bail!(
                    "coding.sandbox.ro_binds entry {} must not overlap coding.sandbox.state_root",
                    norm_bind.display()
                );
            }
            for forbidden in [
                "/var/lib/hey-computer",
                "/run/hey-computer",
                "/run/user",
                "/run/dbus",
                "/root",
                "/home",
            ] {
                if paths_overlap(&norm_bind, Path::new(forbidden)) {
                    bail!(
                        "coding.sandbox.ro_binds entry {} overlaps forbidden sensitive path {forbidden}",
                        norm_bind.display()
                    );
                }
            }
        }
        if self.idle_ttl_secs == 0 || self.idle_ttl_secs > 30 * 86_400 {
            bail!(
                "coding.sandbox.idle_ttl_secs must be between 1 and 2592000, got {}",
                self.idle_ttl_secs
            );
        }
        if self.worktree_keep_hours > 24 * 365 {
            bail!(
                "coding.sandbox.worktree_keep_hours must be at most 8760, got {}",
                self.worktree_keep_hours
            );
        }
        for (slug, repo) in &self.repos {
            if slug.trim().is_empty()
                || slug.chars().any(char::is_control)
                || slug.contains('/')
                || slug.contains("..")
            {
                bail!("invalid coding.sandbox.repos key `{slug}`");
            }
            if repo.credential_scope == CredentialScope::VpnGitlab
                && self.vpn_gitlab_host.trim().is_empty()
            {
                bail!(
                    "coding.sandbox.repos.{slug} uses vpn_gitlab credential_scope but coding.sandbox.vpn_gitlab_host is empty"
                );
            }
            let (host, inferred_scope) = crate::coding::sandbox::validate_repo_url(
                &repo.url,
                &self.allowed_repo_hosts,
                &self.vpn_gitlab_host,
            )
            .with_context(|| format!("coding.sandbox.repos.{slug}.url"))?;
            if repo.credential_scope == CredentialScope::VpnGitlab
                && inferred_scope != CredentialScope::VpnGitlab
            {
                bail!(
                    "coding.sandbox.repos.{slug} uses vpn_gitlab credential_scope but host `{host}` does not match vpn_gitlab_host"
                );
            }
            if repo.credential_scope == CredentialScope::Github && host != "github.com" {
                bail!(
                    "coding.sandbox.repos.{slug} uses github credential_scope but host `{host}` is not github.com"
                );
            }
            if let Some(ref branch) = repo.default_branch
                && (branch.trim().is_empty()
                    || branch.starts_with('-')
                    || branch.chars().any(|c| c.is_control() || c.is_whitespace()))
            {
                bail!(
                    "coding.sandbox.repos.{slug}.default_branch must be a valid git ref without whitespace, control chars, or leading `-`"
                );
            }
        }
        Ok(())
    }
}

/// Default execution target for dual-mode coding orchestration (`[coding.routing]`).
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CodingTargetDefault {
    #[default]
    Auto,
    Sandbox,
}

/// Routing defaults for dual-mode local vs server-sandbox coding (`[coding.routing]`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct CodingRoutingConfig {
    /// Where `coding start` runs without `--target`.
    pub default_target: CodingTargetDefault,
    /// `auto` prefers a connected desktop node that has the repository, and
    /// otherwise the sandbox when it is enabled.
    pub prefer_local_when_repo_exists: bool,
}

impl Default for CodingRoutingConfig {
    fn default() -> Self {
        Self {
            default_target: CodingTargetDefault::Auto,
            prefer_local_when_repo_exists: true,
        }
    }
}

/// Configuration for coding-CLI orchestration (`[coding]`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct CodingConfig {
    /// Default coding CLI for non-work projects (`"agy"` or `"claude"`).
    pub default_cli: String,
    /// Default coding CLI for work projects (`"agy"` or `"claude"`).
    pub work_cli: String,
    /// Maximum concurrent orchestrated coding sessions (`>= 1`).
    pub max_concurrent: usize,
    /// Executable name or path for Claude Code.
    pub claude_bin: String,
    /// Executable name or path for the Claude ACP adapter (`@agentclientprotocol/claude-agent-acp`).
    pub claude_acp_bin: String,
    /// Executable name or path for Antigravity CLI.
    pub agy_bin: String,
    /// Permission mode passed to orchestrated Claude Code sessions.
    pub claude_permission_mode: String,
    /// Enable Claude-in-Chrome (`--chrome`) for orchestrated Claude Code sessions.
    pub claude_chrome: bool,
    /// Resolve `direnv export json` in the session working directory before spawning `agy` or `claude`.
    pub direnv: bool,
    /// Deprecated: ignored by the ACP driver; kept for backward `config.toml` compatibility.
    pub claude_bg_wait_ceiling_ms: u64,
    /// Optional default model override for orchestrated `agy` sessions.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agy_model: Option<String>,
    /// Server-side coding sandbox configuration (`[coding.sandbox]`).
    #[serde(default)]
    pub sandbox: SandboxConfig,
    /// Dual-mode local vs sandbox routing configuration (`[coding.routing]`).
    #[serde(default)]
    pub routing: CodingRoutingConfig,
}

impl Default for CodingConfig {
    fn default() -> Self {
        Self {
            default_cli: "agy".to_string(),
            work_cli: "claude".to_string(),
            max_concurrent: 4,
            claude_bin: "claude".to_string(),
            claude_acp_bin: "claude-agent-acp".to_string(),
            agy_bin: "agy".to_string(),
            claude_permission_mode: "auto".to_string(),
            claude_chrome: true,
            direnv: true,
            claude_bg_wait_ceiling_ms: 5_000,
            agy_model: None,
            sandbox: SandboxConfig::default(),
            routing: CodingRoutingConfig::default(),
        }
    }
}

fn is_empty_path(path: &Path) -> bool {
    path.as_os_str().is_empty()
}

/// Configuration for consuming events from `hey-computer-bridge` (`[messenger]`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct MessengerConfig {
    /// Connect to `hey-computer-bridge.sock` for bidirectional chat context and phone self-chat.
    pub enabled: bool,
    /// Optional explicit path to `hey-computer-bridge.sock` (empty uses
    /// `$HEY_COMPUTER_BRIDGE_SOCKET` or `$XDG_RUNTIME_DIR/hey-computer-bridge.sock`).
    #[serde(default, skip_serializing_if = "is_empty_path")]
    pub socket: PathBuf,
    /// Optional profile for bridge-originated DM drafts (`None` falls back to `notifications.profile`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub draft_profile: Option<String>,
    /// When true, allow bridge-originated DM events to create fallback drafts when
    /// no recent SwayNC `NotifyHold` handled that message.
    #[serde(default = "default_true")]
    pub prefer_over_notifications: bool,
    /// Accept verified phone self-chat ("Message Yourself" / "Note to Self") requests.
    #[serde(default = "default_true")]
    pub self_chat_enabled: bool,
    /// Optional profile for verified phone self-chat requests.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub self_chat_profile: Option<String>,
    /// Minimum seconds between bridge-originated DM draft turns per `(platform, chat_id)`.
    pub cooldown_secs: f64,
    /// Optional local quiet-hours start (`"HH:MM"`, e.g. `"22:00"`).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub quiet_start: String,
    /// Optional local quiet-hours end (`"HH:MM"`, e.g. `"08:00"`).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub quiet_end: String,
}

impl Default for MessengerConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            socket: PathBuf::new(),
            draft_profile: None,
            prefer_over_notifications: true,
            self_chat_enabled: true,
            self_chat_profile: None,
            cooldown_secs: 60.0,
            quiet_start: String::new(),
            quiet_end: String::new(),
        }
    }
}

/// Retention settings for the local SQLite history database (`history.db`).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct History {
    /// Delete terminal turns older than this many days. Zero disables age pruning.
    pub retention_days: f64,
    /// Maximum terminal turns retained in `history.db`. Zero disables the cap.
    pub max_entries: usize,
    /// Delete suppressed (e.g. `HEARTBEAT_OK`) turns older than this many days.
    /// Zero disables separate suppressed pruning.
    pub suppressed_days: f64,
}

impl Default for History {
    fn default() -> Self {
        Self {
            retention_days: 90.0,
            max_entries: 10_000,
            suppressed_days: 7.0,
        }
    }
}

/// Named profile overriding `[agent]` settings on a per-request basis.
#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Profile {
    /// Overrides `agent.model` when set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// Overrides `agent.thought_level` when set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thought_level: Option<String>,
    /// Restricts which configured `[mcp.<name>]` servers this profile may call
    /// (enforced per turn by `LanePolicy` on `call_mcp_tool` / `mcp_*` calls).
    /// `None` allows all enabled servers; `Some([])` allows none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mcp_servers: Option<Vec<String>>,
    /// Custom progress notification summary while this profile is running
    /// (for example `"Pondering Hard…"`). Omit for `"Thinking… (<name>)"`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thinking_label: Option<String>,
}

/// Static OAuth client credentials written under `oauth` in
/// `<agent_dir>/config/mcp_config.json` for remote MCP servers whose
/// authorization server does not support Dynamic Client Registration.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct McpOAuth {
    /// Pre-registered OAuth client ID (`oauth.clientId`).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub client_id: String,
    /// Non-secret inline OAuth client secret (`oauth.clientSecret`).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub client_secret: String,
    /// Runtime-loaded secret file for `oauth.clientSecret` (trimmed, max 16 KiB).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_secret_file: Option<PathBuf>,
}

/// Configuration for one MCP server written to `<agent_dir>/config/mcp_config.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct McpServer {
    /// Disable a configured server without removing its section.
    pub enabled: bool,
    /// Stdio transport: program path or name on the agent's PATH.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub command: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub args: Vec<String>,
    /// Non-secret environment variables for stdio servers.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub env: BTreeMap<String, String>,
    /// Runtime-loaded secret environment variables (`KEY = "/abs/path"`).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub env_files: BTreeMap<String, PathBuf>,
    /// HTTP/SSE transport endpoint (`https://…` or loopback `http://…`).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub url: String,
    /// `"http"` (default when `url` is set) or `"sse"`.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub transport: String,
    /// Non-secret HTTP headers.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub headers: BTreeMap<String, String>,
    /// Runtime-loaded secret HTTP headers (`Header = "/abs/path"`).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub header_files: BTreeMap<String, PathBuf>,
    /// Optional static OAuth client configuration for remote (`url`) servers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub oauth: Option<McpOAuth>,
    /// Optional Nerd Font icon shown in notification titles when this MCP server
    /// is called (`""` suppresses the server's default icon).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    /// Optional per-tool icon overrides matched against the MCP tool name
    /// (`exact`, `prefix*`, `*suffix`, or `*substring*`; `""` suppresses).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub tool_icons: BTreeMap<String, String>,
}

impl Default for McpServer {
    fn default() -> Self {
        Self {
            enabled: true,
            command: String::new(),
            args: Vec::new(),
            env: BTreeMap::new(),
            env_files: BTreeMap::new(),
            url: String::new(),
            transport: String::new(),
            headers: BTreeMap::new(),
            header_files: BTreeMap::new(),
            oauth: None,
            icon: None,
            tool_icons: BTreeMap::new(),
        }
    }
}

/// Effective model, effort, and MCP server set after applying a
/// profile (if any) on top of `[agent]`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedProfile {
    /// Profile name, or `None` for base `[agent]` (`"default"`).
    pub name: Option<String>,
    pub model: String,
    pub thought_level: String,
    /// Sorted list of enabled `[mcp.<name>]` servers allowed for this profile.
    pub mcp_servers: Vec<String>,
    /// Optional custom progress notification summary for this profile.
    pub thinking_label: Option<String>,
}

/// Maximum length of a profile name in `[profiles.<name>]`.
pub const MAX_PROFILE_NAME_LEN: usize = 32;
/// Maximum character length of `profiles.<name>.thinking_label`.
pub const MAX_THINKING_LABEL_CHARS: usize = 64;
/// Maximum character length of a single tool/MCP icon string.
pub const MAX_TOOL_ICON_CHARS: usize = 16;

/// How automated work authenticates (`[automation] auth`).
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AutomationAuth {
    /// A second agent signed in with a Gemini API key; without `base_url` or
    /// `api_key_file`, automated work is refused.
    #[default]
    ApiKey,
    /// Automated work shares the OAuth agent. Google's terms do not allow
    /// OAuth sign-in for automated use; this exists for other agents.
    Oauth,
}

/// The API-key agent for automated work (`[automation]`).
///
/// agy signs a whole process in one way, so automated work runs in a second
/// `agy acp` with its own directory, `modelProvider = "gemini"`, and
/// `GEMINI_API_KEY` in its environment only.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Automation {
    /// `api_key` (the default), or `oauth` to run automated work on the login
    /// agent, which is only for agents whose terms allow that.
    pub auth: AutomationAuth,
    /// Gemini API endpoint, exported as `GOOGLE_GEMINI_BASE_URL`. Pointed at a
    /// local proxy that adds the key, the agent never holds the real key and
    /// gets a placeholder instead.
    pub base_url: String,
    /// File holding the API key, read at every agent start. Every program
    /// running as the same user can read it (and the agent's environment), so
    /// prefer a key-holding proxy in `base_url`.
    pub api_key_file: PathBuf,
    /// Start the API-key agent with the daemon instead of on its first turn.
    pub warm_start: bool,
    /// Stop the API-key agent after this long without automated work. Zero
    /// keeps it up.
    pub idle_stop_secs: f64,
    /// Fallback model used when the API-key agent rejects a requested model
    /// (for example, an OAuth-only model like `gemini-helium`). Empty disables
    /// fallback and keeps the agent's initial model.
    pub fallback_model: String,
    /// Merged over that agent's `settings.json`, after `agent.settings`.
    pub settings: toml::Table,
}

impl Default for Automation {
    fn default() -> Self {
        Self {
            auth: AutomationAuth::ApiKey,
            base_url: String::new(),
            api_key_file: PathBuf::new(),
            warm_start: false,
            idle_stop_secs: 300.0,
            fallback_model: "gemini-4-hydrogen".to_string(),
            settings: toml::Table::new(),
        }
    }
}

/// Where automated work goes, from `[automation]`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AutomationRoute {
    /// `auth = "oauth"`: the one OAuth agent does everything.
    SameAsOAuth,
    /// A separate API-key agent.
    ApiKey,
    /// `auth = "api_key"` without `base_url` or `api_key_file`: refuse.
    Unconfigured,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Agent {
    /// The ACP agent: program and arguments, never a shell line.
    /// `{agent_dir}` is replaced by the agent's private directory.
    pub command: Vec<String>,
    /// Set on every new session; empty leaves the agent's own choice.
    pub model: String,
    /// The agent's thinking effort, set on every new session; empty leaves
    /// the agent's own choice.
    pub thought_level: String,
    /// Start the agent with the daemon, so the first request does not pay
    /// for its start (about a second). Off starts it on the first request.
    pub warm_start: bool,
    /// Wait for the Freedesktop Secret Service (`org.freedesktop.secrets`
    /// `/org/freedesktop/secrets/aliases/default`) to report `Locked == false`
    /// before spawning the agent, avoiding a hidden `gcr-prompter` timeout
    /// behind a boot lock screen. Degrades cleanly when no Secret Service is
    /// present on the session bus.
    pub wait_for_keyring: bool,
    /// Stop the agent after this long without a request. Zero keeps it up.
    pub idle_stop_secs: f64,
    /// First delay before restarting an agent that died; it doubles with
    /// every failure in a row, up to a minute.
    pub restart_delay_secs: f64,
    /// agy keeps every conversation (requests, answers, tool output) in its
    /// directory. Before each agent start, conversations and logs older than
    /// this many days are deleted. Zero keeps them all.
    pub history_days: f64,
    /// Optional path to an existing `mcp_oauth_tokens.json` (for example from
    /// an interactive `agy` install) symlinked into both the interactive OAuth
    /// and automated API-key agents' `<agent_dir>/antigravity-cli/` before
    /// start. Leave unset to give each agent its own private token store.
    pub mcp_oauth_tokens_file: PathBuf,
    /// Optional default MCP server allowlist for `[agent]` (`default` profile).
    /// `None` allows all enabled `[mcp.*]` servers; `Some([])` allows none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mcp_servers: Option<Vec<String>>,
    /// Merged over the agent's `settings.json` that the daemon writes.
    pub settings: toml::Table,
}

/// Mandatory baseline deny list (`SEC-5`) re-exported from [`crate::policy`].
pub use crate::policy::MANDATORY_NODE_EXEC_DENY;

/// Reserved internal MCP server name for unified thread orchestration.
pub const INTERNAL_THREADS_MCP_SERVER: &str = "threads";

/// Reserved internal MCP server name for remote host node capability tools.
pub const INTERNAL_HOSTS_MCP_SERVER: &str = "hosts";

/// Concurrency, warm-session pooling, and interaction settings for unified
/// user threads (`[threads]`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Threads {
    /// Maximum concurrent user threads executing simultaneously (`1..=8`).
    pub max_concurrent: usize,
    /// Maximum threads waiting in the FIFO queue (`1..=256`).
    pub max_queued: usize,
    /// Maximum idle ACP sessions retained in the LRU warm pool (`0..=32`).
    pub warm_sessions: usize,
    /// Idle TTL in seconds for warm ACP sessions (`0.0..=MAX_SECS`; `0` closes immediately).
    pub warm_ttl_secs: f64,
    /// Window in seconds within which rich/widget answers auto-open
    /// `hey-computer-viewer` (`0.0..=60.0`; `0` disables auto-open).
    pub fast_return_secs: f64,
    /// Timeout in seconds for an unanswered `needs_attention` runtime
    /// question (`0.0..=MAX_SECS`; `0` = unlimited).
    pub question_timeout_secs: f64,
    /// Maximum seconds a suspended `waiting_coding` turn waits for WAN
    /// connectivity to recover after a transient network outage
    /// (`0.0..=MAX_SECS`; `0` disables network-recovery deferral).
    pub network_recovery_timeout_secs: f64,
    /// Max plain-text characters before a non-UI tool call promoted as live
    /// status narration (`0..=1000`; `0` disables safety net).
    pub narration_max_chars: usize,
}

impl Default for Threads {
    fn default() -> Self {
        Self {
            max_concurrent: 4,
            max_queued: 32,
            warm_sessions: 8,
            warm_ttl_secs: 1800.0,
            fast_return_secs: 8.0,
            question_timeout_secs: 3600.0,
            network_recovery_timeout_secs: 1800.0,
            narration_max_chars: 240,
        }
    }
}

/// Settings for the daemon's SQLite-backed hybrid scheduler (`hey-computer schedule`).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Scheduler {
    /// Enable the background job scheduler loop inside the daemon.
    pub enabled: bool,
    /// Minimum allowed interval between recurring runs in seconds.
    pub min_interval_secs: f64,
    /// Timeout in seconds for `--script` pre-collector shell commands.
    pub script_timeout_secs: f64,
    /// Maximum number of scheduled jobs stored in `history.db`.
    pub max_jobs: usize,
    /// Declarative jobs reconciled into `history.db` (`managed = 1`) on daemon start.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub jobs: BTreeMap<String, ScheduledJobConfig>,
}

impl Default for Scheduler {
    fn default() -> Self {
        Self {
            enabled: true,
            min_interval_secs: 60.0,
            script_timeout_secs: 30.0,
            max_jobs: 128,
            jobs: BTreeMap::new(),
        }
    }
}

fn default_true() -> bool {
    true
}

/// Declarative scheduled job under `[scheduler.jobs.<name>]`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ScheduledJobConfig {
    #[serde(default = "default_true")]
    pub enabled: bool,
    /// When it runs, as `hey-computer schedule add` takes it: `daily 08:00`,
    /// `every 15m`, a five-field cron line.
    pub schedule: String,
    /// What the agent is asked.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub prompt: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub profile: String,
    /// A program run first. Without output from it the run is skipped and the
    /// agent is not asked.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub script: String,
    /// Only notify; the agent is not asked.
    pub no_agent: bool,
    /// An answer that matches this token is not shown (a heartbeat).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suppress_token: Option<String>,
    /// What a failure does: `notify`, `log` or `silent`.
    pub failure_deliver: crate::store::FailureDeliver,
}

impl Default for ScheduledJobConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            schedule: String::new(),
            prompt: String::new(),
            profile: String::new(),
            script: String::new(),
            no_agent: false,
            suppress_token: None,
            failure_deliver: crate::store::FailureDeliver::Notify,
        }
    }
}

/// Automatic model/effort profile routing when `--profile` is omitted.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Routing {
    /// Enable automatic profile routing.
    pub enabled: bool,
    /// Profile used for fast/simple turns (`"default"` or a named profile).
    pub fast_profile: String,
    /// Profile used for complex/analytical turns or escalations.
    pub deep_profile: String,
    /// Retry once on `deep_profile` if an auto-routed `fast_profile` turn ends
    /// with an empty answer or retryable agent/tool failure.
    pub escalate_on_failure: bool,
    /// Run a bounded, tool-disabled LLM triage turn on `fast_profile` when
    /// heuristics are unsure — strictly for non-voice inputs (`source != voice`).
    pub triage_non_voice: bool,
    /// Timeout in seconds for the non-voice LLM triage turn.
    pub triage_timeout_secs: f64,
}

impl Default for Routing {
    fn default() -> Self {
        Self {
            enabled: false,
            fast_profile: "default".to_string(),
            deep_profile: "deep".to_string(),
            escalate_on_failure: true,
            triage_non_voice: true,
            triage_timeout_secs: 8.0,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Permissions {
    /// Command words the agent is refused, so that it gets a clean answer it
    /// can report. A courtesy, not a boundary: string matching can always be
    /// got round, and see the README's permission model for what the service
    /// itself does and does not stop.
    pub deny: Vec<String>,
}

/// Default character cap for `instructions.memory_file` (~750–1,000 tokens).
pub const DEFAULT_MEMORY_MAX_CHARS: usize = 4_000;
/// Hard upper bound for `instructions.memory_max_chars`.
pub const MAX_MEMORY_MAX_CHARS: usize = 32_768;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Instructions {
    /// Appended to the built-in instructions in the agent's `AGENTS.md`.
    pub extra: String,
    /// An Obsidian vault the agent may read and write. Empty means none.
    pub vault: PathBuf,
    /// Skill directories made available to the agent: either one skill (a
    /// directory with a `SKILL.md`) or a directory of such skills.
    pub skills: Vec<PathBuf>,
    /// Optional user-owned Markdown memory file (absolute path), loaded into
    /// `AGENTS.md` before each agent start and refreshed when idle outside
    /// active conversations. Empty disables; missing/empty files are ignored.
    pub memory_file: PathBuf,
    /// Additional user-owned Markdown memory files (absolute paths, outside the
    /// vault) appended after `memory_file` within the shared `memory_max_chars` cap.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub memory_files: Vec<PathBuf>,
    /// Maximum number of characters loaded across configured memory files.
    pub memory_max_chars: usize,
}

impl Default for Instructions {
    fn default() -> Self {
        Self {
            extra: String::new(),
            vault: PathBuf::new(),
            skills: Vec::new(),
            memory_file: PathBuf::new(),
            memory_files: Vec::new(),
            memory_max_chars: DEFAULT_MEMORY_MAX_CHARS,
        }
    }
}

/// Ephemeral per-turn ambient context prepended to the user prompt inside
/// `<untrusted_desktop_context>` delimiters (opt-in).
#[derive(Debug, Default, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Context {
    /// Prepend local date, time, timezone offset and weekday to each user turn.
    pub time: bool,
    /// Prepend active Hyprland workspace and focused window class/title to each
    /// user turn (requires `hyprctl` on PATH; degrades silently when unavailable).
    pub desktop: bool,
    /// Prepend the privacy-filtered active browser tab URL and title from the
    /// local browser bridge (degrades silently when unavailable; suppressed on
    /// private/incognito windows).
    pub browser: bool,
}

impl Context {
    pub fn is_enabled(&self) -> bool {
        self.time || self.desktop || self.browser
    }
}

/// Media volume behavior while spoken TTS audio is playing.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MediaDuck {
    #[default]
    None,
    Pause,
    Lower,
}

/// Optional spoken-answer and earcon settings (`[present.speak]`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Speak {
    /// Default enabled state when no runtime `<state_dir>/speak_enabled`
    /// toggle file has been written yet.
    pub enabled: bool,
    /// Speak only when the request arrived via voice (`source == "voice"`),
    /// keeping typed/CLI requests text-only.
    #[serde(default = "default_true")]
    pub voice_only: bool,
    /// Default TTS command fed one sentence on stdin (`{lang}` replaced by
    /// `"en"` or `"de"`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub command: Vec<String>,
    /// Optional English-specific TTS command override (fed sentence on stdin).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub command_en: Vec<String>,
    /// Optional German-specific TTS command override (fed sentence on stdin).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub command_de: Vec<String>,
    /// Optional subtle audio cue played when a voice turn starts.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub earcon_start: Vec<String>,
    /// Optional subtle audio cue played when a voice turn finishes.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub earcon_done: Vec<String>,
    /// Optional subtle audio cue played when a turn or TTS playback is cancelled.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub earcon_cancel: Vec<String>,
    /// Optional media ducking (`"none"`, `"pause"`, or `"lower"`) while speaking.
    pub media_duck: MediaDuck,
    /// Optional custom pronunciation replacements applied before sending text to TTS.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub pronunciations: BTreeMap<String, String>,
}

impl Default for Speak {
    fn default() -> Self {
        Self {
            enabled: false,
            voice_only: true,
            command: Vec::new(),
            command_en: Vec::new(),
            command_de: Vec::new(),
            earcon_start: Vec::new(),
            earcon_done: Vec::new(),
            earcon_cancel: Vec::new(),
            media_duck: MediaDuck::None,
            pronunciations: BTreeMap::new(),
        }
    }
}

/// Sequential Nerd Font tool/MCP icon settings (`[present.tool_icons]`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ToolIcons {
    /// Append sequential Nerd Font icons for tools and MCP servers used during
    /// a turn to notifications on Linux. A server decides this for its nodes.
    pub enabled: bool,
    /// Maximum distinct icons shown in a notification title before appending `…`.
    pub max_icons: usize,
    /// Overrides for built-in tool kinds (`execute`, `read`, `edit`, `search`,
    /// `fetch`, `mcp_ui`, `vault`). Set a value to `""` to hide that kind.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub kinds: BTreeMap<String, String>,
    /// Overrides for `execute` command basenames (e.g. `gh`, `openhue`).
    /// Set a value to `""` to suppress that command's icon.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub commands: BTreeMap<String, String>,
}

impl Default for ToolIcons {
    fn default() -> Self {
        Self {
            enabled: false,
            max_icons: 8,
            kinds: BTreeMap::new(),
            commands: BTreeMap::new(),
        }
    }
}

/// Default remote destination folder passed to `remarkable-ctl send-url --dir`.
pub const DEFAULT_REMARKABLE_DIR: &str = "/Reading/Morning Brief";

fn default_remarkable_dir() -> String {
    DEFAULT_REMARKABLE_DIR.to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Present {
    /// Master switch for every notification, errors included.
    pub notifications: bool,
    /// Mark `notify-send` popups transient (`--hint=boolean:transient:true`) so
    /// ephemeral `hey-computer` toasts do not persist in notification history
    /// panels (such as SwayNC's Control Center).
    #[serde(default = "default_true")]
    pub transient: bool,
    /// A "Thinking…" notification while a request runs (updated with tool
    /// progress), replaced in place by the answer.
    pub progress: bool,
    /// Allow interactive turns to complete silently (without a desktop
    /// notification or TTS speech) when the model responds with `SILENT_OK`
    /// for an immediately apparent action.
    #[serde(default = "default_true")]
    pub allow_silent_completion: bool,
    /// An answer longer than this many characters goes to the viewer.
    pub max_chars: usize,
    /// An answer with more lines than this goes to the viewer.
    pub max_lines: usize,
    /// The notification program, called with notify-send's options.
    pub notifier: Vec<String>,
    /// Opens a long answer: program and arguments, `{file}` is the Markdown
    /// file (appended when no argument mentions it) and `{id}` is the turn ID.
    /// Empty shows the file's path in a notification instead.
    pub viewer: Vec<String>,
    /// Optional command launched when the user clicks `Reply` on a short-answer
    /// notification (`{id}` replaced by turn ID). When empty, opens the viewer
    /// with the follow-up composer focused.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub reply_command: Vec<String>,
    /// Optional command vector used by `hey-computer-viewer` to send external
    /// article URLs to a reMarkable tablet (`{url}`, `{dir}`, and `{title}`
    /// placeholders are substituted; when `{url}` is omitted, the validated
    /// `http(s)://` URL is appended as the final argument). When empty, the
    /// viewer auto-detects `remarkable-ctl` on `PATH` and invokes
    /// `["remarkable-ctl", "send-url", "--dir", <remarkable_dir>, "--json", "--", <url>]`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub remarkable_command: Vec<String>,
    /// Default remote reMarkable directory passed to auto-detected
    /// `remarkable-ctl send-url --dir` and substituted for `{dir}` in custom
    /// `present.remarkable_command`.
    #[serde(default = "default_remarkable_dir")]
    pub remarkable_dir: String,
    /// Copies an answer to the clipboard (`hey-computer last --copy`): program
    /// and arguments, fed the raw answer on stdin.
    pub clipboard: Vec<String>,
    /// How many answer files to keep.
    pub keep_answers: usize,
    /// Optional spoken answers and earcon hooks.
    #[serde(default)]
    pub speak: Speak,
    /// Sequential Nerd Font tool/MCP icons in notification titles.
    #[serde(default)]
    pub tool_icons: ToolIcons,
}

impl Default for Agent {
    fn default() -> Self {
        Self {
            command: [
                "agy",
                "acp",
                "--gemini-dir",
                "{agent_dir}",
                "--agent",
                crate::environment::MANAGED_AGENT_NAME,
            ]
            .map(String::from)
            .to_vec(),
            model: "gemini-helium".to_string(),
            thought_level: "low".to_string(),
            warm_start: true,
            wait_for_keyring: false,
            idle_stop_secs: 0.0,
            restart_delay_secs: 1.0,
            history_days: 7.0,
            mcp_oauth_tokens_file: PathBuf::new(),
            mcp_servers: None,
            settings: toml::Table::new(),
        }
    }
}

impl Default for Permissions {
    fn default() -> Self {
        Self {
            deny: MANDATORY_NODE_EXEC_DENY
                .iter()
                .map(|s| (*s).to_string())
                .collect(),
        }
    }
}

impl Default for Present {
    fn default() -> Self {
        #[cfg(target_os = "macos")]
        let (notifier, clipboard) = (Vec::new(), vec!["pbcopy".to_string()]);
        #[cfg(not(target_os = "macos"))]
        let (notifier, clipboard) = (vec!["notify-send".to_string()], vec!["wl-copy".to_string()]);

        Self {
            notifications: true,
            transient: true,
            progress: true,
            allow_silent_completion: true,
            max_chars: 230,
            max_lines: 4,
            notifier,
            viewer: Vec::new(),
            reply_command: Vec::new(),
            remarkable_command: Vec::new(),
            remarkable_dir: default_remarkable_dir(),
            clipboard,
            keep_answers: 20,
            speak: Speak::default(),
            tool_icons: ToolIcons::default(),
        }
    }
}

/// Resolve an XDG-first config path (`$XDG_CONFIG_HOME/hey-computer/<leaf>`),
/// preferring `~/.config/hey-computer/<leaf>` on macOS and falling back to
/// `dirs::config_dir()` only if `~/.config/...` does not exist and the
/// platform config dir already has one.
fn resolve_config_path_with(
    leaf: &str,
    xdg_config_home: Option<&OsStr>,
    home_dir: Option<&Path>,
    dirs_config_dir: Option<&Path>,
    is_macos: bool,
) -> Option<PathBuf> {
    if let Some(dir) = xdg_config_home.filter(|d| !d.is_empty()) {
        return Some(PathBuf::from(dir).join("hey-computer").join(leaf));
    }
    if is_macos {
        let xdg_fallback = home_dir.map(|h| h.join(".config").join("hey-computer").join(leaf));
        if let Some(ref p) = xdg_fallback
            && p.exists()
        {
            return Some(p.clone());
        }
        if let Some(alt) = dirs_config_dir.map(|d| d.join("hey-computer").join(leaf))
            && alt.exists()
        {
            return Some(alt);
        }
        return xdg_fallback.or_else(|| dirs_config_dir.map(|d| d.join("hey-computer").join(leaf)));
    }
    dirs_config_dir.map(|d| d.join("hey-computer").join(leaf))
}

fn resolve_state_dir_with(
    configured: &Path,
    env_state_dir: Option<&OsStr>,
    xdg_state_home: Option<&OsStr>,
    dirs_state_dir: Option<&Path>,
    home_dir: Option<&Path>,
) -> Result<PathBuf> {
    if !configured.as_os_str().is_empty() {
        return Ok(configured.to_path_buf());
    }
    if let Some(dir) = env_state_dir.filter(|d| !d.is_empty()) {
        return Ok(PathBuf::from(dir));
    }
    if let Some(dir) = xdg_state_home.filter(|d| !d.is_empty()) {
        return Ok(PathBuf::from(dir).join("hey-computer"));
    }
    if let Some(dir) = dirs_state_dir {
        return Ok(dir.join("hey-computer"));
    }
    if let Some(home) = home_dir {
        return Ok(home.join(".local").join("state").join("hey-computer"));
    }
    bail!("no state directory: set state_dir, HEY_COMPUTER_STATE_DIR, XDG_STATE_HOME, or HOME")
}

/// The longest duration any setting may have: a year.
pub const MAX_SECS: f64 = 365.0 * 24.0 * 3600.0;
/// Restarts back off up to this.
pub const MAX_RESTART_DELAY_SECS: f64 = 60.0;

/// Seconds from the config as a `Duration`; zero or less means "never".
pub fn secs(value: f64) -> Option<Duration> {
    (value > 0.0 && value.is_finite()).then(|| Duration::from_secs_f64(value))
}

impl Config {
    /// Returns true when this host operates in remote thin-client or Host Node
    /// mode (either `[client].api_url` / `HEY_COMPUTER_API_URL` is configured, or
    /// `[node].enabled` is true). In remote mode, authoritative history/schedule/
    /// project/memory state lives on the remote server and callers must never
    /// silently fall back to a stale local `<state_dir>/history.db`.
    pub fn is_remote_mode(&self) -> bool {
        self.client.is_remote() || self.node.enabled
    }

    /// `$XDG_CONFIG_HOME/hey-computer/config.toml` (or `~/.config/hey-computer/config.toml`
    /// on macOS before falling back to `dirs::config_dir()`).
    pub fn default_path() -> Option<PathBuf> {
        let xdg = std::env::var_os("XDG_CONFIG_HOME");
        let home = dirs::home_dir();
        let platform_cfg = dirs::config_dir();
        resolve_config_path_with(
            "config.toml",
            xdg.as_deref(),
            home.as_deref(),
            platform_cfg.as_deref(),
            cfg!(target_os = "macos"),
        )
    }

    /// Load from `path`, or from the default location when `path` is `None`.
    /// A missing default file yields the defaults; a missing explicit one, a
    /// malformed one or one that cannot work is an error.
    pub fn load(path: Option<&Path>) -> Result<Self> {
        let explicit = path.is_some();
        let Some(path) = path.map(Path::to_path_buf).or_else(Self::default_path) else {
            return Ok(Self::default());
        };

        let mut config: Self = match std::fs::read_to_string(&path) {
            Ok(text) => toml::from_str(&text)
                .with_context(|| format!("parsing config file {}", path.display()))?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound && !explicit => Self::default(),
            Err(e) => {
                return Err(e).with_context(|| format!("reading config file {}", path.display()));
            }
        };
        config
            .validate()
            .with_context(|| format!("in config file {}", path.display()))?;
        config.card_tools = Tools::for_agent(&config.agent.command);
        Ok(config)
    }

    /// What serde cannot check.
    pub fn validate(&self) -> Result<()> {
        if self.agent.command.is_empty() || self.agent.command[0].is_empty() {
            bail!("agent.command must name a program");
        }
        for (key, value) in [
            ("agent.idle_stop_secs", self.agent.idle_stop_secs),
            ("agent.restart_delay_secs", self.agent.restart_delay_secs),
            ("threads.warm_ttl_secs", self.threads.warm_ttl_secs),
            (
                "threads.question_timeout_secs",
                self.threads.question_timeout_secs,
            ),
            (
                "threads.network_recovery_timeout_secs",
                self.threads.network_recovery_timeout_secs,
            ),
        ] {
            if !value.is_finite() || value < 0.0 {
                bail!("{key} must be zero or a positive number of seconds, not {value}");
            }
            // Far beyond any sensible setting, and well inside what a
            // Duration added to an Instant can hold.
            if value > MAX_SECS {
                bail!("{key} must be at most {MAX_SECS} seconds (a year), not {value}");
            }
        }
        let days = self.agent.history_days;
        if !days.is_finite() || !(0.0..=3650.0).contains(&days) {
            bail!("agent.history_days must be between 0 and 3650, not {days}");
        }
        for (key, value) in [
            ("history.retention_days", self.history.retention_days),
            ("history.suppressed_days", self.history.suppressed_days),
        ] {
            if !value.is_finite() || !(0.0..=3650.0).contains(&value) {
                bail!("{key} must be between 0 and 3650, not {value}");
            }
        }
        if self.agent.restart_delay_secs > MAX_RESTART_DELAY_SECS {
            bail!(
                "agent.restart_delay_secs must be at most {MAX_RESTART_DELAY_SECS}, the longest the back-off waits"
            );
        }
        if !self.present.notifier.is_empty() && self.present.notifier[0].is_empty() {
            bail!("present.notifier must name a program");
        }
        if !self.present.clipboard.is_empty() && self.present.clipboard[0].is_empty() {
            bail!("present.clipboard must name a program");
        }
        if !self.present.reply_command.is_empty() && self.present.reply_command[0].is_empty() {
            bail!("present.reply_command must name a program");
        }
        if !self.present.remarkable_command.is_empty()
            && self.present.remarkable_command[0].trim().is_empty()
        {
            bail!("present.remarkable_command must name a program");
        }
        if self.present.remarkable_dir.chars().any(char::is_control) {
            bail!("present.remarkable_dir must not contain control characters");
        }
        for (key, cmd) in [
            ("present.speak.command", &self.present.speak.command),
            ("present.speak.command_en", &self.present.speak.command_en),
            ("present.speak.command_de", &self.present.speak.command_de),
            (
                "present.speak.earcon_start",
                &self.present.speak.earcon_start,
            ),
            ("present.speak.earcon_done", &self.present.speak.earcon_done),
            (
                "present.speak.earcon_cancel",
                &self.present.speak.earcon_cancel,
            ),
        ] {
            if !cmd.is_empty() && cmd[0].is_empty() {
                bail!("{key} must name a program");
            }
        }
        if self.present.max_lines == 0 || self.present.max_chars == 0 {
            bail!("present.max_lines and present.max_chars must be positive");
        }
        if !(1..=16).contains(&self.present.tool_icons.max_icons) {
            bail!(
                "present.tool_icons.max_icons must be between 1 and 16, not {}",
                self.present.tool_icons.max_icons
            );
        }
        for (kind, icon) in &self.present.tool_icons.kinds {
            if !crate::icons::VALID_ICON_KINDS.contains(&kind.as_str()) {
                bail!(
                    "present.tool_icons.kinds.{kind}: unknown kind (expected one of: {})",
                    crate::icons::VALID_ICON_KINDS.join(", ")
                );
            }
            validate_icon_value(&format!("present.tool_icons.kinds.{kind}"), icon)?;
        }
        for (cmd, icon) in &self.present.tool_icons.commands {
            if cmd.is_empty()
                || cmd.contains('/')
                || cmd.chars().any(|c| c.is_whitespace() || c.is_control())
            {
                bail!(
                    "present.tool_icons.commands.{cmd:?}: command key must be a non-empty command basename without '/' or whitespace"
                );
            }
            validate_icon_value(&format!("present.tool_icons.commands.{cmd}"), icon)?;
        }
        if !self.agent.mcp_oauth_tokens_file.as_os_str().is_empty()
            && !self.agent.mcp_oauth_tokens_file.is_absolute()
        {
            bail!("agent.mcp_oauth_tokens_file must be an absolute path");
        }
        self.validate_automation()?;
        if !self.instructions.vault.as_os_str().is_empty() && !self.instructions.vault.is_absolute()
        {
            bail!("instructions.vault must be an absolute path");
        }
        for (label, mem_path) in std::iter::once((
            "instructions.memory_file".to_string(),
            &self.instructions.memory_file,
        ))
        .filter(|(_, p)| !p.as_os_str().is_empty())
        .chain(
            self.instructions
                .memory_files
                .iter()
                .enumerate()
                .map(|(i, p)| (format!("instructions.memory_files[{i}]"), p)),
        ) {
            if mem_path.as_os_str().is_empty() || !mem_path.is_absolute() {
                bail!("{label} must be an absolute path");
            }
            if !self.instructions.vault.as_os_str().is_empty() {
                let memory = normalize_lexical(mem_path);
                let vault = normalize_lexical(&self.instructions.vault);
                if memory.starts_with(&vault) {
                    bail!(
                        "{label} must not be inside instructions.vault (the vault is untrusted data)"
                    );
                }
            }
        }
        if let Some(servers) = &self.agent.mcp_servers {
            for server in servers {
                if !self.mcp.contains_key(server) {
                    bail!("agent.mcp_servers references unknown MCP server `{server}`");
                }
            }
        }
        if !(1..=MAX_MEMORY_MAX_CHARS).contains(&self.instructions.memory_max_chars) {
            bail!(
                "instructions.memory_max_chars must be between 1 and {MAX_MEMORY_MAX_CHARS}, not {}",
                self.instructions.memory_max_chars
            );
        }
        for (name, profile) in &self.profiles {
            if name.is_empty()
                || name.len() > MAX_PROFILE_NAME_LEN
                || !name
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
            {
                bail!(
                    "profiles.{name}: profile names must be 1..={MAX_PROFILE_NAME_LEN} ASCII letters, digits, '-' or '_'"
                );
            }
            if name.eq_ignore_ascii_case("default") {
                bail!("profiles.{name}: \"default\" is reserved for the base [agent] settings");
            }
            if let Some(servers) = &profile.mcp_servers {
                for server in servers {
                    if !self.mcp.contains_key(server) {
                        bail!(
                            "profiles.{name}.mcp_servers references unknown MCP server `{server}`"
                        );
                    }
                }
            }
            if let Some(label) = &profile.thinking_label {
                let trimmed = label.trim();
                if trimmed.is_empty()
                    || trimmed.chars().count() > MAX_THINKING_LABEL_CHARS
                    || trimmed.chars().any(char::is_control)
                {
                    bail!(
                        "profiles.{name}.thinking_label must be 1..={MAX_THINKING_LABEL_CHARS} printable characters"
                    );
                }
            }
        }
        for (name, server) in &self.mcp {
            if name.is_empty()
                || name.len() > MAX_PROFILE_NAME_LEN
                || !name
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
            {
                bail!(
                    "mcp.{name}: server names must be 1..={MAX_PROFILE_NAME_LEN} ASCII letters, digits, '-' or '_'"
                );
            }
            if name.eq_ignore_ascii_case(crate::mcp::INTERNAL_UI_MCP_SERVER) {
                bail!("mcp.{name}: \"mcp-ui\" is reserved for hey-computer's internal UI server");
            }
            if name.eq_ignore_ascii_case(INTERNAL_THREADS_MCP_SERVER) {
                bail!(
                    "mcp.{name}: \"{INTERNAL_THREADS_MCP_SERVER}\" is reserved for hey-computer's internal threads server"
                );
            }
            if name.eq_ignore_ascii_case(INTERNAL_HOSTS_MCP_SERVER) {
                bail!(
                    "mcp.{name}: \"{INTERNAL_HOSTS_MCP_SERVER}\" is reserved for hey-computer's internal hosts server"
                );
            }
            let has_cmd = !server.command.is_empty();
            let has_url = !server.url.is_empty();
            if has_cmd == has_url {
                bail!("mcp.{name}: set exactly one of `command` (stdio) or `url` (http/sse)");
            }
            if has_cmd {
                if !server.transport.is_empty()
                    || !server.headers.is_empty()
                    || !server.header_files.is_empty()
                    || server.oauth.is_some()
                {
                    bail!(
                        "mcp.{name}: `transport`, `headers`, `header_files`, and `oauth` only apply to `url` servers"
                    );
                }
            } else {
                if !server.args.is_empty() || !server.env.is_empty() || !server.env_files.is_empty()
                {
                    bail!(
                        "mcp.{name}: `args`, `env`, and `env_files` only apply to `command` servers"
                    );
                }
                if !matches!(server.transport.as_str(), "" | "http" | "sse") {
                    bail!(
                        "mcp.{name}.transport must be \"http\" or \"sse\", not {:?}",
                        server.transport
                    );
                }
                if !is_allowed_mcp_url(&server.url) {
                    bail!(
                        "mcp.{name}.url must use https:// or loopback http:// (127.0.0.1, localhost, [::1])"
                    );
                }
                if let Some(oauth) = &server.oauth {
                    if oauth.client_id.trim().is_empty() {
                        bail!("mcp.{name}.oauth.client_id must be non-empty when `oauth` is set");
                    }
                    if !oauth.client_secret.is_empty() && oauth.client_secret_file.is_some() {
                        bail!(
                            "mcp.{name}.oauth: `client_secret` and `client_secret_file` cannot both be set"
                        );
                    }
                    if let Some(path) = &oauth.client_secret_file
                        && !path.is_absolute()
                    {
                        bail!("mcp.{name}.oauth.client_secret_file must be an absolute path");
                    }
                }
            }
            for (k, path) in &server.env_files {
                if server.env.contains_key(k) {
                    bail!("mcp.{name}: `{k}` cannot be set in both `env` and `env_files`");
                }
                if !path.is_absolute() {
                    bail!("mcp.{name}.env_files.{k} must be an absolute path");
                }
            }
            for (k, path) in &server.header_files {
                if server.headers.contains_key(k) {
                    bail!("mcp.{name}: `{k}` cannot be set in both `headers` and `header_files`");
                }
                if !path.is_absolute() {
                    bail!("mcp.{name}.header_files.{k} must be an absolute path");
                }
            }
            if let Some(icon) = &server.icon {
                validate_icon_value(&format!("mcp.{name}.icon"), icon)?;
            }
            for (pattern, icon) in &server.tool_icons {
                if pattern.trim().is_empty() || pattern.chars().any(char::is_control) {
                    bail!(
                        "mcp.{name}.tool_icons.{pattern:?}: pattern must be non-empty printable characters"
                    );
                }
                validate_icon_value(&format!("mcp.{name}.tool_icons.{pattern}"), icon)?;
            }
        }
        if !(1..=8).contains(&self.threads.max_concurrent) {
            bail!(
                "threads.max_concurrent must be between 1 and 8, not {}",
                self.threads.max_concurrent
            );
        }
        if !(1..=256).contains(&self.threads.max_queued) {
            bail!(
                "threads.max_queued must be between 1 and 256, not {}",
                self.threads.max_queued
            );
        }
        if self.threads.warm_sessions > 32 {
            bail!(
                "threads.warm_sessions must be between 0 and 32, not {}",
                self.threads.warm_sessions
            );
        }
        if !self.threads.fast_return_secs.is_finite()
            || !(0.0..=60.0).contains(&self.threads.fast_return_secs)
        {
            bail!(
                "threads.fast_return_secs must be between 0 and 60, not {}",
                self.threads.fast_return_secs
            );
        }
        if self.threads.narration_max_chars > 1000 {
            bail!(
                "threads.narration_max_chars must be between 0 and 1000, not {}",
                self.threads.narration_max_chars
            );
        }
        for (key, value) in [
            (
                "scheduler.min_interval_secs",
                self.scheduler.min_interval_secs,
            ),
            (
                "scheduler.script_timeout_secs",
                self.scheduler.script_timeout_secs,
            ),
            (
                "routing.triage_timeout_secs",
                self.routing.triage_timeout_secs,
            ),
        ] {
            if !value.is_finite() || value <= 0.0 || value > MAX_SECS {
                bail!("{key} must be positive and at most {MAX_SECS} seconds, not {value}");
            }
        }
        if !(1..=1024).contains(&self.scheduler.max_jobs) {
            bail!(
                "scheduler.max_jobs must be between 1 and 1024, not {}",
                self.scheduler.max_jobs
            );
        }
        if self.scheduler.jobs.len() > self.scheduler.max_jobs {
            bail!(
                "scheduler.jobs defines {} jobs, exceeding scheduler.max_jobs ({})",
                self.scheduler.jobs.len(),
                self.scheduler.max_jobs
            );
        }
        for (name, job) in &self.scheduler.jobs {
            if name.is_empty()
                || name.len() > 64
                || name.chars().all(|c| c.is_ascii_digit())
                || !name
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
            {
                bail!(
                    "scheduler.jobs.{name}: name must be 1..=64 ASCII letters, digits, '-' or '_' (not all digits)"
                );
            }
            let parsed = crate::scheduler::ScheduleSpec::parse(&job.schedule)
                .with_context(|| format!("scheduler.jobs.{name}.schedule"))?;
            if matches!(parsed, crate::scheduler::ScheduleSpec::InSecs(_)) {
                bail!("scheduler.jobs.{name}.schedule cannot use relative `in ...` in config.toml");
            }
            parsed
                .check_min_interval(self.scheduler.min_interval_secs)
                .with_context(|| format!("scheduler.jobs.{name}.schedule"))?;
            if !job.profile.is_empty()
                && let Err(msg) = self.resolve_profile(Some(&job.profile))
            {
                bail!("scheduler.jobs.{name}.profile: {msg}");
            }
            crate::scheduler::validate_script(&job.script, &self.permissions.deny)
                .with_context(|| format!("scheduler.jobs.{name}.script"))?;
            if job.prompt.trim().is_empty() && job.script.trim().is_empty() {
                bail!("scheduler.jobs.{name}: set `prompt`, `script`, or both");
            }
            if let Some(tok) = &job.suppress_token
                && tok.trim().is_empty()
            {
                bail!("scheduler.jobs.{name}.suppress_token must not be empty");
            }
        }
        if self.routing.enabled {
            if let Err(msg) = self.resolve_profile(Some(&self.routing.fast_profile)) {
                bail!("routing.fast_profile: {msg}");
            }
            if let Err(msg) = self.resolve_profile(Some(&self.routing.deep_profile)) {
                bail!("routing.deep_profile: {msg}");
            }
        }
        self.notifications.validate()?;
        if let Some(profile) = self.notifications.profile.as_deref()
            && let Err(msg) = self.resolve_profile(Some(profile))
        {
            bail!("notifications.profile: {msg}");
        }
        if let Some(profile) = self.notifications.triage_profile.as_deref()
            && let Err(msg) = self.resolve_profile(Some(profile))
        {
            bail!("notifications.triage_profile: {msg}");
        }
        for spec in &self.notifications.allowed_mcp_tools {
            if let Some((server, _)) = spec.split_once('/')
                && !self.mcp.contains_key(server)
            {
                bail!(
                    "notifications.allowed_mcp_tools entry `{spec}` references unknown MCP server `{server}`"
                );
            }
        }
        if !self.instructions.vault.as_os_str().is_empty() {
            let vault = normalize_lexical(&self.instructions.vault);
            for (label, path) in [
                (
                    "notifications.senders_file",
                    &self.notifications.senders_file,
                ),
                (
                    "notifications.workday_file",
                    &self.notifications.workday_file,
                ),
            ] {
                if !path.as_os_str().is_empty() && normalize_lexical(path).starts_with(&vault) {
                    bail!(
                        "{label} must not be inside instructions.vault (the vault is untrusted data)"
                    );
                }
            }
        }
        if !self.messenger.socket.as_os_str().is_empty() && !self.messenger.socket.is_absolute() {
            bail!("messenger.socket must be an absolute path");
        }
        if !self.messenger.cooldown_secs.is_finite()
            || self.messenger.cooldown_secs < 0.0
            || self.messenger.cooldown_secs > MAX_SECS
        {
            bail!(
                "messenger.cooldown_secs must be between 0 and {MAX_SECS}, not {}",
                self.messenger.cooldown_secs
            );
        }
        if self.messenger.quiet_start.is_empty() != self.messenger.quiet_end.is_empty() {
            bail!(
                "messenger.quiet_start and messenger.quiet_end must both be set or both be empty"
            );
        }
        if !self.messenger.quiet_start.is_empty() {
            crate::notify_filter::parse_hh_mm(&self.messenger.quiet_start).ok_or_else(|| {
                anyhow::anyhow!(
                    "messenger.quiet_start must be HH:MM (00:00..=23:59), got `{}`",
                    self.messenger.quiet_start
                )
            })?;
            crate::notify_filter::parse_hh_mm(&self.messenger.quiet_end).ok_or_else(|| {
                anyhow::anyhow!(
                    "messenger.quiet_end must be HH:MM (00:00..=23:59), got `{}`",
                    self.messenger.quiet_end
                )
            })?;
        }
        if let Some(profile) = self.messenger.draft_profile.as_deref()
            && let Err(msg) = self.resolve_profile(Some(profile))
        {
            bail!("messenger.draft_profile: {msg}");
        }
        if let Some(profile) = self.messenger.self_chat_profile.as_deref()
            && let Err(msg) = self.resolve_profile(Some(profile))
        {
            bail!("messenger.self_chat_profile: {msg}");
        }
        self.validate_projects()?;
        self.validate_caller()?;
        self.validate_phone_agent()?;
        self.validate_coding()?;
        self.server.validate()?;
        self.client.validate()?;
        self.node.validate()?;
        Ok(())
    }

    /// Resolve a profile name (`None` or `"default"` means base `[agent]`).
    pub fn resolve_profile(
        &self,
        name: Option<&str>,
    ) -> std::result::Result<ResolvedProfile, String> {
        let all_enabled_mcp: Vec<String> = self
            .mcp
            .iter()
            .filter(|(_, s)| s.enabled)
            .map(|(k, _)| k.clone())
            .collect();
        let Some(name) = name else {
            let default_mcp = match &self.agent.mcp_servers {
                None => all_enabled_mcp,
                Some(list) => {
                    let mut chosen: Vec<String> = list
                        .iter()
                        .filter(|s| self.mcp.get(*s).is_some_and(|m| m.enabled))
                        .cloned()
                        .collect();
                    chosen.sort();
                    chosen.dedup();
                    chosen
                }
            };
            return Ok(ResolvedProfile {
                name: None,
                model: self.agent.model.clone(),
                thought_level: self.agent.thought_level.clone(),
                mcp_servers: default_mcp,
                thinking_label: None,
            });
        };
        if name == "default" {
            return self.resolve_profile(None);
        }
        let Some(profile) = self.profiles.get(name) else {
            let available = if self.profiles.is_empty() {
                "none configured".to_string()
            } else {
                self.profiles.keys().cloned().collect::<Vec<_>>().join(", ")
            };
            return Err(format!("unknown profile `{name}` (available: {available})"));
        };
        let mcp_servers = match &profile.mcp_servers {
            None => all_enabled_mcp,
            Some(list) => {
                let mut chosen: Vec<String> = list
                    .iter()
                    .filter(|s| self.mcp.get(*s).is_some_and(|m| m.enabled))
                    .cloned()
                    .collect();
                chosen.sort();
                chosen.dedup();
                chosen
            }
        };
        let thought_level = profile
            .thought_level
            .clone()
            .unwrap_or_else(|| self.agent.thought_level.clone());
        Ok(ResolvedProfile {
            name: Some(name.to_string()),
            model: profile
                .model
                .clone()
                .unwrap_or_else(|| self.agent.model.clone()),
            thought_level,
            mcp_servers,
            thinking_label: profile
                .thinking_label
                .as_deref()
                .map(|s| s.trim().to_string()),
        })
    }

    /// Effective default profile name for `--caller` turns when the client
    /// omits `--profile`: `caller.profile`, else `"fast"` when `[profiles.fast]`
    /// is configured, else `None` (base `[agent]`).
    pub fn default_caller_profile(&self) -> Option<&str> {
        self.caller
            .profile
            .as_deref()
            .or_else(|| self.profiles.contains_key("fast").then_some("fast"))
    }

    /// Effective default profile name for server-side `phone_task` sub-agent
    /// sessions when the caller omits `profile`: `phone_agent.profile`, else
    /// `routing.fast_profile` when configured and non-default, else `"fast"`
    /// when `[profiles.fast]` exists, else `None` (base `[agent]`).
    pub fn default_phone_agent_profile(&self) -> Option<&str> {
        if let Some(p) = self
            .phone_agent
            .profile
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            return Some(p);
        }
        let fast = self.routing.fast_profile.trim();
        if !fast.is_empty() && fast != "default" && self.profiles.contains_key(fast) {
            return Some(fast);
        }
        self.profiles.contains_key("fast").then_some("fast")
    }

    /// `state_dir`, or `$HEY_COMPUTER_STATE_DIR`, or `$XDG_STATE_HOME/hey-computer`,
    /// or `dirs::state_dir()/hey-computer`, or `~/.local/state/hey-computer`.
    pub fn state_dir(&self) -> Result<PathBuf> {
        let env_state = std::env::var_os("HEY_COMPUTER_STATE_DIR");
        let xdg_state = std::env::var_os("XDG_STATE_HOME");
        let platform_state = dirs::state_dir();
        let home = dirs::home_dir();
        resolve_state_dir_with(
            &self.state_dir,
            env_state.as_deref(),
            xdg_state.as_deref(),
            platform_state.as_deref(),
            home.as_deref(),
        )
    }

    /// Where automated work runs.
    pub fn automation_route(&self) -> AutomationRoute {
        match self.automation.auth {
            AutomationAuth::Oauth => AutomationRoute::SameAsOAuth,
            AutomationAuth::ApiKey
                if !self.automation.base_url.is_empty()
                    || !self.automation.api_key_file.as_os_str().is_empty() =>
            {
                AutomationRoute::ApiKey
            }
            AutomationAuth::ApiKey => AutomationRoute::Unconfigured,
        }
    }

    /// The configuration the API-key agent's conductor runs with: the same
    /// profiles and budgets, but its own start/idle policy, no keyring wait
    /// (the keyring holds the OAuth login it must not use), no warm-session
    /// pool (scheduled/automated jobs are one-shot), and `automation.settings`
    /// merged over `agent.settings`.
    pub fn automated_config(&self) -> Self {
        let mut config = self.clone();
        config.agent.warm_start = self.automation.warm_start;
        config.agent.idle_stop_secs = self.automation.idle_stop_secs;
        config.agent.wait_for_keyring = false;
        config.threads.warm_sessions = 0;
        config.threads.network_recovery_timeout_secs = 0.0;
        config.present.allow_silent_completion = false;
        for (key, value) in &self.automation.settings {
            config.agent.settings.insert(key.clone(), value.clone());
        }
        config
    }

    fn validate_projects(&self) -> Result<()> {
        let p = &self.projects;
        let trimmed_dir = p.vault_dir.trim();
        if trimmed_dir.is_empty()
            || trimmed_dir.chars().any(char::is_control)
            || Path::new(trimmed_dir).is_absolute()
            || Path::new(trimmed_dir)
                .components()
                .any(|c| matches!(c, std::path::Component::ParentDir))
        {
            bail!(
                "projects.vault_dir must be a non-empty relative path without `..`, not {:?}",
                p.vault_dir
            );
        }
        if !(1..=MAX_MEMORY_MAX_CHARS).contains(&p.memory_max_chars) {
            bail!(
                "projects.memory_max_chars must be between 1 and {MAX_MEMORY_MAX_CHARS}, not {}",
                p.memory_max_chars
            );
        }
        if p.done_visible_days > 3650 {
            bail!(
                "projects.done_visible_days must be at most 3650, not {}",
                p.done_visible_days
            );
        }
        if !(1..=MAX_MEMORY_MAX_CHARS).contains(&p.index_max_chars) {
            bail!(
                "projects.index_max_chars must be between 1 and {MAX_MEMORY_MAX_CHARS}, not {}",
                p.index_max_chars
            );
        }
        if !(1..=MAX_MEMORY_MAX_CHARS).contains(&p.hub_excerpt_max_chars) {
            bail!(
                "projects.hub_excerpt_max_chars must be between 1 and {MAX_MEMORY_MAX_CHARS}, not {}",
                p.hub_excerpt_max_chars
            );
        }
        Ok(())
    }

    fn validate_caller(&self) -> Result<()> {
        let c = &self.caller;
        if !(1..=32).contains(&c.max_concurrent) {
            bail!(
                "caller.max_concurrent must be between 1 and 32, not {}",
                c.max_concurrent
            );
        }
        if !(1..=256).contains(&c.max_queued) {
            bail!(
                "caller.max_queued must be between 1 and 256, not {}",
                c.max_queued
            );
        }
        if let Some(profile) = c.profile.as_deref()
            && let Err(msg) = self.resolve_profile(Some(profile))
        {
            bail!("caller.profile: {msg}");
        }
        Ok(())
    }

    fn validate_phone_agent(&self) -> Result<()> {
        let p = &self.phone_agent;
        if !(1..=crate::protocol::MAX_PHONE_TASK_WAIT_SECS).contains(&p.max_wait_secs) {
            bail!(
                "phone_agent.max_wait_secs must be between 1 and {}, not {}",
                crate::protocol::MAX_PHONE_TASK_WAIT_SECS,
                p.max_wait_secs
            );
        }
        if !(1..=86_400).contains(&p.warm_ttl_secs) {
            bail!(
                "phone_agent.warm_ttl_secs must be between 1 and 86400, not {}",
                p.warm_ttl_secs
            );
        }
        if !(1..=32).contains(&p.warm_sessions) {
            bail!(
                "phone_agent.warm_sessions must be between 1 and 32, not {}",
                p.warm_sessions
            );
        }
        if let Some(profile) = p.profile.as_deref()
            && let Err(msg) = self.resolve_profile(Some(profile))
        {
            bail!("phone_agent.profile: {msg}");
        }
        Ok(())
    }

    fn validate_coding(&self) -> Result<()> {
        let c = &self.coding;
        if !matches!(c.default_cli.as_str(), "agy" | "claude") {
            bail!(
                "coding.default_cli must be \"agy\" or \"claude\", not {:?}",
                c.default_cli
            );
        }
        if !matches!(c.work_cli.as_str(), "agy" | "claude") {
            bail!(
                "coding.work_cli must be \"agy\" or \"claude\", not {:?}",
                c.work_cli
            );
        }
        if !(1..=32).contains(&c.max_concurrent) {
            bail!(
                "coding.max_concurrent must be between 1 and 32, not {}",
                c.max_concurrent
            );
        }
        for (key, val) in [
            ("coding.claude_bin", c.claude_bin.as_str()),
            ("coding.claude_acp_bin", c.claude_acp_bin.as_str()),
            ("coding.agy_bin", c.agy_bin.as_str()),
            (
                "coding.claude_permission_mode",
                c.claude_permission_mode.as_str(),
            ),
        ] {
            if val.trim().is_empty() || val.chars().any(char::is_control) {
                bail!("{key} must be a non-empty string without control characters");
            }
        }
        if c.claude_bg_wait_ceiling_ms > 600_000 {
            bail!(
                "coding.claude_bg_wait_ceiling_ms must be at most 600000 ms, not {}",
                c.claude_bg_wait_ceiling_ms
            );
        }
        if let Some(model) = &c.agy_model
            && (model.trim().is_empty() || model.chars().any(char::is_control))
        {
            bail!("coding.agy_model must be non-empty without control characters when set");
        }
        if c.sandbox.enabled {
            let daemon_state_dir = self.state_dir().unwrap_or_else(|_| self.state_dir.clone());
            c.sandbox.validate(&daemon_state_dir)?;
        }
        Ok(())
    }

    fn validate_automation(&self) -> Result<()> {
        let automation = &self.automation;
        let idle = automation.idle_stop_secs;
        if !idle.is_finite() || !(0.0..=MAX_SECS).contains(&idle) {
            bail!("automation.idle_stop_secs must be between 0 and {MAX_SECS} seconds, not {idle}");
        }
        let url = automation.base_url.as_str();
        if !url.is_empty()
            && (!(url.starts_with("http://") || url.starts_with("https://"))
                || url.chars().any(|c| c.is_whitespace() || c.is_control()))
        {
            bail!("automation.base_url must be an http:// or https:// URL");
        }
        if !automation.api_key_file.as_os_str().is_empty() && !automation.api_key_file.is_absolute()
        {
            bail!("automation.api_key_file must be an absolute path");
        }
        if automation.fallback_model.chars().any(char::is_control) {
            bail!("automation.fallback_model must not contain control characters");
        }
        if automation.auth == AutomationAuth::Oauth
            && (!url.is_empty() || !automation.api_key_file.as_os_str().is_empty())
        {
            bail!(
                "automation.base_url and automation.api_key_file need automation.auth = \"api_key\""
            );
        }
        Ok(())
    }

    /// Directory where user-saved widget templates and approved distilled
    /// `SKILL.md` skills live (`$HEY_COMPUTER_SKILLS_DIR`, or
    /// `$XDG_CONFIG_HOME/hey-computer/skills` when `state_dir` is not overridden
    /// to a scratch test directory).
    pub fn user_skills_dir(&self) -> Option<PathBuf> {
        if let Some(dir) = std::env::var_os("HEY_COMPUTER_SKILLS_DIR").filter(|d| !d.is_empty()) {
            return Some(PathBuf::from(dir));
        }
        if !self.state_dir.as_os_str().is_empty() {
            // Keep isolated/test configs with an explicit `state_dir` inside
            // `<state_dir>/user-skills` rather than touching `~/.config`.
            return Some(self.state_dir.join("user-skills"));
        }
        let xdg = std::env::var_os("XDG_CONFIG_HOME");
        let home = dirs::home_dir();
        let platform_cfg = dirs::config_dir();
        resolve_config_path_with(
            "skills",
            xdg.as_deref(),
            home.as_deref(),
            platform_cfg.as_deref(),
            cfg!(target_os = "macos"),
        )
    }
}

/// Collapse `.` and `..` components without touching the filesystem.
pub(crate) fn normalize_lexical(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => {
                out.pop();
            }
            other => out.push(other),
        }
    }
    out
}

fn paths_overlap(a: &Path, b: &Path) -> bool {
    a.starts_with(b) || b.starts_with(a)
}

fn is_forbidden_sandbox_root(norm: &Path) -> bool {
    matches!(
        norm.to_str(),
        Some(
            "/" | "/var"
                | "/var/lib"
                | "/etc"
                | "/home"
                | "/root"
                | "/run"
                | "/proc"
                | "/sys"
                | "/dev"
        )
    )
}

fn validate_absolute_clean_path(key: &str, path: &Path) -> Result<()> {
    if path.as_os_str().is_empty() || !path.is_absolute() {
        bail!("{key} must be an absolute path");
    }
    if path
        .components()
        .any(|c| matches!(c, std::path::Component::ParentDir))
    {
        bail!("{key} must not contain `..` path traversal components");
    }
    if let Some(s) = path.to_str()
        && s.chars().any(char::is_control)
    {
        bail!("{key} must not contain control characters");
    }
    Ok(())
}

fn validate_sandbox_hostname(key: &str, host: &str) -> Result<()> {
    let trimmed = host.trim();
    if trimmed.is_empty()
        || trimmed != host
        || trimmed.len() > 253
        || trimmed.starts_with('.')
        || trimmed.ends_with('.')
        || trimmed.starts_with('-')
        || trimmed.ends_with('-')
        || trimmed.contains("..")
        || !trimmed
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-'))
    {
        bail!("{key} contains invalid hostname `{host}`");
    }
    Ok(())
}

fn validate_cgroup_memory_spec(key: &str, raw: &str) -> Result<()> {
    let s = raw.trim();
    if s.is_empty() || s != raw || s.chars().any(char::is_control) {
        bail!("{key} must be a non-empty cgroup memory specification");
    }
    let (num_part, suffix) = match s.as_bytes().last().copied() {
        Some(b'K' | b'M' | b'G' | b'T' | b'k' | b'm' | b'g' | b't' | b'%') => {
            (&s[..s.len() - 1], true)
        }
        _ => (s, false),
    };
    let val: f64 = num_part.parse().with_context(|| {
        format!("{key} must be a positive memory size (e.g. \"3G\"), got `{raw}`")
    })?;
    if !val.is_finite() || val <= 0.0 || (suffix && s.ends_with('%') && val > 100.0) {
        bail!("{key} must be a positive memory size, got `{raw}`");
    }
    Ok(())
}

fn validate_icon_value(key_path: &str, raw: &str) -> Result<()> {
    if raw.is_empty() {
        return Ok(());
    }
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || raw.chars().any(char::is_control)
        || trimmed.chars().count() > MAX_TOOL_ICON_CHARS
    {
        bail!(
            "{key_path} must be empty (to suppress) or 1..={MAX_TOOL_ICON_CHARS} printable characters"
        );
    }
    Ok(())
}

fn is_allowed_mcp_url(url: &str) -> bool {
    if let Some(rest) = url.strip_prefix("https://") {
        return !rest.is_empty() && !rest.starts_with('/');
    }
    for prefix in ["http://127.0.0.1", "http://localhost", "http://[::1]"] {
        if let Some(rest) = url.strip_prefix(prefix) {
            return rest.is_empty() || matches!(rest.as_bytes()[0], b':' | b'/' | b'?' | b'#');
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_round_trip_through_toml() {
        let text = toml::to_string(&Config::default()).unwrap();
        let parsed: Config = toml::from_str(&text).unwrap();
        assert_eq!(parsed.agent.model, "gemini-helium");
        assert_eq!(parsed.automation.fallback_model, "gemini-4-hydrogen");
        assert_eq!(parsed.present.max_chars, 230);
        assert!(parsed.instructions.memory_file.as_os_str().is_empty());
        assert_eq!(
            parsed.instructions.memory_max_chars,
            DEFAULT_MEMORY_MAX_CHARS
        );
        parsed.validate().unwrap();
    }

    #[test]
    fn partial_config_keeps_defaults() {
        let parsed: Config =
            toml::from_str("[agent]\nthought_level = \"medium\"\n[present]\nmax_lines = 6\n")
                .unwrap();
        assert_eq!(parsed.agent.thought_level, "medium");
        assert_eq!(parsed.present.max_lines, 6);
        assert_eq!(parsed.threads.max_concurrent, 4);
        assert_eq!(parsed.threads.max_queued, 32);
        assert_eq!(parsed.threads.warm_sessions, 8);
        assert_eq!(parsed.threads.warm_ttl_secs, 1800.0);
        assert_eq!(parsed.threads.fast_return_secs, 8.0);
        assert_eq!(parsed.threads.question_timeout_secs, 3600.0);
        assert_eq!(parsed.threads.network_recovery_timeout_secs, 1800.0);
        assert_eq!(parsed.threads.narration_max_chars, 240);
        assert_eq!(parsed.permissions.deny[0], "sudo");
        assert!(parsed.instructions.memory_file.as_os_str().is_empty());
        assert_eq!(
            parsed.instructions.memory_max_chars,
            DEFAULT_MEMORY_MAX_CHARS
        );
    }

    #[test]
    fn whole_seconds_and_fractions_both_parse() {
        let parsed: Config = toml::from_str(
            "[threads]\nfast_return_secs = 0.5\n[notifications]\nmax_turn_secs = 30\n",
        )
        .unwrap();
        assert_eq!(parsed.notifications.max_turn_secs, 30.0);
        assert_eq!(
            secs(parsed.threads.fast_return_secs).unwrap().as_millis(),
            500
        );
        assert_eq!(secs(0.0), None);
    }

    #[test]
    fn unknown_keys_are_errors() {
        assert!(toml::from_str::<Config>("[agent]\nmodle = \"x\"\n").is_err());
        assert!(toml::from_str::<Config>("colour = 1\n").is_err());
        assert!(toml::from_str::<Config>("[conversation]\nfollow_up_secs = 60\n").is_err());
        assert!(toml::from_str::<Config>("[tasks]\nmax_concurrent = 2\n").is_err());
        assert!(toml::from_str::<Config>("[routing]\nauto_background = true\n").is_err());
        assert!(
            toml::from_str::<Config>("[messenger]\nself_chat_lane = \"background\"\n").is_err()
        );
        assert!(toml::from_str::<Config>("[threads]\nunknown_key = true\n").is_err());
    }

    #[test]
    fn free_form_agent_settings_are_kept() {
        let parsed: Config =
            toml::from_str("[agent.settings]\nshowTips = false\n[agent.settings.permissions]\nallow = [\"read_url(example.com)\"]\n")
                .unwrap();
        assert_eq!(
            parsed.agent.settings["showTips"],
            toml::Value::Boolean(false)
        );
    }

    #[test]
    fn nonsense_values_are_refused() {
        let mut config = Config::default();
        config.agent.command.clear();
        assert!(config.validate().is_err());

        let mut config = Config::default();
        config.instructions.vault = PathBuf::from("Notes");
        assert!(config.validate().is_err());
    }

    #[test]
    fn durations_beyond_a_year_are_refused() {
        // 1e19 s does not fit a Duration added to an Instant; it panicked the
        // conductor after passing validation.
        let mut config = Config::default();
        config.agent.idle_stop_secs = 1e19;
        assert!(config.validate().is_err());

        let mut config = Config::default();
        config.threads.warm_ttl_secs = 1e19;
        assert!(config.validate().is_err());

        let mut config = Config::default();
        config.threads.question_timeout_secs = 1e19;
        assert!(config.validate().is_err());

        let mut config = Config::default();
        config.threads.network_recovery_timeout_secs = 1e19;
        assert!(config.validate().is_err());

        let mut config = Config::default();
        config.agent.restart_delay_secs = 61.0;
        assert!(config.validate().is_err());

        let mut config = Config::default();
        config.agent.idle_stop_secs = MAX_SECS;
        config.threads.warm_ttl_secs = MAX_SECS;
        config.threads.question_timeout_secs = MAX_SECS;
        config.threads.network_recovery_timeout_secs = MAX_SECS;
        config.agent.restart_delay_secs = 60.0;
        config.validate().unwrap();
    }

    #[test]
    fn memory_config_is_validated() {
        let mut config = Config::default();
        config.instructions.memory_file = PathBuf::from("memory.md");
        assert!(config.validate().is_err());

        let mut config = Config::default();
        config.instructions.memory_max_chars = 0;
        assert!(config.validate().is_err());

        let mut config = Config::default();
        config.instructions.memory_max_chars = MAX_MEMORY_MAX_CHARS + 1;
        assert!(config.validate().is_err());

        for bad in [
            "/tmp/vault/memory.md",
            "/tmp/vault/sub/memory.md",
            "/tmp/other/../vault/memory.md",
        ] {
            let mut config = Config::default();
            config.instructions.vault = PathBuf::from("/tmp/vault");
            config.instructions.memory_file = PathBuf::from(bad);
            assert!(config.validate().is_err(), "{bad} should be refused");
        }

        for good in ["/tmp/vault-memory.md", "/tmp/config/memory.md"] {
            let mut config = Config::default();
            config.instructions.vault = PathBuf::from("/tmp/vault");
            config.instructions.memory_file = PathBuf::from(good);
            config.validate().unwrap();
        }
    }

    #[test]
    fn context_config_parses_partially() {
        let default = Config::default();
        assert!(!default.context.time);
        assert!(!default.context.desktop);
        assert!(!default.context.browser);
        assert!(!default.context.is_enabled());

        let parsed: Config = toml::from_str("[context]\ntime = true\n").unwrap();
        assert!(parsed.context.time);
        assert!(!parsed.context.desktop);
        assert!(!parsed.context.browser);
        assert!(parsed.context.is_enabled());
        parsed.validate().unwrap();

        let browser_only: Config = toml::from_str("[context]\nbrowser = true\n").unwrap();
        assert!(!browser_only.context.time);
        assert!(!browser_only.context.desktop);
        assert!(browser_only.context.browser);
        assert!(browser_only.context.is_enabled());
        browser_only.validate().unwrap();
    }

    #[test]
    fn clipboard_config_defaults_and_validates() {
        let default = Config::default();
        #[cfg(target_os = "macos")]
        assert_eq!(default.present.clipboard, vec!["pbcopy"]);
        #[cfg(not(target_os = "macos"))]
        assert_eq!(default.present.clipboard, vec!["wl-copy"]);
        default.validate().unwrap();

        let mut empty = Config::default();
        empty.present.clipboard.clear();
        empty.validate().unwrap();

        let mut blank = Config::default();
        blank.present.clipboard = vec![String::new()];
        assert!(blank.validate().is_err());
    }

    #[test]
    fn profiles_parse_validate_and_resolve() {
        let parsed: Config = toml::from_str(
            r#"
            [agent]
            model = "fast-model"
            thought_level = "low"

            [profiles.deep]
            model = "deep-model"
            thought_level = "high"
            thinking_label = "Pondering Hard…"

            [profiles.quick]
            thought_level = "low"
            "#,
        )
        .unwrap();
        parsed.validate().unwrap();

        let base = parsed.resolve_profile(None).unwrap();
        assert_eq!(base.name, None);
        assert_eq!(base.model, "fast-model");
        assert_eq!(base.thought_level, "low");

        assert_eq!(parsed.resolve_profile(Some("default")).unwrap(), base);

        let deep = parsed.resolve_profile(Some("deep")).unwrap();
        assert_eq!(deep.name.as_deref(), Some("deep"));
        assert_eq!(deep.model, "deep-model");
        assert_eq!(deep.thought_level, "high");
        assert_eq!(deep.thinking_label.as_deref(), Some("Pondering Hard…"));

        let quick = parsed.resolve_profile(Some("quick")).unwrap();
        assert_eq!(quick.model, "fast-model");
        assert_eq!(quick.thinking_label, None);

        let err = parsed.resolve_profile(Some("missing")).unwrap_err();
        assert!(err.contains("unknown profile `missing`"), "{err}");
        assert!(err.contains("deep"), "{err}");

        // Reserved "default", bad characters, bad labels, and relative OAuth paths are rejected.
        for bad in [
            "[profiles.default]\nthought_level = \"high\"\n",
            "[profiles.\"bad name\"]\nthought_level = \"high\"\n",
            "[profiles.deep]\nthinking_label = \"   \"\n",
            "[profiles.deep]\nthinking_label = \"line1\\nline2\"\n",
            "[agent]\nmcp_oauth_tokens_file = \"relative/tokens.json\"\n",
            "[scheduler]\nmin_interval_secs = 0\n",
            "[scheduler]\nscript_timeout_secs = -1\n",
            "[scheduler]\nmax_jobs = 0\n",
            "[routing]\nenabled = true\nfast_profile = \"missing\"\ndeep_profile = \"default\"\n",
            "[routing]\nenabled = true\nfast_profile = \"default\"\ndeep_profile = \"missing\"\n",
            "[routing]\ntriage_timeout_secs = 0\n",
        ] {
            let cfg: Config = toml::from_str(bad).unwrap();
            assert!(cfg.validate().is_err(), "{bad} should fail validation");
        }
    }

    #[test]
    fn scheduler_and_routing_defaults_and_validation() {
        let cfg = Config::default();
        assert!(cfg.scheduler.enabled);
        assert_eq!(cfg.scheduler.min_interval_secs, 60.0);
        assert_eq!(cfg.scheduler.script_timeout_secs, 30.0);
        assert_eq!(cfg.scheduler.max_jobs, 128);
        assert!(!cfg.routing.enabled);
        assert_eq!(cfg.routing.fast_profile, "default");
        assert_eq!(cfg.routing.deep_profile, "deep");
        assert_eq!(cfg.routing.triage_timeout_secs, 8.0);
        assert_eq!(cfg.notifications.triage_timeout_secs, 10.0);
        cfg.validate().unwrap();

        let parsed: Config = toml::from_str(
            r#"
            [profiles.fast]
            thought_level = "low"
            [profiles.deep]
            thought_level = "high"
            [routing]
            enabled = true
            fast_profile = "fast"
            deep_profile = "deep"
            triage_timeout_secs = 3.5
            [scheduler]
            enabled = true
            min_interval_secs = 30
            script_timeout_secs = 15
            max_jobs = 64
            "#,
        )
        .unwrap();
        parsed.validate().unwrap();

        for ok_url in [
            "https://mcp.example.com/mcp",
            "http://localhost",
            "http://localhost:8080/mcp",
            "http://127.0.0.1:3000",
            "http://[::1]:9000/sse",
        ] {
            let cfg: Config = toml::from_str(&format!("[mcp.t]\nurl = {ok_url:?}\n")).unwrap();
            cfg.validate().unwrap_or_else(|e| panic!("{ok_url}: {e}"));
        }
        for bad_url in [
            "http://localhost.evil.example/mcp",
            "http://127.0.0.1.nip.io/mcp",
            "http://localhost@evil.example/mcp",
            "https://",
            "http://example.com/mcp",
        ] {
            let cfg: Config = toml::from_str(&format!("[mcp.t]\nurl = {bad_url:?}\n")).unwrap();
            assert!(cfg.validate().is_err(), "{bad_url} should be rejected");
        }
    }

    #[test]
    fn speak_reply_command_and_reserved_mcp_ui_validate() {
        let cfg = Config::default();
        assert!(!cfg.present.speak.enabled);
        assert!(cfg.present.speak.voice_only);
        assert_eq!(cfg.present.speak.media_duck, MediaDuck::None);
        cfg.validate().unwrap();

        let parsed: Config = toml::from_str(
            r#"
            [present]
            reply_command = ["rofi-ask", "--reply-to", "{id}"]
            [present.speak]
            enabled = true
            voice_only = true
            command_en = ["piper-speak", "en"]
            command_de = ["piper-speak", "de"]
            earcon_start = ["pw-play", "/tmp/start.oga"]
            media_duck = "pause"
            "#,
        )
        .unwrap();
        parsed.validate().unwrap();
        assert_eq!(parsed.present.speak.media_duck, MediaDuck::Pause);

        for bad in [
            "[mcp.mcp-ui]\ncommand = \"/bin/true\"\n",
            "[present]\nreply_command = [\"\"]\n",
            "[present.speak]\ncommand = [\"\"]\n",
            "[present.speak]\nearcon_cancel = [\"\"]\n",
        ] {
            let cfg: Config = toml::from_str(bad).unwrap();
            assert!(cfg.validate().is_err(), "{bad} should fail validation");
        }
    }

    #[test]
    fn automation_routes_fail_closed_and_validates() {
        let cfg = Config::default();
        assert_eq!(cfg.automation.auth, AutomationAuth::ApiKey);
        assert_eq!(cfg.automation_route(), AutomationRoute::Unconfigured);

        let parsed: Config = toml::from_str(
            "[automation]\nbase_url = \"http://127.0.0.1:8765\"\nwarm_start = true\nidle_stop_secs = 60\n\
             [automation.settings]\nshowTips = true\n[agent]\nwait_for_keyring = true\nwarm_start = true\n",
        )
        .unwrap();
        parsed.validate().unwrap();
        assert_eq!(parsed.automation_route(), AutomationRoute::ApiKey);
        let automated = parsed.automated_config();
        assert!(automated.agent.warm_start);
        assert_eq!(automated.agent.idle_stop_secs, 60.0);
        // The keyring holds the OAuth login, which the API-key agent must not wait for.
        assert!(!automated.agent.wait_for_keyring);
        // Automated turns are one-shot and never retain a warm session pool.
        assert_eq!(automated.threads.warm_sessions, 0);
        assert_eq!(
            automated.agent.settings["showTips"],
            toml::Value::Boolean(true)
        );

        let oauth: Config = toml::from_str("[automation]\nauth = \"oauth\"\n").unwrap();
        oauth.validate().unwrap();
        assert_eq!(oauth.automation_route(), AutomationRoute::SameAsOAuth);

        for (text, needle) in [
            (
                "[automation]\nbase_url = \"127.0.0.1:8765\"\n",
                "automation.base_url",
            ),
            (
                "[automation]\napi_key_file = \"key\"\n",
                "automation.api_key_file",
            ),
            (
                "[automation]\nidle_stop_secs = -1\n",
                "automation.idle_stop_secs",
            ),
            (
                "[automation]\nauth = \"oauth\"\nbase_url = \"http://127.0.0.1:1\"\n",
                "need automation.auth",
            ),
            (
                "[automation]\nfallback_model = \"bad\\nmodel\"\n",
                "automation.fallback_model",
            ),
        ] {
            let cfg: Config = toml::from_str(text).unwrap();
            let err = format!("{:#}", cfg.validate().unwrap_err());
            assert!(err.contains(needle), "{text}: {err}");
        }
        assert!(toml::from_str::<Config>("[automation]\napi_key = \"x\"\n").is_err());
    }

    #[test]
    fn keyring_wait_and_tool_icons_defaults_and_validation() {
        let cfg = Config::default();
        assert!(!cfg.agent.wait_for_keyring);
        assert!(!cfg.present.tool_icons.enabled);
        assert_eq!(cfg.present.tool_icons.max_icons, 8);
        assert!(cfg.present.tool_icons.kinds.is_empty());
        assert!(cfg.present.tool_icons.commands.is_empty());
        cfg.validate().unwrap();

        let parsed: Config = toml::from_str(
            r#"
            [agent]
            wait_for_keyring = true

            [mcp.slack]
            command = "/bin/true"
            icon = "\ue8a4"

            [mcp.google-workspace]
            command = "/bin/true"
            icon = ""
            [mcp.google-workspace.tool_icons]
            "*gmail*" = "\uf42f"
            "exact_tool" = ""

            [present.tool_icons]
            enabled = true
            max_icons = 12
            [present.tool_icons.kinds]
            fetch = "\U000f059f"
            read = ""
            [present.tool_icons.commands]
            gh = "\ue709"
            openhue = ""
            "#,
        )
        .unwrap();
        assert!(parsed.agent.wait_for_keyring);
        assert!(parsed.present.tool_icons.enabled);
        assert_eq!(parsed.present.tool_icons.max_icons, 12);
        parsed.validate().unwrap();

        for bad in [
            "[present.tool_icons]\nmax_icons = 0\n",
            "[present.tool_icons]\nmax_icons = 17\n",
            "[present.tool_icons.kinds]\nbogus = \"x\"\n",
            "[present.tool_icons.kinds]\nread = \"a\\nb\"\n",
            "[present.tool_icons.kinds]\nread = \"   \"\n",
            "[present.tool_icons.kinds]\nread = \"12345678901234567\"\n",
            "[present.tool_icons.commands]\n\"/usr/bin/gh\" = \"x\"\n",
            "[present.tool_icons.commands]\n\"gh pr\" = \"x\"\n",
            "[mcp.s]\ncommand = \"/bin/true\"\nicon = \"a\\nb\"\n",
            "[mcp.s]\ncommand = \"/bin/true\"\n[mcp.s.tool_icons]\n\"   \" = \"x\"\n",
            "[mcp.s]\ncommand = \"/bin/true\"\n[mcp.s.tool_icons]\n\"*a*\" = \"12345678901234567\"\n",
        ] {
            let cfg: Config = toml::from_str(bad).unwrap();
            assert!(cfg.validate().is_err(), "{bad} should fail validation");
        }
    }

    #[test]
    fn notifications_and_messenger_config_defaults_and_validation() {
        let cfg = Config::default();
        assert!(!cfg.notifications.enabled);
        assert_eq!(cfg.notifications.max_hold_secs, 60.0);
        assert!(!cfg.messenger.enabled);
        assert!(cfg.messenger.prefer_over_notifications);
        assert!(cfg.messenger.self_chat_enabled);
        assert_eq!(cfg.messenger.cooldown_secs, 60.0);
        cfg.validate().unwrap();

        let parsed: Config = toml::from_str(
            r#"
            [profiles.fast]
            thought_level = "low"

            [notifications]
            enabled = true
            profile = "fast"
            max_hold_secs = 60
            max_turn_secs = 45
            draft_ttl_secs = 43200
            quiet_start = "22:00"
            quiet_end = "08:00"
            senders_file = "/tmp/senders.json"
            workday_file = "/tmp/workday.json"

            [notifications.apps.signal]
            match_apps = ["signal"]
            allow_senders = ["Alice"]

            [messenger]
            enabled = true
            socket = "/run/user/1000/hey-computer-bridge.sock"
            draft_profile = "fast"
            prefer_over_notifications = true
            self_chat_enabled = true
            self_chat_profile = "fast"
            cooldown_secs = 30
            quiet_start = "23:00"
            quiet_end = "07:00"
            "#,
        )
        .unwrap();
        parsed.validate().unwrap();

        for bad in [
            "[notifications]\nmax_hold_secs = 0.5\n",
            "[notifications]\nmax_hold_secs = 301\n",
            "[notifications]\nprofile = \"missing\"\n",
            "[notifications]\nsenders_file = \"relative.json\"\n",
            "[notifications]\nworkday_file = \"relative.json\"\n",
            "[instructions]\nvault = \"/tmp/v\"\n[notifications]\nsenders_file = \"/tmp/v/senders.json\"\n",
            "[instructions]\nvault = \"/tmp/v\"\n[notifications]\nworkday_file = \"/tmp/v/workday.json\"\n",
            "[messenger]\nsocket = \"relative.sock\"\n",
            "[messenger]\ncooldown_secs = -1\n",
            "[messenger]\nquiet_start = \"22:00\"\n",
            "[messenger]\nquiet_start = \"25:00\"\nquiet_end = \"08:00\"\n",
            "[messenger]\ndraft_profile = \"missing\"\n",
            "[messenger]\nself_chat_profile = \"missing\"\n",
        ] {
            let cfg: Config = toml::from_str(bad).unwrap();
            assert!(cfg.validate().is_err(), "{bad} should fail validation");
        }
    }

    #[test]
    fn mcp_oauth_config_validates() {
        for good in [
            "[mcp.obs]\nurl = \"https://obs.example.test/mcp\"\n[mcp.obs.oauth]\nclient_id = \"mcp-cli\"\n",
            "[mcp.obs]\nurl = \"https://obs.example.test/mcp\"\n[mcp.obs.oauth]\nclient_id = \"mcp-cli\"\nclient_secret_file = \"/run/secrets/obs\"\n",
        ] {
            let cfg: Config = toml::from_str(good).unwrap();
            cfg.validate().unwrap_or_else(|e| panic!("{good}: {e:#}"));
        }

        for bad in [
            "[mcp.local]\ncommand = \"/bin/true\"\n[mcp.local.oauth]\nclient_id = \"mcp-cli\"\n",
            "[mcp.obs]\nurl = \"https://obs.example.test/mcp\"\n[mcp.obs.oauth]\nclient_id = \"\"\n",
            "[mcp.obs]\nurl = \"https://obs.example.test/mcp\"\n[mcp.obs.oauth]\nclient_id = \"mcp-cli\"\nclient_secret = \"inline\"\nclient_secret_file = \"/run/secrets/obs\"\n",
            "[mcp.obs]\nurl = \"https://obs.example.test/mcp\"\n[mcp.obs.oauth]\nclient_id = \"mcp-cli\"\nclient_secret_file = \"relative/secret\"\n",
        ] {
            let cfg: Config = toml::from_str(bad).unwrap();
            assert!(cfg.validate().is_err(), "{bad} should fail validation");
        }
    }

    #[test]
    fn projects_caller_and_coding_config_defaults_and_validation() {
        let cfg = Config::default();
        cfg.validate().unwrap();
        assert!(cfg.projects.enabled);
        assert_eq!(cfg.projects.vault_dir, "Projects");
        assert_eq!(cfg.projects.memory_max_chars, 6_000);
        assert_eq!(cfg.projects.done_visible_days, 30);
        assert_eq!(cfg.projects.index_max_chars, 1_800);
        assert_eq!(cfg.projects.hub_excerpt_max_chars, 2_500);
        assert_eq!(cfg.caller.max_concurrent, 4);
        assert_eq!(cfg.caller.max_queued, 32);
        assert_eq!(cfg.caller.profile, None);
        assert_eq!(cfg.default_caller_profile(), None);
        assert_eq!(cfg.coding.default_cli, "agy");
        assert_eq!(cfg.coding.work_cli, "claude");
        assert_eq!(cfg.coding.max_concurrent, 4);
        assert_eq!(cfg.coding.claude_bin, "claude");
        assert_eq!(cfg.coding.claude_acp_bin, "claude-agent-acp");
        assert_eq!(cfg.coding.agy_bin, "agy");
        assert_eq!(cfg.coding.claude_permission_mode, "auto");
        assert!(cfg.coding.claude_chrome);
        assert!(cfg.coding.direnv);
        assert_eq!(cfg.coding.claude_bg_wait_ceiling_ms, 5_000);
        assert_eq!(cfg.coding.agy_model, None);

        let with_fast: Config = toml::from_str(
            r#"
            [profiles.fast]
            thought_level = "low"
            [projects]
            vault_dir = "Areas/Projects"
            memory_max_chars = 8000
            done_visible_days = 0
            [caller]
            max_concurrent = 6
            max_queued = 64
            [coding]
            default_cli = "claude"
            work_cli = "agy"
            max_concurrent = 2
            claude_acp_bin = "/usr/local/bin/claude-agent-acp"
            claude_chrome = false
            direnv = false
            agy_model = "gemini-4-neon"
            "#,
        )
        .unwrap();
        with_fast.validate().unwrap();
        assert_eq!(with_fast.default_caller_profile(), Some("fast"));
        assert_eq!(
            with_fast.coding.claude_acp_bin,
            "/usr/local/bin/claude-agent-acp"
        );
        assert!(!with_fast.coding.claude_chrome);
        assert!(!with_fast.coding.direnv);

        // Unknown fields are rejected by `deny_unknown_fields`.
        for unknown in [
            "[projects]\nunknown_key = true\n",
            "[caller]\nunknown_key = true\n",
            "[coding]\nunknown_key = true\n",
        ] {
            assert!(
                toml::from_str::<Config>(unknown).is_err(),
                "{unknown} should reject unknown fields"
            );
        }

        for bad in [
            "[projects]\nvault_dir = \"\"\n",
            "[projects]\nvault_dir = \"/abs/path\"\n",
            "[projects]\nvault_dir = \"../escape\"\n",
            "[projects]\nmemory_max_chars = 0\n",
            "[projects]\nmemory_max_chars = 32769\n",
            "[projects]\nindex_max_chars = 0\n",
            "[projects]\nhub_excerpt_max_chars = 0\n",
            "[caller]\nmax_concurrent = 0\n",
            "[caller]\nmax_queued = 0\n",
            "[caller]\nprofile = \"nonexistent\"\n",
            "[coding]\ndefault_cli = \"codex\"\n",
            "[coding]\nwork_cli = \"vim\"\n",
            "[coding]\nmax_concurrent = 0\n",
            "[coding]\nclaude_bin = \"\"\n",
            "[coding]\nclaude_acp_bin = \"\"\n",
            "[coding]\nclaude_acp_bin = \"   \"\n",
            "[coding]\nagy_bin = \"   \"\n",
            "[coding]\nclaude_permission_mode = \"\"\n",
            "[coding]\nagy_model = \"\"\n",
        ] {
            let cfg: Config = toml::from_str(bad).unwrap();
            assert!(cfg.validate().is_err(), "{bad} should fail validation");
        }
    }

    #[test]
    fn threads_config_defaults_validation_and_reserved_mcp_name() {
        let cfg = Config::default();
        assert_eq!(cfg.threads.max_concurrent, 4);
        assert_eq!(cfg.threads.max_queued, 32);
        assert_eq!(cfg.threads.warm_sessions, 8);
        assert_eq!(cfg.threads.warm_ttl_secs, 1800.0);
        assert_eq!(cfg.threads.fast_return_secs, 8.0);
        assert_eq!(cfg.threads.question_timeout_secs, 3600.0);
        assert_eq!(cfg.threads.network_recovery_timeout_secs, 1800.0);
        assert_eq!(
            cfg.automated_config().threads.network_recovery_timeout_secs,
            0.0
        );
        assert_eq!(cfg.threads.narration_max_chars, 240);
        cfg.validate().unwrap();

        let parsed: Config = toml::from_str(
            r#"
            [threads]
            max_concurrent = 8
            max_queued = 256
            warm_sessions = 0
            warm_ttl_secs = 0
            fast_return_secs = 60
            question_timeout_secs = 0
            network_recovery_timeout_secs = 0
            narration_max_chars = 1000
            "#,
        )
        .unwrap();
        parsed.validate().unwrap();
        assert_eq!(parsed.threads.max_concurrent, 8);
        assert_eq!(parsed.threads.warm_sessions, 0);
        assert_eq!(parsed.threads.fast_return_secs, 60.0);
        assert_eq!(parsed.threads.network_recovery_timeout_secs, 0.0);
        assert_eq!(parsed.threads.narration_max_chars, 1000);

        for bad in [
            "[mcp.threads]\ncommand = \"/bin/true\"\n",
            "[mcp.Threads]\ncommand = \"/bin/true\"\n",
            "[threads]\nmax_concurrent = 0\n",
            "[threads]\nmax_concurrent = 9\n",
            "[threads]\nmax_queued = 0\n",
            "[threads]\nmax_queued = 257\n",
            "[threads]\nwarm_sessions = 33\n",
            "[threads]\nwarm_ttl_secs = -1\n",
            "[threads]\nfast_return_secs = -0.1\n",
            "[threads]\nfast_return_secs = 60.1\n",
            "[threads]\nquestion_timeout_secs = -1\n",
            "[threads]\nnetwork_recovery_timeout_secs = -1\n",
            "[threads]\nnarration_max_chars = 1001\n",
        ] {
            let cfg: Config = toml::from_str(bad).unwrap();
            assert!(cfg.validate().is_err(), "{bad} should fail validation");
        }
    }

    #[test]
    fn present_allow_silent_completion_defaults_true_parses_false_and_disables_in_automated() {
        let cfg = Config::default();
        assert!(cfg.present.allow_silent_completion);
        assert!(!cfg.automated_config().present.allow_silent_completion);

        let parsed: Config = toml::from_str(
            r#"
            [present]
            allow_silent_completion = false
            "#,
        )
        .unwrap();
        parsed.validate().unwrap();
        assert!(!parsed.present.allow_silent_completion);
    }

    #[test]
    fn present_remarkable_defaults_roundtrip_and_validation() {
        let cfg = Config::default();
        assert!(cfg.present.remarkable_command.is_empty());
        assert_eq!(cfg.present.remarkable_dir, DEFAULT_REMARKABLE_DIR);
        cfg.validate().unwrap();

        let parsed: Config = toml::from_str(
            r#"
            [present]
            remarkable_command = ["remarkable-ctl", "send-url", "--dir", "{dir}", "{url}"]
            remarkable_dir = "/Reading/Weekend"
            "#,
        )
        .unwrap();
        parsed.validate().unwrap();
        assert_eq!(
            parsed.present.remarkable_command,
            vec!["remarkable-ctl", "send-url", "--dir", "{dir}", "{url}"]
        );
        assert_eq!(parsed.present.remarkable_dir, "/Reading/Weekend");

        let serialized = toml::to_string(&parsed).unwrap();
        let reparsed: Config = toml::from_str(&serialized).unwrap();
        assert_eq!(
            reparsed.present.remarkable_command,
            parsed.present.remarkable_command
        );
        assert_eq!(reparsed.present.remarkable_dir, "/Reading/Weekend");

        for bad in [
            "[present]\nremarkable_command = [\"\"]\n",
            "[present]\nremarkable_command = [\"   \"]\n",
            "[present]\nremarkable_dir = \"/Reading/Bad\\nDir\"\n",
        ] {
            let cfg: Config = toml::from_str(bad).unwrap();
            assert!(cfg.validate().is_err(), "{bad} should fail validation");
        }
    }

    #[test]
    fn server_config_defaults_and_fail_closed_validation() {
        let cfg = Config::default();
        assert!(!cfg.server.enabled);
        assert_eq!(cfg.server.cert_validity_days, 90);
        assert_eq!(cfg.server.enrollment_ttl_secs, 600);
        assert_eq!(cfg.server.session_ttl_secs, 86_400);
        assert_eq!(cfg.server.step_up_ttl_secs, 300);
        assert!(cfg.server.cookie_secure);
        cfg.validate().unwrap();

        let valid_proxy: Config = toml::from_str(
            r#"
            [server]
            enabled = true
            api_listen = "127.0.0.1:8443"
            dashboard_listen = "127.0.0.1:8444"
            trust_proxy_mtls_headers = true
            rp_id = "hc.example.com"
            rp_origin = "https://hc.example.com"
            "#,
        )
        .unwrap();
        valid_proxy.validate().unwrap();

        let valid_local_http: Config = toml::from_str(
            r#"
            [server]
            enabled = true
            dashboard_listen = "127.0.0.1:8444"
            rp_id = "localhost"
            rp_origin = "http://localhost:8444"
            cookie_secure = false
            "#,
        )
        .unwrap();
        valid_local_http.validate().unwrap();

        for bad in [
            "[server]\nenabled = true\n",
            "[server]\nenabled = true\napi_listen = \"127.0.0.1:8443\"\n",
            "[server]\nenabled = true\napi_listen = \"0.0.0.0:8443\"\ntrust_proxy_mtls_headers = true\n",
            "[server]\nenabled = true\napi_listen = \"127.0.0.1:8443\"\napi_tls_cert = \"/tmp/a.crt\"\ntrust_proxy_mtls_headers = true\n",
            "[server]\nenabled = true\ndashboard_listen = \"0.0.0.0:8444\"\nrp_id = \"hc.example.com\"\nrp_origin = \"https://hc.example.com\"\n",
            "[server]\nenabled = true\ndashboard_listen = \"127.0.0.1:8444\"\nrp_id = \"hc.example.com\"\nrp_origin = \"http://hc.example.com\"\n",
            "[server]\nenabled = true\ndashboard_listen = \"127.0.0.1:8444\"\nrp_origin = \"https://hc.example.com\"\n",
            "[server]\nenabled = true\napi_listen = \"127.0.0.1:8443\"\ntrust_proxy_mtls_headers = true\ncert_validity_days = 0\n",
            "[server]\nenabled = true\napi_listen = \"127.0.0.1:8443\"\ntrust_proxy_mtls_headers = true\nenrollment_ttl_secs = 10\n",
            "[server]\nenabled = true\napi_listen = \"127.0.0.1:8443\"\ntrust_proxy_mtls_headers = true\nsession_ttl_secs = 60\n",
            "[server]\nenabled = true\napi_listen = \"127.0.0.1:8443\"\ntrust_proxy_mtls_headers = true\nstep_up_ttl_secs = 9999\n",
            "[server]\nenabled = true\napi_listen = \"127.0.0.1:8443\"\ntrust_proxy_mtls_headers = true\nauth_rate_limit_per_min = 0\n",
        ] {
            let cfg: Config = toml::from_str(bad).unwrap();
            assert!(cfg.validate().is_err(), "{bad} should fail validation");
        }
    }

    #[test]
    fn client_config_defaults_roundtrip_and_url_validation() {
        let cfg = Config::default();
        assert!(cfg.client.api_url.is_empty());
        assert!(cfg.client.dashboard_url.is_empty());
        assert!(cfg.client.prefer_local_socket);
        cfg.validate().unwrap();

        let parsed: Config = toml::from_str(
            r#"
            [client]
            api_url = "https://api.hc.example.com"
            dashboard_url = "https://hc.example.com"
            prefer_local_socket = false
            host_name = "laptop"
            location = "office"
            "#,
        )
        .unwrap();
        parsed.validate().unwrap();
        assert!(!parsed.client.prefer_local_socket);
        let serialized = toml::to_string(&parsed).unwrap();
        let reparsed: Config = toml::from_str(&serialized).unwrap();
        assert_eq!(reparsed.client, parsed.client);

        let local_http: Config = toml::from_str(
            r#"
            [client]
            api_url = "http://127.0.0.1:8443"
            dashboard_url = "http://localhost:8444"
            "#,
        )
        .unwrap();
        local_http.validate().unwrap();

        for bad in [
            "[client]\napi_url = \"http://api.hc.example.com\"\n",
            "[client]\ndashboard_url = \"ftp://hc.example.com\"\n",
            "[client]\napi_url = \"not a url\"\n",
        ] {
            let cfg: Config = toml::from_str(bad).unwrap();
            assert!(cfg.validate().is_err(), "{bad} should fail validation");
        }
    }

    #[test]
    fn node_config_defaults_round_trip_and_validation() {
        assert_eq!(INTERNAL_HOSTS_MCP_SERVER, "hosts");

        let defaults = Config::default();
        defaults.validate().unwrap();
        assert!(!defaults.node.enabled);
        assert!(defaults.node.socket.as_os_str().is_empty());
        assert_eq!(defaults.node.heartbeat_secs, 15);
        assert_eq!(defaults.node.cert_renew_before_days, 14);
        assert!(defaults.node.allow_exec);
        assert_eq!(defaults.node.exec_timeout_secs, 60);
        assert_eq!(defaults.node.exec_max_output_bytes, 262_144);
        assert!(defaults.node.location_tag.is_empty());
        assert_eq!(defaults.node.reconnect_base_ms, 500);
        assert_eq!(defaults.node.reconnect_max_ms, 30_000);
        assert!(defaults.node.capabilities.exec);
        assert!(defaults.node.capabilities.present);
        let default_caps = defaults.node.capabilities.to_wire(true);
        assert!(default_caps.file_read && default_caps.file_write);
        assert!(!default_caps.agent && !defaults.node.agent.enabled);

        let parsed: Config = toml::from_str(
            r#"
            [node]
            enabled = true
            socket = "/tmp/node.sock"
            heartbeat_secs = 30
            cert_renew_before_days = 7
            allow_exec = false
            exec_timeout_secs = 120
            exec_max_output_bytes = 65536
            location_tag = "studio"
            presence_cmd = ["echo", "{}"]
            reconnect_base_ms = 250
            reconnect_max_ms = 10000

            [node.capabilities]
            exec = true
            tts = false

            [node.agent]
            enabled = true
            skills = ["/nix/store/skills"]
            warm_sessions = 2
            warm_ttl_secs = 60
            idle_timeout_secs = 120
            max_concurrent = 1
            max_turn_secs = 30
            "#,
        )
        .unwrap();
        parsed.validate().unwrap();
        assert!(
            !parsed
                .node
                .capabilities
                .to_wire(parsed.node.allow_exec)
                .exec
        );
        assert!(!parsed.node.capabilities.to_wire(parsed.node.allow_exec).tts);
        // File access goes with `allow_exec`.
        let no_exec_caps = parsed.node.capabilities.to_wire(parsed.node.allow_exec);
        assert!(!no_exec_caps.file_read);
        assert!(!no_exec_caps.file_write);
        // These take no command.
        assert!(no_exec_caps.play_album && no_exec_caps.lights);
        let serialized = toml::to_string(&parsed).unwrap();
        let reparsed: Config = toml::from_str(&serialized).unwrap();
        assert_eq!(reparsed.node, parsed.node);

        for bad in [
            "[node]\nheartbeat_secs = 4\n",
            "[node]\nheartbeat_secs = 301\n",
            "[node]\ncert_renew_before_days = 0\n",
            "[node]\ncert_renew_before_days = 61\n",
            "[node]\nexec_timeout_secs = 0\n",
            "[node]\nexec_timeout_secs = 601\n",
            "[node]\nexec_max_output_bytes = 4095\n",
            "[node]\nexec_max_output_bytes = 4194305\n",
            "[node]\nreconnect_base_ms = 0\n",
            "[node]\nreconnect_base_ms = 1000\nreconnect_max_ms = 500\n",
            "[node.agent]\nskills = [\"skills\"]\n",
            "[node.agent]\nwarm_sessions = 0\n",
            "[node.agent]\nwarm_sessions = 65\n",
            "[node.agent]\nwarm_ttl_secs = 0\n",
            "[node.agent]\nidle_timeout_secs = 86401\n",
            "[node.agent]\nmax_concurrent = 0\n",
            "[node.agent]\nmax_concurrent = 17\n",
            "[node.agent]\nmax_turn_secs = 0\n",
            "[node.agent]\nmax_turn_secs = 86401\n",
        ] {
            let cfg: Config = toml::from_str(bad).unwrap();
            assert!(cfg.validate().is_err(), "{bad} should fail validation");
        }

        let reserved_mcp: Config = toml::from_str(
            r#"
            [mcp.hosts]
            command = "echo"
            "#,
        )
        .unwrap();
        assert!(reserved_mcp.validate().is_err());
    }

    #[test]
    fn coding_sandbox_and_routing_config_validation() {
        let defaults = SandboxConfig::default();
        assert!(!defaults.enabled);
        assert_eq!(defaults.backend, SandboxBackendKind::RunnerSocket);
        assert_eq!(defaults.max_concurrent, 1);
        assert_eq!(defaults.allowed_repo_hosts, vec!["github.com"]);
        defaults
            .validate(Path::new("/var/lib/hey-computer"))
            .unwrap();

        let parsed: Config = toml::from_str(
            r#"
            state_dir = "/tmp/hc-test-daemon-state"

            [coding.routing]
            default_target = "sandbox"
            prefer_local_when_repo_exists = false

            [coding.sandbox]
            enabled = true
            backend = "bwrap"
            state_root = "/tmp/hc-test-sandboxes"
            caller_socket = "/tmp/hc-test-run/caller.sock"
            runner_socket = "/tmp/hc-test-run/runner.sock"
            agy_state_dir = "/tmp/hc-test-agy-sandbox"
            vpn_gitlab_host = "git.internal.example"
            vpn_gitlab_proxy_socket = "/tmp/hc-test-run/vpn-git.sock"
            allowed_repo_hosts = ["github.com", "git.internal.example"]

            [coding.sandbox.repos.demo]
            url = "https://github.com/org/demo.git"
            default_branch = "main"
            credential_scope = "github"

            [coding.sandbox.repos.internal]
            url = "git@git.internal.example:team/service.git"
            credential_scope = "vpn_gitlab"
            "#,
        )
        .unwrap();
        parsed.validate().unwrap();
        assert_eq!(
            parsed.coding.routing.default_target,
            CodingTargetDefault::Sandbox
        );
        assert!(!parsed.coding.routing.prefer_local_when_repo_exists);
        assert_eq!(parsed.coding.sandbox.backend, SandboxBackendKind::Bwrap);

        // Unknown field rejected.
        assert!(toml::from_str::<Config>("[coding.sandbox]\nunknown_flag = true\n").is_err());
        assert!(toml::from_str::<Config>("[coding.routing]\nunknown_flag = true\n").is_err());

        let daemon_dir = Path::new("/tmp/hc-test-daemon-state");

        // Empty allowed_repo_hosts rejected.
        let mut bad = parsed.coding.sandbox.clone();
        bad.allowed_repo_hosts.clear();
        assert!(bad.validate(daemon_dir).is_err());

        // max_concurrent == 0 rejected.
        let mut bad = parsed.coding.sandbox.clone();
        bad.max_concurrent = 0;
        assert!(bad.validate(daemon_dir).is_err());

        // state_root overlapping daemon_state_dir rejected (both directions).
        let mut bad = parsed.coding.sandbox.clone();
        bad.state_root = daemon_dir.join("sandboxes");
        assert!(bad.validate(daemon_dir).is_err());
        bad.state_root = PathBuf::from("/tmp");
        assert!(bad.validate(daemon_dir).is_err());

        // agy_state_dir overlapping daemon_state_dir rejected.
        let mut bad = parsed.coding.sandbox.clone();
        bad.agy_state_dir = Some(daemon_dir.join("agy"));
        assert!(bad.validate(daemon_dir).is_err());

        // VpnGitlab repo with empty vpn_gitlab_host rejected.
        let mut bad = parsed.coding.sandbox.clone();
        bad.vpn_gitlab_host.clear();
        assert!(bad.validate(daemon_dir).is_err());

        // Sensitive ro_bind rejected.
        let mut bad = parsed.coding.sandbox.clone();
        bad.ro_binds.push(PathBuf::from("/var/lib/hey-computer"));
        assert!(bad.validate(daemon_dir).is_err());
    }

    #[test]
    fn server_m5a_oauth_and_integrations_validation_fail_closed() {
        // Valid M5a server config parses and validates.
        let valid: Config = toml::from_str(
            r#"
            [server]
            enabled = true
            dashboard_listen = "127.0.0.1:8444"
            rp_id = "hc.example.com"
            rp_origin = "https://hc.example.com"

            [server.oauth.linear]
            client_id = "linear-client-123"
            client_secret_file = "/run/secrets/linear-secret"
            token_file = "/var/lib/hey-computer/tokens/linear.json"
            scopes = ["read", "write"]
            authorize_url = "https://linear.app/oauth/authorize"
            token_url = "https://api.linear.app/oauth/token"

            [server.integrations]
            claude_oauth_token_file = "/run/secrets/claude-oauth"
            spotify_credentials_file = "/var/lib/hey-computer/.cache/spotify-player/credentials.json"
            vpn_gitlab_health_url = "https://git.example.com/-/health"
            vpn_gitlab_login_url = "https://sso.example.com/login"
            obsidian_vault_dir = "/var/lib/hey-computer/vault"
            dashboard_dir = "/var/lib/hey-computer/dashboard"
            "#,
        )
        .unwrap();
        valid.validate().unwrap();

        // Inline client_secret is rejected by deny_unknown_fields.
        assert!(
            toml::from_str::<Config>(
                r#"
                [server.oauth.linear]
                client_id = "abc"
                client_secret = "inline-secret-nope"
                "#,
            )
            .is_err()
        );

        // Non-https non-loopback OAuth URL rejected.
        let mut bad = valid.clone();
        bad.server.oauth.get_mut("linear").unwrap().token_url =
            "http://evil.example.com/token".to_string();
        assert!(bad.validate().is_err());

        // Loopback http://[::1] allowed for local mock tests.
        let mut loopback_v6 = valid.clone();
        loopback_v6
            .server
            .oauth
            .get_mut("linear")
            .unwrap()
            .token_url = "http://[::1]:8080/token".to_string();
        loopback_v6.validate().unwrap();

        // Relative secret/token path rejected.
        let mut bad_rel = valid.clone();
        bad_rel
            .server
            .oauth
            .get_mut("linear")
            .unwrap()
            .client_secret_file = Some(PathBuf::from("relative/secret"));
        assert!(bad_rel.validate().is_err());

        // Traversal path rejected.
        let mut bad_trav = valid.clone();
        bad_trav.server.integrations.claude_oauth_token_file =
            Some(PathBuf::from("/run/secrets/../etc/shadow"));
        assert!(bad_trav.validate().is_err());

        // Relative and traversal spotify_credentials_file rejected.
        let mut bad_spotify_rel = valid.clone();
        bad_spotify_rel.server.integrations.spotify_credentials_file =
            Some(PathBuf::from("relative/spotify/credentials.json"));
        assert!(bad_spotify_rel.validate().is_err());

        let mut bad_spotify_trav = valid.clone();
        bad_spotify_trav
            .server
            .integrations
            .spotify_credentials_file = Some(PathBuf::from("/var/lib/hc/../etc/passwd"));
        assert!(bad_spotify_trav.validate().is_err());

        // Invalid vpn_gitlab_health_url scheme rejected.
        let mut bad_vpn = valid.clone();
        bad_vpn.server.integrations.vpn_gitlab_health_url = Some("file:///etc/passwd".to_string());
        assert!(bad_vpn.validate().is_err());

        // The removed Web Push section is rejected, not silently ignored.
        assert!(
            toml::from_str::<Config>(
                r#"
                [server.web_push]
                enabled = true
                "#,
            )
            .is_err()
        );
    }

    #[test]
    fn xdg_first_config_and_macos_state_dir_fallbacks() {
        let base =
            std::env::temp_dir().join(format!("hc-config-darwin-paths-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let home = base.join("home");
        let app_support = base.join("Library/Application Support");
        let xdg = base.join("custom-xdg");
        std::fs::create_dir_all(&home).unwrap();
        std::fs::create_dir_all(&app_support).unwrap();

        // 1. XDG_CONFIG_HOME always wins on both Linux and macOS.
        assert_eq!(
            resolve_config_path_with(
                "config.toml",
                Some(xdg.as_os_str()),
                Some(&home),
                Some(&app_support),
                true,
            ),
            Some(xdg.join("hey-computer/config.toml"))
        );

        // 2. macOS prefers ~/.config/hey-computer/config.toml when neither exists.
        assert_eq!(
            resolve_config_path_with("config.toml", None, Some(&home), Some(&app_support), true),
            Some(home.join(".config/hey-computer/config.toml"))
        );

        // 3. macOS falls back to Application Support if ~/.config lacks one and Application Support has one.
        let app_cfg = app_support.join("hey-computer/config.toml");
        std::fs::create_dir_all(app_cfg.parent().unwrap()).unwrap();
        std::fs::write(&app_cfg, "").unwrap();
        assert_eq!(
            resolve_config_path_with("config.toml", None, Some(&home), Some(&app_support), true),
            Some(app_cfg.clone())
        );

        // 4. Once ~/.config/hey-computer/config.toml exists, macOS prefers it over Application Support.
        let xdg_cfg = home.join(".config/hey-computer/config.toml");
        std::fs::create_dir_all(xdg_cfg.parent().unwrap()).unwrap();
        std::fs::write(&xdg_cfg, "").unwrap();
        assert_eq!(
            resolve_config_path_with("config.toml", None, Some(&home), Some(&app_support), true),
            Some(xdg_cfg)
        );

        // 5. Same XDG-first resolution applies to user_skills_dir ("skills").
        assert_eq!(
            resolve_config_path_with(
                "skills",
                Some(xdg.as_os_str()),
                Some(&home),
                Some(&app_support),
                true
            ),
            Some(xdg.join("hey-computer/skills"))
        );
        assert_eq!(
            resolve_config_path_with("skills", None, Some(&home), Some(&app_support), true),
            Some(home.join(".config/hey-computer/skills"))
        );

        // 6. state_dir resolution: configured > HEY_COMPUTER_STATE_DIR > XDG_STATE_HOME > dirs::state_dir() > ~/.local/state/hey-computer.
        let xdg_state = base.join("xdg-state");
        assert_eq!(
            resolve_state_dir_with(
                Path::new(""),
                None,
                Some(xdg_state.as_os_str()),
                None,
                Some(&home),
            )
            .unwrap(),
            xdg_state.join("hey-computer")
        );
        // Critical macOS fix: dirs::state_dir() returns None on Darwin; falls back to ~/.local/state/hey-computer.
        assert_eq!(
            resolve_state_dir_with(Path::new(""), None, None, None, Some(&home)).unwrap(),
            home.join(".local/state/hey-computer")
        );
        assert!(resolve_state_dir_with(Path::new(""), None, None, None, None).is_err());

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn server_integrations_self_service_config_validation() {
        let mut cfg = Config::default();
        cfg.server.integrations.google_workspace_client_secret_file =
            Some(PathBuf::from("/run/secrets/google-client.json"));
        cfg.server.integrations.google_workspace_accounts =
            vec!["acct-1".to_string(), "acct-2".to_string()];
        cfg.server.integrations.google_workspace_scopes = vec![
            "openid".to_string(),
            "https://www.googleapis.com/auth/userinfo.email".to_string(),
        ];
        cfg.server.integrations.google_workspace_redirect_uri =
            Some("http://127.0.0.1:18766/oauth2callback".to_string());
        cfg.server.integrations.tablet_register_url =
            Some("https://connect.example.com/device".to_string());
        cfg.server.integrations.tablet_register_cmd =
            vec!["tablet-register".to_string(), "--stdin".to_string()];
        cfg.server.integrations.vpn_gitlab_auth_socket =
            Some(PathBuf::from("/run/nb-gitlab-auth/helper.sock"));
        cfg.server.integrations.slack_probe_auth_test = true;
        cfg.server.integrations.guides.insert(
            "obsidian".to_string(),
            IntegrationGuideConfig {
                title: "Obsidian Sync".to_string(),
                summary: "Run ob login on the server.".to_string(),
                steps: vec![IntegrationGuideStepConfig {
                    title: "Authenticate".to_string(),
                    detail: Some("Run as service user".to_string()),
                    command: Some("ob login".to_string()),
                    url: Some("https://docs.example.com/obsidian".to_string()),
                }],
            },
        );
        cfg.validate().unwrap();

        // Fallback to mcp["google-workspace"].env["GOOGLE_CLIENT_SECRET_PATH"] when explicit path unset.
        let mut fallback_cfg = Config::default();
        let mut gw_mcp = McpServer {
            enabled: true,
            command: "workspace-mcp".to_string(),
            ..Default::default()
        };
        gw_mcp.env.insert(
            "GOOGLE_CLIENT_SECRET_PATH".to_string(),
            "/run/secrets/gw-from-mcp.json".to_string(),
        );
        fallback_cfg
            .mcp
            .insert("google-workspace".to_string(), gw_mcp);
        assert_eq!(
            fallback_cfg.resolve_google_workspace_client_secret_file(),
            Some(PathBuf::from("/run/secrets/gw-from-mcp.json"))
        );

        // Relative paths fail closed.
        let mut bad = cfg.clone();
        bad.server.integrations.google_workspace_client_secret_file =
            Some(PathBuf::from("relative/secret.json"));
        assert!(bad.validate().is_err());

        let mut bad_sock = cfg.clone();
        bad_sock.server.integrations.vpn_gitlab_auth_socket =
            Some(PathBuf::from("/run/../etc/passwd"));
        assert!(bad_sock.validate().is_err());

        // Non-https tablet_register_url fails closed.
        let mut bad_tab_url = cfg.clone();
        bad_tab_url.server.integrations.tablet_register_url =
            Some("http://127.0.0.1:8080/register".to_string());
        assert!(bad_tab_url.validate().is_err());

        // Non-loopback google_workspace_redirect_uri fails closed.
        let mut bad_gw_redir = cfg.clone();
        bad_gw_redir
            .server
            .integrations
            .google_workspace_redirect_uri = Some("https://evil.example.com/cb".to_string());
        assert!(bad_gw_redir.validate().is_err());

        // Empty or control-char tablet_register_cmd fails closed.
        let mut bad_tab_cmd = cfg.clone();
        bad_tab_cmd.server.integrations.tablet_register_cmd = vec!["".to_string()];
        assert!(bad_tab_cmd.validate().is_err());

        let mut bad_tab_ctrl = cfg.clone();
        bad_tab_ctrl.server.integrations.tablet_register_cmd =
            vec!["bin".to_string(), "arg\nnewline".to_string()];
        assert!(bad_tab_ctrl.validate().is_err());

        // Guide with > 10 steps or javascript: URL or control chars fails closed.
        let mut too_many_steps = cfg.clone();
        too_many_steps.server.integrations.guides.insert(
            "mcp_slack".to_string(),
            IntegrationGuideConfig {
                title: "Too many".to_string(),
                summary: String::new(),
                steps: (0..11)
                    .map(|i| IntegrationGuideStepConfig {
                        title: format!("Step {i}"),
                        ..Default::default()
                    })
                    .collect(),
            },
        );
        assert!(too_many_steps.validate().is_err());

        let mut bad_guide_url = cfg.clone();
        bad_guide_url.server.integrations.guides.insert(
            "mcp_slack".to_string(),
            IntegrationGuideConfig {
                title: "Bad URL".to_string(),
                summary: String::new(),
                steps: vec![IntegrationGuideStepConfig {
                    title: "Click".to_string(),
                    url: Some("javascript:alert(1)".to_string()),
                    ..Default::default()
                }],
            },
        );
        assert!(bad_guide_url.validate().is_err());

        let mut bad_guide_ctrl = cfg;
        bad_guide_ctrl.server.integrations.guides.insert(
            "mcp_slack".to_string(),
            IntegrationGuideConfig {
                title: "Bad\nTitle".to_string(),
                summary: String::new(),
                steps: Vec::new(),
            },
        );
        assert!(bad_guide_ctrl.validate().is_err());
    }

    #[test]
    fn phone_agent_config_defaults_resolution_and_validation() {
        let mut cfg = Config::default();
        assert_eq!(cfg.default_phone_agent_profile(), None);
        assert!(cfg.validate().is_ok());

        cfg.profiles.insert("fast".to_string(), Profile::default());
        assert_eq!(cfg.default_phone_agent_profile(), Some("fast"));

        cfg.profiles
            .insert("helium".to_string(), Profile::default());
        cfg.routing.fast_profile = "helium".to_string();
        assert_eq!(cfg.default_phone_agent_profile(), Some("helium"));

        cfg.profiles.insert("phone".to_string(), Profile::default());
        cfg.phone_agent.profile = Some("phone".to_string());
        assert_eq!(cfg.default_phone_agent_profile(), Some("phone"));
        assert!(cfg.validate().is_ok());

        let mut bad_prof = cfg.clone();
        bad_prof.phone_agent.profile = Some("missing".to_string());
        assert!(bad_prof.validate().is_err());

        let mut bad_wait = cfg.clone();
        bad_wait.phone_agent.max_wait_secs = 200;
        assert!(bad_wait.validate().is_err());

        let mut bad_sessions = cfg;
        bad_sessions.phone_agent.warm_sessions = 0;
        assert!(bad_sessions.validate().is_err());
    }
}
