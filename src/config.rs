//! Configuration loaded from `~/.config/hey-computer/config.toml`.
//!
//! Every key has a default, so a missing file is not an error; an unknown key
//! is, so a typo cannot silently leave a setting at its default.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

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
    pub subagents: Subagents,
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
    #[serde(default)]
    pub coding: CodingConfig,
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
    /// Optional hard wall-clock time limit in seconds for a single orchestrated
    /// coding turn (`0` = unlimited, default `0`).
    pub max_turn_secs: u64,
    /// Optional maximum number of tool calls permitted in a single orchestrated
    /// coding turn (`0` = unlimited, default `0`).
    pub max_tool_calls: usize,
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
            max_turn_secs: 0,
            max_tool_calls: 0,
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
    /// Overrides `agent.inactivity_timeout_secs` when set (0 disables the timeout).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inactivity_timeout_secs: Option<f64>,
    /// Overrides `agent.max_turn_secs` when set (0 disables the cap).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_turn_secs: Option<f64>,
    /// Overrides `agent.max_tool_calls` when set (`0` disables the cap, i.e. unlimited;
    /// Stage 1 `notifications.triage_profile` and `[notifications]` enforce their own
    /// restricted tool-call budgets separately).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_tool_calls: Option<usize>,
    /// Overrides `agent.max_repeat_tool_calls` when set (0 disables the guard).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_repeat_tool_calls: Option<usize>,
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

/// Effective model, effort, budgets, and MCP server set after applying a
/// profile (if any) on top of `[agent]`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedProfile {
    /// Profile name, or `None` for base `[agent]` (`"default"`).
    pub name: Option<String>,
    pub model: String,
    pub thought_level: String,
    pub inactivity: Option<Duration>,
    pub max_turn: Option<Duration>,
    pub max_tool_calls: Option<usize>,
    pub max_repeat_tool_calls: Option<usize>,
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
    /// A request is cancelled when the agent sends nothing for this long.
    /// It is not a cap on the whole request: one shell command alone can
    /// take ten seconds.
    pub inactivity_timeout_secs: f64,
    /// Hard wall-clock cap on a single turn, even while updates keep arriving.
    /// Zero disables the cap.
    pub max_turn_secs: f64,
    /// Maximum distinct tool calls allowed in a single turn. Zero disables the
    /// cap.
    pub max_tool_calls: usize,
    /// Abort a turn when the agent makes this many consecutive identical tool
    /// calls (same tool name/kind and canonical JSON arguments). Zero disables
    /// the guard.
    pub max_repeat_tool_calls: usize,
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

/// Reserved internal MCP server name for unified thread orchestration.
pub const INTERNAL_THREADS_MCP_SERVER: &str = "threads";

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

/// Configuration for native synchronous subagent delegation (`[subagents]`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Subagents {
    /// Enable the internal `subagents` MCP server (`delegate`) and socket delegation lane.
    pub enabled: bool,
    /// Default profile for delegated subagent turns (`None` falls back to
    /// `routing.fast_profile` when `routing.enabled`, else base `[agent]`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
    /// Maximum concurrent delegated subagent sessions (`1..=16`).
    pub max_concurrent: usize,
    /// Maximum queued delegated subagent turns (`1..=64`).
    pub max_queued: usize,
    /// Hard wall-clock cap per delegated subagent turn in seconds (`1.0..=3600.0`).
    pub max_turn_secs: f64,
    /// Maximum tool calls per delegated subagent turn (`0..=500`; `0` disables the cap).
    pub max_tool_calls: usize,
}

impl Default for Subagents {
    fn default() -> Self {
        Self {
            enabled: true,
            profile: None,
            max_concurrent: 4,
            max_queued: 16,
            max_turn_secs: 120.0,
            max_tool_calls: 25,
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
    pub schedule: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub prompt: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub profile: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub script: String,
    pub no_agent: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suppress_token: Option<String>,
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
    /// a turn to notification titles.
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
            inactivity_timeout_secs: 45.0,
            max_turn_secs: 300.0,
            max_tool_calls: 30,
            max_repeat_tool_calls: 3,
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
            deny: ["sudo", "su", "doas", "pkexec", "run0"]
                .map(String::from)
                .to_vec(),
        }
    }
}

impl Default for Present {
    fn default() -> Self {
        Self {
            notifications: true,
            transient: true,
            progress: true,
            allow_silent_completion: true,
            max_chars: 230,
            max_lines: 4,
            notifier: vec!["notify-send".to_string()],
            viewer: Vec::new(),
            reply_command: Vec::new(),
            remarkable_command: Vec::new(),
            remarkable_dir: default_remarkable_dir(),
            clipboard: vec!["wl-copy".to_string()],
            keep_answers: 20,
            speak: Speak::default(),
            tool_icons: ToolIcons::default(),
        }
    }
}

/// The longest duration any setting may have: a year.
pub const MAX_SECS: f64 = 365.0 * 24.0 * 3600.0;
/// Restarts back off up to this.
pub const MAX_RESTART_DELAY_SECS: f64 = 60.0;

/// Seconds from the config as a `Duration`; zero or less means "never".
pub fn secs(value: f64) -> Option<Duration> {
    (value > 0.0 && value.is_finite()).then(|| Duration::from_secs_f64(value))
}

/// Minimum default inactivity timeout for high-effort profiles when
/// `profiles.<name>.inactivity_timeout_secs` is not explicitly configured.
/// High-effort models (`thought_level = "high"`) routinely spend >45 s
/// synthesizing or streaming large `write_file` tool-call payloads before
/// `agy acp` emits the next `session/update`.
const HIGH_THOUGHT_MIN_INACTIVITY: Duration = Duration::from_secs(120);

fn default_inactivity_for_thought_level(
    base: Option<Duration>,
    thought_level: &str,
    max_turn: Option<Duration>,
) -> Option<Duration> {
    let base = base?;
    let is_high = matches!(
        thought_level.trim().to_ascii_lowercase().as_str(),
        "high" | "xhigh" | "max"
    );
    if !is_high {
        return Some(base);
    }
    let raised = base.max(HIGH_THOUGHT_MIN_INACTIVITY);
    Some(match max_turn {
        Some(cap) => raised.min(cap.max(base)),
        None => raised,
    })
}

impl Config {
    /// `~/.config/hey-computer/config.toml`.
    pub fn default_path() -> Option<PathBuf> {
        dirs::config_dir().map(|d| d.join("hey-computer").join("config.toml"))
    }

    /// Load from `path`, or from the default location when `path` is `None`.
    /// A missing default file yields the defaults; a missing explicit one, a
    /// malformed one or one that cannot work is an error.
    pub fn load(path: Option<&Path>) -> Result<Self> {
        let explicit = path.is_some();
        let Some(path) = path.map(Path::to_path_buf).or_else(Self::default_path) else {
            return Ok(Self::default());
        };

        let config: Self = match std::fs::read_to_string(&path) {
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
        Ok(config)
    }

    /// What serde cannot check.
    pub fn validate(&self) -> Result<()> {
        if self.agent.command.is_empty() || self.agent.command[0].is_empty() {
            bail!("agent.command must name a program");
        }
        for (key, value) in [
            ("agent.idle_stop_secs", self.agent.idle_stop_secs),
            (
                "agent.inactivity_timeout_secs",
                self.agent.inactivity_timeout_secs,
            ),
            ("agent.max_turn_secs", self.agent.max_turn_secs),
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
            if let Some(v) = profile.inactivity_timeout_secs
                && (!v.is_finite() || v < 0.0 || v > MAX_SECS)
            {
                bail!(
                    "profiles.{name}.inactivity_timeout_secs must be between 0 and {MAX_SECS} seconds, not {v}"
                );
            }
            if let Some(v) = profile.max_turn_secs
                && (!v.is_finite() || v < 0.0 || v > MAX_SECS)
            {
                bail!(
                    "profiles.{name}.max_turn_secs must be between 0 and {MAX_SECS} seconds, not {v}"
                );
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
            if name.eq_ignore_ascii_case(crate::mcp::INTERNAL_SUBAGENT_MCP_SERVER) {
                bail!(
                    "mcp.{name}: \"{}\" is reserved for hey-computer's internal subagent server",
                    crate::mcp::INTERNAL_SUBAGENT_MCP_SERVER
                );
            }
            if name.eq_ignore_ascii_case(INTERNAL_THREADS_MCP_SERVER) {
                bail!(
                    "mcp.{name}: \"{INTERNAL_THREADS_MCP_SERVER}\" is reserved for hey-computer's internal threads server"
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
        if !(1..=16).contains(&self.subagents.max_concurrent) {
            bail!(
                "subagents.max_concurrent must be between 1 and 16, not {}",
                self.subagents.max_concurrent
            );
        }
        if !(1..=64).contains(&self.subagents.max_queued) {
            bail!(
                "subagents.max_queued must be between 1 and 64, not {}",
                self.subagents.max_queued
            );
        }
        if !self.subagents.max_turn_secs.is_finite()
            || (self.subagents.max_turn_secs != 0.0
                && !(1.0..=3600.0).contains(&self.subagents.max_turn_secs))
        {
            bail!(
                "subagents.max_turn_secs must be 0 or between 1 and 3600 seconds, not {}",
                self.subagents.max_turn_secs
            );
        }
        if self.subagents.max_tool_calls > 500 {
            bail!(
                "subagents.max_tool_calls must be at most 500, not {}",
                self.subagents.max_tool_calls
            );
        }
        if let Some(profile) = self.subagents.profile.as_deref()
            && let Err(msg) = self.resolve_profile(Some(profile))
        {
            bail!("subagents.profile: {msg}");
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
        self.validate_coding()?;
        Ok(())
    }

    /// Resolve a profile name (`None` or `"default"` means base `[agent]`).
    pub fn resolve_profile(
        &self,
        name: Option<&str>,
    ) -> std::result::Result<ResolvedProfile, String> {
        let base_inactivity = secs(self.agent.inactivity_timeout_secs);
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
                inactivity: base_inactivity,
                max_turn: secs(self.agent.max_turn_secs),
                max_tool_calls: (self.agent.max_tool_calls > 0)
                    .then_some(self.agent.max_tool_calls),
                max_repeat_tool_calls: (self.agent.max_repeat_tool_calls > 0)
                    .then_some(self.agent.max_repeat_tool_calls),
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
        let max_tool_calls = profile.max_tool_calls.unwrap_or(self.agent.max_tool_calls);
        let max_repeat_tool_calls = profile
            .max_repeat_tool_calls
            .unwrap_or(self.agent.max_repeat_tool_calls);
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
        let max_turn = secs(profile.max_turn_secs.unwrap_or(self.agent.max_turn_secs));
        let thought_level = profile
            .thought_level
            .clone()
            .unwrap_or_else(|| self.agent.thought_level.clone());
        let inactivity = match profile.inactivity_timeout_secs {
            Some(v) => secs(v),
            None => default_inactivity_for_thought_level(base_inactivity, &thought_level, max_turn),
        };
        Ok(ResolvedProfile {
            name: Some(name.to_string()),
            model: profile
                .model
                .clone()
                .unwrap_or_else(|| self.agent.model.clone()),
            thought_level,
            inactivity,
            max_turn,
            max_tool_calls: (max_tool_calls > 0).then_some(max_tool_calls),
            max_repeat_tool_calls: (max_repeat_tool_calls > 0).then_some(max_repeat_tool_calls),
            mcp_servers,
            thinking_label: profile
                .thinking_label
                .as_deref()
                .map(|s| s.trim().to_string()),
        })
    }

    /// Effective default profile name for delegated subagent turns when the
    /// caller omits `profile`: `subagents.profile`, else `routing.fast_profile`
    /// when `routing.enabled`, else `None` (base `[agent]`).
    pub fn default_subagent_profile(&self) -> Option<&str> {
        self.subagents.profile.as_deref().or_else(|| {
            self.routing
                .enabled
                .then_some(self.routing.fast_profile.as_str())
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

    /// `state_dir`, or `$HEY_COMPUTER_STATE_DIR`, or `$XDG_STATE_HOME/hey-computer`.
    pub fn state_dir(&self) -> Result<PathBuf> {
        if !self.state_dir.as_os_str().is_empty() {
            return Ok(self.state_dir.clone());
        }
        if let Some(dir) = std::env::var_os("HEY_COMPUTER_STATE_DIR").filter(|d| !d.is_empty()) {
            return Ok(PathBuf::from(dir));
        }
        dirs::state_dir()
            .map(|d| d.join("hey-computer"))
            .context("no state directory: set state_dir, HEY_COMPUTER_STATE_DIR or XDG_STATE_HOME")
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
        if c.max_turn_secs > MAX_SECS as u64 {
            bail!(
                "coding.max_turn_secs must be at most {} seconds (a year), not {}",
                MAX_SECS as u64,
                c.max_turn_secs
            );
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
        dirs::config_dir().map(|d| d.join("hey-computer").join("skills"))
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
        assert_eq!(parsed.agent.max_turn_secs, 300.0);
        assert_eq!(parsed.agent.max_tool_calls, 30);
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
        assert_eq!(parsed.agent.inactivity_timeout_secs, 45.0);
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
            "[agent]\ninactivity_timeout_secs = 30\n[threads]\nfast_return_secs = 0.5\n",
        )
        .unwrap();
        assert_eq!(parsed.agent.inactivity_timeout_secs, 30.0);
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
        config.agent.inactivity_timeout_secs = -1.0;
        assert!(config.validate().is_err());

        let mut config = Config::default();
        config.agent.inactivity_timeout_secs = 0.0;
        assert!(config.validate().is_ok());
        assert_eq!(config.resolve_profile(None).unwrap().inactivity, None);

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
        config.agent.inactivity_timeout_secs = MAX_SECS + 1.0;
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
    fn turn_budget_config_is_validated() {
        let parsed: Config =
            toml::from_str("[agent]\nmax_turn_secs = 0\nmax_tool_calls = 0\n").unwrap();
        assert_eq!(parsed.agent.max_turn_secs, 0.0);
        assert_eq!(parsed.agent.max_tool_calls, 0);
        parsed.validate().unwrap();

        let parsed: Config =
            toml::from_str("[agent]\nmax_turn_secs = 12.5\nmax_tool_calls = 15\n").unwrap();
        assert_eq!(parsed.agent.max_turn_secs, 12.5);
        assert_eq!(parsed.agent.max_tool_calls, 15);
        parsed.validate().unwrap();

        for bad in [-1.0, f64::NAN, f64::INFINITY, MAX_SECS + 1.0] {
            let mut config = Config::default();
            config.agent.max_turn_secs = bad;
            assert!(config.validate().is_err(), "{bad} should be refused");
        }

        let mut config = Config::default();
        config.agent.max_turn_secs = MAX_SECS;
        config.validate().unwrap();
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
            max_tool_calls = 20
            max_turn_secs = 300

            [profiles.deep]
            model = "deep-model"
            thought_level = "high"
            max_tool_calls = 40
            max_turn_secs = 600
            thinking_label = "Pondering Hard…"

            [profiles.quick]
            thought_level = "low"
            max_tool_calls = 0
            "#,
        )
        .unwrap();
        parsed.validate().unwrap();

        let base = parsed.resolve_profile(None).unwrap();
        assert_eq!(base.name, None);
        assert_eq!(base.model, "fast-model");
        assert_eq!(base.thought_level, "low");
        assert_eq!(base.max_tool_calls, Some(20));

        assert_eq!(parsed.resolve_profile(Some("default")).unwrap(), base);

        let deep = parsed.resolve_profile(Some("deep")).unwrap();
        assert_eq!(deep.name.as_deref(), Some("deep"));
        assert_eq!(deep.model, "deep-model");
        assert_eq!(deep.thought_level, "high");
        assert_eq!(deep.max_tool_calls, Some(40));
        assert_eq!(deep.max_turn, Some(Duration::from_secs(600)));
        assert_eq!(deep.thinking_label.as_deref(), Some("Pondering Hard…"));

        let quick = parsed.resolve_profile(Some("quick")).unwrap();
        assert_eq!(quick.model, "fast-model");
        assert_eq!(quick.max_tool_calls, None);
        assert_eq!(quick.thinking_label, None);

        let err = parsed.resolve_profile(Some("missing")).unwrap_err();
        assert!(err.contains("unknown profile `missing`"), "{err}");
        assert!(err.contains("deep"), "{err}");

        // Reserved "default", bad characters, bad durations, bad labels, and relative OAuth paths are rejected.
        for bad in [
            "[profiles.default]\nthought_level = \"high\"\n",
            "[profiles.\"bad name\"]\nthought_level = \"high\"\n",
            "[profiles.deep]\ninactivity_timeout_secs = -1\n",
            "[profiles.deep]\nmax_turn_secs = -5\n",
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
    fn scheduler_routing_and_repeat_guard_defaults_and_validation() {
        let cfg = Config::default();
        assert_eq!(cfg.agent.max_repeat_tool_calls, 3);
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
            [agent]
            max_repeat_tool_calls = 4
            [profiles.fast]
            thought_level = "low"
            max_repeat_tool_calls = 0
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
        assert_eq!(
            parsed.resolve_profile(None).unwrap().max_repeat_tool_calls,
            Some(4)
        );
        assert_eq!(
            parsed
                .resolve_profile(Some("fast"))
                .unwrap()
                .max_repeat_tool_calls,
            None
        );
        assert_eq!(
            parsed
                .resolve_profile(Some("deep"))
                .unwrap()
                .max_repeat_tool_calls,
            Some(4)
        );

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
            max_tool_calls = 0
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
    fn high_thought_profile_raises_default_inactivity_floor_and_respects_explicit_override() {
        let parsed: Config = toml::from_str(
            r#"
            [agent]
            inactivity_timeout_secs = 45
            thought_level = "low"

            [profiles.deep]
            model = "gemini-4-neon"
            thought_level = "high"
            max_turn_secs = 900

            [profiles.deep_short]
            model = "gemini-4-neon"
            thought_level = "high"
            max_turn_secs = 80

            [profiles.deep_explicit]
            model = "gemini-4-neon"
            thought_level = "high"
            inactivity_timeout_secs = 180
            max_turn_secs = 900

            [profiles.deep_unlimited]
            model = "gemini-4-neon"
            thought_level = "high"
            inactivity_timeout_secs = 0
            max_turn_secs = 0

            [profiles.fast]
            model = "gemini-4-hydrogen"
            thought_level = "low"
            "#,
        )
        .unwrap();
        parsed.validate().unwrap();

        let deep = parsed.resolve_profile(Some("deep")).unwrap();
        assert_eq!(deep.inactivity, Some(Duration::from_secs(120)));

        let deep_short = parsed.resolve_profile(Some("deep_short")).unwrap();
        assert_eq!(deep_short.inactivity, Some(Duration::from_secs(80)));

        let deep_explicit = parsed.resolve_profile(Some("deep_explicit")).unwrap();
        assert_eq!(deep_explicit.inactivity, Some(Duration::from_secs(180)));

        let deep_unlimited = parsed.resolve_profile(Some("deep_unlimited")).unwrap();
        assert_eq!(deep_unlimited.inactivity, None);
        assert_eq!(deep_unlimited.max_turn, None);

        let fast = parsed.resolve_profile(Some("fast")).unwrap();
        assert_eq!(fast.inactivity, Some(Duration::from_secs(45)));

        // When base [agent] disables inactivity (0), high-thought profiles inherit None unless overridden.
        let base_off: Config = toml::from_str(
            r#"
            [agent]
            inactivity_timeout_secs = 0
            [profiles.deep]
            thought_level = "high"
            [profiles.fast]
            inactivity_timeout_secs = 60
            "#,
        )
        .unwrap();
        base_off.validate().unwrap();
        assert_eq!(
            base_off.resolve_profile(Some("deep")).unwrap().inactivity,
            None
        );
        assert_eq!(
            base_off.resolve_profile(Some("fast")).unwrap().inactivity,
            Some(Duration::from_secs(60))
        );
    }

    #[test]
    fn subagents_config_defaults_validation_and_reserved_mcp_name() {
        let cfg = Config::default();
        assert!(cfg.subagents.enabled);
        assert_eq!(cfg.subagents.profile, None);
        assert_eq!(cfg.subagents.max_concurrent, 4);
        assert_eq!(cfg.subagents.max_queued, 16);
        assert_eq!(cfg.subagents.max_turn_secs, 120.0);
        assert_eq!(cfg.subagents.max_tool_calls, 25);
        assert_eq!(cfg.default_subagent_profile(), None);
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

            [subagents]
            enabled = true
            max_concurrent = 6
            max_queued = 24
            max_turn_secs = 90
            max_tool_calls = 30
            "#,
        )
        .unwrap();
        parsed.validate().unwrap();
        // When `subagents.profile` is None and routing is enabled, falls back to `routing.fast_profile`.
        assert_eq!(parsed.default_subagent_profile(), Some("fast"));

        let explicit: Config = toml::from_str(
            r#"
            [profiles.fast]
            thought_level = "low"
            [profiles.deep]
            thought_level = "high"
            [routing]
            enabled = true
            fast_profile = "fast"
            deep_profile = "deep"
            [subagents]
            profile = "deep"
            max_turn_secs = 0
            max_tool_calls = 0
            "#,
        )
        .unwrap();
        explicit.validate().unwrap();
        assert_eq!(explicit.default_subagent_profile(), Some("deep"));

        for bad in [
            "[mcp.subagents]\ncommand = \"/bin/true\"\n",
            "[mcp.Subagents]\ncommand = \"/bin/true\"\n",
            "[subagents]\nmax_concurrent = 0\n",
            "[subagents]\nmax_concurrent = 17\n",
            "[subagents]\nmax_queued = 0\n",
            "[subagents]\nmax_queued = 65\n",
            "[subagents]\nmax_turn_secs = -1\n",
            "[subagents]\nmax_turn_secs = 0.5\n",
            "[subagents]\nmax_turn_secs = 3601\n",
            "[subagents]\nmax_tool_calls = 501\n",
            "[subagents]\nprofile = \"missing\"\n",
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
        assert_eq!(cfg.coding.max_turn_secs, 0);
        assert_eq!(cfg.coding.max_tool_calls, 0);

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
            max_turn_secs = 900
            max_tool_calls = 150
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
        assert_eq!(with_fast.coding.max_turn_secs, 900);
        assert_eq!(with_fast.coding.max_tool_calls, 150);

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
}
