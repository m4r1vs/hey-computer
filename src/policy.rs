//! The deny list: which commands the agent is refused.
//!
//! This is a courtesy, not a boundary. A model that wants to can always find a
//! spelling this does not catch (a variable, base64, a script it writes
//! first). The service's `NoNewPrivileges` stops a setuid program the agent
//! runs itself, but not one it has another process start for it (the systemd
//! user manager, the compositor); see "Permission model" in the README. The
//! list exists so the usual attempt gets a clean refusal the daemon can
//! explain, instead of a password prompt that hangs or a confusing failure.

use std::collections::VecDeque;
use std::path::{Component, Path, PathBuf};

/// Programs that only run another command, so the word after them (past their
/// options) is the command that matters. `systemd-run` is one: through the
/// user manager its command runs outside the service, where `NoNewPrivileges`
/// no longer holds.
const WRAPPERS: &[&str] = &[
    "env",
    "command",
    "exec",
    "nohup",
    "time",
    "nice",
    "ionice",
    "stdbuf",
    "timeout",
    "xargs",
    "setsid",
    "chrt",
    "taskset",
    "unbuffer",
    "builtin",
    "systemd-run",
];

/// Wrapper options whose value is the next word (`env -u NAME`,
/// `timeout -s KILL 5`, `systemd-run -u NAME`), so that value is not taken
/// for the command.
fn takes_value(wrapper: &str, option: &str) -> bool {
    let options: &[&str] = match wrapper {
        "env" => &["-u", "--unset", "-C", "--chdir"],
        "timeout" => &["-s", "--signal", "-k", "--kill-after"],
        "nice" => &["-n", "--adjustment"],
        "ionice" => &["-c", "--class", "-n", "--classdata", "-p", "--pid"],
        "stdbuf" => &["-i", "-o", "-e"],
        "xargs" => &[
            "-a",
            "-d",
            "-E",
            "-I",
            "-L",
            "-n",
            "-P",
            "-s",
            "--arg-file",
            "--delimiter",
        ],
        "systemd-run" => &[
            "-u",
            "--unit",
            "-p",
            "--property",
            "-E",
            "--setenv",
            "-H",
            "--host",
            "-M",
            "--machine",
            "--description",
            "--slice",
            "--uid",
            "--gid",
            "--nice",
            "--working-directory",
            "--service-type",
            "--on-active",
            "--on-boot",
            "--on-startup",
            "--on-unit-active",
            "--on-unit-inactive",
            "--on-calendar",
            "--timer-property",
            "--path-property",
            "--socket-property",
            "--json",
        ],
        _ => &[],
    };
    options.contains(&option)
}

/// Shells whose `-c` argument is itself a command line.
const SHELLS: &[&str] = &["sh", "bash", "zsh", "dash", "fish", "ksh"];

/// POSIX shell prefix keywords that may precede a command word in the same
/// segment (`! sudo id`, `if true; then sudo id; fi`, `while true; do sudo id; done`).
const SHELL_PREFIX_KEYWORDS: &[&str] = &[
    "!", "if", "then", "else", "elif", "do", "while", "until", "coproc",
];

/// Mandatory baseline privilege-escalation / system-rebuild commands (`SEC-5`)
/// unconditionally denied on remote `host_exec` by both server and host node,
/// even if `[permissions].deny = []` in config.
pub const MANDATORY_NODE_EXEC_DENY: &[&str] = &[
    "sudo",
    "su",
    "doas",
    "pkexec",
    "run0",
    "nixos-rebuild",
    "rebuild",
];

#[derive(Debug, Clone, Default)]
pub struct Policy {
    deny: Vec<String>,
}

impl Policy {
    pub fn new(deny: &[String]) -> Self {
        Self {
            deny: deny.iter().filter(|w| !w.is_empty()).cloned().collect(),
        }
    }

    /// The denied commands, as given.
    pub fn words(&self) -> &[String] {
        &self.deny
    }

    /// Return a copy of this policy with [`MANDATORY_NODE_EXEC_DENY`]
    /// unconditionally merged into the deny set (`SEC-5`).
    pub fn with_mandatory_node_exec_deny(&self) -> Self {
        let mut deny = self.deny.clone();
        for &cmd in MANDATORY_NODE_EXEC_DENY {
            if !deny.iter().any(|existing| existing == cmd) {
                deny.push(cmd.to_string());
            }
        }
        Self { deny }
    }

    /// The denied command word `line` uses, if any.
    pub fn denied_word(&self, line: &str) -> Option<String> {
        if self.deny.is_empty() {
            return None;
        }
        collect_command_words(line, 0, true)
            .into_iter()
            .find(|word| self.deny.iter().any(|d| d == word))
    }

    /// Like [`Self::denied_word`], unconditionally enforcing
    /// [`MANDATORY_NODE_EXEC_DENY`] on top of this policy's configured deny
    /// list (`SEC-5`).
    pub fn denied_node_exec_word(&self, line: &str) -> Option<String> {
        collect_command_words(line, 0, true)
            .into_iter()
            .find(|word| {
                MANDATORY_NODE_EXEC_DENY.contains(&word.as_str())
                    || self.deny.iter().any(|d| d == word)
            })
    }
}

/// Decision made by a [`LanePolicy`] for one `session/request_permission`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PermissionDecision {
    Allow,
    Deny {
        /// Short category/word safe to log at `info`.
        tag: String,
        /// Command or tool name included in the refusal report.
        detail: String,
    },
}

/// Which conductor lane constructed a [`LanePolicy`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PolicyLane {
    Standard,
    Restricted,
    Caller,
    SandboxCaller,
    PhoneAgent,
}

/// Reason category behind a [`LanePolicy`] denial.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DenySource {
    Mcp,
    ToolKind,
    ToolName,
    ShellCommand,
    ReadPath { missing: bool },
}

/// Internal classification result shared by permission and update checks.
#[derive(Debug, Clone, PartialEq, Eq)]
enum ToolDecision {
    Allow,
    Deny {
        tag: String,
        detail: String,
        source: DenySource,
    },
}

/// Metadata for a denied `tool_call` / `tool_call_update` notification.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeniedUpdate {
    /// Short category/word safe to log at `info`.
    pub tag: String,
    /// Command or tool name included in the refusal report.
    pub detail: String,
    /// Whether `status == "in_progress"` must abort the turn immediately
    /// instead of waiting for `session/request_permission`.
    ///
    /// True on restricted lanes (strict prompt-injection containment), for
    /// `deny_tool_names` matches (built-in orchestration tools such as
    /// `ask_question` / `schedule` that `agy acp` auto-executes without
    /// sending `session/request_permission`), and for `DenySource::ShellCommand`
    /// / `DenySource::Mcp` when `always_proceed` is true (on an
    /// `"always-proceed"` agent where no pre-execution
    /// `session/request_permission` arrives). False on `request-review`
    /// non-restricted lanes for shell deny-list and MCP denials so `agy acp`'s
    /// subsequent `session/request_permission` receives `reject_once` and the
    /// assistant can recover; a bypassed `status == "completed"` still aborts
    /// immediately.
    pub abort_on_in_progress: bool,
    /// True when the denial was solely because a read tool call lacked any
    /// file path (e.g., an argument-less `pending` stub whose path arrives in a
    /// subsequent `tool_call_update`).
    pub missing_read_path: bool,
}

/// Tool kinds unconditionally denied in [`LanePolicy::restricted`].
///
/// Only `"read"` and `"think"` remain permitted by kind (further gated by
/// [`RESTRICTED_DENY_NAMES`] and canonical read-path allowlists).
pub const RESTRICTED_DENY_KINDS: &[&str] = &[
    "execute", "edit", "delete", "move", "fetch", "search", "other",
];

/// Built-in tool names unconditionally denied in [`LanePolicy::restricted`],
/// even if a future agent release ever reports their `kind` as `"read"`.
pub const RESTRICTED_DENY_NAMES: &[&str] = &[
    "read_url_content",
    "search_web",
    "open_browser_url",
    "browser_subagent",
    "invoke_subagent",
    "define_subagent",
    "manage_subagents",
    "run_workflow",
    "swarm",
    "schedule",
    "send_message",
    "ask_question",
    "manage_task",
    "run_command",
    "write_file",
    "edit_file",
];

/// Built-in `agy` tool names unconditionally denied across non-restricted
/// lanes (`Standard` and `Caller`) because they clash with `hey-computer`'s
/// `threads` (`ask_user`) and `hey-computer schedule` CLI.
///
/// Checked only against exact non-MCP ACP `toolCall.name` values (after lazy
/// `call_mcp_tool` / `list_resources` / `read_resource` and eager `mcp_*`
/// dispatch), so MCP tools (`threads/ask_user`, etc.) and shell commands
/// (`hey-computer schedule`) are never falsely denied.
pub const UNSUPPORTED_BUILTIN_DENY_NAMES: &[&str] = &["schedule", "ask_question"];

/// Per-lane permission profile hook.
///
/// Interactive and background lanes enforce the configured shell deny list and
/// allow configured MCP servers (and native `agy` subagents); restricted lanes
/// additionally refuse every mutating, network, search, subagent, workflow, and
/// unknown tool kind/name and disable MCP unless allowlisted.
#[derive(Debug, Clone)]
pub struct LanePolicy {
    lane: PolicyLane,
    pub deny_commands: Policy,
    pub deny_tool_kinds: Vec<String>,
    pub deny_tool_names: Vec<String>,
    pub allow_mcp: bool,
    /// Whether the internal `mcp-ui` server (`show_widget`, `propose_widget_template`)
    /// is permitted on this lane. Checked before the internal-server early-allow.
    pub allow_mcp_ui: bool,
    /// Whether the internal `threads` server (`notify_user`, `ask_user`,
    /// `attach_to_thread`, `list_threads`, `read_thread`, `send_thread_message`,
    /// `check_inbox`, `cancel_thread`) is permitted on this lane.
    /// Checked before the internal-server early-allow (`true` only on visible/human
    /// standard turns; `false` on automated, restricted, and caller lanes).
    pub allow_threads: bool,
    /// Whether the internal `hosts` server (`list_hosts`, `probe_host_context`,
    /// `host_exec`, `host_read_file`, `host_push_file`, `host_ask`, `host_present`,
    /// `host_clipboard_copy`, `host_open_url`, `phone_*`) is permitted on this
    /// lane. Checked before the internal-server early-allow
    /// (`true` only on visible/human standard turns; `false` on automated,
    /// restricted, and caller lanes).
    pub allow_hosts: bool,
    /// Optional per-turn allowlist of MCP server names (`None` allows all
    /// configured servers when `allow_mcp` is true).
    pub allowed_mcp_servers: Option<Vec<String>>,
    /// Optional explicit `"server/tool"` allowlist (used by Stage 2 restricted
    /// notification enrichment to allow strictly read-only calendar/contact
    /// lookups while still denying every unlisted MCP tool and `mcp-ui`).
    pub allowed_mcp_tools: Vec<String>,
    /// Configured MCP server names, used to disambiguate `mcp_<server>_<tool>`
    /// prefixes when server names themselves contain underscores.
    pub known_mcp_servers: Vec<String>,
    /// Optional read-path allowlist enforced on `kind == "read"` / `read_file`
    /// (and any tool call carrying a file path) when `Some`.
    ///
    /// `None` disables path filtering (non-restricted lanes). `Some(paths)`
    /// fails closed: every extracted file path must canonicalize (resolving
    /// symlinks) inside one of `paths` or inside
    /// `allowed_mcp_schema_agent_dir`'s `.../mcp/` schema tree; missing,
    /// relative, or unresolvable paths are denied.
    pub allowed_read_paths: Option<Vec<PathBuf>>,
    /// Optional `<agent_dir>` root whose `<agent_dir>/.../mcp/` lazy schema
    /// files may be read on a restricted lane when `allowed_mcp_tools` is
    /// non-empty.
    pub allowed_mcp_schema_agent_dir: Option<PathBuf>,
    /// Whether the backing agent runs with `toolPermission = "always-proceed"`
    /// (so pre-execution `session/request_permission` will not arrive and
    /// denied shell/MCP calls must abort immediately on `in_progress`).
    pub always_proceed: bool,
}

impl LanePolicy {
    pub fn standard(deny: &[String]) -> Self {
        Self {
            lane: PolicyLane::Standard,
            deny_commands: Policy::new(deny),
            deny_tool_kinds: Vec::new(),
            deny_tool_names: UNSUPPORTED_BUILTIN_DENY_NAMES
                .iter()
                .map(|s| (*s).to_string())
                .collect(),
            allow_mcp: true,
            allow_mcp_ui: true,
            allow_threads: true,
            allow_hosts: true,
            allowed_mcp_servers: None,
            allowed_mcp_tools: Vec::new(),
            known_mcp_servers: Vec::new(),
            allowed_read_paths: None,
            allowed_mcp_schema_agent_dir: None,
            always_proceed: false,
        }
    }

    /// Restricted read-only lane: refuses mutating, network, search, and
    /// unknown tool kinds (`RESTRICTED_DENY_KINDS`), blocks risky tool names
    /// (`RESTRICTED_DENY_NAMES`) even if reported as `"read"`, disables all
    /// MCP servers (including internal `mcp-ui` and `threads`) unless
    /// specific read-only `"server/tool"` entries are added via
    /// [`Self::with_allowed_mcp_tools`], and fails closed on filesystem reads
    /// (`allowed_read_paths = Some(vec![])`) unless explicit roots are granted
    /// via [`Self::with_allowed_read_paths`] / [`Self::with_allowed_mcp_schema_agent_dir`].
    pub fn restricted() -> Self {
        Self {
            lane: PolicyLane::Restricted,
            deny_commands: Policy::new(&[]),
            deny_tool_kinds: RESTRICTED_DENY_KINDS
                .iter()
                .map(|s| (*s).to_string())
                .collect(),
            deny_tool_names: RESTRICTED_DENY_NAMES
                .iter()
                .map(|s| (*s).to_string())
                .collect(),
            allow_mcp: false,
            allow_mcp_ui: false,
            allow_threads: false,
            allow_hosts: false,
            allowed_mcp_servers: None,
            allowed_mcp_tools: Vec::new(),
            known_mcp_servers: Vec::new(),
            allowed_read_paths: Some(Vec::new()),
            allowed_mcp_schema_agent_dir: None,
            always_proceed: false,
        }
    }

    /// Coding-CLI `--caller` lane: full trust for tools, MCP servers, Obsidian,
    /// and schedules (inheriting `config.permissions.deny` and configured MCP
    /// servers like [`Self::standard`]), while disabling `mcp-ui` (prevents
    /// empty stdout widget-only turns) and `threads`, and adding
    /// `claude`, `agy`, `hey-computer ask`, and `hey-computer coding` to
    /// `deny_commands` to prevent recursive CLI spawning or re-entering
    /// `hey-computer ask` while still permitting non-recursive subcommands like
    /// `projects`, `memory`, `recall`, and `schedule`.
    pub fn caller(config: &crate::config::Config) -> Self {
        let mut deny = config.permissions.deny.clone();
        for cmd in ["claude", "agy", "hey-computer ask", "hey-computer coding"] {
            if !deny.iter().any(|existing| existing == cmd) {
                deny.push(cmd.to_string());
            }
        }
        let mut known_mcp_servers: Vec<String> = config.mcp.keys().cloned().collect();
        for internal in [
            crate::mcp::INTERNAL_UI_MCP_SERVER,
            crate::config::INTERNAL_THREADS_MCP_SERVER,
            crate::config::INTERNAL_HOSTS_MCP_SERVER,
        ] {
            if !known_mcp_servers.iter().any(|s| s == internal) {
                known_mcp_servers.push(internal.to_string());
            }
        }
        Self {
            lane: PolicyLane::Caller,
            deny_commands: Policy::new(&deny),
            deny_tool_kinds: Vec::new(),
            deny_tool_names: UNSUPPORTED_BUILTIN_DENY_NAMES
                .iter()
                .map(|s| (*s).to_string())
                .collect(),
            allow_mcp: true,
            allow_mcp_ui: false,
            allow_threads: false,
            allow_hosts: false,
            allowed_mcp_servers: None,
            allowed_mcp_tools: Vec::new(),
            known_mcp_servers,
            allowed_read_paths: None,
            allowed_mcp_schema_agent_dir: None,
            always_proceed: false,
        }
    }

    /// For a host node's own agent: [`Self::caller`], plus what a node never
    /// runs for the server ([`MANDATORY_NODE_EXEC_DENY`]). It catches mistakes;
    /// a command can always be written so that no such list recognizes it.
    pub fn node_agent(config: &crate::config::Config) -> Self {
        let mut policy = Self::caller(config);
        policy.deny_commands = policy.deny_commands.with_mandatory_node_exec_deny();
        policy
    }

    /// Server-side coding sandbox `Caller`-lane policy (`SEC-7`): strictly
    /// read-only and fail-closed.
    ///
    /// Denies all mutating, exec, network, search, and unknown tool kinds
    /// (`RESTRICTED_DENY_KINDS`) and risky tool names (`RESTRICTED_DENY_NAMES`),
    /// disables all MCP servers (`allow_mcp = false`, `allowed_mcp_servers = Some(vec![])`,
    /// `allow_mcp_ui = false`, `allow_threads = false`, `allow_hosts = false`),
    /// and constrains filesystem reads strictly to the configured Obsidian vault
    /// root and/or the sandbox's bound project doc/memory directory (empty/deny-all
    /// if neither is configured — NEVER `None`).
    pub fn sandbox_caller(
        config: &crate::config::Config,
        bound_project_paths: Vec<PathBuf>,
    ) -> Self {
        let mut deny = config.permissions.deny.clone();
        for cmd in ["claude", "agy", "hey-computer ask", "hey-computer coding"] {
            if !deny.iter().any(|existing| existing == cmd) {
                deny.push(cmd.to_string());
            }
        }
        let mut known_mcp_servers: Vec<String> = config.mcp.keys().cloned().collect();
        for internal in [
            crate::mcp::INTERNAL_UI_MCP_SERVER,
            crate::config::INTERNAL_THREADS_MCP_SERVER,
            crate::config::INTERNAL_HOSTS_MCP_SERVER,
        ] {
            if !known_mcp_servers.iter().any(|s| s == internal) {
                known_mcp_servers.push(internal.to_string());
            }
        }
        let mut allowed_read_paths = Vec::new();
        if !config.instructions.vault.as_os_str().is_empty() {
            allowed_read_paths.push(config.instructions.vault.clone());
        }
        for path in bound_project_paths {
            if !path.as_os_str().is_empty() && !allowed_read_paths.iter().any(|p| p == &path) {
                allowed_read_paths.push(path);
            }
        }
        Self {
            lane: PolicyLane::SandboxCaller,
            deny_commands: Policy::new(&deny),
            deny_tool_kinds: RESTRICTED_DENY_KINDS
                .iter()
                .map(|s| (*s).to_string())
                .collect(),
            deny_tool_names: RESTRICTED_DENY_NAMES
                .iter()
                .map(|s| (*s).to_string())
                .collect(),
            allow_mcp: false,
            allow_mcp_ui: false,
            allow_threads: false,
            allow_hosts: false,
            allowed_mcp_servers: Some(Vec::new()),
            allowed_mcp_tools: Vec::new(),
            known_mcp_servers,
            allowed_read_paths: Some(allowed_read_paths),
            allowed_mcp_schema_agent_dir: None,
            always_proceed: false,
        }
    }

    /// Dedicated server-side phone-control sub-agent lane (`phone_task`).
    ///
    /// Strictly scoped to phone-control tools (`hosts/phone_*`,
    /// `hosts/host_open_url`, `hosts/host_clipboard_copy`), non-blocking
    /// progress notes (`threads/notify_user`), and reading screenshots/schemas
    /// under `artifacts_dir` / `agent_dir`. Denies shell commands, web/file
    /// writes, external MCP servers, `mcp-ui`, and recursive `hosts/phone_task`.
    pub fn phone_agent(
        artifacts_dir: Option<PathBuf>,
        agent_dir: Option<PathBuf>,
        always_proceed: bool,
    ) -> Self {
        let allowed_read_paths = artifacts_dir
            .filter(|p| !p.as_os_str().is_empty())
            .into_iter()
            .collect();
        let allowed_mcp_tools = [
            "hosts/phone_ui",
            "hosts/phone_screenshot",
            "hosts/phone_device",
            "hosts/phone_clock",
            "hosts/phone_notifications",
            "hosts/host_open_url",
            "hosts/host_clipboard_copy",
            "threads/notify_user",
        ]
        .iter()
        .map(|s| (*s).to_string())
        .collect();
        Self {
            lane: PolicyLane::PhoneAgent,
            deny_commands: Policy::new(&[]),
            deny_tool_kinds: RESTRICTED_DENY_KINDS
                .iter()
                .map(|s| (*s).to_string())
                .collect(),
            deny_tool_names: RESTRICTED_DENY_NAMES
                .iter()
                .map(|s| (*s).to_string())
                .collect(),
            allow_mcp: true,
            allow_mcp_ui: false,
            allow_threads: true,
            allow_hosts: true,
            allowed_mcp_servers: None,
            allowed_mcp_tools,
            known_mcp_servers: vec![
                crate::config::INTERNAL_HOSTS_MCP_SERVER.to_string(),
                crate::config::INTERNAL_THREADS_MCP_SERVER.to_string(),
                crate::mcp::INTERNAL_UI_MCP_SERVER.to_string(),
            ],
            allowed_read_paths: Some(allowed_read_paths),
            allowed_mcp_schema_agent_dir: agent_dir,
            always_proceed,
        }
    }

    /// Which lane this policy governs.
    pub fn lane(&self) -> PolicyLane {
        self.lane
    }

    /// Whether this policy governs a restricted, sandbox-caller, or phone-agent lane.
    pub fn is_restricted(&self) -> bool {
        matches!(
            self.lane,
            PolicyLane::Restricted | PolicyLane::SandboxCaller | PolicyLane::PhoneAgent
        )
    }

    /// Control whether this lane runs on an `always-proceed` agent where
    /// denied shell/MCP calls must abort immediately on `in_progress`.
    pub fn with_always_proceed(mut self, always_proceed: bool) -> Self {
        self.always_proceed = always_proceed;
        self
    }

    /// Control whether this lane may call the internal `threads` MCP server.
    pub fn with_allow_threads(mut self, allow: bool) -> Self {
        self.allow_threads = allow;
        self
    }

    /// Whether this lane allows calls to the internal `threads` MCP server.
    pub fn allows_threads(&self) -> bool {
        self.allow_threads
    }

    /// Control whether this lane may call the internal `hosts` MCP server.
    pub fn with_allow_hosts(mut self, allow: bool) -> Self {
        self.allow_hosts = allow;
        self
    }

    /// Whether this lane allows calls to the internal `hosts` MCP server.
    pub fn allows_hosts(&self) -> bool {
        self.allow_hosts
    }

    /// Return a copy of this policy scoped to a specific MCP server allowlist.
    pub fn with_mcp_servers(&self, allowed: Option<Vec<String>>) -> Self {
        let mut copy = self.clone();
        copy.allowed_mcp_servers = allowed;
        copy
    }

    /// Permit an explicit `"server/tool"` MCP subset (e.g. strictly read-only
    /// calendar lookups on a restricted enrichment turn).
    pub fn with_allowed_mcp_tools(mut self, tools: Vec<String>) -> Self {
        if !tools.is_empty() {
            self.allow_mcp = true;
        }
        self.allowed_mcp_tools = tools;
        self
    }

    /// Attach the full set of configured MCP server names for longest-prefix
    /// disambiguation on eager `mcp_<server>_<tool>` tool names.
    pub fn with_known_mcp_servers(mut self, known: Vec<String>) -> Self {
        self.known_mcp_servers = known;
        self
    }

    /// Restrict filesystem read tools (`kind == "read"` / `read_file`) to paths
    /// whose canonicalized target (resolving symlinks) falls inside one of
    /// `paths`. An empty list denies all filesystem reads.
    pub fn with_allowed_read_paths(mut self, paths: Vec<PathBuf>) -> Self {
        self.allowed_read_paths = Some(paths);
        self
    }

    /// Permit reading lazy MCP tool schema files under `<agent_dir>/.../mcp/`
    /// in a restricted lane (only set when `allowed_mcp_tools` is non-empty).
    pub fn with_allowed_mcp_schema_agent_dir(mut self, agent_dir: Option<PathBuf>) -> Self {
        self.allowed_mcp_schema_agent_dir = agent_dir;
        self
    }

    pub fn evaluate_permission(&self, params: &serde_json::Value) -> PermissionDecision {
        let Some(tool_call) = params.get("toolCall") else {
            return PermissionDecision::Allow;
        };
        match self.evaluate_tool_call(tool_call) {
            ToolDecision::Allow => PermissionDecision::Allow,
            ToolDecision::Deny { tag, detail, .. } => PermissionDecision::Deny { tag, detail },
        }
    }

    pub fn will_deny_update(&self, update: &serde_json::Value) -> bool {
        matches!(self.evaluate_tool_call(update), ToolDecision::Deny { .. })
    }

    /// Return structured denial metadata if `update` represents a tool call
    /// denied by this policy, including whether `status == "in_progress"`
    /// should abort the turn immediately.
    pub fn denied_update_info(&self, update: &serde_json::Value) -> Option<DeniedUpdate> {
        match self.evaluate_tool_call(update) {
            ToolDecision::Deny {
                tag,
                detail,
                source,
            } => Some(DeniedUpdate {
                tag,
                detail,
                abort_on_in_progress: self.is_restricted()
                    || matches!(source, DenySource::ToolName)
                    || (self.always_proceed
                        && matches!(source, DenySource::ShellCommand | DenySource::Mcp)),
                missing_read_path: matches!(source, DenySource::ReadPath { missing: true }),
            }),
            ToolDecision::Allow => None,
        }
    }

    fn evaluate_tool_call(&self, tool_call: &serde_json::Value) -> ToolDecision {
        let name = tool_call.get("name").and_then(serde_json::Value::as_str);
        // Handle lazy MCP dispatch tools (`call_mcp_tool`, `list_resources`,
        // `read_resource`) before `deny_tool_kinds` / shell deny-list checks.
        if crate::acp::is_lazy_mcp_tool(name) {
            let server = crate::acp::mcp_server_name(tool_call);
            let tool = crate::acp::mcp_tool_name(tool_call);
            let fallback = name.unwrap_or("call_mcp_tool");
            let detail = match (&server, &tool) {
                (Some(s), Some(t)) => format!("mcp:{s}/{t}"),
                (Some(s), None) if fallback == "call_mcp_tool" => format!("mcp:{s}"),
                (Some(s), None) => format!("mcp:{s}/{fallback}"),
                _ => fallback.to_string(),
            };
            if !self.allow_mcp {
                return ToolDecision::Deny {
                    tag: "mcp".to_string(),
                    detail,
                    source: DenySource::Mcp,
                };
            }
            if !self.allowed_mcp_tools.is_empty() {
                let allowed_exact = name == Some("call_mcp_tool")
                    && match (&server, &tool) {
                        (Some(s), Some(t)) => {
                            let candidate = format!("{s}/{t}");
                            self.allowed_mcp_tools
                                .iter()
                                .any(|entry| entry == &candidate)
                        }
                        _ => false,
                    };
                if !allowed_exact {
                    return ToolDecision::Deny {
                        tag: "mcp".to_string(),
                        detail,
                        source: DenySource::Mcp,
                    };
                }
            }
            if server.as_deref() == Some(crate::mcp::INTERNAL_UI_MCP_SERVER) {
                return if self.allow_mcp_ui {
                    ToolDecision::Allow
                } else {
                    ToolDecision::Deny {
                        tag: "mcp".to_string(),
                        detail,
                        source: DenySource::Mcp,
                    }
                };
            }
            if server.as_deref() == Some(crate::config::INTERNAL_THREADS_MCP_SERVER) {
                return if self.allow_threads {
                    ToolDecision::Allow
                } else {
                    ToolDecision::Deny {
                        tag: "mcp".to_string(),
                        detail,
                        source: DenySource::Mcp,
                    }
                };
            }
            if server.as_deref() == Some(crate::config::INTERNAL_HOSTS_MCP_SERVER) {
                return if self.allow_hosts {
                    ToolDecision::Allow
                } else {
                    ToolDecision::Deny {
                        tag: "mcp".to_string(),
                        detail,
                        source: DenySource::Mcp,
                    }
                };
            }
            if let Some(allowed) = &self.allowed_mcp_servers
                && !server
                    .as_deref()
                    .is_some_and(|s| allowed.iter().any(|a| a == s))
            {
                return ToolDecision::Deny {
                    tag: "mcp".to_string(),
                    detail,
                    source: DenySource::Mcp,
                };
            }
            return ToolDecision::Allow;
        }
        if let Some(mcp_name) = name.filter(|n| n.starts_with("mcp_")) {
            if !self.allow_mcp {
                return ToolDecision::Deny {
                    tag: "mcp".to_string(),
                    detail: mcp_name.to_string(),
                    source: DenySource::Mcp,
                };
            }
            if !self.allowed_mcp_tools.is_empty() {
                let matched = self.allowed_mcp_tools.iter().any(|entry| {
                    entry
                        .split_once('/')
                        .is_some_and(|(s, t)| mcp_name == format!("mcp_{s}_{t}"))
                });
                if !matched {
                    return ToolDecision::Deny {
                        tag: "mcp".to_string(),
                        detail: mcp_name.to_string(),
                        source: DenySource::Mcp,
                    };
                }
            }
            if mcp_name.starts_with(&format!("mcp_{}_", crate::mcp::INTERNAL_UI_MCP_SERVER)) {
                return if self.allow_mcp_ui {
                    ToolDecision::Allow
                } else {
                    ToolDecision::Deny {
                        tag: "mcp".to_string(),
                        detail: mcp_name.to_string(),
                        source: DenySource::Mcp,
                    }
                };
            }
            let threads_prefix = format!("mcp_{}_", crate::config::INTERNAL_THREADS_MCP_SERVER);
            let longer_known_threads_prefix = self.known_mcp_servers.iter().any(|s| {
                s.len() > crate::config::INTERNAL_THREADS_MCP_SERVER.len()
                    && mcp_name.starts_with(&format!("mcp_{s}_"))
            });
            if !longer_known_threads_prefix && mcp_name.starts_with(&threads_prefix) {
                return if self.allow_threads {
                    ToolDecision::Allow
                } else {
                    ToolDecision::Deny {
                        tag: "mcp".to_string(),
                        detail: mcp_name.to_string(),
                        source: DenySource::Mcp,
                    }
                };
            }
            let hosts_prefix = format!("mcp_{}_", crate::config::INTERNAL_HOSTS_MCP_SERVER);
            let longer_known_hosts_prefix = self.known_mcp_servers.iter().any(|s| {
                s.len() > crate::config::INTERNAL_HOSTS_MCP_SERVER.len()
                    && mcp_name.starts_with(&format!("mcp_{s}_"))
            });
            if !longer_known_hosts_prefix && mcp_name.starts_with(&hosts_prefix) {
                return if self.allow_hosts {
                    ToolDecision::Allow
                } else {
                    ToolDecision::Deny {
                        tag: "mcp".to_string(),
                        detail: mcp_name.to_string(),
                        source: DenySource::Mcp,
                    }
                };
            }
            if let Some(allowed) = &self.allowed_mcp_servers {
                let is_allowed = if !self.known_mcp_servers.is_empty() {
                    let matched_server = self
                        .known_mcp_servers
                        .iter()
                        .filter(|s| mcp_name.starts_with(&format!("mcp_{s}_")))
                        .max_by_key(|s| s.len());
                    matched_server.is_some_and(|srv| allowed.iter().any(|a| a == srv))
                } else {
                    allowed
                        .iter()
                        .any(|s| mcp_name.starts_with(&format!("mcp_{s}_")))
                };
                if !is_allowed {
                    return ToolDecision::Deny {
                        tag: "mcp".to_string(),
                        detail: mcp_name.to_string(),
                        source: DenySource::Mcp,
                    };
                }
            }
            return ToolDecision::Allow;
        }

        let kind = tool_call
            .get("kind")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("other");
        let command = crate::acp::tool_command(tool_call);
        if self.deny_tool_kinds.iter().any(|k| k == kind) {
            let detail = command
                .or_else(|| {
                    tool_call
                        .get("title")
                        .and_then(serde_json::Value::as_str)
                        .map(String::from)
                })
                .or_else(|| name.map(String::from))
                .unwrap_or_else(|| kind.to_string());
            return ToolDecision::Deny {
                tag: kind.to_string(),
                detail,
                source: DenySource::ToolKind,
            };
        }
        if let Some(tool_name) = name
            && self
                .deny_tool_names
                .iter()
                .any(|denied| denied.eq_ignore_ascii_case(tool_name))
        {
            let detail = command
                .or_else(|| {
                    tool_call
                        .get("title")
                        .and_then(serde_json::Value::as_str)
                        .map(String::from)
                })
                .unwrap_or_else(|| tool_name.to_string());
            return ToolDecision::Deny {
                tag: tool_name.to_string(),
                detail,
                source: DenySource::ToolName,
            };
        }
        if let Some(cmd) = command
            && let Some(word) = self.deny_commands.denied_word(&cmd)
        {
            return ToolDecision::Deny {
                tag: word,
                detail: cmd,
                source: DenySource::ShellCommand,
            };
        }
        if self.allowed_read_paths.is_some() {
            let is_read = is_read_tool_call(tool_call);
            let paths = extract_read_paths(tool_call);
            if is_read || !paths.is_empty() {
                if paths.is_empty() {
                    let tool_label = name.unwrap_or(kind);
                    return ToolDecision::Deny {
                        tag: "read".to_string(),
                        detail: format!("{tool_label} (missing path)"),
                        source: DenySource::ReadPath { missing: true },
                    };
                }
                for raw_path in &paths {
                    if !self.is_allowed_read_path(raw_path) {
                        let tool_label = name.unwrap_or("read");
                        return ToolDecision::Deny {
                            tag: "read".to_string(),
                            detail: format!("{tool_label}: {raw_path}"),
                            source: DenySource::ReadPath { missing: false },
                        };
                    }
                }
            }
        }
        ToolDecision::Allow
    }

    fn is_allowed_read_path(&self, raw_path: &str) -> bool {
        if raw_path.is_empty() || raw_path.contains('\0') {
            return false;
        }
        let candidate = Path::new(raw_path);
        if !candidate.is_absolute() {
            return false;
        }
        let Ok(canon_target) = std::fs::canonicalize(candidate) else {
            return false;
        };
        if let Some(roots) = &self.allowed_read_paths {
            for root in roots {
                if root.as_os_str().is_empty() {
                    continue;
                }
                if let Ok(canon_root) = std::fs::canonicalize(root)
                    && canon_target.starts_with(&canon_root)
                {
                    return true;
                }
            }
        }
        if let Some(agent_dir) = &self.allowed_mcp_schema_agent_dir
            && !agent_dir.as_os_str().is_empty()
            && let Ok(canon_agent_dir) = std::fs::canonicalize(agent_dir)
            && is_canonical_mcp_schema_path(&canon_target, &canon_agent_dir)
        {
            return true;
        }
        false
    }
}

fn is_read_tool_call(tool_call: &serde_json::Value) -> bool {
    let kind = tool_call.get("kind").and_then(serde_json::Value::as_str);
    let name = tool_call.get("name").and_then(serde_json::Value::as_str);
    kind == Some("read") || name.is_some_and(|n| n.eq_ignore_ascii_case("read_file"))
}

/// Extract all non-empty file path strings referenced by a tool call across
/// `rawInput`, `args`, and `locations`.
pub fn extract_read_paths(tool_call: &serde_json::Value) -> Vec<String> {
    const PATH_KEYS: &[&str] = &[
        "Path",
        "path",
        "file_path",
        "FilePath",
        "filePath",
        "AbsolutePath",
        "absolutePath",
        "TargetFile",
        "targetFile",
        "target_file",
        "DirectoryPath",
        "directoryPath",
        "SearchPath",
        "searchPath",
        "SourcePath",
        "sourcePath",
        "file",
    ];
    let mut paths = Vec::new();
    for container in ["rawInput", "args"] {
        if let Some(input) = tool_call.get(container) {
            for field in PATH_KEYS {
                if let Some(p) = input
                    .get(*field)
                    .and_then(serde_json::Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    && !paths.iter().any(|existing| existing == p)
                {
                    paths.push(p.to_string());
                }
            }
        }
    }
    if let Some(locs) = tool_call
        .get("locations")
        .and_then(serde_json::Value::as_array)
    {
        for loc in locs {
            if let Some(p) = loc
                .get("path")
                .and_then(serde_json::Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                && !paths.iter().any(|existing| existing == p)
            {
                paths.push(p.to_string());
            }
        }
    }
    paths
}

/// Returns true iff `canon_target` lies inside `<canon_agent_dir>/.../mcp/...`
/// (excluding `workspace/`), ensuring secrets like `config/mcp_config.json` and
/// `antigravity-cli/mcp_oauth_tokens.json` are never matched.
fn is_canonical_mcp_schema_path(canon_target: &Path, canon_agent_dir: &Path) -> bool {
    let Ok(rel) = canon_target.strip_prefix(canon_agent_dir) else {
        return false;
    };
    if rel.starts_with("workspace") {
        return false;
    }
    let Some(parent) = rel.parent() else {
        return false;
    };
    parent
        .components()
        .any(|c| matches!(c, Component::Normal(s) if s == "mcp"))
}

/// The words in command position in a shell line: the first word of every
/// simple command, past variable assignments and wrappers, as base names.
/// Recurses into `sh -c '…'`, shell heredocs, and `$( … )`, a few levels deep.
pub fn command_words(line: &str, depth: usize) -> Vec<String> {
    collect_command_words(line, depth, false)
}

fn collect_command_words(line: &str, depth: usize, include_subcommands: bool) -> Vec<String> {
    let mut found = Vec::new();
    if depth > 4 {
        return found;
    }
    let (segments, subs) = split_commands_and_substitutions(line);
    for segment in segments {
        let words = split_words(&segment.text);
        let mut i = 0;
        // Assignments and POSIX shell prefix keywords before the command:
        // `FOO=1 sudo …`, `! sudo id`, `if true; then sudo id; fi`,
        // `while true; do sudo id; done`.
        while i < words.len()
            && (is_assignment(&words[i]) || SHELL_PREFIX_KEYWORDS.contains(&words[i].as_str()))
        {
            i += 1;
        }
        // Wrappers, with their options and (for timeout, nice -n) arguments.
        while i < words.len() {
            let name = base_name(&words[i]);
            if !WRAPPERS.contains(&name.as_str()) {
                break;
            }
            found.push(name.clone());
            i += 1;
            // Options, assignments (`env`) and numbers (`timeout 5`,
            // `nice -n 5`) belong to the wrapper.
            while i < words.len()
                && (words[i].starts_with('-')
                    || is_assignment(&words[i])
                    || looks_like_duration(&words[i]))
            {
                if words[i] == "--" {
                    i += 1;
                    break;
                }
                if name == "env" {
                    if words[i] == "-S" || words[i] == "--split-string" {
                        if let Some(split_arg) = words.get(i + 1) {
                            found.extend(collect_command_words(
                                split_arg,
                                depth + 1,
                                include_subcommands,
                            ));
                        }
                        i += 2;
                        continue;
                    }
                    if let Some(rest) = words[i]
                        .strip_prefix("--split-string=")
                        .or_else(|| words[i].strip_prefix("-S").filter(|r| !r.is_empty()))
                    {
                        found.extend(collect_command_words(rest, depth + 1, include_subcommands));
                        i += 1;
                        continue;
                    }
                }
                if takes_value(&name, &words[i]) {
                    i += 1;
                }
                i += 1;
            }
        }
        let Some(word) = words.get(i) else {
            continue;
        };
        let name = base_name(word);
        if name == "eval" {
            let mut eval_start = i + 1;
            if words.get(eval_start).map(String::as_str) == Some("--") {
                eval_start += 1;
            }
            if eval_start < words.len() {
                let eval_line = words[eval_start..].join(" ");
                found.extend(collect_command_words(
                    &eval_line,
                    depth + 1,
                    include_subcommands,
                ));
            }
        } else if SHELLS.contains(&name.as_str()) {
            for script in shell_scripts(&name, &words[i + 1..]) {
                found.extend(collect_command_words(
                    script,
                    depth + 1,
                    include_subcommands,
                ));
            }
            for body in &segment.heredoc_bodies {
                found.extend(collect_command_words(body, depth + 1, include_subcommands));
            }
        }
        if include_subcommands {
            let mut j = i + 1;
            while let Some(arg) = words.get(j) {
                if arg == "--" {
                    j += 1;
                    break;
                }
                if arg.starts_with('-') {
                    if matches!(
                        arg.as_str(),
                        "--config" | "--socket" | "--state-dir" | "--log-level"
                    ) {
                        j += 1;
                    }
                    j += 1;
                    continue;
                }
                break;
            }
            if let Some(sub) = words.get(j) {
                found.push(format!("{name} {}", base_name(sub)));
            }
        }
        found.push(name);
    }
    for inner in subs {
        found.extend(collect_command_words(
            &inner,
            depth + 1,
            include_subcommands,
        ));
    }
    found
}

/// Command strings passed to a shell invocation via `-c` (including combined
/// short flags such as `-lc`, `-ec`, `-ce`, `-xec`), and for `fish` also
/// `--command`, `-C`, and `--init-command`.
fn shell_scripts<'a>(shell: &str, args: &'a [String]) -> Vec<&'a str> {
    if shell == "fish" {
        return fish_scripts(args);
    }
    let mut saw_c = false;
    let mut j = 0;
    while j < args.len() {
        let arg = args[j].as_str();
        if arg == "--" || arg == "-" {
            j += 1;
            break;
        }
        if arg.starts_with("--") {
            if matches!(arg, "--rcfile" | "--init-file") {
                j += 1;
            }
            j += 1;
            continue;
        }
        if (arg.starts_with('-') || arg.starts_with('+')) && arg.len() > 1 {
            let flags = &arg[1..];
            if arg.starts_with('-') && flags.contains('c') {
                saw_c = true;
            }
            // `-o OPT` / `+o OPT` (and bash's `-O OPT` / `+O OPT`) consume the
            // next word as the option name; leave it alone if it looks like
            // another flag (e.g. `sh -oerrexit -c …`).
            let takes_opt_name = flags.contains('o') || (shell == "bash" && flags.contains('O'));
            if takes_opt_name
                && let Some(next) = args.get(j + 1)
                && !next.starts_with(['-', '+'])
            {
                j += 1;
            }
            j += 1;
            continue;
        }
        break;
    }
    if saw_c && let Some(script) = args.get(j) {
        vec![script.as_str()]
    } else {
        Vec::new()
    }
}

fn fish_scripts(args: &[String]) -> Vec<&str> {
    let mut scripts = Vec::new();
    let mut j = 0;
    while j < args.len() {
        let arg = args[j].as_str();
        if arg == "--" || arg == "-" {
            break;
        }
        if let Some(script) = arg
            .strip_prefix("--command=")
            .or_else(|| arg.strip_prefix("--init-command="))
        {
            scripts.push(script);
            j += 1;
            continue;
        }
        if matches!(arg, "--command" | "--init-command") {
            if let Some(script) = args.get(j + 1) {
                scripts.push(script.as_str());
            }
            j += 2;
            continue;
        }
        if arg.starts_with("--") {
            if matches!(
                arg,
                "--features" | "--profile" | "--profile-startup" | "--debug" | "--debug-output"
            ) {
                j += 1;
            }
            j += 1;
            continue;
        }
        if let Some(flags) = arg.strip_prefix('-')
            && !flags.is_empty()
        {
            let mut consumed_next = false;
            for (idx, ch) in flags.char_indices() {
                let rest = &flags[idx + ch.len_utf8()..];
                match ch {
                    'c' | 'C' => {
                        if !rest.is_empty() {
                            scripts.push(rest);
                        } else if let Some(script) = args.get(j + 1) {
                            scripts.push(script.as_str());
                            consumed_next = true;
                        }
                        break;
                    }
                    'f' | 'p' | 'd' | 'o' => {
                        if rest.is_empty() {
                            consumed_next = true;
                        }
                        break;
                    }
                    _ => {}
                }
            }
            j += if consumed_next { 2 } else { 1 };
            continue;
        }
        break;
    }
    scripts
}

fn is_assignment(word: &str) -> bool {
    match word.split_once('=') {
        Some((name, _)) => {
            !name.is_empty()
                && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
                && !name.starts_with(|c: char| c.is_ascii_digit())
        }
        None => false,
    }
}

fn looks_like_duration(word: &str) -> bool {
    let digits = word.strip_suffix(['s', 'm', 'h', 'd']).unwrap_or(word);
    !digits.is_empty() && digits.chars().all(|c| c.is_ascii_digit() || c == '.')
}

fn base_name(word: &str) -> String {
    Path::new(word)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| word.to_string())
}

#[derive(Debug, Clone)]
struct PendingHeredoc {
    delimiter: String,
    strip_tabs: bool,
    quoted: bool,
    segment_idx: usize,
}

#[derive(Debug, Clone)]
struct CommandSegment {
    text: String,
    heredoc_bodies: Vec<String>,
}

enum SubContext {
    CommandSub {
        parens: usize,
        pending_heredocs: VecDeque<PendingHeredoc>,
    },
    Double,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Quote {
    Single,
    Double,
    AnsiC,
}

fn next_char(line: &str, pos: usize) -> usize {
    line[pos..]
        .chars()
        .next()
        .map_or(line.len(), |c| pos + c.len_utf8())
}

fn skip_escaped(line: &str, backslash_pos: usize) -> usize {
    let after = backslash_pos + 1;
    if after < line.len() {
        next_char(line, after)
    } else {
        line.len()
    }
}

/// Whether `line[pos]` (`#`) starts a shell comment (must be at token start,
/// outside quotes — never inside words like `.#myhost` or `${#arr[@]}`).
fn is_comment_start(line: &str, pos: usize) -> bool {
    let bytes = line.as_bytes();
    bytes.get(pos) == Some(&b'#')
        && (pos == 0
            || matches!(
                bytes[pos - 1],
                b' ' | b'\t' | b'\r' | b'\n' | b';' | b'&' | b'|' | b'(' | b')' | b'{' | b'}'
            ))
}

/// Advance from `#` up to (but not consuming) the terminating `\n` or EOF so
/// the caller still processes the newline (and any queued heredocs on the line).
fn skip_comment(line: &str, start: usize) -> usize {
    match line.as_bytes()[start..].iter().position(|&b| b == b'\n') {
        Some(rel) => start + rel,
        None => line.len(),
    }
}

/// Parse a POSIX heredoc redirect starting at `<<` (caller ensures it is NOT
/// `<<<`). Returns `(delimiter, strip_tabs, quoted, next_pos)`.
fn parse_heredoc_op(line: &str, pos: usize) -> Option<(String, bool, bool, usize)> {
    let bytes = line.as_bytes();
    if bytes.get(pos) != Some(&b'<')
        || bytes.get(pos + 1) != Some(&b'<')
        || bytes.get(pos + 2) == Some(&b'<')
    {
        return None;
    }
    let mut p = pos + 2;
    let strip_tabs = bytes.get(p) == Some(&b'-');
    if strip_tabs {
        p += 1;
    }
    while p < bytes.len() && matches!(bytes[p], b' ' | b'\t') {
        p += 1;
    }
    let mut delimiter = String::new();
    let mut quoted = false;
    let mut saw_token = false;
    while p < bytes.len() {
        match bytes[p] {
            b' ' | b'\t' | b'\r' | b'\n' | b';' | b'&' | b'|' | b'(' | b')' | b'{' | b'}'
            | b'<' | b'>' => break,
            b'\'' => {
                quoted = true;
                saw_token = true;
                p += 1;
                let start = p;
                match bytes[p..].iter().position(|&b| b == b'\'') {
                    Some(rel) => {
                        delimiter.push_str(&line[start..start + rel]);
                        p = start + rel + 1;
                    }
                    None => {
                        delimiter.push_str(&line[start..]);
                        p = bytes.len();
                    }
                }
            }
            b'"' => {
                quoted = true;
                saw_token = true;
                p += 1;
                while p < bytes.len() {
                    match bytes[p] {
                        b'"' => {
                            p += 1;
                            break;
                        }
                        b'\\' if p + 1 < bytes.len() => {
                            let next = bytes[p + 1];
                            if matches!(next, b'"' | b'\\' | b'$' | b'`') {
                                delimiter.push(next as char);
                                p += 2;
                            } else if next == b'\n' {
                                p += 2;
                            } else {
                                delimiter.push('\\');
                                p += 1;
                            }
                        }
                        _ => {
                            let next = next_char(line, p);
                            delimiter.push_str(&line[p..next]);
                            p = next;
                        }
                    }
                }
            }
            b'\\' => {
                quoted = true;
                saw_token = true;
                if p + 1 < bytes.len() {
                    if bytes[p + 1] == b'\n' {
                        p += 2;
                    } else {
                        let next = next_char(line, p + 1);
                        delimiter.push_str(&line[p + 1..next]);
                        p = next;
                    }
                } else {
                    p += 1;
                }
            }
            _ => {
                saw_token = true;
                let next = next_char(line, p);
                delimiter.push_str(&line[p..next]);
                p = next;
            }
        }
    }
    if !saw_token {
        return None;
    }
    Some((delimiter, strip_tabs, quoted, p))
}

/// Consume all queued heredoc bodies starting immediately after a `\n`.
/// Returns `(segment_idx, body_slice, quoted)` tuples in FIFO order and the
/// byte offset after the last closing delimiter line (or EOF).
fn consume_pending_heredocs<'a>(
    line: &'a str,
    after_newline: usize,
    pending: &mut VecDeque<PendingHeredoc>,
) -> (Vec<(usize, &'a str, bool)>, usize) {
    let bytes = line.as_bytes();
    let mut pos = after_newline;
    let mut bodies = Vec::new();
    while let Some(hd) = pending.pop_front() {
        let body_start = pos;
        let mut matched = false;
        while pos < bytes.len() {
            let line_start = pos;
            let (line_end, next_line) = match bytes[pos..].iter().position(|&b| b == b'\n') {
                Some(rel) => (pos + rel, pos + rel + 1),
                None => (bytes.len(), bytes.len()),
            };
            let raw = &line[line_start..line_end];
            let trimmed = raw.strip_suffix('\r').unwrap_or(raw);
            let candidate = if hd.strip_tabs {
                trimmed.trim_start_matches('\t')
            } else {
                trimmed
            };
            if candidate == hd.delimiter {
                bodies.push((hd.segment_idx, &line[body_start..line_start], hd.quoted));
                pos = next_line;
                matched = true;
                break;
            }
            pos = next_line;
        }
        if !matched {
            bodies.push((hd.segment_idx, &line[body_start..bytes.len()], hd.quoted));
        }
    }
    (bodies, pos)
}

/// Extract `$( … )` and backtick command substitutions from an **unquoted**
/// heredoc body. Unlike normal shell syntax, `'` and `"` are NOT quoting
/// characters inside an unquoted heredoc; only `\$`, `` \` ``, `\\`, and
/// `\<newline>` escape.
fn heredoc_substitutions(body: &str) -> Vec<String> {
    let mut found = Vec::new();
    let bytes = body.as_bytes();
    let mut pos = 0;
    while pos < bytes.len() {
        match bytes[pos] {
            b'\\' if pos + 1 < bytes.len() => {
                if matches!(bytes[pos + 1], b'$' | b'`' | b'\\' | b'\n') {
                    pos += 2;
                } else {
                    pos += 1;
                }
            }
            b'$' if bytes.get(pos + 1) == Some(&b'(') => {
                let start = pos + 2;
                let (end, next) = scan_command_sub(body, start);
                found.push(body[start..end].to_string());
                pos = next;
            }
            b'`' => {
                let (inner, next) = scan_backtick(body, pos + 1, false);
                found.push(inner);
                pos = next;
            }
            _ => pos = next_char(body, pos),
        }
    }
    found
}

/// Skip past the closing `'` of a single-quoted string (`start` is after the
/// opening `'`). Backslashes are not special inside `'…'`.
fn skip_single_quote(line: &str, start: usize) -> usize {
    match line.as_bytes()[start..].iter().position(|&b| b == b'\'') {
        Some(rel) => start + rel + 1,
        None => line.len(),
    }
}

/// Skip past the closing `'` of an ANSI-C `$'…'` string (`start` is after `$'`).
fn skip_ansi_c_quote(line: &str, start: usize) -> usize {
    let bytes = line.as_bytes();
    let mut pos = start;
    while pos < bytes.len() {
        match bytes[pos] {
            b'\\' => pos = skip_escaped(line, pos),
            b'\'' => return pos + 1,
            _ => pos = next_char(line, pos),
        }
    }
    line.len()
}

/// Scan from right after an opening `` ` `` to its matching unescaped `` ` ``
/// (or EOF), returning the one-level-unescaped command text and the byte index
/// after the closing `` ` ``.
fn scan_backtick(line: &str, start: usize, in_double: bool) -> (String, usize) {
    let mut inner = String::new();
    let bytes = line.as_bytes();
    let mut pos = start;
    while pos < bytes.len() {
        match bytes[pos] {
            b'`' => return (inner, pos + 1),
            b'\\' if pos + 1 < bytes.len() => {
                let next = bytes[pos + 1];
                if matches!(next, b'$' | b'`' | b'\\') || (in_double && next == b'"') {
                    inner.push(next as char);
                    pos += 2;
                } else {
                    inner.push('\\');
                    pos += 1;
                }
            }
            _ => {
                let Some(ch) = line[pos..].chars().next() else {
                    break;
                };
                inner.push(ch);
                pos += ch.len_utf8();
            }
        }
    }
    (inner, pos)
}

/// Scan from right after `$(` to its matching `)` (respecting nested quotes,
/// `$'…'`, backticks, escapes, comments, heredocs, subshells, and nested
/// `$(…)`). Returns `(content_end, next_pos)`.
fn scan_command_sub(line: &str, start: usize) -> (usize, usize) {
    let bytes = line.as_bytes();
    let mut stack = vec![SubContext::CommandSub {
        parens: 1,
        pending_heredocs: VecDeque::new(),
    }];
    let mut pos = start;
    while pos < bytes.len() {
        let Some(top) = stack.last_mut() else {
            break;
        };
        match top {
            SubContext::Double => match bytes[pos] {
                b'"' => {
                    stack.pop();
                    pos += 1;
                }
                b'\\' => pos = skip_escaped(line, pos),
                b'$' if bytes.get(pos + 1) == Some(&b'(') => {
                    stack.push(SubContext::CommandSub {
                        parens: 1,
                        pending_heredocs: VecDeque::new(),
                    });
                    pos += 2;
                }
                b'`' => {
                    let (_, next) = scan_backtick(line, pos + 1, true);
                    pos = next;
                }
                _ => pos = next_char(line, pos),
            },
            SubContext::CommandSub {
                parens,
                pending_heredocs,
            } => match bytes[pos] {
                b'\\' => pos = skip_escaped(line, pos),
                b'\'' => pos = skip_single_quote(line, pos + 1),
                b'$' if bytes.get(pos + 1) == Some(&b'\'') => {
                    pos = skip_ansi_c_quote(line, pos + 2);
                }
                b'$' if bytes.get(pos + 1) == Some(&b'(') => {
                    stack.push(SubContext::CommandSub {
                        parens: 1,
                        pending_heredocs: VecDeque::new(),
                    });
                    pos += 2;
                }
                b'"' => {
                    stack.push(SubContext::Double);
                    pos += 1;
                }
                b'`' => {
                    let (_, next) = scan_backtick(line, pos + 1, false);
                    pos = next;
                }
                b'#' if is_comment_start(line, pos) => {
                    pos = skip_comment(line, pos);
                }
                b'<' if bytes.get(pos + 1) == Some(&b'<') => {
                    if bytes.get(pos + 2) == Some(&b'<') {
                        pos += 3;
                    } else if let Some((delimiter, strip_tabs, quoted, next)) =
                        parse_heredoc_op(line, pos)
                    {
                        pending_heredocs.push_back(PendingHeredoc {
                            delimiter,
                            strip_tabs,
                            quoted,
                            segment_idx: 0,
                        });
                        pos = next;
                    } else {
                        pos += 2;
                    }
                }
                b'\n' => {
                    pos += 1;
                    if !pending_heredocs.is_empty() {
                        let (_, next) = consume_pending_heredocs(line, pos, pending_heredocs);
                        pos = next;
                    }
                }
                b'(' => {
                    *parens += 1;
                    pos += 1;
                }
                b')' => {
                    *parens -= 1;
                    if *parens == 0 {
                        stack.pop();
                        if stack.is_empty() {
                            return (pos, pos + 1);
                        }
                    }
                    pos += 1;
                }
                _ => pos = next_char(line, pos),
            },
        }
    }
    (line.len(), line.len())
}

/// Split at `;`, `&`, `|`, newlines and parentheses outside quotes/comments/heredocs,
/// while simultaneously extracting `$( … )` and backtick command substitutions
/// (skipping quoted heredoc bodies and comments, and scanning unquoted heredoc
/// bodies with heredoc-specific expansion rules).
fn split_commands_and_substitutions(line: &str) -> (Vec<CommandSegment>, Vec<String>) {
    let mut segments: Vec<CommandSegment> = Vec::new();
    let mut subs: Vec<String> = Vec::new();
    let mut pending_heredocs: VecDeque<PendingHeredoc> = VecDeque::new();
    let mut current = String::new();
    let mut in_double = false;
    let bytes = line.as_bytes();
    let mut pos = 0;
    while pos < bytes.len() {
        if in_double {
            match bytes[pos] {
                b'"' => {
                    in_double = false;
                    current.push('"');
                    pos += 1;
                }
                b'\\' => {
                    let next = skip_escaped(line, pos);
                    current.push_str(&line[pos..next]);
                    pos = next;
                }
                b'$' if bytes.get(pos + 1) == Some(&b'(') => {
                    let start = pos + 2;
                    let (end, next) = scan_command_sub(line, start);
                    subs.push(line[start..end].to_string());
                    current.push_str(&line[pos..next]);
                    pos = next;
                }
                b'`' => {
                    let (inner, next) = scan_backtick(line, pos + 1, true);
                    subs.push(inner);
                    current.push_str(&line[pos..next]);
                    pos = next;
                }
                _ => {
                    let next = next_char(line, pos);
                    current.push_str(&line[pos..next]);
                    pos = next;
                }
            }
        } else {
            match bytes[pos] {
                b'\'' => {
                    let next = skip_single_quote(line, pos + 1);
                    current.push_str(&line[pos..next]);
                    pos = next;
                }
                b'$' if bytes.get(pos + 1) == Some(&b'\'') => {
                    let next = skip_ansi_c_quote(line, pos + 2);
                    current.push_str(&line[pos..next]);
                    pos = next;
                }
                b'"' => {
                    in_double = true;
                    current.push('"');
                    pos += 1;
                }
                b'\\' => {
                    let next = skip_escaped(line, pos);
                    current.push_str(&line[pos..next]);
                    pos = next;
                }
                b'$' if bytes.get(pos + 1) == Some(&b'(') => {
                    let start = pos + 2;
                    let (end, next) = scan_command_sub(line, start);
                    subs.push(line[start..end].to_string());
                    current.push_str(&line[pos..next]);
                    pos = next;
                }
                b'`' => {
                    let (inner, next) = scan_backtick(line, pos + 1, false);
                    subs.push(inner);
                    current.push_str(&line[pos..next]);
                    pos = next;
                }
                b'#' if is_comment_start(line, pos) => {
                    pos = skip_comment(line, pos);
                }
                b'<' if bytes.get(pos + 1) == Some(&b'<') => {
                    if bytes.get(pos + 2) == Some(&b'<') {
                        current.push_str("<<<");
                        pos += 3;
                    } else if let Some((delimiter, strip_tabs, quoted, next)) =
                        parse_heredoc_op(line, pos)
                    {
                        current.push_str(&line[pos..next]);
                        pending_heredocs.push_back(PendingHeredoc {
                            delimiter,
                            strip_tabs,
                            quoted,
                            segment_idx: segments.len(),
                        });
                        pos = next;
                    } else {
                        current.push_str("<<");
                        pos += 2;
                    }
                }
                b'\n' => {
                    segments.push(CommandSegment {
                        text: std::mem::take(&mut current),
                        heredoc_bodies: Vec::new(),
                    });
                    pos += 1;
                    if !pending_heredocs.is_empty() {
                        let (bodies, next) =
                            consume_pending_heredocs(line, pos, &mut pending_heredocs);
                        for (seg_idx, body, quoted) in bodies {
                            if !quoted {
                                subs.extend(heredoc_substitutions(body));
                            }
                            if let Some(seg) = segments.get_mut(seg_idx) {
                                seg.heredoc_bodies.push(body.to_string());
                            }
                        }
                        pos = next;
                    }
                }
                b';' | b'&' | b'|' | b'(' | b')' | b'{' | b'}' => {
                    segments.push(CommandSegment {
                        text: std::mem::take(&mut current),
                        heredoc_bodies: Vec::new(),
                    });
                    pos += 1;
                }
                _ => {
                    let next = next_char(line, pos);
                    current.push_str(&line[pos..next]);
                    pos = next;
                }
            }
        }
    }
    segments.push(CommandSegment {
        text: current,
        heredoc_bodies: Vec::new(),
    });
    segments.retain(|s| !s.text.trim().is_empty());
    (segments, subs)
}

/// Words of one simple command, with quotes removed.
fn split_words(segment: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut current = String::new();
    let mut in_word = false;
    let mut quote: Option<Quote> = None;
    let mut chars = segment.chars().peekable();
    while let Some(c) = chars.next() {
        match (quote, c) {
            (Some(Quote::Single), '\'') => quote = None,
            (Some(Quote::Single), c) => current.push(c),
            (Some(Quote::AnsiC), '\'') => quote = None,
            (Some(Quote::AnsiC), '\\') => {
                if let Some(next) = chars.next() {
                    match next {
                        'n' => current.push('\n'),
                        'r' => current.push('\r'),
                        't' => current.push('\t'),
                        '\'' => current.push('\''),
                        '"' => current.push('"'),
                        '\\' => current.push('\\'),
                        other => {
                            current.push('\\');
                            current.push(other);
                        }
                    }
                }
            }
            (Some(Quote::AnsiC), c) => current.push(c),
            (Some(Quote::Double), '"') => quote = None,
            (Some(Quote::Double), '\\') => {
                if let Some(next) = chars.next() {
                    match next {
                        '$' | '`' | '"' | '\\' => current.push(next),
                        '\n' => {}
                        other => {
                            current.push('\\');
                            current.push(other);
                        }
                    }
                }
            }
            (Some(Quote::Double), c) => current.push(c),
            (None, '$') if chars.peek() == Some(&'\'') => {
                chars.next();
                quote = Some(Quote::AnsiC);
                in_word = true;
            }
            (None, '$') if chars.peek() == Some(&'"') => {
                chars.next();
                quote = Some(Quote::Double);
                in_word = true;
            }
            (None, '\'') => {
                quote = Some(Quote::Single);
                in_word = true;
            }
            (None, '"') => {
                quote = Some(Quote::Double);
                in_word = true;
            }
            (None, '\\') => {
                if let Some(next) = chars.next() {
                    if next != '\n' {
                        current.push(next);
                        in_word = true;
                    }
                } else {
                    in_word = true;
                }
            }
            (None, c) if c.is_whitespace() => {
                if in_word {
                    words.push(std::mem::take(&mut current));
                    in_word = false;
                }
            }
            (None, c) => {
                current.push(c);
                in_word = true;
            }
        }
    }
    if in_word {
        words.push(current);
    }
    words
}

#[cfg(test)]
mod tests {
    use super::*;

    fn policy() -> Policy {
        Policy::new(&["sudo", "su", "doas", "pkexec", "run0"].map(String::from))
    }

    #[test]
    fn refuses_privilege_escalation_in_command_position() {
        let p = policy();
        for line in [
            "sudo -n true",
            "/run/wrappers/bin/sudo systemctl restart foo",
            "FOO=1 sudo ls",
            "env sudo ls",
            "env -i PATH=/bin sudo ls",
            "timeout 5 sudo ls",
            "nice -n 5 pkexec true",
            "true && sudo ls",
            "ls | sudo tee /etc/x",
            "echo hi; su -c id",
            "bash -c 'sudo ls'",
            "sh -c \"doas id\"",
            "echo $(sudo cat /etc/shadow)",
            "(run0 id)",
            "`sudo id`",
            // Out of the service through the user manager, where
            // NoNewPrivileges does not hold.
            "systemd-run --user --pipe --wait sudo -n true",
            "systemd-run --user --wait --pipe --quiet --collect -u probe sudo -n true",
            "systemd-run --user -p NoNewPrivileges=no --unit=x -- sudo id",
            "systemd-run --user --on-active=10m sh -c 'sudo reboot'",
            "env -u HOME sudo ls",
            "timeout -s KILL 5 sudo ls",
        ] {
            assert!(p.denied_word(line).is_some(), "{line}");
        }
    }

    #[test]
    fn allows_ordinary_commands_that_mention_the_words() {
        let p = policy();
        for line in [
            "hyprctl version",
            "man sudo",
            "echo 'sudo is not available here'",
            "grep -r su notes/",
            "obsidian-cli search query=sudoku",
            "playerctl play-pause",
            "cat ~/notes/sudo.md",
            "git log --author=su",
            "systemd-run --user --on-active=10m notify-send Tea",
            "systemd-run --user -u su-reminder --on-active=5m notify-send Tea",
        ] {
            assert_eq!(p.denied_word(line), None, "{line}");
        }
    }

    #[test]
    fn an_empty_list_denies_nothing() {
        assert_eq!(Policy::new(&[]).denied_word("sudo ls"), None);
    }

    #[test]
    fn sec5_shell_prefix_keywords_eval_and_mandatory_node_exec_floor() {
        let p = Policy::new(&[]).with_mandatory_node_exec_deny();
        for line in [
            "! sudo id",
            "! FOO=1 sudo id",
            "if true; then sudo id; fi",
            "if false; then echo ok; elif sudo id; then echo x; fi",
            "if false; then echo ok; else sudo id; fi",
            "while true; do sudo id; done",
            "until false; do sudo id; done",
            "coproc sudo id",
            "eval \"sudo id\"",
            "eval sudo id",
            "eval -- \"if true; then sudo id; fi\"",
            "builtin eval \"sudo id\"",
            "nixos-rebuild switch --flake .",
            "rebuild",
            "sh -c '! sudo id'",
            "sh -c 'if true; then nixos-rebuild switch; fi'",
            "sh -c 'eval \"rebuild\"'",
        ] {
            assert!(
                p.denied_word(line).is_some(),
                "expected denied_word match for: {line}"
            );
            assert!(
                Policy::new(&[]).denied_node_exec_word(line).is_some(),
                "expected mandatory node exec deny floor to match even with empty deny list: {line}"
            );
        }

        // Ordinary commands mentioning those words as arguments stay allowed.
        for ok_line in [
            "if true; then echo 'sudo id'; fi",
            "while false; do echo nixos-rebuild; done",
            "eval \"echo hello\"",
            "! false",
        ] {
            assert_eq!(
                Policy::new(&[]).denied_node_exec_word(ok_line),
                None,
                "expected allowed command: {ok_line}"
            );
        }
    }

    #[test]
    fn refuses_combined_and_complex_shell_c_flags() {
        let p = policy();
        for line in [
            "bash -lc 'sudo id'",
            "sh -ec 'sudo id'",
            "sh -ce 'sudo id'",
            "bash -xec 'sudo id'",
            "bash -euc 'sudo id'",
            "zsh -lc 'sudo id'",
            "dash -ec 'sudo id'",
            "ksh -lc 'sudo id'",
            "/bin/bash -lc 'sudo id'",
            "env -i bash -lc 'sudo id'",
            "systemd-run --user --wait -- bash -lc 'sudo id'",
            "bash --login -c 'sudo id'",
            "bash --norc --noprofile -lc 'sudo id'",
            "bash -o errexit -c 'sudo id'",
            "bash -euo pipefail -c 'sudo id'",
            "bash +o nounset -c 'sudo id'",
            "bash -O extglob -c 'sudo id'",
            "bash +O extglob -lc 'sudo id'",
            "bash -co errexit 'sudo id'",
            "bash -oc errexit 'sudo id'",
            "sh -oerrexit -c 'sudo id'",
            "bash --rcfile /dev/null -c 'sudo id'",
            "bash --init-file /dev/null -lc 'sudo id'",
            "bash -c -e 'sudo id'",
            "bash -c -- 'sudo id'",
            "bash -lc -- 'sudo id'",
            "sh -c - 'sudo id'",
            "bash -lc \"sh -ec 'sudo id'\"",
            "bash -c $'sudo id'",
            "bash -c $'true\\nsudo id'",
            "bash -c \"echo \\' && sudo id\"",
            "fish -lc 'sudo id'",
            "fish -c'sudo id'",
            "fish --command 'sudo id'",
            "fish --command='sudo id'",
            "fish -C 'sudo id' -c 'echo ok'",
            "fish --init-command='sudo id'",
        ] {
            assert!(p.denied_word(line).is_some(), "{line}");
        }
    }

    #[test]
    fn allows_shell_invocations_without_denied_c_script() {
        let p = policy();
        for line in [
            "bash -- -c 'sudo id'",
            "sh - -c 'sudo id'",
            "bash script.sh -c 'sudo id'",
            "bash script.sh -lc 'sudo id'",
            "fish -- -c 'sudo id'",
            "fish script.fish -c 'sudo id'",
            "bash -c 'echo ok' -- 'sudo id'",
            "bash -c ''",
            "bash -c",
        ] {
            assert_eq!(p.denied_word(line), None, "{line}");
        }
    }

    #[test]
    fn refuses_substitutions_across_quotes_and_escapes() {
        let p = policy();
        for line in [
            "echo \"$(sudo id)\"",
            "echo \"foo'bar $(sudo id)\"",
            "echo \"foo\\\"'$(sudo id)'\"",
            "echo \"\\\\$(sudo id)\"",
            "echo '\\\\'$(sudo id)",
            "echo \\'$(sudo id)\\'",
            "bash -c \"echo '$(sudo id)'\"",
            "echo \"$(echo ')'; sudo id)\"",
            "echo \"$(echo \")\"; sudo id)\"",
            "echo \"$(echo \\); sudo id)\"",
            "echo \"$(echo '\"')\"; sudo id",
            "echo \"$(echo \"a $(echo \")\")\"; sudo id)\"",
            "echo \"$( (echo ok); sudo id )\"",
            "echo \"`sudo id`\"",
            "echo \"\\\\`sudo id`\"",
            "echo \"`bash -lc \\\"sudo id\\\"`\"",
            "echo \"`echo \\`sudo id\\``\"",
            "echo $'a\\'b' && sudo id",
            "echo $'a\\'b' $(sudo id)",
            "echo $'a\\\\' $(sudo id)",
            "echo \\ä $(sudo id)",
            "echo \"Grüße $(sudo id)\"",
        ] {
            assert!(p.denied_word(line).is_some(), "{line}");
        }
    }

    #[test]
    fn allows_literal_substitutions_in_quotes_or_escaped() {
        let p = policy();
        for line in [
            "echo '$(sudo id)'",
            "echo '`sudo id`'",
            "echo $'$(sudo id)'",
            "echo $'`sudo id`'",
            "echo \"\\$(sudo id)\"",
            "echo \"\\`sudo id\\`\"",
            "echo \\`sudo id\\`",
            "echo \"\\\\\"'$(sudo id)'",
            "echo \"$(echo '$(sudo id)')\"",
            "bash -c \"echo '\\$(sudo id)'\"",
            "bash -lc 'echo '\\''$(sudo id)'\\'''",
            "echo 'Grüße $(sudo id)'",
        ] {
            assert_eq!(p.denied_word(line), None, "{line}");
        }
    }

    #[test]
    fn words_in_command_position() {
        assert_eq!(
            command_words("A=1 env B=2 /usr/bin/hyprctl dispatch exec firefox", 0),
            ["env", "hyprctl"]
        );
        assert_eq!(command_words("ls -l | wc -l", 0), ["ls", "wc"]);
        assert_eq!(
            command_words("systemd-run --user --scope -u v -- env A=1 marker f", 0),
            ["systemd-run", "env", "marker"]
        );
    }

    #[test]
    fn lane_policy_restricted_blocks_mutating_kinds_and_mcp_only() {
        use serde_json::json;

        let std_lane = LanePolicy::standard(&["sudo".to_string()]);
        assert_eq!(
            std_lane.evaluate_permission(&json!({
                "toolCall": {"kind": "edit", "title": "Edit note.md"}
            })),
            PermissionDecision::Allow
        );
        assert!(matches!(
            std_lane.evaluate_permission(&json!({
                "toolCall": {"kind": "execute", "rawInput": {"CommandLine": "sudo id"}}
            })),
            PermissionDecision::Deny { ref tag, .. } if tag == "sudo"
        ));

        let restricted = LanePolicy::restricted();
        assert!(!restricted.allow_mcp);
        for blocked in [
            json!({"toolCall": {"kind": "execute", "rawInput": {"CommandLine": "ls"}}}),
            json!({"toolCall": {"kind": "edit", "title": "notes.md"}}),
            json!({"toolCall": {"kind": "delete", "title": "notes.md"}}),
            json!({"toolCall": {"kind": "move", "title": "notes.md"}}),
            json!({"toolCall": {"kind": "fetch", "title": "Fetch https://example.com"}}),
            json!({"toolCall": {"kind": "search", "title": "grep"}}),
            json!({"toolCall": {"kind": "other", "title": "Unknown action"}}),
            json!({"toolCall": {"title": "Missing kind defaults to other"}}),
            json!({"toolCall": {"kind": "read", "name": "read_url_content", "title": "Fetch URL"}}),
            json!({"toolCall": {"kind": "read", "name": "search_web", "title": "Search web"}}),
            json!({"toolCall": {"kind": "read", "name": "open_browser_url", "title": "Open URL"}}),
            json!({"toolCall": {"kind": "read", "name": "browser_subagent"}}),
            json!({"toolCall": {"kind": "read", "name": "invoke_subagent"}}),
            json!({"toolCall": {"kind": "read", "name": "define_subagent"}}),
            json!({"toolCall": {"kind": "read", "name": "manage_subagents"}}),
            json!({"toolCall": {"kind": "read", "name": "run_workflow"}}),
            json!({"toolCall": {"kind": "read", "name": "swarm"}}),
            json!({"toolCall": {"kind": "read", "name": "schedule"}}),
            json!({"toolCall": {"kind": "read", "name": "send_message"}}),
            json!({"toolCall": {"kind": "read", "name": "manage_task"}}),
            json!({"toolCall": {"kind": "read", "name": "run_command"}}),
            json!({"toolCall": {"kind": "read", "name": "write_file"}}),
            json!({"toolCall": {"kind": "read", "name": "edit_file"}}),
            json!({"toolCall": {"kind": "other", "name": "mcp_slack_post"}}),
            json!({"toolCall": {
                "kind": "execute",
                "name": "call_mcp_tool",
                "rawInput": {"ServerName": "slack", "ToolName": "conversations_history"}
            }}),
        ] {
            assert!(
                matches!(
                    restricted.evaluate_permission(&blocked),
                    PermissionDecision::Deny { .. }
                ),
                "{blocked} should be denied in restricted lane"
            );
            assert!(
                restricted.will_deny_update(&blocked["toolCall"]),
                "will_deny_update must deny {blocked} in restricted lane"
            );
        }
        // Per-profile MCP allowlists gate `call_mcp_tool` by ServerName.
        let scoped = std_lane.with_mcp_servers(Some(vec!["nixos".to_string()]));
        assert_eq!(
            scoped.evaluate_permission(&json!({"toolCall": {
                "kind": "execute",
                "name": "call_mcp_tool",
                "rawInput": {"ServerName": "nixos", "ToolName": "nix"}
            }})),
            PermissionDecision::Allow
        );
        assert!(matches!(
            scoped.evaluate_permission(&json!({"toolCall": {
                "kind": "execute",
                "name": "call_mcp_tool",
                "rawInput": {"ServerName": "slack", "ToolName": "conversations_history"}
            }})),
            PermissionDecision::Deny { ref tag, ref detail }
                if tag == "mcp" && detail == "mcp:slack/conversations_history"
        ));
        // Default restricted lane allows `think` but fails closed on `read_file`
        // without an explicit allowed path.
        let think_call = json!({"toolCall": {"kind": "think", "title": "reasoning"}});
        assert_eq!(
            restricted.evaluate_permission(&think_call),
            PermissionDecision::Allow
        );
        assert!(!restricted.will_deny_update(&think_call["toolCall"]));
        let pathless_read =
            json!({"toolCall": {"kind": "read", "name": "read_file", "title": "notes.md"}});
        assert!(matches!(
            restricted.evaluate_permission(&pathless_read),
            PermissionDecision::Deny { ref tag, .. } if tag == "read"
        ));
        assert!(restricted.will_deny_update(&pathless_read["toolCall"]));

        // Lazy MCP resource reads (`list_resources`, `read_resource`) are gated
        // both in restricted lanes and by per-profile `mcp_servers`.
        for res_tool in ["list_resources", "read_resource"] {
            assert!(matches!(
                restricted.evaluate_permission(&json!({"toolCall": {
                    "kind": "read",
                    "name": res_tool,
                    "rawInput": {"ServerName": "nixos"}
                }})),
                PermissionDecision::Deny { ref tag, .. } if tag == "mcp"
            ));
            assert_eq!(
                scoped.evaluate_permission(&json!({"toolCall": {
                    "kind": "read",
                    "name": res_tool,
                    "rawInput": {"ServerName": "nixos"}
                }})),
                PermissionDecision::Allow
            );
            assert!(matches!(
                scoped.evaluate_permission(&json!({"toolCall": {
                    "kind": "read",
                    "name": res_tool,
                    "rawInput": {"ServerName": "slack"}
                }})),
                PermissionDecision::Deny { ref tag, .. } if tag == "mcp"
            ));
        }

        // Longest-prefix disambiguation prevents `git` from allowing `git_admin`.
        let known = std_lane
            .with_known_mcp_servers(vec!["git".to_string(), "git_admin".to_string()])
            .with_mcp_servers(Some(vec!["git".to_string()]));
        assert_eq!(
            known.evaluate_permission(&json!({
                "toolCall": {"kind": "other", "name": "mcp_git_status"}
            })),
            PermissionDecision::Allow
        );
        assert!(matches!(
            known.evaluate_permission(&json!({
                "toolCall": {"kind": "other", "name": "mcp_git_admin_drop"}
            })),
            PermissionDecision::Deny { ref tag, .. } if tag == "mcp"
        ));

        // Internal `mcp-ui` server is always allowed in non-restricted lanes (even
        // when a profile sets `mcp_servers = []` or scopes to another server),
        // and always denied in restricted lanes (`allow_mcp == false`).
        let std_lane_fresh = LanePolicy::standard(&["sudo".to_string()]);
        let empty_mcp = std_lane_fresh.with_mcp_servers(Some(vec![]));
        for ui_call in [
            json!({"toolCall": {
                "kind": "execute",
                "name": "call_mcp_tool",
                "rawInput": {"ServerName": "mcp-ui", "ToolName": "show_widget"}
            }}),
            json!({"toolCall": {
                "kind": "other",
                "name": "mcp_mcp-ui_show_widget",
                "rawInput": {"kind": "transit_board", "title": "Departures", "data": {}}
            }}),
            json!({"toolCall": {
                "kind": "other",
                "name": "mcp_mcp-ui_propose_widget_template",
                "rawInput": {"skill_name": "widget-demo"}
            }}),
        ] {
            assert_eq!(
                std_lane_fresh.evaluate_permission(&ui_call),
                PermissionDecision::Allow
            );
            assert_eq!(
                scoped.evaluate_permission(&ui_call),
                PermissionDecision::Allow
            );
            assert_eq!(
                empty_mcp.evaluate_permission(&ui_call),
                PermissionDecision::Allow
            );
            assert!(
                matches!(
                    restricted.evaluate_permission(&ui_call),
                    PermissionDecision::Deny { ref tag, .. } if tag == "mcp"
                ),
                "{ui_call} must be denied in restricted lane"
            );
        }

        // `env -S` / `--split-string` inner commands are checked, and arguments
        // after unquoted substitutions are not misparsed as command words.
        let p = Policy::new(&["sudo".to_string()]);
        assert_eq!(p.denied_word("env -S 'sudo id'").as_deref(), Some("sudo"));
        assert_eq!(p.denied_word("env -S sudo id").as_deref(), Some("sudo"));
        assert_eq!(
            p.denied_word("env --split-string='sudo id'").as_deref(),
            Some("sudo")
        );
        assert_eq!(p.denied_word("echo $(date) sudo"), None);
        assert_eq!(p.denied_word("echo `date` sudo"), None);
        assert_eq!(p.denied_word("echo $(sudo id)").as_deref(), Some("sudo"));

        // Restricted lane with explicit `allowed_mcp_tools` allows ONLY exact read-only tools.
        let restricted_cal = LanePolicy::restricted()
            .with_known_mcp_servers(vec!["google-workspace".to_string()])
            .with_allowed_mcp_tools(vec!["google-workspace/get_events".to_string()]);
        assert_eq!(
            restricted_cal.evaluate_permission(&json!({"toolCall": {
                "kind": "other",
                "name": "call_mcp_tool",
                "rawInput": {"ServerName": "google-workspace", "ToolName": "get_events"}
            }})),
            PermissionDecision::Allow
        );
        assert_eq!(
            restricted_cal.evaluate_permission(&json!({"toolCall": {
                "kind": "other",
                "name": "mcp_google-workspace_get_events"
            }})),
            PermissionDecision::Allow
        );
        for blocked in [
            json!({"toolCall": {
                "kind": "other",
                "name": "call_mcp_tool",
                "rawInput": {"ServerName": "google-workspace", "ToolName": "send_gmail_message"}
            }}),
            json!({"toolCall": {
                "kind": "execute",
                "name": "call_mcp_tool",
                "rawInput": {"ServerName": "mcp-ui", "ToolName": "show_widget"}
            }}),
            json!({"toolCall": {
                "kind": "execute",
                "name": "call_mcp_tool",
                "rawInput": {"ServerName": "threads", "ToolName": "notify_user"}
            }}),
            json!({"toolCall": {
                "kind": "read",
                "name": "list_resources",
                "rawInput": {"ServerName": "google-workspace"}
            }}),
            json!({"toolCall": {
                "kind": "execute",
                "name": "run_command",
                "rawInput": {"CommandLine": "id"}
            }}),
        ] {
            assert!(
                matches!(
                    restricted_cal.evaluate_permission(&blocked),
                    PermissionDecision::Deny { .. }
                ),
                "expected {blocked} to be denied"
            );
        }
    }

    #[test]
    fn caller_lane_policy_allows_tools_and_mcp_while_blocking_ui_and_recursion() {
        use serde_json::json;

        let mut cfg = crate::config::Config::default();
        cfg.mcp.insert(
            "slack".to_string(),
            crate::config::McpServer {
                command: "/bin/true".to_string(),
                ..Default::default()
            },
        );
        cfg.mcp.insert(
            "linear".to_string(),
            crate::config::McpServer {
                url: "https://mcp.linear.app/sse".to_string(),
                ..Default::default()
            },
        );

        let policy = LanePolicy::caller(&cfg);
        assert!(policy.allow_mcp);
        assert!(!policy.allow_mcp_ui);
        assert!(policy.known_mcp_servers.iter().any(|s| s == "slack"));
        assert!(policy.known_mcp_servers.iter().any(|s| s == "linear"));
        assert!(policy.known_mcp_servers.iter().any(|s| s == "mcp-ui"));

        // Normal commands, file edits, web, schedules, native subagents, and configured MCP servers are allowed.
        for allowed in [
            json!({"toolCall": {"kind": "read", "name": "read_file", "title": "vault/note.md"}}),
            json!({"toolCall": {"kind": "edit", "name": "write_file", "title": "vault/note.md"}}),
            json!({"toolCall": {"kind": "execute", "name": "run_command", "rawInput": {"CommandLine": "rg TODO vault/"}}}),
            json!({"toolCall": {"kind": "execute", "name": "run_command", "rawInput": {"CommandLine": "git status"}}}),
            json!({"toolCall": {"kind": "execute", "name": "run_command", "rawInput": {"CommandLine": "hey-computer projects memory append nixconfig --section Decisions 'note'"}}}),
            json!({"toolCall": {"kind": "execute", "name": "run_command", "rawInput": {"CommandLine": "hey-computer --config /tmp/c.toml projects show nixconfig"}}}),
            json!({"toolCall": {"kind": "execute", "name": "run_command", "rawInput": {"CommandLine": "hey-computer memory add 'note'"}}}),
            json!({"toolCall": {"kind": "execute", "name": "run_command", "rawInput": {"CommandLine": "hey-computer recall --query nix"}}}),
            json!({"toolCall": {"kind": "execute", "name": "run_command", "rawInput": {"CommandLine": "hey-computer schedule list"}}}),
            json!({"toolCall": {"kind": "other", "name": "invoke_subagent"}}),
            json!({"toolCall": {
                "kind": "execute",
                "name": "call_mcp_tool",
                "rawInput": {"ServerName": "slack", "ToolName": "conversations_history"}
            }}),
            json!({"toolCall": {"kind": "other", "name": "mcp_linear_list_issues"}}),
        ] {
            assert_eq!(
                policy.evaluate_permission(&allowed),
                PermissionDecision::Allow,
                "expected caller policy to allow {allowed}"
            );
        }

        // Denied: inherited permissions.deny, mcp-ui, and coding-CLI / self-recursion commands.
        for blocked in [
            json!({"toolCall": {"kind": "execute", "name": "run_command", "rawInput": {"CommandLine": "sudo id"}}}),
            json!({"toolCall": {"kind": "execute", "name": "run_command", "rawInput": {"CommandLine": "claude -p hi"}}}),
            json!({"toolCall": {"kind": "execute", "name": "run_command", "rawInput": {"CommandLine": "/usr/bin/agy -p hi"}}}),
            json!({"toolCall": {"kind": "execute", "name": "run_command", "rawInput": {"CommandLine": "hey-computer ask --print hi"}}}),
            json!({"toolCall": {"kind": "execute", "name": "run_command", "rawInput": {"CommandLine": "hey-computer --config /tmp/c.toml ask --print hi"}}}),
            json!({"toolCall": {"kind": "execute", "name": "run_command", "rawInput": {"CommandLine": "hey-computer coding start --cwd /tmp hi"}}}),
            json!({"toolCall": {"kind": "execute", "name": "run_command", "rawInput": {"CommandLine": "env FOO=1 bash -c 'hey-computer ask hi'"}}}),
            json!({"toolCall": {"kind": "execute", "name": "call_mcp_tool", "rawInput": {"ServerName": "mcp-ui", "ToolName": "show_widget"}}}),
            json!({"toolCall": {"kind": "other", "name": "mcp_mcp-ui_show_widget"}}),
        ] {
            assert!(
                matches!(
                    policy.evaluate_permission(&blocked),
                    PermissionDecision::Deny { .. }
                ),
                "expected caller policy to deny {blocked}"
            );
        }
    }

    #[test]
    fn quoted_heredocs_and_comments_do_not_trigger_false_denials() {
        let p = Policy::new(
            &[
                "sudo",
                "su",
                "doas",
                "pkexec",
                "run0",
                "nixos-rebuild",
                "rebuild",
            ]
            .map(String::from),
        );

        // Exact turn #324 pattern: `$(cat <<'EOF' ...)` with markdown backticks
        // mentioning `nixos-rebuild` and `rebuild`.
        let turn_324_cmd = r#"hey-computer coding start \
  --cli agy \
  --cwd /home/mn/NixConfig \
  --project nixconfig \
  --title "Verify & fix Tier 1 NixConfig changes" \
  "$(cat <<'EOF'
Run a complete verification pass.
1) Don't commit changes (unbalanced parens or apostrophes in prose).
2) Run `nixos-rebuild build --flake .#myhost` and `nix flake check`.
3) Check `nix eval .#darwinConfigurations.mylaptop.config.homebrew.casks`.
STRICT RULES:
- NEVER run `rebuild`, `nixos-rebuild switch`, `nh`, or `home-manager switch`.
EOF
)""#;
        assert_eq!(p.denied_word(turn_324_cmd), None);

        // Direct stdin quoted heredoc variants (single, double, backslash, mixed, tab-stripped, space after <<).
        for allowed in [
            "hey-computer coding start --cli agy <<'EOF'\nnixos-rebuild switch\n`sudo id`\n$(sudo id)\nEOF",
            "cat <<\"EOF\"\nsudo id\n`rebuild`\n$(pkexec sh)\nEOF",
            "cat <<\\EOF\nsudo id\n`nixos-rebuild`\nEOF",
            "cat <<E'O'F\nsudo id\n`sudo id`\nEOF",
            "cat <<-'EOF'\n\t\tsudo id\n\t\t`nixos-rebuild`\n\tEOF",
            "cat << 'EOF'\nsudo id\nEOF",
            // Multiple quoted heredocs on the same command line.
            "cat <<'A' <<'B'\nsudo id\nA\n`nixos-rebuild`\nB\necho ok",
            // Unquoted heredoc with escaped substitutions.
            "cat <<EOF\n\\$(sudo id)\n\\`nixos-rebuild\\`\nEOF",
            // Here-strings (<<<) must NOT be misparsed as heredocs.
            "cat <<< 'sudo id'",
            "cat <<< \"nixos-rebuild switch\"",
            // Comments mentioning denied words / backticks / apostrophes.
            "# don't run `nixos-rebuild` or $(sudo id)\ngit status",
            "echo ok # never run `sudo id` here",
            "echo $( # don't break on ) inside comment\n echo ok )",
            // `#` inside a word (flake ref) is NOT a comment, and not denied here.
            "nix eval .#myhost",
        ] {
            assert_eq!(p.denied_word(allowed), None, "should allow:\n{allowed}");
        }
    }

    #[test]
    fn heredocs_here_strings_and_comments_still_catch_real_denied_commands() {
        let p = Policy::new(
            &[
                "sudo",
                "su",
                "doas",
                "pkexec",
                "run0",
                "nixos-rebuild",
                "rebuild",
            ]
            .map(String::from),
        );

        for denied in [
            // Unquoted heredoc expands $(...) and backticks (even after apostrophe).
            "cat <<EOF\n$(sudo id)\nEOF",
            "cat <<EOF\ndon't break `nixos-rebuild switch`\nEOF",
            "cat <<-EOF\n\t$(rebuild)\n\tEOF",
            // Unquoted heredoc inside `$(cat <<EOF ...)`.
            "echo \"$(cat <<EOF\n$(sudo id)\nEOF\n)\"",
            // Shell executing a quoted heredoc body as a script.
            "bash <<'EOF'\nsudo id\nEOF",
            "sh -e <<'EOF'\nnixos-rebuild switch\nEOF",
            "env FOO=1 bash <<'EOF'\nrebuild\nEOF",
            // Real denied command AFTER a quoted heredoc or command sub closes.
            "cat <<'EOF'\nhello\nEOF\nsudo id",
            "cat <<'A' <<'B'\nok\nA\nok\nB\nsudo id",
            "cat <<'EOF' # comment on redirect line\nok\nEOF\nsudo id",
            "echo \"$(cat <<'EOF'\n1) don't break\nEOF\n)\" && sudo id",
            "cat <<'EOF' && sudo id\nhello\nEOF",
            // Here-string with live substitution or trailing denied command.
            "cat <<< \"$(sudo id)\"",
            "cat <<< 'ok'; sudo id",
            // `#` mid-word (flake ref) does NOT comment out `&& sudo id`.
            "nix eval .#myhost && sudo id",
        ] {
            assert!(p.denied_word(denied).is_some(), "should deny:\n{denied}");
        }
    }

    #[test]
    fn caller_lane_allows_heredoc_mentioning_clis_and_sets_abort_on_in_progress() {
        use serde_json::json;

        let cfg = crate::config::Config::default();
        let caller = LanePolicy::caller(&cfg);
        assert_eq!(caller.lane(), PolicyLane::Caller);
        assert!(!caller.is_restricted());

        // Quoted heredoc writing project memory that mentions `agy`, `claude`, `hey-computer ask` is allowed.
        let append_mem = json!({"toolCall": {
            "kind": "execute",
            "name": "run_command",
            "rawInput": {
                "CommandLine": "hey-computer projects memory append hey-computer --section Decisions <<'EOF'\nUpdated `agy` and `claude` handling; never call `hey-computer ask` recursively.\nEOF"
            }
        }});
        assert_eq!(
            caller.evaluate_permission(&append_mem),
            PermissionDecision::Allow
        );

        // Shell command denial on standard & caller lanes defers `in_progress` abort
        // so `session/request_permission` receives `reject_once`.
        let std_lane = LanePolicy::standard(&["sudo".to_string()]);
        assert_eq!(std_lane.lane(), PolicyLane::Standard);
        let sudo_update = json!({
            "kind": "execute",
            "name": "run_command",
            "rawInput": {"CommandLine": "sudo id"}
        });
        let info = std_lane.denied_update_info(&sudo_update).unwrap();
        assert_eq!(info.tag, "sudo");
        assert!(!info.abort_on_in_progress);

        let caller_shell = json!({
            "kind": "execute",
            "name": "run_command",
            "rawInput": {"CommandLine": "hey-computer coding start hi"}
        });
        let info = caller.denied_update_info(&caller_shell).unwrap();
        assert!(!info.abort_on_in_progress);

        // Clashing built-in tool (`deny_tool_names`) on caller lane
        // aborts immediately on `in_progress` because `agy` auto-executes it.
        let clashing_builtin = json!({"kind": "other", "name": "ask_question"});
        let info = caller.denied_update_info(&clashing_builtin).unwrap();
        assert!(info.abort_on_in_progress);

        // Restricted lane ALWAYS aborts immediately on `in_progress`.
        let restricted = LanePolicy::restricted();
        assert_eq!(restricted.lane(), PolicyLane::Restricted);
        assert!(restricted.is_restricted());
        let info = restricted.denied_update_info(&sudo_update).unwrap();
        assert!(info.abort_on_in_progress);

        // On an `always-proceed` agent, denied ShellCommand and MCP calls on
        // Standard and Caller lanes abort immediately on `in_progress`.
        let std_ap = LanePolicy::standard(&["sudo".to_string()])
            .with_mcp_servers(Some(vec!["allowed-srv".to_string()]))
            .with_always_proceed(true);
        let wrapper_sudo = json!({
            "kind": "execute",
            "name": "run_command",
            "rawInput": {"CommandLine": "env sudo -n true"}
        });
        let info = std_ap.denied_update_info(&wrapper_sudo).unwrap();
        assert_eq!(info.tag, "sudo");
        assert!(info.abort_on_in_progress);

        let disallowed_mcp = json!({
            "kind": "execute",
            "name": "call_mcp_tool",
            "rawInput": {"ServerName": "slack", "ToolName": "post_message"}
        });
        let info = std_ap.denied_update_info(&disallowed_mcp).unwrap();
        assert_eq!(info.tag, "mcp");
        assert!(info.abort_on_in_progress);
        // Same disallowed MCP on a `request-review` lane defers to `reject_once`.
        let std_rr = LanePolicy::standard(&["sudo".to_string()])
            .with_mcp_servers(Some(vec!["allowed-srv".to_string()]));
        let info_rr = std_rr.denied_update_info(&disallowed_mcp).unwrap();
        assert!(!info_rr.abort_on_in_progress);

        let caller_ap = LanePolicy::caller(&cfg).with_always_proceed(true);
        let caller_info = caller_ap.denied_update_info(&caller_shell).unwrap();
        assert!(caller_info.abort_on_in_progress);
        let caller_ui = json!({
            "kind": "execute",
            "name": "call_mcp_tool",
            "rawInput": {"ServerName": "mcp-ui", "ToolName": "show_widget"}
        });
        let caller_ui_info = caller_ap.denied_update_info(&caller_ui).unwrap();
        assert!(caller_ui_info.abort_on_in_progress);
        let caller_threads = json!({
            "kind": "execute",
            "name": "call_mcp_tool",
            "rawInput": {"ServerName": "threads", "ToolName": "notify_user"}
        });
        let caller_threads_info = caller_ap.denied_update_info(&caller_threads).unwrap();
        assert!(caller_threads_info.abort_on_in_progress);
    }

    #[test]
    fn threads_mcp_server_is_isolated_to_human_standard_lane_and_bypasses_profile_allowlists() {
        use serde_json::json;

        let std_default = LanePolicy::standard(&["sudo".to_string()]);
        assert!(std_default.allows_threads());

        // Bypasses per-profile `mcp_servers = Some([])` (e.g. "fast" or "deep" profiles).
        let std_empty_mcp = std_default.with_mcp_servers(Some(vec![]));
        assert!(std_empty_mcp.allows_threads());

        // Automated turns on standard lane disable `threads` via `with_allow_threads(false)`.
        let std_automated = LanePolicy::standard(&["sudo".to_string()]).with_allow_threads(false);
        assert!(!std_automated.allows_threads());

        let restricted = LanePolicy::restricted();
        assert!(!restricted.allows_threads());
        let restricted_cal = LanePolicy::restricted()
            .with_known_mcp_servers(vec!["google-workspace".to_string()])
            .with_allowed_mcp_tools(vec!["google-workspace/get_events".to_string()]);
        assert!(!restricted_cal.allows_threads());

        let caller_cfg = crate::config::Config::default();
        let caller = LanePolicy::caller(&caller_cfg);
        assert!(!caller.allows_threads());
        assert!(caller.known_mcp_servers.iter().any(|s| s == "threads"));

        let thread_calls = [
            json!({"toolCall": {
                "kind": "execute",
                "name": "call_mcp_tool",
                "rawInput": {"ServerName": "threads", "ToolName": "notify_user", "Arguments": {"message": "Working"}}
            }}),
            json!({"toolCall": {
                "kind": "other",
                "name": "call_mcp_tool",
                "rawInput": {"ServerName": "threads", "ToolName": "ask_user", "Arguments": {"question": "Proceed?"}}
            }}),
            json!({"toolCall": {
                "kind": "read",
                "name": "list_resources",
                "rawInput": {"ServerName": "threads"}
            }}),
            json!({"toolCall": {
                "kind": "read",
                "name": "read_resource",
                "rawInput": {"ServerName": "threads", "Uri": "threads://active"}
            }}),
            json!({"toolCall": {
                "kind": "other",
                "name": "mcp_threads_attach_to_thread",
                "rawInput": {"conversation_id": 7}
            }}),
        ];

        for call in &thread_calls {
            assert_eq!(
                std_default.evaluate_permission(call),
                PermissionDecision::Allow,
                "standard default should allow {call}"
            );
            assert_eq!(
                std_empty_mcp.evaluate_permission(call),
                PermissionDecision::Allow,
                "standard empty mcp_servers allowlist should still allow {call}"
            );
            for denied_policy in [&std_automated, &restricted, &restricted_cal, &caller] {
                assert!(
                    matches!(
                        denied_policy.evaluate_permission(call),
                        PermissionDecision::Deny { ref tag, .. } if tag == "mcp"
                    ),
                    "{:?} lane must deny {call}",
                    denied_policy.lane()
                );
                assert!(
                    denied_policy.will_deny_update(&call["toolCall"]),
                    "{:?} lane will_deny_update must deny {call}",
                    denied_policy.lane()
                );
            }
        }

        // Longest-prefix disambiguation: a server named `threads_custom` is NOT confused with internal `threads`.
        let custom_prefix_policy = LanePolicy::standard(&[])
            .with_known_mcp_servers(vec!["threads".to_string(), "threads_custom".to_string()])
            .with_mcp_servers(Some(vec![]));
        assert!(matches!(
            custom_prefix_policy.evaluate_permission(&json!({
                "toolCall": {"kind": "other", "name": "mcp_threads_custom_ping"}
            })),
            PermissionDecision::Deny { ref tag, .. } if tag == "mcp"
        ));
        assert_eq!(
            custom_prefix_policy.evaluate_permission(&json!({
                "toolCall": {"kind": "other", "name": "mcp_threads_notify_user"}
            })),
            PermissionDecision::Allow
        );
    }

    #[test]
    fn hosts_mcp_server_is_isolated_to_human_standard_lane() {
        use serde_json::json;

        let std_default = LanePolicy::standard(&["sudo".to_string()]);
        assert!(std_default.allows_hosts());

        let std_empty_mcp = std_default.with_mcp_servers(Some(vec![]));
        assert!(std_empty_mcp.allows_hosts());

        let std_automated = LanePolicy::standard(&["sudo".to_string()]).with_allow_hosts(false);
        assert!(!std_automated.allows_hosts());

        let restricted = LanePolicy::restricted();
        assert!(!restricted.allows_hosts());
        let restricted_cal = LanePolicy::restricted()
            .with_known_mcp_servers(vec!["google-workspace".to_string()])
            .with_allowed_mcp_tools(vec!["google-workspace/get_events".to_string()]);
        assert!(!restricted_cal.allows_hosts());

        let caller_cfg = crate::config::Config::default();
        let caller = LanePolicy::caller(&caller_cfg);
        assert!(!caller.allows_hosts());
        assert!(caller.known_mcp_servers.iter().any(|s| s == "hosts"));

        let host_calls = [
            json!({"toolCall": {
                "kind": "execute",
                "name": "call_mcp_tool",
                "rawInput": {"ServerName": "hosts", "ToolName": "host_exec", "Arguments": {"host": "desk", "command": "ls"}}
            }}),
            json!({"toolCall": {
                "kind": "other",
                "name": "call_mcp_tool",
                "rawInput": {"ServerName": "hosts", "ToolName": "list_hosts", "Arguments": {}}
            }}),
            json!({"toolCall": {
                "kind": "read",
                "name": "list_resources",
                "rawInput": {"ServerName": "hosts"}
            }}),
            json!({"toolCall": {
                "kind": "other",
                "name": "mcp_hosts_host_exec",
                "rawInput": {"host": "desk", "command": "ls"}
            }}),
            json!({"toolCall": {
                "kind": "other",
                "name": "mcp_hosts_host_clipboard_copy",
                "rawInput": {"host": "desk", "text": "hi"}
            }}),
            json!({"toolCall": {
                "kind": "other",
                "name": "mcp_hosts_host_open_url",
                "rawInput": {"host": "desk", "url": "https://example.com"}
            }}),
        ];

        for call in &host_calls {
            assert_eq!(
                std_default.evaluate_permission(call),
                PermissionDecision::Allow,
                "standard default should allow {call}"
            );
            assert_eq!(
                std_empty_mcp.evaluate_permission(call),
                PermissionDecision::Allow,
                "standard empty mcp_servers allowlist should still allow {call}"
            );
            for denied_policy in [&std_automated, &restricted, &restricted_cal, &caller] {
                assert!(
                    matches!(
                        denied_policy.evaluate_permission(call),
                        PermissionDecision::Deny { ref tag, .. } if tag == "mcp"
                    ),
                    "{:?} lane must deny {call}",
                    denied_policy.lane()
                );
            }
        }

        // Longest-prefix disambiguation: `hosts_custom` must not be confused with internal `hosts`.
        let custom_prefix_policy = LanePolicy::standard(&[])
            .with_known_mcp_servers(vec!["hosts".to_string(), "hosts_custom".to_string()])
            .with_mcp_servers(Some(vec![]));
        assert!(matches!(
            custom_prefix_policy.evaluate_permission(&json!({
                "toolCall": {"kind": "other", "name": "mcp_hosts_custom_ping"}
            })),
            PermissionDecision::Deny { ref tag, .. } if tag == "mcp"
        ));
        assert_eq!(
            custom_prefix_policy.evaluate_permission(&json!({
                "toolCall": {"kind": "other", "name": "mcp_hosts_list_hosts"}
            })),
            PermissionDecision::Allow
        );
    }

    #[test]
    fn unsupported_builtin_agy_tools_are_denied_across_all_lanes_without_blocking_mcp_or_cli() {
        use serde_json::json;

        let mut caller_cfg = crate::config::Config::default();
        caller_cfg.mcp.insert(
            "slack".to_string(),
            crate::config::McpServer {
                command: "/bin/true".to_string(),
                ..Default::default()
            },
        );
        caller_cfg.mcp.insert(
            "cal".to_string(),
            crate::config::McpServer {
                command: "/bin/true".to_string(),
                ..Default::default()
            },
        );

        let standard = LanePolicy::standard(&["sudo".to_string()]);
        let caller = LanePolicy::caller(&caller_cfg);
        let restricted = LanePolicy::restricted();

        // Clashing built-in `agy` tools (`schedule`, `ask_question`) are denied on every lane
        // (even if reported with `kind: "read"` or mixed case) and abort on `in_progress`.
        for tool_name in ["schedule", "ask_question", "ASK_QUESTION"] {
            for kind in ["other", "read"] {
                let perm = json!({"toolCall": {"kind": kind, "name": tool_name}});
                for policy in [&standard, &caller, &restricted] {
                    assert!(
                        matches!(
                            policy.evaluate_permission(&perm),
                            PermissionDecision::Deny { .. }
                        ),
                        "{:?} lane must deny built-in `{tool_name}` (kind={kind})",
                        policy.lane()
                    );
                    let info = policy
                        .denied_update_info(&perm["toolCall"])
                        .unwrap_or_else(|| {
                            panic!(
                                "{:?} lane denied_update_info must deny `{tool_name}` (kind={kind})",
                                policy.lane()
                            )
                        });
                    assert!(
                        info.abort_on_in_progress,
                        "{:?} lane must abort on in_progress for built-in `{tool_name}`",
                        policy.lane()
                    );
                }
            }
        }

        // Native `agy` subagent/workflow tools are allowed on Standard & Caller,
        // and still denied on Restricted.
        for native_sub in [
            "invoke_subagent",
            "define_subagent",
            "manage_subagents",
            "run_workflow",
            "send_message",
        ] {
            let perm = json!({"toolCall": {"kind": "other", "name": native_sub}});
            for policy in [&standard, &caller] {
                assert_eq!(
                    policy.evaluate_permission(&perm),
                    PermissionDecision::Allow,
                    "{:?} lane must allow native `{native_sub}`",
                    policy.lane()
                );
            }
            assert!(
                matches!(
                    restricted.evaluate_permission(&perm),
                    PermissionDecision::Deny { .. }
                ),
                "restricted lane must deny `{native_sub}`"
            );
        }

        // Shell `hey-computer schedule ...`, `read_file` on schedule files, and
        // MCP tools whose tool name happens to match (`threads/ask_user`,
        // `slack/send_message`, `cal/schedule`) are NEVER falsely denied by
        // `UNSUPPORTED_BUILTIN_DENY_NAMES`.
        for allowed in [
            json!({"toolCall": {"kind": "execute", "name": "run_command", "rawInput": {"CommandLine": "hey-computer schedule list"}}}),
            json!({"toolCall": {"kind": "execute", "name": "run_command", "rawInput": {"CommandLine": "hey-computer schedule add remind --schedule 'in 5m' --prompt hi"}}}),
            json!({"toolCall": {"kind": "read", "name": "read_file", "title": "schedule.md"}}),
            json!({"toolCall": {"kind": "execute", "name": "call_mcp_tool", "rawInput": {"ServerName": "slack", "ToolName": "send_message"}}}),
            json!({"toolCall": {"kind": "other", "name": "mcp_slack_send_message"}}),
            json!({"toolCall": {"kind": "execute", "name": "call_mcp_tool", "rawInput": {"ServerName": "cal", "ToolName": "schedule"}}}),
            json!({"toolCall": {"kind": "other", "name": "mcp_cal_schedule"}}),
        ] {
            for policy in [&standard, &caller] {
                assert_eq!(
                    policy.evaluate_permission(&allowed),
                    PermissionDecision::Allow,
                    "{:?} lane must NOT falsely deny {allowed}",
                    policy.lane()
                );
                assert!(
                    !policy.will_deny_update(&allowed["toolCall"]),
                    "{:?} lane will_deny_update must NOT falsely deny {allowed}",
                    policy.lane()
                );
            }
        }

        // Standard lane still permits `threads/ask_user`.
        for std_only in [
            json!({"toolCall": {"kind": "execute", "name": "call_mcp_tool", "rawInput": {"ServerName": "threads", "ToolName": "ask_user"}}}),
            json!({"toolCall": {"kind": "other", "name": "mcp_threads_ask_user"}}),
        ] {
            assert_eq!(
                standard.evaluate_permission(&std_only),
                PermissionDecision::Allow,
                "standard lane must allow {std_only}"
            );
        }
    }

    #[test]
    fn restricted_lane_enforces_canonical_read_path_allowlist_and_mcp_schemas() {
        use serde_json::json;
        use std::os::unix::fs::symlink;

        struct TempDir(PathBuf);
        impl Drop for TempDir {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
        let root_path = std::env::temp_dir().join(format!(
            "hey-computer-policy-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&root_path).unwrap();
        let tmp = TempDir(root_path);
        let root = tmp.0.as_path();

        let vault = root.join("vault");
        std::fs::create_dir_all(vault.join("Journal")).unwrap();
        let vault_note = vault.join("Journal/2026-12-07.md");
        std::fs::write(&vault_note, "# Notes\n").unwrap();

        let ssh_dir = root.join("fake-home/.ssh");
        std::fs::create_dir_all(&ssh_dir).unwrap();
        let ssh_key = ssh_dir.join("id_rsa");
        std::fs::write(&ssh_key, "PRIVATE KEY").unwrap();

        let google_creds = root.join("fake-home/.config/google/oauth.json");
        std::fs::create_dir_all(google_creds.parent().unwrap()).unwrap();
        std::fs::write(&google_creds, "{}").unwrap();

        let agent_dir = root.join("state/agy");
        let mcp_config = agent_dir.join("config/mcp_config.json");
        std::fs::create_dir_all(mcp_config.parent().unwrap()).unwrap();
        std::fs::write(&mcp_config, "{\"mcpServers\":{}}").unwrap();

        let mcp_oauth = agent_dir.join("antigravity-cli/mcp_oauth_tokens.json");
        std::fs::create_dir_all(mcp_oauth.parent().unwrap()).unwrap();
        std::fs::write(&mcp_oauth, "{\"token\":\"secret\"}").unwrap();

        let mcp_schema = agent_dir.join("antigravity-cli/mcp/google-workspace/get_events.json");
        std::fs::create_dir_all(mcp_schema.parent().unwrap()).unwrap();
        std::fs::write(&mcp_schema, "{\"name\":\"get_events\"}").unwrap();

        // Symlink inside vault pointing outside vault -> MUST be denied.
        let evil_vault_link = vault.join("escape.md");
        symlink(&ssh_key, &evil_vault_link).unwrap();

        // Symlinks inside mcp/ pointing to ssh key and to mcp_config.json -> MUST be denied.
        let evil_mcp_link = agent_dir.join("antigravity-cli/mcp/google-workspace/escape.json");
        symlink(&ssh_key, &evil_mcp_link).unwrap();
        let evil_mcp_config_link = agent_dir.join("antigravity-cli/mcp/google-workspace/cfg.json");
        symlink(&mcp_config, &evil_mcp_config_link).unwrap();

        // Stage 2 notify-enrich policy: vault + MCP schemas (when `allowed_mcp_tools` is non-empty).
        let enrich_policy = LanePolicy::restricted()
            .with_allowed_mcp_tools(vec!["google-workspace/get_events".to_string()])
            .with_allowed_read_paths(vec![vault.clone()])
            .with_allowed_mcp_schema_agent_dir(Some(agent_dir.clone()));

        // Allowed: canonical file inside vault.
        let allow_vault = json!({"toolCall": {
            "kind": "read",
            "name": "read_file",
            "rawInput": {"Path": vault_note.to_str().unwrap()}
        }});
        assert_eq!(
            enrich_policy.evaluate_permission(&allow_vault),
            PermissionDecision::Allow
        );
        assert!(!enrich_policy.will_deny_update(&allow_vault["toolCall"]));

        // Allowed: MCP schema JSON under <agent_dir>/.../mcp/ when allowed_mcp_tools is non-empty.
        let allow_schema = json!({"toolCall": {
            "kind": "read",
            "name": "read_file",
            "rawInput": {"Path": mcp_schema.to_str().unwrap()}
        }});
        assert_eq!(
            enrich_policy.evaluate_permission(&allow_schema),
            PermissionDecision::Allow
        );
        assert!(!enrich_policy.will_deny_update(&allow_schema["toolCall"]));

        // Denied: secrets, symlink escapes, traversal, missing path, relative path, smuggled locations.
        let traversal = format!("{}/../fake-home/.ssh/id_rsa", vault.display());
        for denied_call in [
            json!({"toolCall": {"kind": "read", "name": "read_file", "rawInput": {"Path": ssh_key.to_str().unwrap()}}}),
            json!({"toolCall": {"kind": "read", "name": "read_file", "rawInput": {"Path": google_creds.to_str().unwrap()}}}),
            json!({"toolCall": {"kind": "read", "name": "read_file", "rawInput": {"Path": mcp_config.to_str().unwrap()}}}),
            json!({"toolCall": {"kind": "read", "name": "read_file", "rawInput": {"Path": mcp_oauth.to_str().unwrap()}}}),
            json!({"toolCall": {"kind": "read", "name": "read_file", "rawInput": {"Path": evil_vault_link.to_str().unwrap()}}}),
            json!({"toolCall": {"kind": "read", "name": "read_file", "rawInput": {"Path": evil_mcp_link.to_str().unwrap()}}}),
            json!({"toolCall": {"kind": "read", "name": "read_file", "rawInput": {"Path": evil_mcp_config_link.to_str().unwrap()}}}),
            json!({"toolCall": {"kind": "read", "name": "read_file", "rawInput": {"Path": traversal}}}),
            json!({"toolCall": {"kind": "read", "name": "read_file", "rawInput": {"Path": "relative/note.md"}}}),
            json!({"toolCall": {"kind": "read", "name": "read_file", "rawInput": {}}}),
            json!({"toolCall": {"kind": "read", "name": "read_file"}}),
            json!({"toolCall": {
                "kind": "read",
                "name": "read_file",
                "rawInput": {"Path": vault_note.to_str().unwrap()},
                "locations": [{"path": ssh_key.to_str().unwrap()}]
            }}),
        ] {
            assert!(
                matches!(
                    enrich_policy.evaluate_permission(&denied_call),
                    PermissionDecision::Deny { ref tag, .. } if tag == "read"
                ),
                "expected {denied_call} to be denied in restricted enrich policy"
            );
            let info = enrich_policy
                .denied_update_info(&denied_call["toolCall"])
                .expect("expected denied_update_info");
            assert_eq!(info.tag, "read");
            assert!(info.abort_on_in_progress);
        }

        // Missing-path stub sets `missing_read_path = true`, concrete denied path sets `false`.
        let missing_info = enrich_policy
            .denied_update_info(&json!({"kind": "read", "name": "read_file"}))
            .unwrap();
        assert!(missing_info.missing_read_path);
        let concrete_info = enrich_policy
            .denied_update_info(&json!({
                "kind": "read",
                "name": "read_file",
                "rawInput": {"Path": ssh_key.to_str().unwrap()}
            }))
            .unwrap();
        assert!(!concrete_info.missing_read_path);

        // When no MCP schema dir is configured (e.g. `allowed_mcp_tools` is empty),
        // even legitimate MCP schema files are denied.
        let no_mcp_policy = LanePolicy::restricted().with_allowed_read_paths(vec![vault.clone()]);
        assert!(matches!(
            no_mcp_policy.evaluate_permission(&allow_schema),
            PermissionDecision::Deny { ref tag, .. } if tag == "read"
        ));
        assert_eq!(
            no_mcp_policy.evaluate_permission(&allow_vault),
            PermissionDecision::Allow
        );

        // Bare `LanePolicy::restricted()` (Stage 1 triage / Tier 3 routing) denies even vault reads.
        let bare = LanePolicy::restricted();
        assert!(matches!(
            bare.evaluate_permission(&allow_vault),
            PermissionDecision::Deny { ref tag, .. } if tag == "read"
        ));
    }

    #[test]
    fn sandbox_caller_policy_enforces_sec7_read_only_confinement() {
        use serde_json::json;

        let root = std::env::temp_dir().join(format!(
            "hc-policy-sandbox-caller-sec7-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&root);
        let vault = root.join("vault");
        let proj_dir = root.join("state/projects/demo");
        let other_proj = root.join("state/projects/other");
        let secret_dir = root.join("secrets");
        std::fs::create_dir_all(&vault).unwrap();
        std::fs::create_dir_all(&proj_dir).unwrap();
        std::fs::create_dir_all(&other_proj).unwrap();
        std::fs::create_dir_all(&secret_dir).unwrap();

        let vault_note = vault.join("notes.md");
        let proj_mem = proj_dir.join("memory.md");
        let other_mem = other_proj.join("memory.md");
        let host_secret = secret_dir.join("id_ed25519");
        std::fs::write(&vault_note, "# Vault\n").unwrap();
        std::fs::write(&proj_mem, "# Demo\n").unwrap();
        std::fs::write(&other_mem, "# Secret Other Project\n").unwrap();
        std::fs::write(&host_secret, "PRIVATE KEY\n").unwrap();

        // Symlink inside vault pointing outside to host secret must still be denied.
        let escape_link = vault.join("escape.md");
        std::os::unix::fs::symlink(&host_secret, &escape_link).unwrap();

        let mut cfg = crate::config::Config::default();
        cfg.instructions.vault = vault.clone();
        cfg.mcp
            .insert("slack".to_string(), crate::config::McpServer::default());

        let policy = LanePolicy::sandbox_caller(&cfg, vec![proj_dir.clone()]);
        assert_eq!(policy.lane(), PolicyLane::SandboxCaller);
        assert!(policy.is_restricted());
        assert!(!policy.allow_mcp);
        assert!(!policy.allow_mcp_ui);
        assert!(!policy.allow_threads);
        assert!(!policy.allow_hosts);
        assert_eq!(policy.allowed_mcp_servers, Some(Vec::new()));
        assert!(policy.allowed_read_paths.is_some());

        // 1. All mutating / exec / network / search tool kinds are denied (and abort on in_progress).
        for call in [
            json!({"toolCall": {"kind": "execute", "name": "run_command", "rawInput": {"CommandLine": "id"}}}),
            json!({"toolCall": {"kind": "edit", "name": "edit_file", "rawInput": {"Path": vault_note.to_str().unwrap()}}}),
            json!({"toolCall": {"kind": "delete", "name": "delete_file"}}),
            json!({"toolCall": {"kind": "move", "name": "move_file"}}),
            json!({"toolCall": {"kind": "fetch", "name": "read_url_content", "rawInput": {"Url": "https://example.com"}}}),
            json!({"toolCall": {"kind": "search", "name": "search_web"}}),
            json!({"toolCall": {"kind": "other", "name": "custom_tool"}}),
        ] {
            assert!(
                matches!(
                    policy.evaluate_permission(&call),
                    PermissionDecision::Deny { .. }
                ),
                "expected sandbox_caller to deny {call}"
            );
            let info = policy
                .denied_update_info(&call["toolCall"])
                .expect("expected denied_update_info");
            assert!(info.abort_on_in_progress);
        }

        // 2. All MCP servers (external and internal) are denied (both lazy and eager forms).
        for mcp_call in [
            json!({"toolCall": {"kind": "other", "name": "call_mcp_tool", "rawInput": {"ServerName": "slack", "ToolName": "list_channels"}}}),
            json!({"toolCall": {"kind": "other", "name": "call_mcp_tool", "rawInput": {"ServerName": "hosts", "ToolName": "host_exec"}}}),
            json!({"toolCall": {"kind": "other", "name": "call_mcp_tool", "rawInput": {"ServerName": "threads", "ToolName": "notify_user"}}}),
            json!({"toolCall": {"kind": "other", "name": "call_mcp_tool", "rawInput": {"ServerName": "mcp-ui", "ToolName": "show_widget"}}}),
            json!({"toolCall": {"kind": "other", "name": "mcp_slack_list_channels"}}),
            json!({"toolCall": {"kind": "other", "name": "mcp_hosts_host_exec"}}),
        ] {
            assert!(
                matches!(
                    policy.evaluate_permission(&mcp_call),
                    PermissionDecision::Deny { ref tag, .. } if tag == "mcp"
                ),
                "expected sandbox_caller to deny MCP call {mcp_call}"
            );
        }

        // 3. Reads inside vault and bound project dir are allowed; outside / other project / symlink escape denied.
        assert_eq!(
            policy.evaluate_permission(&json!({
                "toolCall": {"kind": "read", "name": "read_file", "rawInput": {"Path": vault_note.to_str().unwrap()}}
            })),
            PermissionDecision::Allow
        );
        assert_eq!(
            policy.evaluate_permission(&json!({
                "toolCall": {"kind": "read", "name": "read_file", "rawInput": {"Path": proj_mem.to_str().unwrap()}}
            })),
            PermissionDecision::Allow
        );
        for bad_read in [&other_mem, &host_secret, &escape_link] {
            assert!(
                matches!(
                    policy.evaluate_permission(&json!({
                        "toolCall": {"kind": "read", "name": "read_file", "rawInput": {"Path": bad_read.to_str().unwrap()}}
                    })),
                    PermissionDecision::Deny { ref tag, .. } if tag == "read"
                ),
                "expected sandbox_caller to deny read of {}",
                bad_read.display()
            );
        }

        // 4. Empty vault + empty bound_project_paths fails closed (`Some([])`, NEVER `None`).
        let mut empty_cfg = crate::config::Config::default();
        empty_cfg.instructions.vault = PathBuf::new();
        let deny_all = LanePolicy::sandbox_caller(&empty_cfg, Vec::new());
        assert_eq!(deny_all.allowed_read_paths, Some(Vec::new()));
        assert!(matches!(
            deny_all.evaluate_permission(&json!({
                "toolCall": {"kind": "read", "name": "read_file", "rawInput": {"Path": vault_note.to_str().unwrap()}}
            })),
            PermissionDecision::Deny { ref tag, .. } if tag == "read"
        ));

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn phone_agent_lane_scopes_mcp_and_reads_strictly() {
        use serde_json::json;
        let root =
            std::env::temp_dir().join(format!("hc-phone-agent-policy-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let artifacts = root.join("artifacts");
        let agent_dir = root.join("agy");
        let schema_dir = agent_dir.join("antigravity-cli/mcp/hosts");
        let secret_dir = root.join("secrets");
        std::fs::create_dir_all(&artifacts).unwrap();
        std::fs::create_dir_all(&schema_dir).unwrap();
        std::fs::create_dir_all(&secret_dir).unwrap();

        let shot = artifacts.join("phone-s24.jpg");
        let schema = schema_dir.join("phone_ui.json");
        let secret = secret_dir.join("token.txt");
        std::fs::write(&shot, b"jpg").unwrap();
        std::fs::write(&schema, b"{}").unwrap();
        std::fs::write(&secret, b"secret").unwrap();

        let policy = LanePolicy::phone_agent(Some(artifacts), Some(agent_dir), true);
        assert_eq!(policy.lane(), PolicyLane::PhoneAgent);
        assert!(policy.is_restricted());

        // Allowed phone MCP tools + threads/notify_user.
        for (server, tool) in [
            ("hosts", "phone_ui"),
            ("hosts", "phone_screenshot"),
            ("hosts", "phone_device"),
            ("hosts", "phone_clock"),
            ("hosts", "phone_notifications"),
            ("hosts", "host_open_url"),
            ("hosts", "host_clipboard_copy"),
            ("threads", "notify_user"),
        ] {
            let call = json!({
                "toolCall": {
                    "kind": "execute",
                    "name": "call_mcp_tool",
                    "rawInput": { "ServerName": server, "ToolName": tool }
                }
            });
            assert_eq!(
                policy.evaluate_permission(&call),
                PermissionDecision::Allow,
                "expected phone_agent to allow {server}/{tool}"
            );
        }

        // Denied: recursive phone_task, host_exec, ask_user, mcp-ui, external MCP, shell, subagents.
        for bad in [
            json!({"toolCall": {"kind": "execute", "name": "call_mcp_tool", "rawInput": {"ServerName": "hosts", "ToolName": "phone_task"}}}),
            json!({"toolCall": {"kind": "execute", "name": "call_mcp_tool", "rawInput": {"ServerName": "hosts", "ToolName": "host_exec"}}}),
            json!({"toolCall": {"kind": "execute", "name": "call_mcp_tool", "rawInput": {"ServerName": "threads", "ToolName": "ask_user"}}}),
            json!({"toolCall": {"kind": "execute", "name": "call_mcp_tool", "rawInput": {"ServerName": "mcp-ui", "ToolName": "show_widget"}}}),
            json!({"toolCall": {"kind": "execute", "name": "call_mcp_tool", "rawInput": {"ServerName": "slack", "ToolName": "channels_list"}}}),
            json!({"toolCall": {"kind": "execute", "name": "run_command", "rawInput": {"CommandLine": "id"}}}),
            json!({"toolCall": {"kind": "other", "name": "invoke_subagent"}}),
            json!({"toolCall": {"kind": "edit", "name": "write_file"}}),
        ] {
            assert!(
                matches!(
                    policy.evaluate_permission(&bad),
                    PermissionDecision::Deny { .. }
                ),
                "expected phone_agent to deny {bad}"
            );
            let denied_update = policy.denied_update_info(&bad["toolCall"]).unwrap();
            assert!(denied_update.abort_on_in_progress);
        }

        // Reads allowed only for artifacts + MCP schemas; outside denied.
        assert_eq!(
            policy.evaluate_permission(&json!({
                "toolCall": {"kind": "read", "name": "read_file", "rawInput": {"Path": shot.to_str().unwrap()}}
            })),
            PermissionDecision::Allow
        );
        assert_eq!(
            policy.evaluate_permission(&json!({
                "toolCall": {"kind": "read", "name": "read_file", "rawInput": {"Path": schema.to_str().unwrap()}}
            })),
            PermissionDecision::Allow
        );
        assert!(matches!(
            policy.evaluate_permission(&json!({
                "toolCall": {"kind": "read", "name": "read_file", "rawInput": {"Path": secret.to_str().unwrap()}}
            })),
            PermissionDecision::Deny { ref tag, .. } if tag == "read"
        ));

        let _ = std::fs::remove_dir_all(&root);
    }
}
