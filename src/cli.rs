//! Hey Computer: local daemon, CLI, and central mTLS server with host nodes.
//!
//! One binary, several roles: `daemon` owns the agent and the socket (and, with
//! `[server].enabled`, serves the device API and the dashboard), `node` is the
//! workstation host node that owns the local socket and proxies it to a server,
//! and every other subcommand is a client that talks to the socket or the
//! server's API and exits.

use std::ffi::OsString;
use std::fs::{OpenOptions, Permissions};
use std::io::IsTerminal;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use anyhow::{Context, Result};
use clap::{Parser, Subcommand};
use serde_json::json;
use tokio::io::AsyncReadExt;

use crate::attachments;
use crate::browser::{self, BrowserCommand};
use crate::config::Config;
use crate::distill::{self, DistillOptions};
use crate::ipc::{self, NotRunning};
use crate::notify::{self, compose};
use crate::present;
use crate::protocol::{
    self, Attachment, AttachmentKind, CallerKind, DraftAction, InputSource, MAX_PROMPT_TEXT_BYTES,
    MAX_REQUEST_LINE, NodeUrgency, NotifyReleaseAction, Reply, Request, SpeakAction,
};
use crate::{
    coding, daemon, debug, mcp, memory, mock, node, projects, scheduler, store, transport,
    viewer_bridge,
};

#[derive(Debug, Parser)]
#[command(name = "hey-computer", version, about, long_about = None)]
struct Cli {
    /// Path to the config file (default: ~/.config/hey-computer/config.toml).
    #[arg(long, global = true, value_name = "FILE")]
    config: Option<PathBuf>,

    /// The daemon's socket (default: $HEY_COMPUTER_SOCKET, then
    /// $XDG_RUNTIME_DIR/hey-computer.sock).
    #[arg(long, global = true, value_name = "PATH")]
    socket: Option<PathBuf>,

    /// Force connecting to the configured remote HTTPS/WSS server instead of
    /// preferring a local Unix daemon socket.
    #[arg(long, global = true)]
    remote: bool,

    /// Increase log verbosity; repeat for more.
    #[arg(short, long, global = true, action = clap::ArgAction::Count)]
    verbose: u8,

    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Run the daemon that keeps the agent warm.
    Daemon,
    /// Run the workstation host node daemon (outbound mTLS WSS + local compat socket).
    Node,
    /// Hand Computer a request: the arguments, or stdin when there are none.
    Ask {
        /// Wait for the answer and print it, instead of having the daemon show it.
        #[arg(long)]
        print: bool,
        /// Start a new conversation, even right after the last answer.
        #[arg(long)]
        new: bool,
        /// Continue the conversation of an earlier turn ID.
        #[arg(long, value_name = "ID", conflicts_with = "new")]
        reply_to: Option<u64>,
        /// Cancel and redirect an in-flight thread when paired with `--reply-to`.
        #[arg(short = 'I', long, requires = "reply_to")]
        interrupt: bool,
        /// Print the accepted turn ID to stdout when not waiting (`--print` / `--json`).
        #[arg(long)]
        print_id: bool,
        /// Suppress notifications and stdout when the answer matches this exact
        /// token (e.g. `HEARTBEAT_OK`), exiting 0 cleanly.
        #[arg(long, value_name = "TOKEN")]
        suppress_token: Option<String>,
        /// Use a named profile from `[profiles.<name>]` (or `default`).
        #[arg(short = 'p', long, value_name = "NAME")]
        profile: Option<String>,
        /// Tag this request as coming from voice dictation (shorthand for `--source voice`;
        /// skips LLM triage when `[routing]` is enabled).
        #[arg(long, conflicts_with = "source")]
        voice: bool,
        /// Input source (`cli`, `voice`, or `typed`) for automatic routing.
        #[arg(long, value_enum)]
        source: Option<InputSourceArg>,
        /// Scope this request to a project slug (injects trusted project context + vault excerpt).
        #[arg(long, value_name = "SLUG")]
        project: Option<String>,
        /// Identify an external coding-CLI caller (`claude` or `agy`); implies `--print`,
        /// isolates the turn from user history/follow-up, and suppresses desktop notifications.
        #[arg(long, value_enum)]
        caller: Option<CallerKindArg>,
        /// Working directory context reported by a coding-CLI caller (defaults to current dir).
        #[arg(long, value_name = "PATH")]
        cwd: Option<PathBuf>,
        /// Wait and print the answer as JSON (`{id, conversation_id, project_slug, text, denied, suppressed, profile, status_notes?}`).
        #[arg(long)]
        json: bool,
        /// Attach a UTF-8 text file as embedded context (repeatable).
        #[arg(short = 'f', long = "file", value_name = "PATH")]
        files: Vec<PathBuf>,
        /// Attach a raster image (PNG, JPEG, WebP, GIF) (repeatable).
        #[arg(short = 'i', long = "image", value_name = "PATH")]
        images: Vec<PathBuf>,
        /// The request; several words are joined with spaces.
        #[arg(allow_hyphen_values = true, trailing_var_arg = true)]
        text: Vec<String>,
    },
    /// Stop spoken answers, or cancel a specific turn or conversation.
    Cancel {
        /// Specific turn or conversation ID to cancel.
        #[arg(value_name = "ID", conflicts_with = "id_flag")]
        positional_id: Option<u64>,
        /// Specific turn or conversation ID to cancel.
        #[arg(long = "id", value_name = "ID")]
        id_flag: Option<u64>,
        /// Keep orchestrator-owned coding sessions spawned by the cancelled turn running.
        #[arg(long)]
        keep_coding: bool,
    },
    /// Inspect and manage background tasks and recent turns.
    Tasks {
        #[command(subcommand)]
        action: Option<TasksCommand>,
    },
    /// Create, inspect, and manage scheduled jobs in the daemon's SQLite store.
    Schedule {
        #[command(subcommand)]
        action: Option<ScheduleCommand>,
    },
    /// Inspect, copy, edit, dismiss, or test-hold notification reply drafts.
    Draft {
        #[command(subcommand)]
        action: Option<DraftCommand>,
    },
    /// Browse recent conversation history and active tasks (fast read-only SQLite feed).
    History {
        /// Maximum number of history items to return (1..=200).
        #[arg(short = 'n', long, default_value_t = 60)]
        limit: usize,
        /// Restrict history items to one lane (`all` by default).
        #[arg(long, value_enum, default_value_t = LaneFilter::All)]
        lane: LaneFilter,
        /// Show individual turns instead of collapsing multi-turn conversations.
        #[arg(long)]
        no_threads: bool,
        /// Include failed and cancelled turns alongside completed answers.
        #[arg(long)]
        include_failed: bool,
        /// Include suppressed heartbeat turns (implies `--include-failed`).
        #[arg(long)]
        all: bool,
        /// Include hidden caller-lane turns (debug opt-in).
        #[arg(long)]
        include_hidden: bool,
        /// Restrict history items to one project slug.
        #[arg(long, value_name = "SLUG")]
        project: Option<String>,
        /// Only include turns created at or after this time (`24h`, `7d`, `2w`,
        /// `today`, `yesterday`, or `YYYY-MM-DD`).
        #[arg(long, value_name = "SPEC")]
        since: Option<String>,
        /// Emit structured JSON (`{now_ms, query, active_threads, items}`).
        #[arg(long)]
        json: bool,
        /// Optional full-text search query (uses SQLite FTS5).
        #[arg(allow_hyphen_values = true, trailing_var_arg = true)]
        query: Vec<String>,
    },
    /// Search past completed answers using the local SQLite FTS5 index.
    Recall {
        /// Only include turns created at or after this time (`24h`, `7d`, `2w`,
        /// `today`, `yesterday`, or `YYYY-MM-DD`).
        #[arg(long, value_name = "SPEC", conflicts_with_all = ["on", "id", "thread"])]
        since: Option<String>,
        /// Only include turns created before this time (`24h`, `7d`, `today`,
        /// `yesterday`, or `YYYY-MM-DD`; calendar dates are inclusive of that entire day).
        #[arg(long, value_name = "SPEC", conflicts_with_all = ["on", "id", "thread"])]
        until: Option<String>,
        /// Only include turns created on a single local calendar day (`today`,
        /// `yesterday`, or `YYYY-MM-DD`).
        #[arg(long, value_name = "DATE", conflicts_with_all = ["since", "until", "id", "thread"])]
        on: Option<String>,
        /// Exclude automated scheduled, pre-collector, and distill turns.
        #[arg(long)]
        user_only: bool,
        /// Restrict search to one project slug.
        #[arg(long, value_name = "SLUG")]
        project: Option<String>,
        /// Fetch a single turn by numeric ID (sanitized inside `<untrusted_recall>`).
        #[arg(long, value_name = "ID", conflicts_with_all = ["thread", "on", "since", "until"])]
        id: Option<u64>,
        /// Fetch the full chronological conversation thread for a turn ID
        /// (sanitized inside `<untrusted_recall>`).
        #[arg(long, value_name = "ID", conflicts_with_all = ["id", "on", "since", "until"])]
        thread: Option<u64>,
        /// Maximum number of matches to return (1..=50).
        #[arg(short = 'n', long, default_value_t = 5)]
        limit: usize,
        /// Restrict search to one lane.
        #[arg(long, value_enum, default_value_t = LaneFilter::All)]
        lane: LaneFilter,
        /// Sort order (`relevance` or `recent`).
        #[arg(long, value_enum, default_value_t = RecallSortArg::Relevance)]
        sort: RecallSortArg,
        /// Match any search term (`OR`) instead of all terms (`AND`).
        #[arg(long)]
        any: bool,
        /// Return full request/answer text (truncated to `--max-chars`) instead of snippets.
        #[arg(long)]
        full: bool,
        /// Maximum characters per field when `--full`, `--id`, or `--thread` is set.
        #[arg(long, default_value_t = 1200)]
        max_chars: usize,
        /// Pass the query directly to SQLite FTS5 `MATCH` without sanitization.
        #[arg(long)]
        raw_fts: bool,
        /// Emit results as JSON.
        #[arg(long)]
        json: bool,
        /// Omit `<untrusted_recall>` framing (for direct human terminal piping).
        #[arg(long)]
        plain: bool,
        /// Search terms; omit to list the most recent completed turns.
        #[arg(allow_hyphen_values = true, trailing_var_arg = true)]
        query: Vec<String>,
    },
    /// Review recent user turns and propose durable memory updates or draft skills.
    Distill {
        /// Only review user turns created at or after this time (`7d`, `2w`, `24h`,
        /// `today`, `yesterday`, `YYYY-MM-DD`, or `all`).
        #[arg(long, value_name = "SPEC", default_value = distill::DEFAULT_DISTILL_SINCE)]
        since: String,
        /// Maximum number of recent user turns to inspect (1..=500).
        #[arg(short = 'n', long, default_value_t = distill::DEFAULT_DISTILL_LIMIT)]
        limit: usize,
        /// Named profile from `[profiles.<name>]` (defaults to `deep` when configured).
        #[arg(short = 'p', long, value_name = "NAME")]
        profile: Option<String>,
        /// Distill turns scoped to one project into its private `memory.md`.
        #[arg(long, value_name = "SLUG")]
        project: Option<String>,
        /// Detach after queueing distillation and print its turn ID.
        #[arg(short = 'd', long, conflicts_with_all = ["print", "json"])]
        detach: bool,
        /// Wait and print the prose summary and plain-text diff instead of opening Hey Computer.
        #[arg(long, conflicts_with = "json")]
        print: bool,
        /// Wait and print the full `Reply::Answer` (`text` + `widgets`) as JSON.
        #[arg(long, conflicts_with = "print")]
        json: bool,
    },
    /// Manage dual-store Obsidian + private agent projects.
    Projects {
        #[command(subcommand)]
        action: Option<ProjectsCommand>,
    },
    /// Discover, jump to, and orchestrate Claude Code and Antigravity coding sessions.
    Coding {
        #[command(subcommand)]
        action: Option<CodingCommand>,
    },
    /// Read open tabs, search, capture screenshots, history, and localhost diagnostics from connected browsers.
    Browser {
        #[command(subcommand)]
        action: BrowserCommand,
    },
    /// Inspect, append to, edit, or reload durable user memory.
    Memory {
        #[command(subcommand)]
        action: Option<MemoryCommand>,
        /// Emit structured JSON (for default `show`).
        #[arg(long)]
        json: bool,
    },
    /// Query or toggle spoken answers (`present.speak`).
    Speak {
        /// Control action (`on`, `off`, `toggle`, `stop`, or `status`; defaults to `status`).
        #[arg(value_enum)]
        action: Option<SpeakCliAction>,
        /// Emit speak status as JSON (`{"enabled":true,"speaking":false}`).
        #[arg(long)]
        json: bool,
    },
    /// Open Hey Computer (`hey-computer-viewer`).
    View {
        /// Optional Markdown file to render, or numeric turn ID (`42` / `#42`)
        /// when no file with that name exists.
        #[arg(value_name = "TARGET")]
        target: Option<String>,
        /// Conversation turn ID to load from `history.db`.
        #[arg(long, value_name = "ID", conflicts_with_all = ["schedule", "schedules", "project", "projects"])]
        turn_id: Option<u64>,
        /// Open the Schedule Inspector for one scheduled job (numeric ID or name).
        #[arg(long, value_name = "TARGET", conflicts_with_all = ["schedules", "turn_id", "history", "recall", "project", "projects"])]
        schedule: Option<String>,
        /// Open the Schedules overview in Hey Computer.
        #[arg(long, conflicts_with_all = ["schedule", "turn_id", "history", "recall", "project", "projects"])]
        schedules: bool,
        /// Open the Project Workspace for one project slug in Hey Computer.
        #[arg(long, value_name = "SLUG", conflicts_with_all = ["projects", "schedule", "schedules", "turn_id", "history", "recall", "resume", "memory"])]
        project: Option<String>,
        /// Open the Projects overview in Hey Computer.
        #[arg(long, conflicts_with_all = ["project", "schedule", "schedules", "turn_id", "history", "recall", "resume", "memory"])]
        projects: bool,
        /// Open Hey Computer with the Conversations drawer expanded.
        #[arg(long, conflicts_with_all = ["schedule", "schedules", "recall", "project", "projects"])]
        history: bool,
        /// Open Hey Computer with the Conversations drawer pre-filtered by this recall query.
        #[arg(long, value_name = "QUERY", conflicts_with_all = ["schedule", "schedules", "history", "project", "projects"])]
        recall: Option<String>,
        /// Reopen the last viewed conversation or schedule at its saved scroll position.
        #[arg(long, conflicts_with_all = ["turn_id", "schedule", "schedules", "history", "recall", "project", "projects"])]
        resume: bool,
        /// Open the Memory Editor tab in Hey Computer.
        #[arg(long, conflicts_with_all = ["turn_id", "schedule", "schedules", "history", "recall", "resume", "project", "projects"])]
        memory: bool,
        /// Focus the bottom follow-up composer on startup.
        #[arg(long)]
        focus_composer: bool,
        /// Spawn Hey Computer detached and return immediately (auto-enabled inside
        /// agent turns when `HEY_COMPUTER_AGENT_TURN=1`).
        #[arg(short = 'd', long, conflicts_with = "foreground")]
        detach: bool,
        /// Force foreground exec even when `HEY_COMPUTER_AGENT_TURN=1` is set.
        #[arg(long, hide = true, conflicts_with = "detach")]
        foreground: bool,
    },
    /// Print what the daemon is doing.
    Status {
        /// Print the status as JSON.
        #[arg(long)]
        json: bool,
    },
    /// Retrieve the last answer: print it, copy it to the clipboard, or open it in Hey Computer.
    Last {
        /// Copy the last answer to the clipboard instead of printing it.
        #[arg(long, conflicts_with = "open")]
        copy: bool,
        /// Open the last answer in Hey Computer instead of printing it.
        #[arg(long, conflicts_with = "copy")]
        open: bool,
        /// Which lane to read from (`thread` by default).
        #[arg(long, value_enum, default_value_t = LaneFilter::Thread)]
        lane: LaneFilter,
        /// Print the record as JSON.
        #[arg(long, conflicts_with_all = ["copy", "open"])]
        json: bool,
    },
    /// Show a notification on this machine, for scripts around Hey Computer.
    /// Does not ask the daemon.
    Notify {
        title: String,
        #[arg(default_value = "")]
        body: String,
        /// How much it should stand out.
        #[arg(long, value_enum, default_value_t = UrgencyArg::Normal)]
        urgency: UrgencyArg,
        /// Icon theme name or path instead of Hey Computer's icon (Linux only).
        #[arg(long, value_name = "ICON")]
        icon: Option<String>,
    },
    /// Enroll this client with a remote server using a single-use bootstrap token.
    Enroll {
        /// Dashboard/enrollment base URL (defaults to [client].dashboard_url).
        #[arg(long)]
        url: Option<String>,
        /// Single-use bootstrap token issued by the server.
        #[arg(long, allow_hyphen_values = true)]
        token: String,
        /// Directory to store client mTLS credentials (defaults to [client].cert_dir).
        #[arg(long)]
        cert_dir: Option<PathBuf>,
        /// Optional custom server CA / pinned certificate PEM.
        #[arg(long)]
        ca_cert: Option<PathBuf>,
        /// Platform label recorded with the enrolled device (defaults to current OS).
        #[arg(long)]
        platform: Option<String>,
        /// Emit structured JSON.
        #[arg(long)]
        json: bool,
    },
    /// Renew this client's mTLS certificate over its active remote session.
    RenewCert {
        /// Remote API base URL (defaults to [client].api_url).
        #[arg(long)]
        api_url: Option<String>,
        /// Directory storing client mTLS credentials (defaults to [client].cert_dir).
        #[arg(long)]
        cert_dir: Option<PathBuf>,
        /// Optional custom server CA / pinned certificate PEM.
        #[arg(long)]
        ca_cert: Option<PathBuf>,
        /// Emit structured JSON.
        #[arg(long)]
        json: bool,
    },
    /// Manage the centralized HTTPS/WSS server (devices, tokens, CA, audit log).
    Server {
        #[command(subcommand)]
        cmd: ServerCmd,
    },
    /// Internal stdio MCP server exposing structured UI widget tools.
    #[command(hide = true, name = "mcp-ui")]
    McpUi,
    /// Internal stdio MCP server exposing unified thread tools.
    #[command(hide = true, name = "mcp-threads")]
    McpThreads,
    /// Internal stdio MCP server exposing connected host node tools.
    #[command(hide = true, name = "mcp-hosts")]
    McpHosts,
    /// Internal stdio NDJSON bridge for the native macOS app.
    #[command(hide = true, name = "viewer-bridge")]
    ViewerBridge,
    /// Check one part of the program on its own.
    #[command(hide = true)]
    Debug {
        #[command(subcommand)]
        what: DebugCommand,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
enum DeviceRoleArg {
    HostNode,
    Mobile,
    Cli,
}

impl DeviceRoleArg {
    fn into_role(self) -> store::DeviceRole {
        match self {
            Self::HostNode => store::DeviceRole::HostNode,
            Self::Mobile => store::DeviceRole::Mobile,
            Self::Cli => store::DeviceRole::Cli,
        }
    }
}

#[derive(Debug, Subcommand)]
enum ServerCmd {
    /// Mint a single-use enrollment token for a device or host node.
    EnrollToken {
        #[arg(long)]
        name: String,
        #[arg(long, value_enum, default_value_t = DeviceRoleArg::HostNode)]
        role: DeviceRoleArg,
        #[arg(long = "cap")]
        capabilities: Vec<String>,
        #[arg(long)]
        ttl: Option<u64>,
        #[arg(long)]
        json: bool,
    },
    /// Mint a single-use bootstrap token for registering a WebAuthn passkey.
    BootstrapPasskey {
        #[arg(long, default_value = "Primary Passkey")]
        label: String,
        #[arg(long)]
        ttl: Option<u64>,
        #[arg(long)]
        json: bool,
    },
    /// List enrolled devices and host nodes.
    Devices {
        #[arg(long)]
        json: bool,
    },
    /// Revoke an enrolled device immediately.
    Revoke { id: String },
    /// Show recent metadata-only security and execution audit events.
    Audit {
        #[arg(long, default_value_t = 50)]
        limit: usize,
        #[arg(long)]
        json: bool,
    },
    /// Show the private CA certificate and fingerprint.
    CaInfo {
        #[arg(long)]
        json: bool,
    },
    /// Initialize the private CA if absent and optionally export the public CA
    /// certificate PEM (`0644`, refusing symlinks; never exports `ca.key`).
    InitPki {
        /// Atomically export the public `ca.crt` PEM to this path.
        #[arg(long, value_name = "PATH")]
        export_ca: Option<PathBuf>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
enum SpeakCliAction {
    On,
    Off,
    Toggle,
    Stop,
    Status,
}

impl SpeakCliAction {
    fn into_action(self) -> SpeakAction {
        match self {
            Self::On => SpeakAction::On,
            Self::Off => SpeakAction::Off,
            Self::Toggle => SpeakAction::Toggle,
            Self::Stop => SpeakAction::Stop,
            Self::Status => SpeakAction::Status,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
enum CallerKindArg {
    Claude,
    Agy,
}

#[derive(Debug, Clone, Copy, clap::ValueEnum)]
enum UrgencyArg {
    Low,
    Normal,
}

impl UrgencyArg {
    fn into_urgency(self) -> NodeUrgency {
        match self {
            Self::Low => NodeUrgency::Low,
            Self::Normal => NodeUrgency::Normal,
        }
    }
}

impl CallerKindArg {
    fn into_caller(self) -> CallerKind {
        match self {
            Self::Claude => CallerKind::Claude,
            Self::Agy => CallerKind::Agy,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
enum CodingCliArg {
    Claude,
    Agy,
}

impl CodingCliArg {
    fn as_str(self) -> &'static str {
        match self {
            Self::Claude => "claude",
            Self::Agy => "agy",
        }
    }

    fn into_coding_cli(self) -> coding::CodingCli {
        match self {
            Self::Claude => coding::CodingCli::Claude,
            Self::Agy => coding::CodingCli::Agy,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
enum ProjectCreateStatusArg {
    Planning,
    Active,
}

impl ProjectCreateStatusArg {
    fn into_status(self) -> projects::ProjectStatus {
        match self {
            Self::Planning => projects::ProjectStatus::Planning,
            Self::Active => projects::ProjectStatus::Active,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
enum ProjectStatusArg {
    Planning,
    Active,
    Done,
    Archived,
}

impl ProjectStatusArg {
    fn into_status(self) -> projects::ProjectStatus {
        match self {
            Self::Planning => projects::ProjectStatus::Planning,
            Self::Active => projects::ProjectStatus::Active,
            Self::Done => projects::ProjectStatus::Done,
            Self::Archived => projects::ProjectStatus::Archived,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
enum PinArg {
    True,
    False,
    Toggle,
}

#[derive(Debug, Subcommand)]
enum ProjectsCommand {
    /// List discovered projects (visible active/planning/recent-done by default).
    List {
        /// Include done and archived projects.
        #[arg(long)]
        all: bool,
        /// Emit structured JSON.
        #[arg(long)]
        json: bool,
    },
    /// Show full details of one project (vault frontmatter, agent config, memory, sub-pages, docs).
    Show {
        slug: String,
        /// Emit structured JSON.
        #[arg(long)]
        json: bool,
    },
    /// Create a new project in Obsidian and the private agent store.
    Create {
        /// Human-readable project title.
        title: String,
        /// Explicit kebab-case slug (defaults to slugified title).
        #[arg(long, value_name = "SLUG")]
        slug: Option<String>,
        /// Initial project status (`planning` or `active`).
        #[arg(long, value_enum, default_value_t = ProjectCreateStatusArg::Active)]
        status: ProjectCreateStatusArg,
        /// Mark as a work project (defaults preferred CLI to `coding.work_cli`).
        #[arg(long)]
        work: bool,
        /// Associated Linear project name/ID (repeatable).
        #[arg(long = "linear", value_name = "ID")]
        linear: Vec<String>,
        /// Associated GitHub repo (`owner/name`, repeatable).
        #[arg(long = "repo", value_name = "REPO")]
        repos: Vec<String>,
        /// Associated local filesystem path (repeatable).
        #[arg(long = "path", value_name = "PATH")]
        paths: Vec<String>,
        /// Vault tag (repeatable).
        #[arg(long = "tag", value_name = "TAG")]
        tags: Vec<String>,
        /// Preferred coding CLI (`agy` or `claude`).
        #[arg(long, value_enum)]
        cli: Option<CodingCliArg>,
        /// Emit structured JSON.
        #[arg(long)]
        json: bool,
    },
    /// Update project status, pin state, preferred coding CLI, workflow instructions, or routing tags.
    Set {
        slug: String,
        /// Set project status (`planning`, `active`, `done`, `archived`).
        #[arg(long, value_enum)]
        status: Option<ProjectStatusArg>,
        /// Pin or unpin the project (`true`, `false`, or `toggle`).
        #[arg(long, alias = "pinned", value_enum)]
        pin: Option<PinArg>,
        /// Set preferred coding CLI (`agy` or `claude`).
        #[arg(long, value_enum)]
        cli: Option<CodingCliArg>,
        /// Set agent workflow instructions stored in `agent.toml`.
        #[arg(long, value_name = "TEXT")]
        workflow: Option<String>,
        /// Add a routing tag to `agent.toml` (repeatable).
        #[arg(long = "add-routing-tag", value_name = "TAG")]
        add_routing_tag: Vec<String>,
        /// Emit structured JSON.
        #[arg(long)]
        json: bool,
    },
    /// Tag the active (or specified) conversation with a project slug (or clear it with `--clear`).
    Switch {
        /// Project slug to switch into (omit when using `--clear`).
        #[arg(required_unless_present = "clear", conflicts_with = "clear")]
        slug: Option<String>,
        /// Remove any project tag from the conversation instead of switching into a project.
        #[arg(long)]
        clear: bool,
        /// Conversation ID to tag (defaults to the active in-flight conversation in the daemon).
        #[arg(long, value_name = "ID")]
        conversation_id: Option<u64>,
        /// Emit structured JSON.
        #[arg(long)]
        json: bool,
    },
    /// Atomically rename a project slug across Obsidian frontmatter, private state dir, and SQLite.
    Rename { old: String, new: String },
    /// Inspect or update a project's private `memory.md`.
    Memory {
        #[command(subcommand)]
        action: ProjectMemoryCommand,
    },
    /// Validate vault project notes, frontmatter, folders, and private state directories.
    Doctor {
        /// Emit structured JSON.
        #[arg(long)]
        json: bool,
    },
}

#[derive(Debug, Subcommand)]
enum ProjectMemoryCommand {
    /// Show a project's private `memory.md` and budget usage.
    Show {
        slug: String,
        /// Emit structured JSON.
        #[arg(long)]
        json: bool,
    },
    /// Atomically replace a project's private `memory.md` from `--file` or stdin.
    Set {
        slug: String,
        /// Read replacement memory content from this file instead of stdin.
        #[arg(long, value_name = "PATH")]
        file: Option<PathBuf>,
    },
    /// Append a single-line entry to a project's private `memory.md`.
    #[command(visible_alias = "append")]
    Add {
        slug: String,
        /// Optional Markdown section heading (e.g. `Architecture` or `## Architecture`).
        #[arg(short = 's', long, value_name = "HEADING")]
        section: Option<String>,
        /// Entry text (joined with spaces; reads stdin when omitted).
        #[arg(allow_hyphen_values = true, trailing_var_arg = true)]
        entry: Vec<String>,
    },
}

#[derive(Debug, Subcommand)]
enum CodingCommand {
    /// Unified discovery of live and recent coding sessions across local, host nodes, and sandboxes.
    List {
        /// Maximum sessions to return.
        #[arg(short = 'n', long, default_value_t = 30)]
        limit: usize,
        /// Substring filter over title, cwd, project, target host, tmux window, or session ID.
        #[arg(short = 'q', long, value_name = "QUERY")]
        query: Option<String>,
        /// Include exited/failed terminal managed sessions.
        #[arg(long)]
        include_terminal: bool,
        /// Filter by target (`auto`, `local`, `local:<host>`, or `sandbox`).
        #[arg(long, value_name = "TARGET")]
        target: Option<String>,
        /// Emit structured JSON.
        #[arg(long)]
        json: bool,
    },
    /// Focus a live coding session pane/window or resume a stopped session in tmux.
    Jump {
        /// Coding CLI (`claude` or `agy`).
        #[arg(long, value_enum)]
        tool: Option<CodingCliArg>,
        /// Session UUID or managed session ID.
        #[arg(long, value_name = "UUID")]
        id: Option<String>,
        /// Optional live tmux pane ID (e.g. `%12`).
        #[arg(long, value_name = "PANE")]
        pane: Option<String>,
        /// Optional working directory when resuming a session not in the discovery list.
        #[arg(long, value_name = "PATH")]
        cwd: Option<PathBuf>,
        /// Optional Claude `--bg` short job ID to attach.
        #[arg(long, value_name = "SHORT")]
        bg_id: Option<String>,
        /// Positional CLI shorthand (`claude` or `agy`) when `--tool` is omitted.
        #[arg(value_name = "TOOL")]
        pos_tool: Option<CodingCliArg>,
        /// Positional session ID shorthand when `--id` is omitted.
        #[arg(value_name = "ID")]
        pos_id: Option<String>,
    },
    /// Start a new daemon-orchestrated coding session.
    Start {
        /// Working directory for the coding session (optional when targeting a sandbox with `--repo` / `--project`).
        #[arg(long, value_name = "PATH")]
        cwd: Option<PathBuf>,
        /// Execution target (`auto`, `local`, `local:<host>`, or `sandbox`).
        #[arg(long, value_name = "TARGET")]
        target: Option<String>,
        /// Repository URL or configured `[coding.sandbox.repos.<slug>]` key.
        #[arg(long, value_name = "URL_OR_SLUG")]
        repo: Option<String>,
        /// Explicit coding CLI (`claude` or `agy`); defaults from project/CWD/config.
        #[arg(long, value_enum)]
        cli: Option<CodingCliArg>,
        /// Optional project slug to associate with the session.
        #[arg(long, value_name = "SLUG")]
        project: Option<String>,
        /// Optional short title for the session.
        #[arg(long, value_name = "TITLE")]
        title: Option<String>,
        /// Optional model override.
        #[arg(long, value_name = "MODEL")]
        model: Option<String>,
        /// Optional spawning turn ID (from `[Turn metadata: ...]`) for cancel cascade.
        #[arg(long, value_name = "ID")]
        turn_id: Option<u64>,
        /// Emit structured JSON.
        #[arg(long)]
        json: bool,
        /// Initial prompt (joined with spaces; reads stdin when omitted).
        #[arg(allow_hyphen_values = true, trailing_var_arg = true)]
        prompt: Vec<String>,
    },
    /// Send a follow-up prompt to an orchestrated coding session.
    Send {
        id: String,
        /// Emit structured JSON.
        #[arg(long)]
        json: bool,
        /// Follow-up prompt (joined with spaces; reads stdin when omitted).
        #[arg(allow_hyphen_values = true, trailing_var_arg = true)]
        prompt: Vec<String>,
    },
    /// Answer, decline, or cancel a pending question on a coding session in `needs_attention`.
    Answer {
        /// Managed coding session ID.
        id: String,
        /// Structured JSON object mapping question keys (e.g. `question_0`) to answers.
        #[arg(long, value_name = "JSON")]
        answers_json: Option<String>,
        /// Decline the pending question (`action = "decline"`).
        #[arg(long, conflicts_with = "cancel")]
        decline: bool,
        /// Cancel the pending question (`action = "cancel"`).
        #[arg(long, conflicts_with = "decline")]
        cancel: bool,
        /// Emit structured JSON.
        #[arg(long)]
        json: bool,
        /// Plain-text answer for a single pending question (joined with spaces).
        #[arg(allow_hyphen_values = true, trailing_var_arg = true)]
        text: Vec<String>,
    },
    /// Query status of one or all orchestrated coding sessions (falls back offline when daemon is stopped).
    Status {
        /// Optional managed session ID (omit to list all).
        id: Option<String>,
        /// Emit structured JSON.
        #[arg(long)]
        json: bool,
    },
    /// Wait until one or more orchestrated coding sessions finish running.
    Wait {
        /// Managed session IDs to wait for.
        #[arg(required = true)]
        ids: Vec<String>,
        /// Poll interval in seconds (clamped to 0.2..=30.0).
        #[arg(long, default_value_t = 2.0)]
        poll_secs: f64,
        /// Emit structured JSON.
        #[arg(long)]
        json: bool,
    },
    /// Take over an orchestrated session in an interactive tmux window.
    Takeover {
        id: String,
        /// Emit structured JSON.
        #[arg(long)]
        json: bool,
    },
    /// Attach an interactive terminal over mTLS WSS PTY to a server sandbox coding session.
    Attach {
        /// Managed coding session ID.
        id: String,
    },
    /// Hand an interactive takeover tmux pane back to the daemon orchestrator.
    Handback {
        /// Managed session ID (auto-detected from tmux window tag / `$HC_SESSION_ID` when omitted).
        #[arg(long, value_name = "ID")]
        id: Option<String>,
        /// Tmux pane ID (e.g. `%12`).
        #[arg(long, value_name = "PANE")]
        pane: Option<String>,
        /// Optional continuation prompt for the orchestrator.
        #[arg(long = "prompt", value_name = "TEXT")]
        prompt_flag: Option<String>,
        /// Emit structured JSON.
        #[arg(long)]
        json: bool,
        /// Optional continuation prompt (trailing words joined with spaces).
        #[arg(allow_hyphen_values = true, trailing_var_arg = true)]
        prompt: Vec<String>,
    },
    /// Stop and close an orchestrated coding session.
    Stop {
        id: String,
        /// Emit structured JSON.
        #[arg(long)]
        json: bool,
    },
    /// Read the full final Markdown output saved for an orchestrated coding session (works offline).
    Output {
        /// Managed coding session ID.
        id: String,
        /// Print only the last N lines of the output.
        #[arg(long, value_name = "LINES")]
        tail: Option<usize>,
        /// Print only the validated artifact file path.
        #[arg(long, conflicts_with = "tail")]
        path: bool,
        /// Emit structured JSON.
        #[arg(long)]
        json: bool,
    },
}

#[derive(Debug, Clone, Copy, clap::ValueEnum)]
enum InputSourceArg {
    Cli,
    Voice,
    Typed,
}

impl InputSourceArg {
    fn into_source(self) -> InputSource {
        match self {
            Self::Cli => InputSource::Cli,
            Self::Voice => InputSource::Voice,
            Self::Typed => InputSource::Typed,
        }
    }
}

#[derive(Debug, Clone, Copy, clap::ValueEnum)]
enum FailureDeliverArg {
    Notify,
    Log,
    Silent,
}

impl FailureDeliverArg {
    fn into_deliver(self) -> store::FailureDeliver {
        match self {
            Self::Notify => store::FailureDeliver::Notify,
            Self::Log => store::FailureDeliver::Log,
            Self::Silent => store::FailureDeliver::Silent,
        }
    }
}

#[derive(Debug, Subcommand)]
enum MemoryCommand {
    /// Show capacity, read-only sources, and mutable memory contents.
    Show {
        /// Emit structured JSON.
        #[arg(long)]
        json: bool,
    },
    /// Print the resolved writable memory file path.
    Path,
    /// Append a single-line entry to writable memory and reload the daemon.
    Add {
        /// Optional Markdown section heading (e.g. `People` or `## People`).
        #[arg(short = 's', long, value_name = "HEADING")]
        section: Option<String>,
        /// Read the entry from stdin instead of command-line arguments.
        #[arg(long, conflicts_with = "text")]
        stdin: bool,
        /// Memory entry text (several words are joined with spaces).
        #[arg(allow_hyphen_values = true, trailing_var_arg = true)]
        text: Vec<String>,
    },
    /// Open the writable memory file in $VISUAL / $EDITOR and reload the daemon.
    Edit,
    /// Ask the running daemon to reload memory immediately.
    Reload,
}

#[derive(Debug, Subcommand)]
enum ScheduleCommand {
    /// Add a new scheduled job or reminder.
    Add {
        /// Unique job name (letters, digits, `-`, `_`).
        name: String,
        /// Schedule specification (`every 15m`, `in 20m`, `at 14:30`, `daily 08:00`,
        /// `weekdays 09:56`, `fri 16:00`, or 5-field cron `MIN HOUR DOM MON DOW`).
        #[arg(short = 's', long = "schedule", value_name = "SPEC")]
        schedule: String,
        /// Prompt sent to Computer (or reminder text when `--no-agent` is set).
        #[arg(long, default_value = "")]
        prompt: String,
        /// Named profile from `[profiles.<name>]` for agent runs.
        #[arg(short = 'p', long, value_name = "NAME")]
        profile: Option<String>,
        /// Optional shell pre-collector: exit 0 + empty stdout skips silently (0 LLM tokens);
        /// non-empty stdout wakes the agent (or notifies directly with `--no-agent`).
        #[arg(long, value_name = "CMD")]
        script: Option<String>,
        /// Notify directly without invoking the LLM (timed reminder or direct script alert).
        #[arg(long)]
        no_agent: bool,
        /// Suppress notifications when the agent replies with this exact token.
        #[arg(long, value_name = "TOKEN")]
        suppress_token: Option<String>,
        /// Failure routing (`notify`, `log`, or `silent`).
        #[arg(long, value_enum, default_value_t = FailureDeliverArg::Notify)]
        failure_deliver: FailureDeliverArg,
        /// Disable automatically after this many runs.
        #[arg(long, value_name = "N")]
        max_runs: Option<u64>,
        /// Auto-disable after this time (`in <N><s|m|h|d>`, `YYYY-MM-DD`, or `YYYY-MM-DD HH:MM`).
        #[arg(long, value_name = "SPEC")]
        expires: Option<String>,
    },
    /// List scheduled jobs (enabled jobs by default; works even when daemon is stopped).
    List {
        /// Include paused and expired jobs.
        #[arg(long)]
        all: bool,
        /// Output as JSON.
        #[arg(long)]
        json: bool,
    },
    /// Show full details of one scheduled job by numeric ID or name.
    Show {
        target: String,
        /// Output as JSON.
        #[arg(long)]
        json: bool,
    },
    /// Edit an existing scheduled job.
    Edit {
        target: String,
        #[arg(short = 's', long = "schedule", value_name = "SPEC")]
        schedule: Option<String>,
        #[arg(long)]
        prompt: Option<String>,
        #[arg(short = 'p', long, value_name = "NAME")]
        profile: Option<String>,
        #[arg(long, value_name = "CMD")]
        script: Option<String>,
        #[arg(
            long,
            num_args = 0..=1,
            default_missing_value = "true",
            value_name = "BOOL"
        )]
        no_agent: Option<bool>,
        /// Set or clear (`""`) the suppress token.
        #[arg(long, value_name = "TOKEN")]
        suppress_token: Option<String>,
        #[arg(long, value_enum)]
        failure_deliver: Option<FailureDeliverArg>,
        /// Set max runs (0 clears the limit).
        #[arg(long, value_name = "N")]
        max_runs: Option<u64>,
        /// Set or clear (`""`) expiration (`in ...`, `YYYY-MM-DD`, or `YYYY-MM-DD HH:MM`).
        #[arg(long, value_name = "SPEC")]
        expires: Option<String>,
    },
    /// Pause a scheduled job.
    Pause { target: String },
    /// Resume a paused scheduled job.
    Resume { target: String },
    /// Permanently delete a scheduled job.
    Remove { target: String },
    /// Trigger an immediate test run via the running daemon.
    Run { target: String },
    /// Open one schedule inspector or the all-schedules overview in Hey Computer.
    #[command(visible_alias = "view")]
    Open {
        /// Optional numeric ID or schedule name (omit to open the overview).
        target: Option<String>,
        /// Spawn Hey Computer detached and return immediately.
        #[arg(short = 'd', long)]
        detach: bool,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
enum LaneFilter {
    Thread,
    Automated,
    Caller,
    Restricted,
    All,
}

impl LaneFilter {
    fn into_lane(self) -> Option<store::Lane> {
        match self {
            Self::Thread => Some(store::Lane::Thread),
            Self::Automated => Some(store::Lane::Automated),
            Self::Caller => Some(store::Lane::Caller),
            Self::Restricted => Some(store::Lane::Restricted),
            Self::All => None,
        }
    }
}

#[derive(Debug, Clone, Copy, clap::ValueEnum)]
enum RecallSortArg {
    Relevance,
    Recent,
}

impl RecallSortArg {
    fn into_sort(self) -> store::RecallSort {
        match self {
            Self::Relevance => store::RecallSort::Relevance,
            Self::Recent => store::RecallSort::Recent,
        }
    }
}

#[derive(Debug, Subcommand)]
enum DraftCommand {
    /// List persisted notification draft checkpoints (pending by default; works offline).
    List {
        /// Include consumed, dismissed, and expired drafts.
        #[arg(long)]
        all: bool,
        /// Maximum drafts to list.
        #[arg(long, default_value_t = 20)]
        limit: usize,
        /// Output as JSON.
        #[arg(long)]
        json: bool,
    },
    /// Show full details of one draft checkpoint by token or `#id` / `id` (works offline).
    Show {
        target: String,
        /// Output as JSON.
        #[arg(long)]
        json: bool,
    },
    /// Claim a draft and copy its text to the clipboard (falls back offline when daemon is stopped).
    Copy { target: String },
    /// Claim a draft, copy its text, and open it in the Hey Computer composer (falls back offline).
    Edit { target: String },
    /// Dismiss a pending draft checkpoint (falls back offline when daemon is stopped).
    Dismiss { target: String },
    /// Simulate a SwayNC `notify_hold` round-trip against the running daemon.
    Hold {
        /// Desktop app name (e.g. `Signal`, `whatsapp-electron`, `Slack`).
        #[arg(long)]
        app: String,
        /// Optional desktop entry ID.
        #[arg(long, default_value = "")]
        desktop_entry: String,
        /// Notification summary / sender name.
        #[arg(long)]
        sender: String,
        /// Notification message body.
        #[arg(long)]
        body: String,
        /// Optional notification category (e.g. `im.received`).
        #[arg(long, default_value = "")]
        category: String,
        /// Simulate Do Not Disturb active.
        #[arg(long)]
        dnd: bool,
        /// Output raw JSON replies.
        #[arg(long)]
        json: bool,
    },
}

#[derive(Debug, Subcommand)]
enum TasksCommand {
    /// List recent tasks (all non-hidden turns by default).
    List {
        /// Which lane to list.
        #[arg(long, value_enum, default_value_t = LaneFilter::All)]
        lane: LaneFilter,
        /// Filter by status (queued, running, needs_attention, completed, suppressed, failed, cancelled).
        #[arg(long, value_name = "STATUS")]
        status: Option<String>,
        /// Include suppressed heartbeat turns.
        #[arg(long)]
        all: bool,
        /// Include hidden caller-lane turns (debug opt-in).
        #[arg(long)]
        include_hidden: bool,
        /// Restrict tasks to one project slug.
        #[arg(long, value_name = "SLUG")]
        project: Option<String>,
        /// Maximum rows to display.
        #[arg(long, default_value_t = 20)]
        limit: usize,
        /// Output as JSON.
        #[arg(long)]
        json: bool,
    },
    /// Print the full details and answer of one task.
    Show {
        id: u64,
        /// Output as JSON.
        #[arg(long)]
        json: bool,
    },
    /// Open a task's answer in Hey Computer.
    Open { id: u64 },
    /// Copy a task's answer to the clipboard.
    Copy { id: u64 },
    /// Cancel a running or queued background task.
    Cancel { id: u64 },
}

#[derive(Debug, Clone, Copy, clap::ValueEnum)]
enum InstructionsLane {
    Interactive,
    Automated,
    Caller,
}

impl From<InstructionsLane> for crate::environment::Lane {
    fn from(lane: InstructionsLane) -> Self {
        match lane {
            InstructionsLane::Interactive => Self::Interactive,
            InstructionsLane::Automated => Self::Automated,
            InstructionsLane::Caller => Self::Caller,
        }
    }
}

#[derive(Debug, Subcommand)]
enum DebugCommand {
    /// Check the configuration and print it with the defaults filled in.
    Config,
    /// Print the instructions a session gets.
    Instructions {
        /// Whose session: `interactive`, `automated` or `caller` (a coding CLI).
        #[arg(long, value_enum, default_value_t = InstructionsLane::Interactive)]
        lane: InstructionsLane,
    },
    /// Print the ambient context block that would be prepended to a turn.
    Context,
    /// Print only the ambient browser context block (testing the live private-window guard).
    BrowserContext,
    /// Prepare the agent's directory and print where everything is.
    Prepare,
    /// Say whether an answer would go to a notification or Hey Computer.
    Classify { text: Vec<String> },
    /// Ask the agent directly, without a daemon, and print the answer.
    Prompt {
        /// Use a named profile from `[profiles.<name>]` (or `default`).
        #[arg(short = 'p', long, value_name = "NAME")]
        profile: Option<String>,
        /// Attach a UTF-8 text file as embedded context (repeatable).
        #[arg(short = 'f', long = "file", value_name = "PATH")]
        files: Vec<PathBuf>,
        /// Attach a raster image (PNG, JPEG, WebP, GIF) (repeatable).
        #[arg(short = 'i', long = "image", value_name = "PATH")]
        images: Vec<PathBuf>,
        text: Vec<String>,
    },
    /// Show an answer the way the daemon would.
    Present { text: Vec<String> },
    /// Show one notification of each kind on this machine, to look at them.
    Notifications,
    /// Print the OpenAPI 3.1 document of the device API (`docs/openapi.json`).
    Openapi,
    /// Print a page with every card fixture, to look at how cards are drawn.
    WidgetGallery {
        /// Only these: a kind (`hue_rooms`), or part of a card's name (`authored/`, `made/long`).
        only: Vec<String>,
        /// The checkout whose fixtures, script and stylesheet are shown.
        #[arg(long, value_name = "DIR", default_value = ".")]
        root: PathBuf,
        /// `default`, `strong`, `grey` or a theme color, `#rrggbb` (repeatable).
        #[arg(long = "palette", value_name = "COLOR")]
        palettes: Vec<String>,
        /// `light` or `dark` (repeatable).
        #[arg(long = "theme", value_name = "THEME")]
        themes: Vec<String>,
        /// The width of a card in pixels (repeatable).
        #[arg(long = "width", value_name = "PX")]
        widths: Vec<u32>,
        /// In glass mode, over a wallpaper from black to white.
        #[arg(long)]
        glass: bool,
    },
    /// Act as a scripted ACP agent, for tests.
    MockAgent {
        script: PathBuf,
        /// Record what the mock sees in this file.
        #[arg(long, value_name = "FILE")]
        log: Option<PathBuf>,
        /// Accepted like agy's, and logged relative to the state directory.
        #[arg(long = "gemini-dir", value_name = "DIR")]
        gemini_dir: Option<PathBuf>,
        /// Accepted like agy's; the mock logs only whether it was given.
        #[arg(long = "cloud_code_endpoint", value_name = "URL")]
        cloud_code_endpoint: Option<String>,
    },
}

pub(crate) fn init_tracing(verbose: u8) {
    let default = match verbose {
        0 => "hey_computer=info",
        1 => "hey_computer=debug",
        _ => "hey_computer=trace,debug",
    };
    let filter = tracing_subscriber::EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new(default));
    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_writer(std::io::stderr)
        .with_target(false)
        .without_time()
        .init();
}

/// The whole program, called by `src/main.rs`.
pub fn main() -> ExitCode {
    let cli = Cli::parse();
    // Apply PR_SET_NO_NEW_PRIVS synchronously on the single main thread BEFORE
    // spawning Tokio worker threads so every worker and spawned descendant
    // inherits `NoNewPrivs: 1` (`SEC-5`). Fail closed if it cannot be applied.
    if matches!(cli.command, Command::Node)
        && let Err(e) = node::exec::apply_no_new_privs()
    {
        eprintln!("hey-computer node: failed to apply PR_SET_NO_NEW_PRIVS: {e}");
        return ExitCode::FAILURE;
    }
    let rt = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    {
        Ok(rt) => rt,
        Err(e) => {
            eprintln!("hey-computer: failed to build async runtime: {e}");
            return ExitCode::FAILURE;
        }
    };
    rt.block_on(async_main(cli))
}

async fn async_main(cli: Cli) -> ExitCode {
    // Internal MCP server and mock ACP agent own stdio; never initialize tracing
    // before handling `mcp-ui` or `mock-agent`.
    if matches!(cli.command, Command::McpUi) {
        return match tokio::task::block_in_place(mcp::run_stdio_ui_server) {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("hey-computer mcp-ui: {e:#}");
                ExitCode::FAILURE
            }
        };
    }
    if matches!(cli.command, Command::McpThreads) {
        return match mcp::run_stdio_threads_server(cli.socket).await {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("hey-computer mcp-threads: {e:#}");
                ExitCode::FAILURE
            }
        };
    }
    if matches!(cli.command, Command::McpHosts) {
        return match mcp::run_stdio_hosts_server(cli.socket).await {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("hey-computer mcp-hosts: {e:#}");
                ExitCode::FAILURE
            }
        };
    }
    if !matches!(
        cli.command,
        Command::Debug {
            what: DebugCommand::MockAgent { .. }
        }
    ) {
        init_tracing(cli.verbose);
    }
    match dispatch(cli).await {
        Ok(code) => code,
        Err(e) => {
            eprintln!("hey-computer: {e:#}");
            ExitCode::FAILURE
        }
    }
}

async fn dispatch(cli: Cli) -> Result<ExitCode> {
    if matches!(cli.command, Command::McpUi) {
        tokio::task::block_in_place(mcp::run_stdio_ui_server)?;
        return Ok(ExitCode::SUCCESS);
    }
    if matches!(cli.command, Command::McpThreads) {
        mcp::run_stdio_threads_server(cli.socket).await?;
        return Ok(ExitCode::SUCCESS);
    }
    if matches!(cli.command, Command::McpHosts) {
        mcp::run_stdio_hosts_server(cli.socket).await?;
        return Ok(ExitCode::SUCCESS);
    }
    if let Command::Debug {
        what:
            DebugCommand::MockAgent {
                script,
                log,
                gemini_dir,
                cloud_code_endpoint,
            },
    } = &cli.command
    {
        let identity =
            mock::Identity::detect(gemini_dir.as_deref(), cloud_code_endpoint.as_deref());
        mock::run(script, log.clone(), identity).await?;
        return Ok(ExitCode::SUCCESS);
    }
    // Needs no config file, daemon or network; `print!` keeps stdout
    // byte-identical to the committed file.
    if let Command::Debug {
        what: DebugCommand::Openapi,
    } = &cli.command
    {
        let doc = crate::server::openapi::openapi_document();
        print!("{}", crate::server::openapi::to_pretty_string(&doc));
        return Ok(ExitCode::SUCCESS);
    }
    if let Command::Debug {
        what:
            DebugCommand::WidgetGallery {
                only,
                root,
                palettes,
                themes,
                widths,
                glass,
            },
    } = &cli.command
    {
        let gallery = crate::widget::gallery::Gallery {
            root: root.clone(),
            only: only.clone(),
            palettes: palettes.clone(),
            themes: themes.clone(),
            widths: widths.clone(),
            glass: *glass,
        };
        print!("{}", gallery.page()?);
        return Ok(ExitCode::SUCCESS);
    }

    // Pure socket client subcommands (and `view` exec) do not read config.toml
    // first so a long-running front end or Waybar watcher survives config
    // additions across rebuilds.
    match &cli.command {
        Command::Cancel {
            positional_id,
            id_flag,
            keep_coding,
        } if !cli.remote
            && cli.config.is_none()
            && std::env::var_os("HEY_COMPUTER_API_URL").is_none()
            && (cli.socket.is_some()
                || ipc::socket_path(None)
                    .ok()
                    .is_some_and(|p| std::os::unix::net::UnixStream::connect(p).is_ok())) =>
        {
            let socket = ipc::socket_path(cli.socket.as_deref())?;
            let t = transport::Transport::LocalSocket(socket);
            return cancel_id(&t, positional_id.or(*id_flag), *keep_coding).await;
        }
        Command::Status { json }
            if !cli.remote
                && cli.config.is_none()
                && std::env::var_os("HEY_COMPUTER_API_URL").is_none()
                && (cli.socket.is_some()
                    || ipc::socket_path(None)
                        .ok()
                        .is_some_and(|p| std::os::unix::net::UnixStream::connect(p).is_ok())) =>
        {
            let socket = ipc::socket_path(cli.socket.as_deref())?;
            return match ipc::request(&socket, &Request::Status).await? {
                Reply::Status(status) => {
                    if *json {
                        println!("{}", serde_json::to_string(&status)?);
                    } else {
                        print!("{}", format_status_text(&status));
                    }
                    Ok(ExitCode::SUCCESS)
                }
                other => unexpected(other),
            };
        }
        Command::Speak { action, json } => {
            let socket = ipc::socket_path(cli.socket.as_deref())?;
            let action = action.unwrap_or(SpeakCliAction::Status).into_action();
            return speak_cmd(cli.config.as_deref(), &socket, action, *json).await;
        }
        Command::View {
            target,
            turn_id,
            schedule,
            schedules,
            project,
            projects,
            history,
            recall,
            resume,
            memory,
            focus_composer,
            detach,
            foreground,
        } => {
            return view_cmd(
                cli.config.as_deref(),
                cli.socket.as_deref(),
                cli.remote,
                target.as_deref(),
                *turn_id,
                schedule.as_deref(),
                *schedules,
                project.as_deref(),
                *projects,
                *history,
                recall.as_deref(),
                *resume,
                *memory,
                *focus_composer,
                *detach,
                *foreground,
            )
            .await;
        }
        _ => {}
    }

    let config_path = cli.config.clone();
    let config = match (&cli.command, cli.config.as_deref()) {
        (
            Command::Ask { .. }
            | Command::Schedule {
                action: None | Some(ScheduleCommand::List { .. } | ScheduleCommand::Show { .. }),
            }
            | Command::Tasks {
                action: None | Some(TasksCommand::List { .. } | TasksCommand::Show { .. }),
            }
            | Command::Recall { .. }
            | Command::Memory { .. }
            | Command::Projects { .. }
            | Command::Coding { .. }
            | Command::Server {
                cmd:
                    ServerCmd::EnrollToken { .. }
                    | ServerCmd::BootstrapPasskey { .. }
                    | ServerCmd::Devices { .. }
                    | ServerCmd::Revoke { .. }
                    | ServerCmd::Audit { .. }
                    | ServerCmd::CaInfo { .. },
            }
            | Command::Enroll { .. }
            | Command::RenewCert { .. }
            | Command::Browser { .. }
            | Command::Debug {
                what: DebugCommand::BrowserContext,
            }
            | Command::Draft {
                action: None | Some(DraftCommand::List { .. } | DraftCommand::Show { .. }),
            }
            | Command::ViewerBridge,
            None,
        ) => match Config::load(None) {
            Ok(cfg) => cfg,
            Err(e) => {
                tracing::debug!("falling back to default client config: {e:#}");
                Config::default()
            }
        },
        _ => Config::load(cli.config.as_deref())?,
    };

    match cli.command {
        Command::Daemon => {
            let socket = ipc::socket_path(cli.socket.as_deref())?;
            daemon::run(config, &socket).await?;
            Ok(ExitCode::SUCCESS)
        }
        Command::Node => {
            node::run(config, cli.socket.as_deref()).await?;
            Ok(ExitCode::SUCCESS)
        }
        Command::Ask {
            print,
            new,
            reply_to,
            interrupt,
            print_id,
            suppress_token,
            profile,
            voice,
            source,
            project,
            caller,
            cwd,
            json,
            files,
            images,
            text,
        } => {
            let transport =
                transport::Transport::resolve(&config, cli.socket.as_deref(), cli.remote)?;
            let input_source = if voice {
                InputSource::Voice
            } else {
                source
                    .map(InputSourceArg::into_source)
                    .unwrap_or(InputSource::Cli)
            };
            ask(
                &config,
                &transport,
                text,
                print,
                new,
                reply_to,
                interrupt,
                print_id,
                suppress_token,
                profile,
                input_source,
                project,
                caller.map(CallerKindArg::into_caller),
                cwd,
                json,
                files,
                images,
            )
            .await
        }
        Command::Cancel {
            positional_id,
            id_flag,
            keep_coding,
        } => {
            let transport =
                transport::Transport::resolve(&config, cli.socket.as_deref(), cli.remote)?;
            cancel_id(&transport, positional_id.or(id_flag), keep_coding).await
        }
        Command::Tasks { action } => {
            let transport =
                transport::Transport::resolve(&config, cli.socket.as_deref(), cli.remote)?;
            tasks(&config, &transport, action).await
        }
        Command::Schedule { action } => {
            let transport =
                transport::Transport::resolve(&config, cli.socket.as_deref(), cli.remote)?;
            let socket = transport
                .local_socket()
                .map(Path::to_path_buf)
                .unwrap_or_default();
            schedule_cmd(
                &config,
                &transport,
                cli.config.as_deref(),
                cli.socket.as_deref(),
                &socket,
                action,
            )
            .await
        }
        Command::Draft { action } => {
            let transport =
                transport::Transport::resolve(&config, cli.socket.as_deref(), cli.remote)?;
            draft_cmd(&config, &transport, action).await
        }
        Command::History {
            limit,
            lane,
            no_threads,
            include_failed,
            all,
            include_hidden,
            project,
            since,
            json,
            query,
        } => {
            let transport =
                transport::Transport::resolve(&config, cli.socket.as_deref(), cli.remote)?;
            history_cmd(
                &config,
                &transport,
                limit,
                lane.into_lane(),
                no_threads,
                include_failed,
                all,
                include_hidden,
                project,
                since,
                json,
                query,
            )
            .await
        }
        Command::Recall {
            since,
            until,
            on,
            user_only,
            project,
            id,
            thread,
            limit,
            lane,
            sort,
            any,
            full,
            max_chars,
            raw_fts,
            json,
            plain,
            query,
        } => {
            let transport =
                transport::Transport::resolve(&config, cli.socket.as_deref(), cli.remote)?;
            recall_cmd(
                &config,
                &transport,
                since,
                until,
                on,
                user_only,
                project,
                id,
                thread,
                limit,
                lane.into_lane(),
                sort.into_sort(),
                any,
                full,
                max_chars,
                raw_fts,
                json,
                plain,
                query,
            )
            .await
        }
        Command::Distill {
            since,
            limit,
            profile,
            project,
            detach,
            print,
            json,
        } => {
            let socket = ipc::socket_path(cli.socket.as_deref())?;
            distill::run_for_project(
                &config,
                &socket,
                &DistillOptions {
                    since,
                    limit,
                    profile,
                    detach,
                    print,
                    json,
                    config_path,
                },
                project.as_deref(),
            )
            .await
        }
        Command::Projects { action } => {
            let transport =
                transport::Transport::resolve(&config, cli.socket.as_deref(), cli.remote)?;
            projects_cmd(&config, &transport, action).await
        }
        Command::Coding { action } => {
            let transport =
                transport::Transport::resolve(&config, cli.socket.as_deref(), cli.remote)?;
            coding_cmd(&config, &transport, action).await
        }
        Command::Enroll {
            url,
            token,
            cert_dir,
            ca_cert,
            platform,
            json,
        } => enroll_cmd(&config, url, token, cert_dir, ca_cert, platform, json).await,
        Command::RenewCert {
            api_url,
            cert_dir,
            ca_cert,
            json,
        } => renew_cert_cmd(&config, api_url, cert_dir, ca_cert, json).await,
        Command::Server {
            cmd: ServerCmd::InitPki { export_ca },
        } => server_init_pki_cmd(&config, export_ca.as_deref()),
        Command::Server { cmd } => {
            let transport =
                transport::Transport::resolve(&config, cli.socket.as_deref(), cli.remote)?;
            server_cmd(&transport, cmd).await
        }
        Command::Memory { action, json } => {
            let transport =
                transport::Transport::resolve(&config, cli.socket.as_deref(), cli.remote)?;
            memory_cmd(&config, &transport, action, json).await
        }
        Command::Speak { .. }
        | Command::View { .. }
        | Command::McpUi
        | Command::McpThreads
        | Command::McpHosts => {
            unreachable!("handled above")
        }
        Command::ViewerBridge => {
            viewer_bridge::run(&config, cli.socket.as_deref(), cli.remote).await?;
            Ok(ExitCode::SUCCESS)
        }
        Command::Status { json } => {
            let transport =
                transport::Transport::resolve(&config, cli.socket.as_deref(), cli.remote)?;
            match transport.request(&Request::Status).await? {
                Reply::Status(status) => {
                    if json {
                        println!("{}", serde_json::to_string(&status)?);
                    } else {
                        print!("{}", format_status_text(&status));
                    }
                    Ok(ExitCode::SUCCESS)
                }
                other => unexpected(other),
            }
        }
        Command::Last {
            copy,
            open,
            lane,
            json,
        } => {
            let transport =
                transport::Transport::resolve(&config, cli.socket.as_deref(), cli.remote)?;
            last(&config, &transport, copy, open, lane.into_lane(), json).await
        }
        Command::Notify {
            title,
            body,
            urgency,
            icon,
        } => {
            let mut notice = compose::notice(&title, &body, urgency.into_urgency());
            if let Some(icon) = icon {
                notice.icon = icon;
            }
            if let Err(e) = notify::show_once(&config.present, &notice).await {
                eprintln!("hey-computer: {e}");
                return Ok(ExitCode::FAILURE);
            }
            Ok(ExitCode::SUCCESS)
        }
        Command::Browser { action } => {
            browser::run_command(&config, action).await?;
            Ok(ExitCode::SUCCESS)
        }
        Command::Debug { what } => {
            let ok = match what {
                DebugCommand::Config => {
                    debug::config(&config)?;
                    true
                }
                DebugCommand::Instructions { lane } => {
                    debug::instructions(&config, lane.into());
                    true
                }
                DebugCommand::Context => {
                    debug::context(&config).await;
                    true
                }
                DebugCommand::BrowserContext => {
                    debug::browser_context().await;
                    true
                }
                DebugCommand::Prepare => {
                    debug::prepare(&config)?;
                    true
                }
                DebugCommand::Classify { text } => {
                    debug::classify(&config, &text_or_stdin(text).await?);
                    true
                }
                DebugCommand::Prompt {
                    profile,
                    files,
                    images,
                    text,
                } => {
                    let attach = resolve_attachments(files, images)?;
                    let prompt_text = if text.is_empty()
                        && !attach.is_empty()
                        && std::io::stdin().is_terminal()
                    {
                        String::new()
                    } else {
                        text_or_stdin(text).await?
                    };
                    debug::prompt(config, prompt_text, profile, attach).await?
                }
                DebugCommand::Notifications => {
                    debug::notifications(&config).await?;
                    true
                }
                DebugCommand::Present { text } => {
                    debug::present(&config, text_or_stdin(text).await?).await?;
                    true
                }
                DebugCommand::MockAgent { .. }
                | DebugCommand::Openapi
                | DebugCommand::WidgetGallery { .. } => {
                    unreachable!("handled above")
                }
            };
            Ok(if ok {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            })
        }
    }
}

fn format_status_text(status: &protocol::Status) -> String {
    use std::fmt::Write as _;
    let mut out = format!("{status}\n");
    for warning in &status.mcp_oauth_warnings {
        let _ = writeln!(
            out,
            "MCP OAuth warning ({}): {}",
            warning.server, warning.detail
        );
    }
    for thread in &status.active_threads {
        let state = match thread.status {
            protocol::ThreadRunState::NeedsAttention => "needs input",
            protocol::ThreadRunState::Running => "running",
            protocol::ThreadRunState::WaitingCoding => "waiting (coding)",
            protocol::ThreadRunState::Queued => "queued",
        };
        let prof = thread
            .profile
            .as_deref()
            .filter(|p| !p.is_empty())
            .map(|p| format!(" · {p}"))
            .unwrap_or_default();
        let proj = thread
            .project_slug
            .as_deref()
            .filter(|s| !s.is_empty())
            .map(|s| format!(" [{s}]"))
            .unwrap_or_default();
        let queued = if thread.queued_followups > 0 {
            format!(" (+{} queued)", thread.queued_followups)
        } else {
            String::new()
        };
        let _ = writeln!(
            out,
            "  #{}  [{state} {:.0}s{prof}]{proj}{queued}  {}",
            thread.conversation_id, thread.elapsed_secs, thread.title
        );
        if let Some(ref q) = thread.pending_question {
            let _ = writeln!(out, "      Question ({}): {}", q.kind, q.question);
        } else if let Some(ref st) = thread.latest_status {
            let _ = writeln!(out, "      Status: {st}");
        }
    }
    out
}

fn unexpected(reply: Reply) -> Result<ExitCode> {
    match reply {
        Reply::Error { message } => eprintln!("hey-computer: {message}"),
        other => eprintln!("hey-computer: unexpected reply {other:?}"),
    }
    Ok(ExitCode::FAILURE)
}

fn print_speak_status(enabled: bool, speaking: bool, as_json: bool) -> Result<()> {
    if as_json {
        println!(
            "{}",
            serde_json::to_string(&json!({
                "enabled": enabled,
                "speaking": speaking,
            }))?
        );
    } else {
        println!("{}", if enabled { "on" } else { "off" });
    }
    Ok(())
}

/// Apply a `SpeakAction` offline directly against `<state_dir>/speak_enabled`.
fn apply_offline_speak_action(
    state_dir: &Path,
    default_enabled: bool,
    action: SpeakAction,
) -> Result<bool> {
    let current = store::load_speak_state(state_dir, default_enabled);
    match action {
        SpeakAction::Status | SpeakAction::Stop => Ok(current),
        SpeakAction::On => {
            store::save_speak_state(state_dir, true)?;
            Ok(true)
        }
        SpeakAction::Off => {
            store::save_speak_state(state_dir, false)?;
            Ok(false)
        }
        SpeakAction::Toggle => {
            let next = !current;
            store::save_speak_state(state_dir, next)?;
            Ok(next)
        }
    }
}

async fn speak_cmd(
    config_path: Option<&Path>,
    socket: &Path,
    action: SpeakAction,
    as_json: bool,
) -> Result<ExitCode> {
    match ipc::request(socket, &Request::Speak { action }).await {
        Ok(Reply::SpeakStatus { enabled, speaking }) => {
            print_speak_status(enabled, speaking, as_json)?;
            Ok(ExitCode::SUCCESS)
        }
        Ok(other) => unexpected(other),
        Err(e) if e.downcast_ref::<NotRunning>().is_some() => {
            let config = match config_path {
                Some(path) => Config::load(Some(path))?,
                None => Config::load(None).unwrap_or_default(),
            };
            let state_dir = config.state_dir()?;
            let enabled =
                apply_offline_speak_action(&state_dir, config.present.speak.enabled, action)?;
            print_speak_status(enabled, false, as_json)?;
            Ok(ExitCode::SUCCESS)
        }
        Err(e) => Err(e),
    }
}

#[derive(Debug, Default)]
struct ViewerLaunchArgs<'a> {
    config_path: Option<&'a Path>,
    socket_path: Option<&'a Path>,
    file: Option<&'a Path>,
    turn_id: Option<u64>,
    schedule: Option<&'a str>,
    schedules: bool,
    project: Option<&'a str>,
    projects: bool,
    history: bool,
    recall: Option<&'a str>,
    resume: bool,
    memory: bool,
    focus_composer: bool,
}

fn build_viewer_args(opts: &ViewerLaunchArgs<'_>) -> Vec<OsString> {
    let mut args = Vec::new();
    if let Some(cfg) = opts.config_path {
        args.push(OsString::from("--config"));
        args.push(cfg.as_os_str().to_os_string());
    }
    if let Some(sock) = opts.socket_path {
        args.push(OsString::from("--socket"));
        args.push(sock.as_os_str().to_os_string());
    }
    if let Some(id) = opts.turn_id {
        args.push(OsString::from("--turn-id"));
        args.push(OsString::from(id.to_string()));
    }
    if let Some(target) = opts.schedule {
        args.push(OsString::from("--schedule"));
        args.push(OsString::from(target));
    }
    if opts.schedules {
        args.push(OsString::from("--schedules"));
    }
    if let Some(slug) = opts.project {
        args.push(OsString::from("--project"));
        args.push(OsString::from(slug));
    }
    if opts.projects {
        args.push(OsString::from("--projects"));
    }
    if opts.history {
        args.push(OsString::from("--history"));
    }
    if let Some(q) = opts.recall {
        args.push(OsString::from("--recall"));
        args.push(OsString::from(q));
    }
    if opts.resume {
        args.push(OsString::from("--resume"));
    }
    if opts.memory {
        args.push(OsString::from("--memory"));
    }
    if opts.focus_composer {
        args.push(OsString::from("--focus-composer"));
    }
    if let Some(file) = opts.file {
        if file.to_string_lossy().starts_with('-') {
            args.push(OsString::from("--"));
        }
        args.push(file.as_os_str().to_os_string());
    }
    args
}

/// Collapse `.` and `..` components without touching the filesystem.
fn normalize_lexical(path: &Path) -> PathBuf {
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

/// Interpret a positional `view` target: numeric `<ID>` or `#<ID>` becomes
/// `turn_id` when no file with that exact path exists on disk.
fn resolve_view_target(
    target: Option<&str>,
    explicit_turn_id: Option<u64>,
    has_other_mode: bool,
) -> (Option<PathBuf>, Option<u64>) {
    let Some(raw) = target else {
        return (None, explicit_turn_id);
    };
    let path = Path::new(raw);
    if explicit_turn_id.is_none() && !has_other_mode && !path.exists() {
        let stripped = raw.strip_prefix('#').unwrap_or(raw);
        if !stripped.is_empty()
            && stripped.bytes().all(|b| b.is_ascii_digit())
            && let Ok(parsed) = stripped.parse::<u64>()
        {
            return (None, Some(parsed));
        }
    }
    let resolved = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .map(|cwd| normalize_lexical(&cwd.join(path)))
            .unwrap_or_else(|_| path.to_path_buf())
    };
    (Some(resolved), explicit_turn_id)
}

fn should_detach_viewer(detach: bool, foreground: bool) -> bool {
    detach
        || (!foreground
            && std::env::var("HEY_COMPUTER_AGENT_TURN")
                .ok()
                .as_deref()
                .is_some_and(|v| v == "1"))
}

fn build_foreground_viewer_command(
    present_viewer: &[String],
    resolved_bin: &Path,
    opts: &ViewerLaunchArgs<'_>,
) -> (OsString, Vec<OsString>) {
    let viewer_args = build_viewer_args(opts);
    if present_viewer.is_empty() {
        return (resolved_bin.as_os_str().to_os_string(), viewer_args);
    }

    let is_shell_c = present_viewer.get(1).is_some_and(|s| s == "-c");
    if let Some(hc_idx) = (!is_shell_c)
        .then(|| {
            present_viewer.iter().position(|arg| {
                Path::new(arg)
                    .file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n == "hey-computer-viewer")
            })
        })
        .flatten()
    {
        // Strip a leading `systemd-run --user --scope ... --` wrapper in foreground
        // exec mode: callers such as Rofi scripts already wrap `hey-computer view`
        // in `systemd-run --user --scope`, and exec'ing a nested `systemd-run` under
        // the same PID collides with its own transient scope unit and exits 1.
        // Detached launches (`--detach` / daemon presentation) still use the full
        // `present.viewer` command via `present::open_viewer_detached`.
        let wraps_with_systemd_run = hc_idx > 0
            && Path::new(&present_viewer[0])
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n == "systemd-run");
        if wraps_with_systemd_run {
            return (OsString::from(&present_viewer[hc_idx]), viewer_args);
        }
        let program = OsString::from(&present_viewer[0]);
        let mut args: Vec<OsString> = present_viewer[1..=hc_idx]
            .iter()
            .map(OsString::from)
            .collect();
        args.extend(viewer_args);
        return (program, args);
    }

    let had_file_placeholder = present_viewer.iter().any(|a| a.contains("{file}"));
    let had_id_placeholder = present_viewer.iter().any(|a| a.contains("{id}"));
    if !had_file_placeholder && !had_id_placeholder {
        let program = OsString::from(&present_viewer[0]);
        let mut args: Vec<OsString> = present_viewer[1..].iter().map(OsString::from).collect();
        args.extend(viewer_args);
        return (program, args);
    }

    let file_str = opts
        .file
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_default();
    let id_str = opts.turn_id.map(|id| id.to_string()).unwrap_or_default();
    let program = OsString::from(
        present_viewer[0]
            .replace("{file}", &file_str)
            .replace("{id}", &id_str),
    );
    let mut args = Vec::new();
    let tail = &present_viewer[1..];
    let mut i = 0;
    while i < tail.len() {
        let raw = &tail[i];
        if raw == "--turn-id"
            && tail.get(i + 1).is_some_and(|next| next.contains("{id}"))
            && id_str.is_empty()
        {
            i += 2;
            continue;
        }
        if (raw.contains("{file}") && file_str.is_empty())
            || (raw.contains("{id}") && id_str.is_empty())
        {
            i += 1;
            continue;
        }
        args.push(OsString::from(
            raw.replace("{file}", &file_str).replace("{id}", &id_str),
        ));
        i += 1;
    }
    (program, args)
}

fn exec_viewer(config: &Config, opts: &ViewerLaunchArgs<'_>) -> Result<ExitCode> {
    let resolved_bin = distill::resolve_viewer_binary();
    let (program, args) =
        build_foreground_viewer_command(&config.present.viewer, &resolved_bin, opts);
    let err = std::process::Command::new(&program)
        .args(&args)
        .env_remove("HEY_COMPUTER_AGENT_TURN")
        .exec();
    Err(err).with_context(|| format!("launching {}", Path::new(&program).display()))
}

#[allow(clippy::too_many_arguments)]
async fn view_cmd(
    config_path: Option<&Path>,
    socket_path: Option<&Path>,
    remote: bool,
    target: Option<&str>,
    turn_id: Option<u64>,
    schedule: Option<&str>,
    schedules: bool,
    project: Option<&str>,
    projects: bool,
    history: bool,
    recall: Option<&str>,
    resume: bool,
    memory: bool,
    focus_composer: bool,
    detach: bool,
    foreground: bool,
) -> Result<ExitCode> {
    let config = match config_path {
        Some(path) => Config::load(Some(path))?,
        None => Config::load(None).unwrap_or_default(),
    };

    let has_other_mode = schedule.is_some()
        || schedules
        || project.is_some()
        || projects
        || history
        || recall.is_some()
        || resume
        || memory;
    let (file, resolved_turn_id) = resolve_view_target(target, turn_id, has_other_mode);
    let launch_args = ViewerLaunchArgs {
        config_path,
        socket_path,
        file: file.as_deref(),
        turn_id: resolved_turn_id,
        schedule,
        schedules,
        project,
        projects,
        history,
        recall,
        resume,
        memory,
        focus_composer,
    };

    #[cfg(target_os = "macos")]
    {
        let native_viewer_available =
            !config.present.viewer.is_empty() || distill::find_viewer_binary().is_some();
        if !native_viewer_available {
            anyhow::bail!(
                "Hey Computer app not found (install hey-computer-viewer or set [present].viewer)"
            );
        }
    }

    if !should_detach_viewer(detach, foreground) {
        return exec_viewer(&config, &launch_args);
    }

    let is_remote_mode = remote || config.is_remote_mode();
    let transport = if is_remote_mode {
        Some(transport::Transport::resolve(&config, socket_path, remote)?)
    } else {
        transport::Transport::resolve(&config, socket_path, false).ok()
    };

    let mut fallback_turn_owned: Option<(u64, String, Vec<String>)> = None;
    if let Some(id) = resolved_turn_id {
        let fetched = if let Some(ref t) = transport {
            match t.request(&Request::TurnGet { id }).await {
                Ok(Reply::Turn { turn }) => turn.map(|b| *b),
                Ok(other) => return unexpected(other),
                Err(e) if !t.is_remote() && e.downcast_ref::<NotRunning>().is_some() => {
                    let state_dir = config.state_dir()?;
                    store::get_turn(&state_dir, id)?
                }
                Err(e) => return Err(e),
            }
        } else {
            let state_dir = config.state_dir()?;
            store::get_turn(&state_dir, id)?
        };
        let Some(turn) = fetched else {
            eprintln!("hey-computer: turn #{id} not found");
            return Ok(ExitCode::FAILURE);
        };
        if turn.answer.trim().is_empty() && turn.widgets.is_empty() {
            eprintln!("hey-computer: turn #{id} has no answer or widgets to open");
            return Ok(ExitCode::FAILURE);
        }
        fallback_turn_owned = Some((turn.id, turn.answer, turn.denied));
    }
    if let Some(sched_target) = schedule {
        let exists = if let Some(ref t) = transport {
            match t
                .request(&Request::ScheduleGet {
                    target: sched_target.to_string(),
                    recent_turns_limit: Some(0),
                })
                .await
            {
                Ok(Reply::ScheduleDetail { schedule, .. }) => schedule.is_some(),
                Ok(other) => return unexpected(other),
                Err(e) if !t.is_remote() && e.downcast_ref::<NotRunning>().is_some() => {
                    let state_dir = config.state_dir()?;
                    store::get_schedule(&state_dir, sched_target)?.is_some()
                }
                Err(e) => return Err(e),
            }
        } else {
            let state_dir = config.state_dir()?;
            store::get_schedule(&state_dir, sched_target)?.is_some()
        };
        if !exists {
            eprintln!("hey-computer: schedule `{sched_target}` not found");
            return Ok(ExitCode::FAILURE);
        }
    }
    if let Some(path) = file.as_deref()
        && !path.exists()
    {
        eprintln!("hey-computer: file {} does not exist", path.display());
        return Ok(ExitCode::FAILURE);
    }

    let viewer_args = build_viewer_args(&launch_args);
    let fallback_ref = fallback_turn_owned
        .as_ref()
        .map(|(id, ans, denied)| (*id, ans.as_str(), denied.as_slice()));
    present::open_viewer_detached(&config.present, &viewer_args, fallback_ref).await?;

    if let Some(id) = resolved_turn_id {
        println!("opened conversation #{id} in Hey Computer");
    } else if let Some(sched) = schedule {
        println!("opened schedule `{sched}` in Hey Computer");
    } else if schedules {
        println!("opened schedules in Hey Computer");
    } else if let Some(slug) = project {
        println!("opened project `{slug}` in Hey Computer");
    } else if projects {
        println!("opened projects in Hey Computer");
    } else if resume {
        println!("resumed Hey Computer");
    } else if memory {
        println!("opened memory in Hey Computer");
    } else if let Some(path) = file.as_deref() {
        println!("opened {} in Hey Computer", path.display());
    } else {
        println!("opened Hey Computer");
    }
    Ok(ExitCode::SUCCESS)
}

async fn last(
    config: &Config,
    transport: &transport::Transport,
    copy: bool,
    open: bool,
    lane: Option<store::Lane>,
    json: bool,
) -> Result<ExitCode> {
    let fetched = if transport.is_remote() {
        match transport.request(&Request::LastGet { lane }).await? {
            Reply::LastAnswer { answer } => answer,
            other => return unexpected(other),
        }
    } else {
        match transport.request(&Request::LastGet { lane }).await {
            Ok(Reply::LastAnswer { answer }) => answer,
            Ok(other) => return unexpected(other),
            Err(e) if e.downcast_ref::<NotRunning>().is_some() => {
                let state_dir = config.state_dir()?;
                store::load_last_for_lane(&state_dir, lane)?
            }
            Err(e) => return Err(e),
        }
    };
    let Some(mut answer) = fetched else {
        eprintln!("hey-computer: no answer recorded yet");
        if copy || open {
            let notice = compose::notice(
                "No previous answer",
                "Ask Computer something first.",
                NodeUrgency::Normal,
            );
            let _ = notify::show_once(&config.present, &notice).await;
        }
        return Ok(ExitCode::FAILURE);
    };

    if copy {
        present::copy_to_clipboard(&config.present, &answer.text).await?;
    } else if open {
        let answers = ipc::runtime_dir()?.join("hey-computer");
        let viewer_cfg = present::viewer_config_with_fallback(&config.present, answer.id);
        present::open_answer(
            &viewer_cfg,
            &answers,
            answer.id,
            &answer.text,
            &answer.denied,
        )
        .await?;
    } else if json {
        store::drop_views(&mut answer.widgets);
        println!("{}", serde_json::to_string(&answer)?);
    } else {
        println!("{}", answer.text);
    }
    Ok(ExitCode::SUCCESS)
}

fn resolve_attachments(files: Vec<PathBuf>, images: Vec<PathBuf>) -> Result<Vec<Attachment>> {
    let mut out = Vec::with_capacity(files.len() + images.len());
    for path in files {
        out.push(Attachment {
            kind: AttachmentKind::File,
            path: attachments::resolve_client_path(&path)?,
            name: None,
            data_base64: None,
            text: None,
        });
    }
    for path in images {
        out.push(Attachment {
            kind: AttachmentKind::Image,
            path: attachments::resolve_client_path(&path)?,
            name: None,
            data_base64: None,
            text: None,
        });
    }
    Ok(out)
}

#[allow(clippy::too_many_arguments)]
async fn history_cmd(
    config: &Config,
    transport: &transport::Transport,
    limit: usize,
    lane: Option<store::Lane>,
    no_threads: bool,
    include_failed: bool,
    all: bool,
    include_hidden: bool,
    project: Option<String>,
    since: Option<String>,
    json: bool,
    words: Vec<String>,
) -> Result<ExitCode> {
    let now_ms = store::unix_timestamp_ms();
    let since_ms = since
        .as_deref()
        .map(|s| store::parse_time_spec(s, now_ms))
        .transpose()?;
    let query = if words.is_empty() {
        None
    } else {
        Some(words.join(" "))
    };
    let req = Request::HistoryFeed {
        limit: Some(limit),
        lane,
        no_threads,
        include_failed: include_failed || all,
        include_suppressed: all,
        include_hidden,
        project_slug: project.clone(),
        since_ms,
        query: query.clone(),
    };
    let feed = if transport.is_remote() {
        match transport.request(&req).await? {
            Reply::HistoryFeed {
                now_ms,
                items,
                active_threads,
                older_unseen,
            } => store::HistoryFeed {
                now_ms,
                query,
                items,
                active_threads,
                older_unseen,
            },
            other => return unexpected(other),
        }
    } else {
        match transport.request(&req).await {
            Ok(Reply::HistoryFeed {
                now_ms,
                items,
                active_threads,
                older_unseen,
            }) => store::HistoryFeed {
                now_ms,
                query,
                items,
                active_threads,
                older_unseen,
            },
            Ok(other) => return unexpected(other),
            Err(e) if e.downcast_ref::<NotRunning>().is_some() => {
                let state_dir = config.state_dir()?;
                store::history_feed(
                    &state_dir,
                    &store::HistoryFeedOptions {
                        query,
                        lane,
                        since_ms,
                        limit,
                        no_threads,
                        include_failed: include_failed || all,
                        include_suppressed: all,
                        include_hidden,
                        project,
                    },
                )?
            }
            Err(e) => return Err(e),
        }
    };
    if json {
        println!("{}", serde_json::to_string(&feed)?);
        return Ok(ExitCode::SUCCESS);
    }
    if !feed.active_threads.is_empty() {
        println!("Active conversations:");
        for thread in &feed.active_threads {
            let status_label = match thread.status {
                store::TurnStatus::NeedsAttention => "needs input",
                store::TurnStatus::Running => "running",
                store::TurnStatus::Queued => "queued",
                other => other.as_str(),
            };
            let prof = if thread.profile.is_empty() {
                String::new()
            } else {
                format!(" · {}", thread.profile)
            };
            let proj = thread
                .project_slug
                .as_deref()
                .map(|s| format!(" [{s}]"))
                .unwrap_or_default();
            println!(
                "  #{}  [{status_label} {}s{prof}]{proj}  {}",
                thread.id, thread.elapsed_secs, thread.title
            );
            if let Some(ref q) = thread.pending_question {
                println!("      Question ({}): {}", q.kind, q.question);
            } else if let Some(ref st) = thread.latest_status {
                println!("      Status: {st}");
            }
        }
    }
    if feed.items.is_empty() {
        if feed.active_threads.is_empty() {
            println!("{}", crate::copy::shared().empty.conversations);
        }
        return Ok(ExitCode::SUCCESS);
    }
    for item in &feed.items {
        let turns_suffix = if item.turn_count > 1 {
            format!(" ({} turns)", item.turn_count)
        } else {
            String::new()
        };
        println!(
            "#{}  {:<6}  {:<10}  {}{}",
            item.id,
            item.relative_time,
            item.origin.as_str(),
            item.title,
            turns_suffix
        );
    }
    Ok(ExitCode::SUCCESS)
}

#[allow(clippy::too_many_arguments)]
async fn recall_cmd(
    config: &Config,
    transport: &transport::Transport,
    since: Option<String>,
    until: Option<String>,
    on: Option<String>,
    user_only: bool,
    project: Option<String>,
    id: Option<u64>,
    thread: Option<u64>,
    limit: usize,
    lane: Option<store::Lane>,
    sort: store::RecallSort,
    match_any: bool,
    full: bool,
    max_chars: usize,
    raw_fts: bool,
    json: bool,
    plain: bool,
    words: Vec<String>,
) -> Result<ExitCode> {
    if let Some(target_id) = id.or(thread) {
        let full_thread = thread.is_some();
        if transport.is_remote() {
            if full_thread {
                let mut turns: Vec<store::TurnRecord> = Vec::new();
                // The server cuts a reply that would become too long.
                loop {
                    let request = Request::ConversationGet {
                        id: target_id,
                        include_later: true,
                        before: turns.first().map(|turn| turn.id),
                        limit: None,
                    };
                    match transport.request(&request).await? {
                        Reply::Conversation {
                            turns: mut older,
                            has_more,
                        } => {
                            let goes_on = has_more && !older.is_empty();
                            older.append(&mut turns);
                            turns = older;
                            if !goes_on {
                                break;
                            }
                        }
                        other => return unexpected(other),
                    }
                }
                if turns.is_empty()
                    && let Reply::Turn { turn: Some(single) } = transport
                        .request(&Request::TurnGet { id: target_id })
                        .await?
                {
                    turns.push(*single);
                }
                if turns.is_empty() {
                    eprintln!("hey-computer: turn #{target_id} not found");
                    return Ok(ExitCode::FAILURE);
                }
                if json {
                    turns.iter_mut().for_each(store::TurnRecord::drop_views);
                    println!("{}", serde_json::to_string(&turns)?);
                } else {
                    for t in turns {
                        println!(
                            "#{} ({})\n{}\n---\n{}\n",
                            t.id, t.profile, t.request, t.answer
                        );
                    }
                }
            } else {
                let mut turn = match transport
                    .request(&Request::TurnGet { id: target_id })
                    .await?
                {
                    Reply::Turn { turn: Some(t) } => *t,
                    Reply::Turn { turn: None } => {
                        eprintln!("hey-computer: turn #{target_id} not found");
                        return Ok(ExitCode::FAILURE);
                    }
                    other => return unexpected(other),
                };
                if json {
                    turn.drop_views();
                    println!("{}", serde_json::to_string(&turn)?);
                } else {
                    println!(
                        "#{} ({})\n{}\n---\n{}",
                        turn.id, turn.profile, turn.request, turn.answer
                    );
                }
            }
            return Ok(ExitCode::SUCCESS);
        }
        let state_dir = config.state_dir()?;
        if json {
            if full_thread {
                let mut turns = store::conversation_turns(&state_dir, target_id, true, 0)?;
                if turns.is_empty()
                    && let Some(single) = store::get_turn(&state_dir, target_id)?
                {
                    turns.push(single);
                }
                if turns.is_empty() {
                    eprintln!("hey-computer: turn #{target_id} not found");
                    return Ok(ExitCode::FAILURE);
                }
                println!("{}", serde_json::to_string(&turns)?);
            } else {
                let Some(turn) = store::get_turn(&state_dir, target_id)? else {
                    eprintln!("hey-computer: turn #{target_id} not found");
                    return Ok(ExitCode::FAILURE);
                };
                println!("{}", serde_json::to_string(&turn)?);
            }
            return Ok(ExitCode::SUCCESS);
        }
        let Some(formatted) =
            store::format_recall_thread(&state_dir, target_id, full_thread, max_chars, plain)?
        else {
            eprintln!("hey-computer: turn #{target_id} not found");
            return Ok(ExitCode::FAILURE);
        };
        println!("{formatted}");
        return Ok(ExitCode::SUCCESS);
    }

    let now_ms = store::unix_timestamp_ms();
    let (since_ms, until_ms) = if let Some(day_spec) = on.as_deref() {
        let (start, end) = store::parse_day_range(day_spec, now_ms)?;
        (Some(start), Some(end))
    } else {
        (
            since
                .as_deref()
                .map(|s| store::parse_time_spec(s, now_ms))
                .transpose()?,
            until
                .as_deref()
                .map(|s| store::parse_until_time_spec(s, now_ms))
                .transpose()?,
        )
    };
    let query = if words.is_empty() {
        None
    } else {
        Some(words.join(" "))
    };
    let req = Request::RecallSearch {
        query: query.clone(),
        since_ms,
        until_ms,
        user_only,
        project_slug: project.clone(),
        lane,
        sort: Some(sort),
        match_any,
        full,
        max_chars: Some(max_chars),
        raw_fts,
        limit: Some(limit),
    };
    let hits = if transport.is_remote() {
        match transport.request(&req).await? {
            Reply::RecallHits { hits } => hits,
            other => return unexpected(other),
        }
    } else {
        match transport.request(&req).await {
            Ok(Reply::RecallHits { hits }) => hits,
            Ok(other) => return unexpected(other),
            Err(e) if e.downcast_ref::<NotRunning>().is_some() => {
                let state_dir = config.state_dir()?;
                store::recall(
                    &state_dir,
                    &store::RecallOptions {
                        query,
                        lane,
                        since_ms,
                        until_ms,
                        limit,
                        sort,
                        match_any,
                        raw_fts,
                        user_only,
                        project,
                    },
                )?
            }
            Err(e) => return Err(e),
        }
    };
    if json {
        println!("{}", serde_json::to_string(&hits)?);
    } else {
        println!(
            "{}",
            store::format_recall_output(&hits, full, max_chars, plain)
        );
    }
    Ok(ExitCode::SUCCESS)
}

async fn cancel_id(
    transport: &transport::Transport,
    id: Option<u64>,
    keep_coding: bool,
) -> Result<ExitCode> {
    match transport
        .request(&Request::Cancel { id, keep_coding })
        .await?
    {
        Reply::Cancelled { id: Some(id) } => {
            println!("cancelled request {id}");
            Ok(ExitCode::SUCCESS)
        }
        Reply::Cancelled { id: None } => {
            println!("nothing to cancel");
            Ok(ExitCode::SUCCESS)
        }
        other => unexpected(other),
    }
}

async fn draft_cmd(
    config: &Config,
    transport: &transport::Transport,
    action: Option<DraftCommand>,
) -> Result<ExitCode> {
    let socket = transport
        .local_socket()
        .map(Path::to_path_buf)
        .unwrap_or_default();
    let socket = socket.as_path();
    let action = action.unwrap_or(DraftCommand::List {
        all: false,
        limit: 20,
        json: false,
    });
    match action {
        DraftCommand::List { all, limit, json } => {
            let req = Request::DraftList {
                include_all: all,
                limit: Some(limit),
            };
            let rows = if transport.is_remote() {
                match transport.request(&req).await? {
                    Reply::DraftList { drafts } => drafts,
                    other => return unexpected(other),
                }
            } else {
                match transport.request(&req).await {
                    Ok(Reply::DraftList { drafts }) => drafts,
                    Ok(other) => return unexpected(other),
                    Err(e) if e.downcast_ref::<NotRunning>().is_some() => {
                        let state_dir = config.state_dir()?;
                        store::list_draft_checkpoints(&state_dir, all, limit)?
                    }
                    Err(e) => return Err(e),
                }
            };
            if json {
                println!("{}", serde_json::to_string(&rows)?);
                return Ok(ExitCode::SUCCESS);
            }
            if rows.is_empty() {
                println!("No drafts");
                return Ok(ExitCode::SUCCESS);
            }
            for row in rows {
                let preview = if !row.draft_text.trim().is_empty() {
                    row.draft_text.lines().next().unwrap_or("").trim()
                } else {
                    row.context_note.lines().next().unwrap_or("").trim()
                };
                println!(
                    "#{}  {:<9}  {:<10}  {}  {}  [{}]",
                    row.id,
                    row.status.as_str(),
                    row.channel,
                    row.sender,
                    preview,
                    row.token,
                );
            }
            Ok(ExitCode::SUCCESS)
        }
        DraftCommand::Show { target, json } => {
            let req = Request::DraftGet {
                target: target.clone(),
            };
            let fetched = if transport.is_remote() {
                match transport.request(&req).await? {
                    Reply::Draft { draft } => draft,
                    other => return unexpected(other),
                }
            } else {
                match transport.request(&req).await {
                    Ok(Reply::Draft { draft }) => draft,
                    Ok(other) => return unexpected(other),
                    Err(e) if e.downcast_ref::<NotRunning>().is_some() => {
                        let state_dir = config.state_dir()?;
                        store::get_draft_checkpoint(&state_dir, &target)?
                    }
                    Err(e) => return Err(e),
                }
            };
            let Some(row) = fetched else {
                eprintln!("hey-computer: draft `{target}` not found");
                return Ok(ExitCode::FAILURE);
            };
            if json {
                println!("{}", serde_json::to_string(&row)?);
                return Ok(ExitCode::SUCCESS);
            }
            println!("id: #{}", row.id);
            println!("token: {}", row.token);
            println!("status: {}", row.status);
            println!("channel: {} ({})", row.channel, row.app_name);
            println!("sender: {}", row.sender);
            if let Some(tid) = row.turn_id {
                println!("turn_id: #{tid}");
            }
            if !row.context_note.trim().is_empty() {
                println!("context: {}", row.context_note);
            }
            if !row.draft_text.trim().is_empty() {
                println!("\n{}", row.draft_text);
            }
            Ok(ExitCode::SUCCESS)
        }
        DraftCommand::Copy { target } => {
            draft_resume_cli(config, socket, target, DraftAction::Copy).await
        }
        DraftCommand::Edit { target } => {
            draft_resume_cli(config, socket, target, DraftAction::Edit).await
        }
        DraftCommand::Dismiss { target } => {
            draft_resume_cli(config, socket, target, DraftAction::Dismiss).await
        }
        DraftCommand::Hold {
            app,
            desktop_entry,
            sender,
            body,
            category,
            dnd,
            json,
        } => {
            let req = Request::NotifyHold {
                noti_id: 1,
                replaces_id: 0,
                app_name: app,
                desktop_entry,
                summary: sender,
                body,
                category,
                urgency: "normal".to_string(),
                has_default_action: true,
                dnd,
            };
            let mut client = ipc::Client::send(socket, &req).await?;
            let max_wait = std::time::Duration::from_secs_f64(
                config.notifications.max_hold_secs.clamp(5.0, 300.0) + 5.0,
            );
            loop {
                let reply = client.next(Some(max_wait)).await?;
                if json {
                    println!("{}", protocol::encode(&reply));
                }
                match reply {
                    Reply::NotifyAccepted { max_hold_ms } => {
                        if !json {
                            eprintln!("accepted (max_hold_ms={max_hold_ms})");
                        }
                    }
                    Reply::NotifyRelease {
                        action,
                        turn_id,
                        token,
                        context_note,
                        draft_text,
                        readonly,
                        reason,
                    } => {
                        if !json {
                            match action {
                                NotifyReleaseAction::ShowRaw => {
                                    println!(
                                        "show_raw{}",
                                        reason
                                            .as_deref()
                                            .map(|r| format!(" ({r})"))
                                            .unwrap_or_default()
                                    );
                                }
                                NotifyReleaseAction::ShowEnriched => {
                                    println!(
                                        "show_enriched turn={:?} token={} readonly={}",
                                        turn_id,
                                        token.as_deref().unwrap_or(""),
                                        readonly.unwrap_or(true),
                                    );
                                    if let Some(ctx) = context_note {
                                        println!("context: {ctx}");
                                    }
                                    if let Some(draft) = draft_text {
                                        println!("draft: {draft}");
                                    }
                                }
                            }
                        }
                        return Ok(ExitCode::SUCCESS);
                    }
                    other => return unexpected(other),
                }
            }
        }
    }
}

async fn draft_resume_cli(
    config: &Config,
    socket: &Path,
    target: String,
    action: DraftAction,
) -> Result<ExitCode> {
    match ipc::request(
        socket,
        &Request::DraftResume {
            token: target.clone(),
            action,
        },
    )
    .await
    {
        Ok(Reply::DraftResumed {
            id,
            status,
            message,
            ..
        }) => {
            if message.is_empty() {
                println!("draft #{id}: {status}");
            } else {
                println!("draft #{id} ({status}): {message}");
            }
            Ok(if status == "expired" {
                ExitCode::FAILURE
            } else {
                ExitCode::SUCCESS
            })
        }
        Ok(other) => unexpected(other),
        Err(e) if e.downcast_ref::<NotRunning>().is_some() => {
            let state_dir = config.state_dir()?;
            let now_ms = store::unix_timestamp_ms();
            match store::claim_draft_checkpoint(&state_dir, &target, action, now_ms)? {
                store::CheckpointClaim::NotFound => {
                    eprintln!("hey-computer: draft `{target}` not found");
                    Ok(ExitCode::FAILURE)
                }
                store::CheckpointClaim::Expired(cp) => {
                    eprintln!("hey-computer: draft #{} expired", cp.id);
                    Ok(ExitCode::FAILURE)
                }
                store::CheckpointClaim::AlreadyUsed(cp) => {
                    if action == DraftAction::Edit && cp.status != store::DraftStatus::Dismissed {
                        let _ =
                            present::open_draft_editor(&config.present, cp.turn_id, &cp.draft_text)
                                .await;
                    }
                    println!("draft #{} (already_used): {}", cp.id, cp.status);
                    Ok(ExitCode::SUCCESS)
                }
                store::CheckpointClaim::Claimed(cp) => {
                    match action {
                        DraftAction::Copy | DraftAction::Paste => {
                            if !cp.draft_text.is_empty() {
                                present::copy_to_clipboard(&config.present, &cp.draft_text).await?;
                            }
                            println!("copied draft #{} to clipboard", cp.id);
                        }
                        DraftAction::Edit => {
                            if !cp.draft_text.is_empty() && !config.present.clipboard.is_empty() {
                                let _ = present::copy_to_clipboard(&config.present, &cp.draft_text)
                                    .await;
                            }
                            present::open_draft_editor(&config.present, cp.turn_id, &cp.draft_text)
                                .await?;
                            println!("opened draft #{} in Hey Computer", cp.id);
                        }
                        DraftAction::Dismiss => {
                            println!("dismissed draft #{}", cp.id);
                        }
                    }
                    Ok(ExitCode::SUCCESS)
                }
            }
        }
        Err(e) => Err(e),
    }
}

fn tasks_from_history_feed(
    active_threads: Vec<store::HistoryActiveThread>,
    items: Vec<store::HistoryItem>,
    lane: Option<store::Lane>,
    status: Option<store::TurnStatus>,
    limit: usize,
) -> Vec<store::TurnRecord> {
    let mut rows: Vec<store::TurnRecord> = Vec::with_capacity(active_threads.len() + items.len());
    let mut seen_ids = std::collections::HashSet::new();

    for active in active_threads {
        if lane.is_some_and(|l| active.lane != l) {
            continue;
        }
        if status.is_some_and(|st| active.status != st) {
            continue;
        }
        if !seen_ids.insert(active.id) {
            continue;
        }
        rows.push(store::TurnRecord {
            id: active.id,
            lane: active.lane,
            status: active.status,
            profile: active.profile,
            session_id: None,
            conversation_id: active.conversation_id,
            created_at_ms: active.created_at_ms,
            started_at_ms: active.started_at_ms,
            finished_at_ms: None,
            request: active.request,
            answer: String::new(),
            denied: Vec::new(),
            attachments: Vec::new(),
            fail_reason: None,
            error_message: None,
            suppressed_token: None,
            widgets: Vec::new(),
            origin: active.origin,
            schedule_id: active.schedule_id,
            hidden: false,
            caller: None,
            project_slug: active.project_slug,
            status_notes: Vec::new(),
            pending_question: active.pending_question,
            tool_icons: Vec::new(),
            thread_hop: 0,
            origin_device_id: None,
            origin_host: None,
            origin_platform: None,
            origin_location: None,
            started_by_action: None,
            asked_by_person: false,
            widget_states: Default::default(),
        });
    }

    for item in items {
        if lane.is_some_and(|l| item.lane != l) {
            continue;
        }
        if status.is_some_and(|st| item.status != st) {
            continue;
        }
        if !seen_ids.insert(item.id) {
            continue;
        }
        rows.push(store::TurnRecord {
            id: item.id,
            lane: item.lane,
            status: item.status,
            profile: item.profile,
            session_id: None,
            conversation_id: item.conversation_id,
            created_at_ms: item.created_at_ms,
            started_at_ms: None,
            finished_at_ms: None,
            request: item.request_preview,
            answer: item.answer_preview,
            denied: Vec::new(),
            attachments: Vec::new(),
            fail_reason: None,
            error_message: item.error_preview,
            suppressed_token: None,
            widgets: Vec::new(),
            origin: item.origin,
            schedule_id: item.schedule_id,
            hidden: false,
            caller: None,
            project_slug: item.project_slug,
            status_notes: Vec::new(),
            pending_question: None,
            tool_icons: Vec::new(),
            thread_hop: 0,
            origin_device_id: None,
            origin_host: None,
            origin_platform: None,
            origin_location: None,
            started_by_action: None,
            asked_by_person: false,
            widget_states: Default::default(),
        });
    }

    rows.sort_by_key(|a| std::cmp::Reverse(a.id));
    rows.truncate(limit.clamp(1, 200));
    rows
}

enum FetchedTurn {
    Found(Box<store::TurnRecord>),
    NotFound,
    Unexpected(Box<Reply>),
}

async fn fetch_turn_for_tasks(
    config: &Config,
    transport: &transport::Transport,
    id: u64,
) -> Result<FetchedTurn> {
    let req = Request::TurnGet { id };
    if transport.is_remote() {
        match transport.request(&req).await? {
            Reply::Turn { turn: Some(t) } => Ok(FetchedTurn::Found(t)),
            Reply::Turn { turn: None } => Ok(FetchedTurn::NotFound),
            other => Ok(FetchedTurn::Unexpected(Box::new(other))),
        }
    } else {
        match transport.request(&req).await {
            Ok(Reply::Turn { turn: Some(t) }) => Ok(FetchedTurn::Found(t)),
            Ok(Reply::Turn { turn: None }) => Ok(FetchedTurn::NotFound),
            Ok(other) => Ok(FetchedTurn::Unexpected(Box::new(other))),
            Err(e) if e.downcast_ref::<NotRunning>().is_some() => {
                let state_dir = config.state_dir()?;
                match store::get_turn(&state_dir, id)? {
                    Some(t) => Ok(FetchedTurn::Found(Box::new(t))),
                    None => Ok(FetchedTurn::NotFound),
                }
            }
            Err(e) => Err(e),
        }
    }
}

async fn tasks(
    config: &Config,
    transport: &transport::Transport,
    action: Option<TasksCommand>,
) -> Result<ExitCode> {
    let action = action.unwrap_or(TasksCommand::List {
        lane: LaneFilter::All,
        status: None,
        all: false,
        include_hidden: false,
        project: None,
        limit: 20,
        json: false,
    });
    match action {
        TasksCommand::Cancel { id } => cancel_id(transport, Some(id), false).await,
        TasksCommand::List {
            lane,
            status,
            all,
            include_hidden,
            project,
            limit,
            json,
        } => {
            let parsed_status = match status.as_deref() {
                Some(s) => match store::TurnStatus::parse(s) {
                    Some(st) => Some(st),
                    None => anyhow::bail!(
                        "unknown status `{s}` (expected queued, running, needs_attention, completed, suppressed, failed, or cancelled)"
                    ),
                },
                None => None,
            };
            let lane_filter = lane.into_lane();
            let req = Request::HistoryFeed {
                limit: Some(if parsed_status.is_some() {
                    200
                } else {
                    limit.clamp(1, 200)
                }),
                lane: lane_filter,
                no_threads: true,
                include_failed: true,
                include_suppressed: all || parsed_status == Some(store::TurnStatus::Suppressed),
                include_hidden,
                project_slug: project.clone(),
                since_ms: None,
                query: None,
            };
            let rows = if transport.is_remote() {
                match transport.request(&req).await? {
                    Reply::HistoryFeed {
                        items,
                        active_threads,
                        ..
                    } => tasks_from_history_feed(
                        active_threads,
                        items,
                        lane_filter,
                        parsed_status,
                        limit,
                    ),
                    other => return unexpected(other),
                }
            } else {
                match transport.request(&req).await {
                    Ok(Reply::HistoryFeed {
                        items,
                        active_threads,
                        ..
                    }) => tasks_from_history_feed(
                        active_threads,
                        items,
                        lane_filter,
                        parsed_status,
                        limit,
                    ),
                    Ok(other) => return unexpected(other),
                    Err(e) if e.downcast_ref::<NotRunning>().is_some() => {
                        let state_dir = config.state_dir()?;
                        store::list_turns(
                            &state_dir,
                            &store::ListFilter {
                                lane: lane_filter,
                                status: parsed_status,
                                include_suppressed: all,
                                include_hidden,
                                project,
                                limit,
                            },
                        )?
                    }
                    Err(e) => return Err(e),
                }
            };
            if json {
                println!("{}", serde_json::to_string(&rows)?);
                return Ok(ExitCode::SUCCESS);
            }
            if rows.is_empty() {
                println!("No tasks recorded");
                return Ok(ExitCode::SUCCESS);
            }
            for row in rows {
                let ts = store::format_local_timestamp(row.created_at_ms);
                let prof = if row.profile.is_empty() {
                    String::new()
                } else {
                    format!(" ({})", row.profile)
                };
                let preview = row.request.replace('\n', " ");
                let preview = match preview.char_indices().nth(72) {
                    Some((i, _)) => format!("{}…", preview[..i].trim_end()),
                    None => preview,
                };
                println!(
                    "#{}  {ts}  {:<10}{prof}  {preview}",
                    row.id,
                    row.status.as_str()
                );
            }
            Ok(ExitCode::SUCCESS)
        }
        TasksCommand::Show { id, json } => {
            let mut row = match fetch_turn_for_tasks(config, transport, id).await? {
                FetchedTurn::Found(row) => *row,
                FetchedTurn::NotFound => {
                    eprintln!("hey-computer: task {id} not found");
                    return Ok(ExitCode::FAILURE);
                }
                FetchedTurn::Unexpected(other) => return unexpected(*other),
            };
            if json {
                row.drop_views();
                println!("{}", serde_json::to_string(&row)?);
                return Ok(ExitCode::SUCCESS);
            }
            println!(
                "#{} [{} / {}]{}  {}",
                row.id,
                row.lane,
                row.status,
                if row.profile.is_empty() {
                    String::new()
                } else {
                    format!(" ({})", row.profile)
                },
                store::format_local_timestamp(row.created_at_ms)
            );
            println!("Request: {}", row.request);
            if !row.answer.is_empty() {
                println!("\n{}", row.answer);
            } else if let Some(msg) = &row.error_message {
                println!("\nError: {msg}");
            } else if let Some(tok) = &row.suppressed_token {
                println!("\nSuppressed ({tok})");
            }
            Ok(ExitCode::SUCCESS)
        }
        TasksCommand::Open { id } => {
            let row = match fetch_turn_for_tasks(config, transport, id).await? {
                FetchedTurn::Found(row) => *row,
                FetchedTurn::NotFound => {
                    eprintln!("hey-computer: task {id} not found");
                    return Ok(ExitCode::FAILURE);
                }
                FetchedTurn::Unexpected(other) => return unexpected(*other),
            };
            if row.answer.trim().is_empty() && row.widgets.is_empty() {
                eprintln!("hey-computer: task {id} has no answer to open");
                return Ok(ExitCode::FAILURE);
            }
            let viewer_cfg = present::viewer_config_with_fallback(&config.present, row.id);
            let answers = ipc::runtime_dir()?.join("hey-computer");
            present::open_answer(&viewer_cfg, &answers, row.id, &row.answer, &row.denied).await?;
            Ok(ExitCode::SUCCESS)
        }
        TasksCommand::Copy { id } => {
            let row = match fetch_turn_for_tasks(config, transport, id).await? {
                FetchedTurn::Found(row) => *row,
                FetchedTurn::NotFound => {
                    eprintln!("hey-computer: task {id} not found");
                    return Ok(ExitCode::FAILURE);
                }
                FetchedTurn::Unexpected(other) => return unexpected(*other),
            };
            if row.answer.trim().is_empty() {
                eprintln!("hey-computer: task {id} has no answer to copy");
                return Ok(ExitCode::FAILURE);
            }
            present::copy_to_clipboard(&config.present, &row.answer).await?;
            Ok(ExitCode::SUCCESS)
        }
    }
}

async fn notify_scheduler_reload(socket: &Path) {
    let _ = ipc::request(socket, &Request::ScheduleReload).await;
}

async fn notify_memory_reload(socket: &Path) -> bool {
    match ipc::request(socket, &Request::MemoryReload).await {
        Ok(Reply::Ok { .. }) => true,
        Ok(_) => false,
        Err(err) if err.downcast_ref::<NotRunning>().is_some() => false,
        Err(err) => {
            tracing::debug!("best-effort memory reload failed: {err:#}");
            false
        }
    }
}

async fn read_memory_entry_input(stdin: bool, words: Vec<String>) -> Result<String> {
    if !stdin && !words.is_empty() {
        return Ok(words.join(" "));
    }
    if !stdin && std::io::stdin().is_terminal() {
        anyhow::bail!("memory entry must not be empty (pass text or --stdin)");
    }
    let mut bytes = Vec::new();
    tokio::io::stdin()
        .take(memory::MAX_MEMORY_WRITE_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .await
        .context("reading memory entry from stdin")?;
    if bytes.len() > memory::MAX_MEMORY_WRITE_BYTES {
        anyhow::bail!("memory entry on stdin exceeds maximum size");
    }
    String::from_utf8(bytes).context("memory entry on stdin is not valid UTF-8")
}

fn run_memory_editor(target: &Path) -> Result<std::process::ExitStatus> {
    for var in ["VISUAL", "EDITOR"] {
        if let Some(raw) = std::env::var_os(var) {
            let trimmed = raw.to_string_lossy();
            let trimmed = trimmed.trim();
            if !trimmed.is_empty() {
                let mut cmd = if Path::new(trimmed).exists() {
                    std::process::Command::new(trimmed)
                } else {
                    let mut parts = trimmed.split_whitespace();
                    let prog = parts.next().context("empty editor command")?;
                    let mut c = std::process::Command::new(prog);
                    c.args(parts);
                    c
                };
                return cmd
                    .arg(target)
                    .status()
                    .with_context(|| format!("running {var} editor `{trimmed}`"));
            }
        }
    }
    for fallback in ["nvim", "vi"] {
        match std::process::Command::new(fallback).arg(target).status() {
            Ok(status) => return Ok(status),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => continue,
            Err(err) => return Err(err).with_context(|| format!("running `{fallback}`")),
        }
    }
    anyhow::bail!("no editor found ($VISUAL, $EDITOR, nvim, or vi)")
}

async fn edit_memory_cmd(config: &Config, socket: &Path) -> Result<ExitCode> {
    let snapshot = memory::inspect_memory(config)?;
    let target = &snapshot.target_file;
    if !distill::is_memory_path_writable(target) {
        anyhow::bail!("memory target {} is not writable", target.display());
    }
    distill::ensure_outside_vault(target, &config.instructions.vault)?;
    if let Ok(meta) = std::fs::symlink_metadata(target)
        && meta.file_type().is_symlink()
    {
        anyhow::bail!(
            "refusing to edit symlinked memory file {}",
            target.display()
        );
    }

    memory::ensure_parent_dir_0700(target)?;
    if !target.exists() {
        let _ = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(target)
            .with_context(|| format!("creating {}", target.display()))?;
    }
    std::fs::set_permissions(target, Permissions::from_mode(0o600))
        .with_context(|| format!("setting 0600 permissions on {}", target.display()))?;

    let status = run_memory_editor(target)?;
    if !status.success() {
        anyhow::bail!(
            "editor exited with status {}",
            status
                .code()
                .map_or_else(|| "signal".to_string(), |c| c.to_string())
        );
    }

    distill::ensure_outside_vault(target, &config.instructions.vault)?;
    if let Ok(meta) = std::fs::symlink_metadata(target)
        && meta.file_type().is_symlink()
    {
        anyhow::bail!("memory file {} became a symlink", target.display());
    }
    let bytes = std::fs::read(target).with_context(|| format!("reading {}", target.display()))?;
    if bytes.len() > memory::MAX_MEMORY_WRITE_BYTES {
        anyhow::bail!(
            "memory file {} is {} bytes, exceeding {} byte limit",
            target.display(),
            bytes.len(),
            memory::MAX_MEMORY_WRITE_BYTES
        );
    }
    let _ = std::str::from_utf8(&bytes)
        .with_context(|| format!("{} is not valid UTF-8", target.display()))?;
    std::fs::set_permissions(target, Permissions::from_mode(0o600))
        .with_context(|| format!("setting 0600 permissions on {}", target.display()))?;

    let after = memory::inspect_memory(config)?;
    if after.combined_used_chars > after.max_chars {
        eprintln!(
            "hey-computer: warning: combined memory ({}/{} chars) exceeds instructions.memory_max_chars ({}); excess will be truncated in AGENTS.md",
            after.combined_used_chars, after.max_chars, after.max_chars
        );
    }
    let reloaded = notify_memory_reload(socket).await;
    println!(
        "saved {} ({}/{} chars){}",
        after.target_file.display(),
        after.combined_used_chars,
        after.max_chars,
        if reloaded { " [reloaded]" } else { "" }
    );
    Ok(ExitCode::SUCCESS)
}

async fn memory_cmd(
    config: &Config,
    transport: &transport::Transport,
    action: Option<MemoryCommand>,
    top_json: bool,
) -> Result<ExitCode> {
    let socket = transport
        .local_socket()
        .map(Path::to_path_buf)
        .unwrap_or_default();
    let socket = socket.as_path();
    match action.unwrap_or(MemoryCommand::Show { json: top_json }) {
        MemoryCommand::Show { json } => {
            let as_json = json || top_json;
            let snapshot = if transport.is_remote() {
                match transport.request(&Request::MemoryInspect).await? {
                    Reply::MemorySnapshot { snapshot } => snapshot,
                    other => return unexpected(other),
                }
            } else {
                match transport.request(&Request::MemoryInspect).await {
                    Ok(Reply::MemorySnapshot { snapshot }) => snapshot,
                    Ok(other) => return unexpected(other),
                    Err(e) if e.downcast_ref::<NotRunning>().is_some() => {
                        memory::inspect_memory(config)?
                    }
                    Err(e) => return Err(e),
                }
            };
            if as_json {
                println!("{}", serde_json::to_string(&snapshot)?);
            } else {
                println!(
                    "Memory: {}",
                    memory::format_memory_budget(snapshot.combined_used_chars, snapshot.max_chars)
                );
                for src in &snapshot.read_only {
                    println!("\n[read-only] {} ({} chars)", src.path.display(), src.chars);
                    if src.content.is_empty() {
                        println!("(empty)");
                    } else {
                        println!("{}", src.content);
                    }
                }
                println!(
                    "\n[writable] {} ({})",
                    snapshot.target_file.display(),
                    memory::format_memory_budget(
                        snapshot.target_used_chars,
                        snapshot.target_max_chars
                    )
                );
                if snapshot.target_content.is_empty() {
                    println!("(empty)");
                } else {
                    println!("{}", snapshot.target_content);
                }
            }
            Ok(ExitCode::SUCCESS)
        }
        MemoryCommand::Path => {
            if transport.is_remote() {
                anyhow::bail!(
                    "`memory path` is only available on the server host; use `memory show`, `memory add`, or `memory edit`"
                );
            }
            let snapshot = memory::inspect_memory(config)?;
            println!("{}", snapshot.target_file.display());
            Ok(ExitCode::SUCCESS)
        }
        MemoryCommand::Add {
            section,
            stdin,
            text,
        } => {
            let entry = read_memory_entry_input(stdin, text).await?;
            if transport.is_remote() {
                match transport
                    .request(&Request::MemoryAppend {
                        section,
                        text: entry,
                    })
                    .await?
                {
                    Reply::MemoryWritten {
                        total_chars,
                        max_chars,
                        ..
                    } => {
                        println!("added to remote memory ({total_chars}/{max_chars} chars)");
                        return Ok(ExitCode::SUCCESS);
                    }
                    other => return unexpected(other),
                }
            }
            let outcome = memory::append_memory_entry(config, section.as_deref(), &entry)?;
            if outcome.deduplicated {
                println!(
                    "already in memory: {} ({}/{} chars)",
                    outcome.target_file.display(),
                    outcome.combined_used_chars,
                    outcome.max_chars
                );
            } else {
                let reloaded = notify_memory_reload(socket).await;
                println!(
                    "added to {} ({}/{} chars){}",
                    outcome.target_file.display(),
                    outcome.combined_used_chars,
                    outcome.max_chars,
                    if reloaded { " [reloaded]" } else { "" }
                );
            }
            Ok(ExitCode::SUCCESS)
        }
        MemoryCommand::Edit => {
            if transport.is_remote() {
                let snapshot = match transport.request(&Request::MemoryInspect).await? {
                    Reply::MemorySnapshot { snapshot } => snapshot,
                    other => return unexpected(other),
                };
                let (tmp, _guard) = write_private_temp_file(config, &snapshot.target_content)?;
                let editor = std::env::var("VISUAL")
                    .or_else(|_| std::env::var("EDITOR"))
                    .unwrap_or_else(|_| "vi".to_string());
                let status = tokio::process::Command::new(&editor)
                    .arg(&tmp)
                    .status()
                    .await
                    .with_context(|| format!("launching editor `{editor}`"))?;
                if !status.success() {
                    anyhow::bail!("editor exited with {status}");
                }
                let updated = std::fs::read_to_string(&tmp)?;
                match transport
                    .request(&Request::MemoryWrite { content: updated })
                    .await?
                {
                    Reply::MemoryWritten {
                        total_chars,
                        max_chars,
                        ..
                    } => {
                        println!("saved remote memory ({total_chars}/{max_chars} chars)");
                        return Ok(ExitCode::SUCCESS);
                    }
                    other => return unexpected(other),
                }
            }
            edit_memory_cmd(config, socket).await
        }
        MemoryCommand::Reload => match transport.request(&Request::MemoryReload).await? {
            Reply::Ok { message } => {
                println!("{message}");
                Ok(ExitCode::SUCCESS)
            }
            other => unexpected(other),
        },
    }
}

struct PrivateTempFileGuard {
    file: PathBuf,
    ephemeral_dir: Option<PathBuf>,
}

impl Drop for PrivateTempFileGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.file);
        if let Some(dir) = &self.ephemeral_dir {
            let _ = std::fs::remove_dir(dir);
        }
    }
}

/// Write `content` into a newly created `0600` file with a random suffix inside
/// a private `0700` directory (`state_dir/tmp` or a fresh `0700` temp subdir).
fn write_private_temp_file(
    config: &Config,
    content: &str,
) -> Result<(PathBuf, PrivateTempFileGuard)> {
    use std::io::Write as _;
    #[cfg(unix)]
    use std::os::unix::fs::{DirBuilderExt as _, OpenOptionsExt as _, PermissionsExt as _};

    let (dir, ephemeral_dir) = if let Ok(state_dir) = config.state_dir() {
        let dir = state_dir.join("tmp");
        let mut builder = std::fs::DirBuilder::new();
        builder.recursive(true);
        #[cfg(unix)]
        builder.mode(0o700);
        builder
            .create(&dir)
            .with_context(|| format!("creating private temp dir {}", dir.display()))?;
        #[cfg(unix)]
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700))
            .with_context(|| format!("setting 0700 permissions on {}", dir.display()))?;
        (dir, None)
    } else {
        let dir = std::env::temp_dir().join(format!("hc-edit-{}", uuid::Uuid::new_v4()));
        let mut builder = std::fs::DirBuilder::new();
        #[cfg(unix)]
        builder.mode(0o700);
        builder
            .create(&dir)
            .with_context(|| format!("creating private temp dir {}", dir.display()))?;
        (dir.clone(), Some(dir))
    };

    let path = dir.join(format!("remote-memory-{}.md", uuid::Uuid::new_v4()));
    let mut opts = std::fs::OpenOptions::new();
    opts.create_new(true).write(true);
    #[cfg(unix)]
    opts.mode(0o600);
    let mut file = opts
        .open(&path)
        .with_context(|| format!("creating private temp file {}", path.display()))?;
    let guard = PrivateTempFileGuard {
        file: path.clone(),
        ephemeral_dir,
    };
    file.write_all(content.as_bytes())
        .with_context(|| format!("writing private temp file {}", path.display()))?;
    file.flush()
        .with_context(|| format!("flushing private temp file {}", path.display()))?;
    Ok((path, guard))
}

fn validate_schedule_name(name: &str) -> Result<()> {
    if name.is_empty()
        || name.len() > 64
        || !name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
    {
        anyhow::bail!("schedule name `{name}` must be 1..=64 ASCII letters, digits, '-' or '_'");
    }
    if name.bytes().all(|b| b.is_ascii_digit()) {
        anyhow::bail!("schedule name `{name}` cannot be purely numeric (ambiguous with job IDs)");
    }
    Ok(())
}

fn schedule_mode(job: &store::ScheduleRecord) -> &'static str {
    if !job.script.is_empty() && job.no_agent {
        "script+notify"
    } else if !job.script.is_empty() {
        "script+agent"
    } else if job.no_agent {
        "reminder"
    } else {
        "agent"
    }
}

#[derive(serde::Serialize)]
pub(crate) struct ScheduleTurnSummary {
    pub(crate) id: u64,
    pub(crate) status: store::TurnStatus,
    pub(crate) created_at_ms: i64,
    pub(crate) created_local: String,
    pub(crate) relative_time: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) finished_at_ms: Option<i64>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub(crate) profile: String,
    pub(crate) has_answer: bool,
    pub(crate) widget_count: usize,
    pub(crate) answer_preview: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) error_message: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) suppressed_token: Option<String>,
}

#[derive(serde::Serialize)]
pub(crate) struct ScheduleListEntry {
    #[serde(flatten)]
    pub(crate) record: store::ScheduleRecord,
    pub(crate) title: String,
    pub(crate) human_schedule: String,
    pub(crate) mode: &'static str,
    pub(crate) running: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) next_run_local: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) next_run_relative: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) last_run_local: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) last_run_relative: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) latest_turn_id: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) active_turn_id: Option<u64>,
}

#[derive(serde::Serialize)]
struct ScheduleShowEntry {
    #[serde(flatten)]
    entry: ScheduleListEntry,
    recent_turns: Vec<ScheduleTurnSummary>,
}

async fn query_running_schedules(socket: &Path) -> Vec<u64> {
    match tokio::time::timeout(
        std::time::Duration::from_millis(500),
        ipc::request(socket, &Request::Status),
    )
    .await
    {
        Ok(Ok(Reply::Status(status))) => status.running_schedules,
        _ => Vec::new(),
    }
}

async fn query_running_schedules_with_transport(transport: &transport::Transport) -> Vec<u64> {
    let timeout = if transport.is_remote() {
        std::time::Duration::from_millis(1500)
    } else {
        std::time::Duration::from_millis(500)
    };
    match tokio::time::timeout(timeout, transport.request(&Request::Status)).await {
        Ok(Ok(Reply::Status(status))) => status.running_schedules,
        _ => Vec::new(),
    }
}

pub(crate) fn enrich_schedule_from_turns(
    job: store::ScheduleRecord,
    turns: Vec<store::TurnRecord>,
    running_ids: &[u64],
    now_ms: i64,
) -> (ScheduleListEntry, Vec<ScheduleTurnSummary>) {
    let latest_turn_id = turns
        .iter()
        .find(|t| {
            t.status == store::TurnStatus::Completed
                && (!t.answer.trim().is_empty() || !t.widgets.is_empty())
        })
        .map(|t| t.id);
    let active_turn_id = turns
        .iter()
        .find(|t| {
            matches!(
                t.status,
                store::TurnStatus::Running | store::TurnStatus::Queued
            )
        })
        .map(|t| t.id);
    let running = running_ids.contains(&job.id) || active_turn_id.is_some();
    let title = scheduler::humanize_schedule_name(&job.name);
    let human_schedule = scheduler::humanize_schedule_spec(&job.schedule_spec);
    let mode = schedule_mode(&job);
    let next_run_local = job.next_run_at.map(store::format_local_timestamp);
    let next_run_relative = job
        .next_run_at
        .map(|ts| store::format_relative_time(ts, now_ms));
    let last_run_local = job.last_run_at.map(store::format_local_timestamp);
    let last_run_relative = job
        .last_run_at
        .map(|ts| store::format_relative_ago(ts, now_ms));

    let recent_turns = turns
        .into_iter()
        .map(|t| {
            let has_answer = !t.answer.trim().is_empty() || !t.widgets.is_empty();
            let answer_preview = if !t.answer.trim().is_empty() {
                store::compact_single_line(&t.answer, 160)
            } else if !t.widgets.is_empty() {
                format!("[{} widget(s)]", t.widgets.len())
            } else if let Some(ref err) = t.error_message {
                store::compact_single_line(err, 140)
            } else if let Some(ref tok) = t.suppressed_token {
                format!("suppressed ({tok})")
            } else {
                String::new()
            };
            ScheduleTurnSummary {
                id: t.id,
                status: t.status,
                created_at_ms: t.created_at_ms,
                created_local: store::format_local_timestamp(t.created_at_ms),
                relative_time: store::format_relative_time(t.created_at_ms, now_ms),
                finished_at_ms: t.finished_at_ms,
                profile: t.profile,
                has_answer,
                widget_count: t.widgets.len(),
                answer_preview,
                error_message: t.error_message,
                suppressed_token: t.suppressed_token,
            }
        })
        .collect();

    let entry = ScheduleListEntry {
        record: job,
        title,
        human_schedule,
        mode,
        running,
        next_run_local,
        next_run_relative,
        last_run_local,
        last_run_relative,
        latest_turn_id,
        active_turn_id,
    };
    (entry, recent_turns)
}

pub(crate) fn enrich_schedule(
    state_dir: &Path,
    job: store::ScheduleRecord,
    running_ids: &[u64],
    now_ms: i64,
    recent_limit: usize,
) -> (ScheduleListEntry, Vec<ScheduleTurnSummary>) {
    let turns =
        store::list_turns_for_schedule_job(state_dir, &job, recent_limit).unwrap_or_default();
    enrich_schedule_from_turns(job, turns, running_ids, now_ms)
}

async fn schedule_cmd(
    config: &Config,
    transport: &transport::Transport,
    config_path: Option<&Path>,
    cli_socket: Option<&Path>,
    socket: &Path,
    action: Option<ScheduleCommand>,
) -> Result<ExitCode> {
    let action = action.unwrap_or(ScheduleCommand::List {
        all: false,
        json: false,
    });
    match action {
        ScheduleCommand::List { all, json } => {
            let jobs = if transport.is_remote() {
                match transport
                    .request(&Request::ScheduleList {
                        include_disabled: all,
                    })
                    .await?
                {
                    Reply::ScheduleList { schedules } => schedules,
                    other => return unexpected(other),
                }
            } else {
                match transport
                    .request(&Request::ScheduleList {
                        include_disabled: all,
                    })
                    .await
                {
                    Ok(Reply::ScheduleList { schedules }) => schedules,
                    Ok(other) => return unexpected(other),
                    Err(e) if e.downcast_ref::<NotRunning>().is_some() => {
                        let state_dir = config.state_dir()?;
                        store::list_schedules(&state_dir, all)?
                    }
                    Err(e) => return Err(e),
                }
            };
            if json {
                if transport.is_remote() {
                    let running_ids = query_running_schedules_with_transport(transport).await;
                    let now_ms = store::unix_timestamp_ms();
                    let enriched: Vec<ScheduleListEntry> = jobs
                        .into_iter()
                        .map(|job| {
                            enrich_schedule_from_turns(job, Vec::new(), &running_ids, now_ms).0
                        })
                        .collect();
                    println!("{}", serde_json::to_string(&enriched)?);
                    return Ok(ExitCode::SUCCESS);
                }
                let state_dir = config.state_dir()?;
                let running_ids = query_running_schedules(socket).await;
                let now_ms = store::unix_timestamp_ms();
                let enriched: Vec<ScheduleListEntry> = jobs
                    .into_iter()
                    .map(|job| enrich_schedule(&state_dir, job, &running_ids, now_ms, 10).0)
                    .collect();
                println!("{}", serde_json::to_string(&enriched)?);
                return Ok(ExitCode::SUCCESS);
            }
            if jobs.is_empty() {
                println!("{}", crate::copy::shared().empty.schedules);
                return Ok(ExitCode::SUCCESS);
            }
            for job in jobs {
                let state = if job.enabled { "active" } else { "paused" };
                let next = job
                    .next_run_at
                    .map(store::format_local_timestamp)
                    .unwrap_or_else(|| "-".to_string());
                let mode = schedule_mode(&job);
                println!(
                    "#{}  {:<20}  {:<6}  {:<13}  {:<16}  next: {}",
                    job.id, job.name, state, mode, job.schedule_spec, next
                );
            }
            Ok(ExitCode::SUCCESS)
        }
        ScheduleCommand::Show { target, json } => {
            if transport.is_remote() {
                let (schedule, mut recent_turns) = match transport
                    .request(&Request::ScheduleGet {
                        target: target.clone(),
                        recent_turns_limit: Some(20),
                    })
                    .await?
                {
                    Reply::ScheduleDetail {
                        schedule,
                        recent_turns,
                    } => (schedule, recent_turns),
                    other => return unexpected(other),
                };
                let Some(job) = schedule else {
                    eprintln!("hey-computer: schedule `{target}` not found");
                    return Ok(ExitCode::FAILURE);
                };
                if json {
                    recent_turns
                        .iter_mut()
                        .for_each(store::TurnRecord::drop_views);
                    println!(
                        "{}",
                        serde_json::to_string(&serde_json::json!({
                            "schedule": job,
                            "recent_turns": recent_turns,
                        }))?
                    );
                    return Ok(ExitCode::SUCCESS);
                }
                println!(
                    "#{} {} [{}]",
                    job.id,
                    job.name,
                    if job.enabled { "active" } else { "paused" }
                );
                println!("Schedule:        {}", job.schedule_spec);
                if !job.prompt.is_empty() {
                    println!("Prompt:          {}", job.prompt);
                }
                return Ok(ExitCode::SUCCESS);
            }
            let state_dir = config.state_dir()?;
            let Some(job) = store::get_schedule(&state_dir, &target)? else {
                eprintln!("hey-computer: schedule `{target}` not found");
                return Ok(ExitCode::FAILURE);
            };
            if json {
                let running_ids = query_running_schedules(socket).await;
                let now_ms = store::unix_timestamp_ms();
                let (entry, recent_turns) =
                    enrich_schedule(&state_dir, job, &running_ids, now_ms, 20);
                println!(
                    "{}",
                    serde_json::to_string(&ScheduleShowEntry {
                        entry,
                        recent_turns,
                    })?
                );
                return Ok(ExitCode::SUCCESS);
            }
            println!(
                "#{} {} [{}]",
                job.id,
                job.name,
                if job.enabled { "active" } else { "paused" }
            );
            println!("Schedule:        {}", job.schedule_spec);
            if let Some(next) = job.next_run_at {
                println!("Next run:        {}", store::format_local_timestamp(next));
            }
            if let Some(last) = job.last_run_at {
                println!(
                    "Last run:        {} ({})",
                    store::format_local_timestamp(last),
                    job.last_status.as_deref().unwrap_or("unknown")
                );
            }
            println!(
                "Runs:            {}{}",
                job.run_count,
                job.max_runs.map(|m| format!(" / {m}")).unwrap_or_default()
            );
            println!("Failure deliver: {}", job.failure_deliver);
            if !job.profile.is_empty() {
                println!("Profile:         {}", job.profile);
            }
            if job.no_agent {
                println!("No agent:        true");
            }
            if let Some(tok) = &job.suppress_token {
                println!("Suppress token:  {tok}");
            }
            if let Some(exp) = job.expires_at {
                println!("Expires:         {}", store::format_local_timestamp(exp));
            }
            if !job.script.is_empty() {
                println!("Script:          {}", job.script);
            }
            if !job.prompt.is_empty() {
                println!("Prompt:          {}", job.prompt);
            }
            if let Some(err) = &job.last_error {
                println!("Last error:      {err}");
            }
            Ok(ExitCode::SUCCESS)
        }
        ScheduleCommand::Add {
            name,
            schedule,
            prompt,
            profile,
            script,
            no_agent,
            suppress_token,
            failure_deliver,
            max_runs,
            expires,
        } => {
            if transport.is_remote() {
                let expires_at = expires
                    .as_deref()
                    .map(|s| scheduler::parse_expires_at(s, store::unix_timestamp_ms()))
                    .transpose()?;
                let req = Request::ScheduleAdd {
                    name,
                    schedule_spec: schedule.trim().to_string(),
                    prompt,
                    profile: profile.filter(|p| p != "default").unwrap_or_default(),
                    script: script.unwrap_or_default(),
                    no_agent,
                    suppress_token,
                    failure_deliver: failure_deliver.into_deliver(),
                    max_runs,
                    expires_at,
                };
                match transport.request(&req).await? {
                    Reply::Schedule { schedule: created } => {
                        println!(
                            "scheduled #{} ({}) — next run: {}",
                            created.id,
                            created.name,
                            created
                                .next_run_at
                                .map(store::format_local_timestamp)
                                .unwrap_or_else(|| "-".to_string())
                        );
                        return Ok(ExitCode::SUCCESS);
                    }
                    other => return unexpected(other),
                }
            }
            validate_schedule_name(&name)?;
            let parsed = scheduler::ScheduleSpec::parse(&schedule)?;
            parsed.check_min_interval(config.scheduler.min_interval_secs)?;
            if let Some(prof) = profile.as_deref()
                && let Err(msg) = config.resolve_profile(Some(prof))
            {
                anyhow::bail!("{msg}");
            }
            let script_str = script.unwrap_or_default();
            scheduler::validate_script(&script_str, &config.permissions.deny)?;
            if prompt.trim().is_empty() && script_str.trim().is_empty() {
                anyhow::bail!("provide --prompt, --script, or both");
            }
            if let Some(tok) = &suppress_token
                && tok.trim().is_empty()
            {
                anyhow::bail!("--suppress-token must not be empty");
            }
            if max_runs == Some(0) {
                anyhow::bail!("--max-runs must be at least 1");
            }
            let now_ms = store::unix_timestamp_ms();
            let next_run_at = parsed.first_run_after(now_ms)?;
            let expires_at = expires
                .as_deref()
                .map(|s| scheduler::parse_expires_at(s, now_ms))
                .transpose()?;
            if let Some(exp) = expires_at
                && exp <= now_ms
            {
                anyhow::bail!("--expires time must be in the future");
            }
            let state_dir = config.state_dir()?;
            let created = store::create_schedule(
                &state_dir,
                &store::NewSchedule {
                    name,
                    schedule_spec: schedule.trim().to_string(),
                    prompt,
                    profile: profile.filter(|p| p != "default").unwrap_or_default(),
                    script: script_str,
                    no_agent,
                    suppress_token,
                    failure_deliver: failure_deliver.into_deliver(),
                    max_runs,
                    expires_at,
                    next_run_at,
                },
                config.scheduler.max_jobs,
            )?;
            notify_scheduler_reload(socket).await;
            println!(
                "scheduled #{} ({}) — next run: {}",
                created.id,
                created.name,
                created
                    .next_run_at
                    .map(store::format_local_timestamp)
                    .unwrap_or_else(|| "-".to_string())
            );
            Ok(ExitCode::SUCCESS)
        }
        ScheduleCommand::Edit {
            target,
            schedule,
            prompt,
            profile,
            script,
            no_agent,
            suppress_token,
            failure_deliver,
            max_runs,
            expires,
        } => {
            let now_ms = store::unix_timestamp_ms();
            let mut patch = store::SchedulePatch::default();
            if let Some(spec_str) = schedule {
                let parsed = scheduler::ScheduleSpec::parse(&spec_str)?;
                parsed.check_min_interval(config.scheduler.min_interval_secs)?;
                let next = parsed.first_run_after(now_ms)?;
                patch.schedule_spec = Some(spec_str.trim().to_string());
                patch.next_run_at = Some(Some(next));
            }
            if let Some(prof) = profile {
                if !prof.is_empty()
                    && let Err(msg) = config.resolve_profile(Some(&prof))
                {
                    anyhow::bail!("{msg}");
                }
                patch.profile = Some(if prof == "default" {
                    String::new()
                } else {
                    prof
                });
            }
            if let Some(s) = script {
                scheduler::validate_script(&s, &config.permissions.deny)?;
                patch.script = Some(s);
            }
            patch.prompt = prompt;
            patch.no_agent = no_agent;
            if let Some(tok) = suppress_token {
                patch.suppress_token = Some((!tok.trim().is_empty()).then_some(tok));
            }
            if let Some(fd) = failure_deliver {
                patch.failure_deliver = Some(fd.into_deliver());
            }
            if let Some(mr) = max_runs {
                patch.max_runs = Some((mr > 0).then_some(mr));
            }
            if let Some(exp) = expires {
                if exp.trim().is_empty() {
                    patch.expires_at = Some(None);
                } else {
                    let ts = scheduler::parse_expires_at(&exp, now_ms)?;
                    if ts <= now_ms {
                        anyhow::bail!("--expires time must be in the future");
                    }
                    patch.expires_at = Some(Some(ts));
                }
            }
            let state_dir = config.state_dir()?;
            let updated = store::update_schedule(&state_dir, &target, &patch)?;
            notify_scheduler_reload(socket).await;
            println!("updated schedule #{} ({})", updated.id, updated.name);
            Ok(ExitCode::SUCCESS)
        }
        ScheduleCommand::Pause { target } => {
            if transport.is_remote() {
                match transport
                    .request(&Request::ScheduleSetEnabled {
                        target,
                        enabled: false,
                    })
                    .await?
                {
                    Reply::Schedule { schedule: job } => {
                        println!("paused schedule #{} ({})", job.id, job.name);
                        return Ok(ExitCode::SUCCESS);
                    }
                    other => return unexpected(other),
                }
            }
            let state_dir = config.state_dir()?;
            let job = store::set_schedule_enabled(&state_dir, &target, false, None)?;
            notify_scheduler_reload(socket).await;
            println!("paused schedule #{} ({})", job.id, job.name);
            Ok(ExitCode::SUCCESS)
        }
        ScheduleCommand::Resume { target } => {
            if transport.is_remote() {
                match transport
                    .request(&Request::ScheduleSetEnabled {
                        target,
                        enabled: true,
                    })
                    .await?
                {
                    Reply::Schedule { schedule: job } => {
                        println!("resumed schedule #{} ({})", job.id, job.name);
                        return Ok(ExitCode::SUCCESS);
                    }
                    other => return unexpected(other),
                }
            }
            let state_dir = config.state_dir()?;
            let Some(existing) = store::get_schedule(&state_dir, &target)? else {
                eprintln!("hey-computer: schedule `{target}` not found");
                return Ok(ExitCode::FAILURE);
            };
            let parsed = scheduler::ScheduleSpec::parse(&existing.schedule_spec)?;
            let next = parsed.first_run_after(store::unix_timestamp_ms())?;
            let job = store::set_schedule_enabled(&state_dir, &target, true, Some(next))?;
            notify_scheduler_reload(socket).await;
            println!(
                "resumed schedule #{} ({}) — next run: {}",
                job.id,
                job.name,
                store::format_local_timestamp(next)
            );
            Ok(ExitCode::SUCCESS)
        }
        ScheduleCommand::Remove { target } => {
            if transport.is_remote() {
                match transport
                    .request(&Request::ScheduleRemove { target })
                    .await?
                {
                    Reply::Ok { message } => {
                        println!("{message}");
                        return Ok(ExitCode::SUCCESS);
                    }
                    other => return unexpected(other),
                }
            }
            let state_dir = config.state_dir()?;
            let Some(removed) = store::delete_schedule(&state_dir, &target)? else {
                eprintln!("hey-computer: schedule `{target}` not found");
                return Ok(ExitCode::FAILURE);
            };
            notify_scheduler_reload(socket).await;
            println!("deleted schedule #{} ({})", removed.id, removed.name);
            Ok(ExitCode::SUCCESS)
        }
        ScheduleCommand::Run { target } => {
            match transport.request(&Request::ScheduleRun { target }).await? {
                Reply::Ok { message } => {
                    println!("{message}");
                    Ok(ExitCode::SUCCESS)
                }
                other => unexpected(other),
            }
        }
        ScheduleCommand::Open { target, detach } => {
            view_cmd(
                config_path,
                cli_socket,
                transport.is_direct_remote(),
                None,
                None,
                target.as_deref(),
                target.is_none(),
                None,
                false,
                false,
                None,
                false,
                false,
                false,
                detach,
                false,
            )
            .await
        }
    }
}

/// How long `ask` waits until the daemon has taken the question.
const ACCEPT_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);

/// What a client asks, before it is known how the daemon is reached.
#[derive(Debug, Default)]
pub(crate) struct Question {
    pub(crate) text: String,
    pub(crate) wait: bool,
    pub(crate) new: bool,
    pub(crate) profile: Option<String>,
    pub(crate) suppress_token: Option<String>,
    pub(crate) files: Vec<PathBuf>,
    pub(crate) images: Vec<PathBuf>,
    pub(crate) source: InputSource,
    pub(crate) reply_to: Option<u64>,
    pub(crate) interrupt: bool,
    pub(crate) automated: bool,
    pub(crate) project: Option<String>,
    pub(crate) caller: Option<CallerKind>,
    pub(crate) caller_cwd: Option<PathBuf>,
    pub(crate) depth: u8,
    pub(crate) orchestrated_session_id: Option<String>,
}

/// Sends a question and waits at most `limit` until the daemon has taken it. Tells the user nothing
/// and does not look for recursion: both are up to the caller.
pub(crate) async fn submit_ask(
    config: &Config,
    transport: &transport::Transport,
    question: Question,
    limit: std::time::Duration,
) -> Result<(u64, transport::TransportStream)> {
    let mut attachments = resolve_attachments(question.files, question.images)?;
    let origin = if transport.is_direct_remote() {
        attachments = attachments::inline_all(&attachments)?;
        Some(transport::build_origin_context(config, None))
    } else {
        None
    };
    let req = Request::Ask {
        text: question.text,
        wait: question.wait,
        new: question.new,
        profile: question.profile,
        suppress_token: question.suppress_token,
        attachments,
        source: question.source,
        reply_to: question.reply_to,
        interrupt: question.interrupt,
        thread_hop: 0,
        stream: false,
        distill: false,
        schedule_id: None,
        automated: question.automated,
        project: question.project,
        caller: question.caller,
        caller_cwd: question.caller_cwd,
        depth: question.depth,
        orchestrated_session_id: question.orchestrated_session_id,
        origin,
    };
    request_size(&req)?;
    transport.ask_request_within(&req, limit).await
}

#[allow(clippy::too_many_arguments)]
async fn ask(
    config: &Config,
    transport: &transport::Transport,
    words: Vec<String>,
    print: bool,
    new: bool,
    reply_to: Option<u64>,
    interrupt: bool,
    print_id: bool,
    suppress_token: Option<String>,
    profile: Option<String>,
    source: InputSource,
    project: Option<String>,
    caller: Option<CallerKind>,
    cwd: Option<PathBuf>,
    json: bool,
    files: Vec<PathBuf>,
    images: Vec<PathBuf>,
) -> Result<ExitCode> {
    if std::env::var_os("HEY_COMPUTER_AGENT_TURN").is_some_and(|v| !v.is_empty()) {
        eprintln!("hey-computer: refusing recursive `ask` inside an active agent turn");
        return Ok(ExitCode::from(2));
    }
    let depth = match std::env::var("HEY_COMPUTER_DEPTH") {
        Ok(raw) if !raw.trim().is_empty() => match raw.trim().parse::<u8>() {
            Ok(d) => d,
            Err(_) => {
                eprintln!("hey-computer: invalid HEY_COMPUTER_DEPTH={raw:?}");
                return Ok(ExitCode::from(2));
            }
        },
        _ => 0,
    };
    if depth >= 2 {
        eprintln!(
            "hey-computer: refusing recursive `ask` at depth {depth} (maximum allowed depth is 1)"
        );
        return Ok(ExitCode::from(2));
    }
    let orchestrated_session_id = std::env::var("HEY_COMPUTER_ORCHESTRATED_SESSION_ID")
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty());

    if let Some(tok) = &suppress_token
        && tok.trim().is_empty()
    {
        eprintln!("hey-computer: --suppress-token must not be empty");
        return Ok(ExitCode::from(2));
    }
    let wait = print || json || caller.is_some();
    let caller_cwd = if caller.is_some() {
        cwd.or_else(|| std::env::current_dir().ok())
    } else {
        cwd
    };
    let automated = if caller.is_some() {
        false
    } else {
        crate::protocol::automated_from_env()
    };

    // Every refusal after this point is also a notification (except for `--caller`).
    let has_attachments = !files.is_empty() || !images.is_empty();
    let text = if words.is_empty() && has_attachments && std::io::stdin().is_terminal() {
        Ok(String::new())
    } else {
        text_or_stdin(words).await
    };
    if let Ok(text) = &text
        && text.trim().is_empty()
        && !has_attachments
    {
        eprintln!("hey-computer: the request is empty; nothing was asked");
        return Ok(ExitCode::from(2));
    }

    let accepted = match text {
        Ok(text) => {
            let question = Question {
                text,
                wait,
                new,
                profile,
                suppress_token,
                files,
                images,
                source,
                reply_to,
                interrupt,
                automated,
                project,
                caller,
                caller_cwd,
                depth,
                orchestrated_session_id,
            };
            submit_ask(config, transport, question, ACCEPT_TIMEOUT).await
        }
        Err(e) => Err(e),
    };
    let (id, mut client) = match accepted {
        Ok(accepted) => accepted,
        Err(e) => {
            // Usually started by a voice command, where nobody reads stderr;
            // with --print the caller reads it, and --caller never emits desktop
            // notifications.
            if caller.is_none() && (!wait || e.downcast_ref::<NotRunning>().is_some()) {
                let (summary, body) = if e.downcast_ref::<NotRunning>().is_some() {
                    #[cfg(target_os = "macos")]
                    let start_hint = "Start it with: launchctl kickstart -k gui/$(id -u)/org.nix-community.home.hey-computer-node";
                    #[cfg(not(target_os = "macos"))]
                    let start_hint = "Start it with: systemctl --user start hey-computer";
                    (
                        crate::copy::shared().fail.agent_down.as_str(),
                        start_hint.to_string(),
                    )
                } else {
                    ("Computer did not take the request", format!("{e:#}"))
                };
                let error = compose::error(summary, &body);
                let _ = notify::show_once(&config.present, &error).await;
            }
            return Err(e);
        }
    };
    tracing::debug!("request {id} accepted");
    if !wait {
        if print_id {
            println!("{id}");
        }
        return Ok(ExitCode::SUCCESS);
    }

    match client.next(None).await? {
        Reply::Answer {
            id,
            conversation_id,
            project_slug,
            text,
            denied,
            suppressed,
            profile,
            status_notes,
            ..
        } => {
            if json {
                let mut payload = json!({
                    "id": id,
                    "conversation_id": conversation_id,
                    "project_slug": project_slug,
                    "text": text,
                    "denied": denied,
                    "suppressed": suppressed,
                    "profile": profile,
                });
                if !status_notes.is_empty() {
                    payload["status_notes"] = serde_json::to_value(&status_notes)?;
                }
                println!("{}", serde_json::to_string(&payload)?);
            } else {
                if !suppressed {
                    println!("{text}");
                }
                for command in denied {
                    eprintln!("hey-computer: refused to run {command}");
                }
            }
            Ok(ExitCode::SUCCESS)
        }
        Reply::Failed { message, .. } => {
            eprintln!("hey-computer: {message}");
            Ok(ExitCode::FAILURE)
        }
        other => unexpected(other),
    }
}

pub(crate) async fn notify_projects_reload(socket: &Path) {
    let _ = ipc::request(socket, &Request::ProjectsReload).await;
}

fn parse_conversation_id_from_tag_message(message: &str) -> Option<u64> {
    let rest = message.split("conversation #").nth(1)?;
    let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
    if digits.is_empty() {
        None
    } else {
        digits.parse::<u64>().ok()
    }
}

#[derive(serde::Serialize)]
pub(crate) struct ProjectListItem {
    #[serde(flatten)]
    pub(crate) summary: projects::ProjectSummary,
    pub(crate) agent: projects::AgentProjectConfig,
}

async fn projects_cmd(
    config: &Config,
    transport: &transport::Transport,
    action: Option<ProjectsCommand>,
) -> Result<ExitCode> {
    let socket = transport
        .local_socket()
        .map(Path::to_path_buf)
        .unwrap_or_default();
    let socket = socket.as_path();
    let state_dir = if transport.is_remote() {
        PathBuf::new()
    } else {
        config.state_dir()?
    };
    let action = action.unwrap_or(ProjectsCommand::List {
        all: false,
        json: false,
    });
    match action {
        ProjectsCommand::List { all, json } => {
            if transport.is_remote() {
                let list = match transport
                    .request(&Request::ProjectsList { include_all: all })
                    .await?
                {
                    Reply::ProjectsList { projects } => projects,
                    other => return unexpected(other),
                };
                if json {
                    println!("{}", serde_json::to_string(&list)?);
                } else if list.is_empty() {
                    println!("{}", crate::copy::shared().empty.projects);
                } else {
                    for p in list {
                        let pin = if p.pinned { " *" } else { "" };
                        println!(
                            "{:<24}  [{:<8}{}]  {}",
                            p.slug,
                            p.status.as_str(),
                            pin,
                            p.title
                        );
                    }
                }
                return Ok(ExitCode::SUCCESS);
            }
            let state_dir = config.state_dir()?;
            let today = projects::local_today_ymd();
            let items: Vec<ProjectListItem> = projects::list_projects(config, &state_dir)?
                .into_iter()
                .filter(|p| {
                    all || p
                        .is_visible_in_default_context(&today, config.projects.done_visible_days)
                })
                .map(|summary| {
                    let agent =
                        projects::load_agent_config(&state_dir, &summary.slug).unwrap_or_default();
                    ProjectListItem { summary, agent }
                })
                .collect();
            if json {
                println!("{}", serde_json::to_string(&items)?);
                return Ok(ExitCode::SUCCESS);
            }
            if items.is_empty() {
                println!("{}", crate::copy::shared().empty.projects);
                return Ok(ExitCode::SUCCESS);
            }
            for item in items {
                let pin = if item.summary.pinned { " *" } else { "" };
                let cli = item
                    .agent
                    .preferred_cli
                    .as_deref()
                    .map(|c| format!(" ({c})"))
                    .unwrap_or_default();
                println!(
                    "{:<24}  [{:<8}{}]  {}{}",
                    item.summary.slug,
                    item.summary.status.as_str(),
                    pin,
                    item.summary.title,
                    cli
                );
            }
            Ok(ExitCode::SUCCESS)
        }
        ProjectsCommand::Show { slug, json } => {
            let detail = if transport.is_remote() {
                match transport
                    .request(&Request::ProjectGet { slug: slug.clone() })
                    .await?
                {
                    Reply::ProjectDetail { detail: Some(d) } => *d,
                    Reply::ProjectDetail { detail: None } => {
                        anyhow::bail!("project `{slug}` not found");
                    }
                    other => return unexpected(other),
                }
            } else {
                let state_dir = config.state_dir()?;
                projects::load_project_detail(config, &state_dir, &slug)?
            };
            if json {
                println!("{}", serde_json::to_string(&detail)?);
                return Ok(ExitCode::SUCCESS);
            }
            println!(
                "{} ({}) [{}{}]",
                detail.summary.title,
                detail.summary.slug,
                detail.summary.status.as_str(),
                if detail.summary.pinned {
                    ", pinned"
                } else {
                    ""
                }
            );
            println!("Hub:        {}", detail.summary.hub_rel_path);
            if let Some(work) = detail.summary.work {
                println!("Work:       {work}");
            }
            if let Some(done) = &detail.summary.completed_at {
                println!("Completed:  {done}");
            }
            if !detail.summary.paths.is_empty() {
                println!("Paths:      {}", detail.summary.paths.join(", "));
            }
            if !detail.summary.repos.is_empty() {
                println!("Repos:      {}", detail.summary.repos.join(", "));
            }
            if !detail.summary.linear_project.is_empty() {
                println!("Linear:     {}", detail.summary.linear_project.join(", "));
            }
            if !detail.summary.tags.is_empty() {
                println!("Tags:       {}", detail.summary.tags.join(", "));
            }
            if let Some(cli) = &detail.agent.preferred_cli {
                println!("CLI:        {cli}");
            }
            if let Some(cwd) = &detail.agent.default_cwd {
                println!("Default cwd:{cwd}");
            }
            if !detail.agent.routing_tags.is_empty() {
                println!("Route tags: {}", detail.agent.routing_tags.join(", "));
            }
            if !detail.agent.workflow_instructions.trim().is_empty() {
                println!("Workflow:   {}", detail.agent.workflow_instructions.trim());
            }
            println!(
                "Memory:     {} ({})",
                memory::format_memory_budget(
                    detail.memory.target_used_chars,
                    detail.memory.max_chars
                ),
                detail.memory.target_file.display()
            );
            if !detail.subpages.is_empty() {
                println!("Sub-pages:  {}", detail.subpages.len());
            }
            if !detail.docs.is_empty() {
                println!("Docs:       {}", detail.docs.join(", "));
            }
            Ok(ExitCode::SUCCESS)
        }
        ProjectsCommand::Create {
            title,
            slug,
            status,
            work,
            linear,
            repos,
            paths,
            tags,
            cli,
            json,
        } => {
            let summary = projects::create_project(
                config,
                &state_dir,
                projects::CreateProjectOpts {
                    title,
                    slug,
                    status: status.into_status(),
                    work: work.then_some(true),
                    linear_project: linear,
                    repos,
                    paths,
                    tags,
                    preferred_cli: cli.map(|c| c.as_str().to_string()),
                    ..projects::CreateProjectOpts::default()
                },
            )?;
            notify_projects_reload(socket).await;
            if json {
                let detail = projects::load_project_detail(config, &state_dir, &summary.slug)?;
                println!("{}", serde_json::to_string(&detail)?);
            } else {
                println!(
                    "created project `{}` ({}) at {}",
                    summary.slug, summary.title, summary.hub_rel_path
                );
            }
            Ok(ExitCode::SUCCESS)
        }
        ProjectsCommand::Set {
            slug,
            status,
            pin,
            cli,
            workflow,
            add_routing_tag,
            json,
        } => {
            let existing = projects::get_project(config, &state_dir, &slug)?
                .ok_or_else(|| anyhow::anyhow!("project `{slug}` not found"))?;
            if status.is_some() || pin.is_some() {
                let pinned = pin.map(|p| match p {
                    PinArg::True => true,
                    PinArg::False => false,
                    PinArg::Toggle => !existing.pinned,
                });
                projects::update_project_meta(
                    config,
                    &state_dir,
                    &slug,
                    status.map(ProjectStatusArg::into_status),
                    pinned,
                    None,
                )?;
            }
            if cli.is_some() || workflow.is_some() || !add_routing_tag.is_empty() {
                let mut agent = projects::load_agent_config(&state_dir, &slug)?;
                if let Some(c) = cli {
                    agent.preferred_cli = Some(c.as_str().to_string());
                }
                if let Some(w) = workflow {
                    agent.workflow_instructions = w;
                }
                for tag in add_routing_tag {
                    let trimmed = tag.trim();
                    if !trimmed.is_empty() && !agent.routing_tags.iter().any(|t| t == trimmed) {
                        agent.routing_tags.push(trimmed.to_string());
                    }
                }
                projects::save_agent_config(&state_dir, &slug, &agent)?;
            }
            notify_projects_reload(socket).await;
            let detail = projects::load_project_detail(config, &state_dir, &slug)?;
            if json {
                println!("{}", serde_json::to_string(&detail)?);
            } else {
                println!(
                    "updated project `{}` [status={}, pinned={}]",
                    detail.summary.slug,
                    detail.summary.status.as_str(),
                    detail.summary.pinned
                );
            }
            Ok(ExitCode::SUCCESS)
        }
        ProjectsCommand::Switch {
            slug,
            clear,
            conversation_id,
            json,
        } => {
            let target_slug = if clear {
                None
            } else {
                let raw_slug = slug.ok_or_else(|| {
                    anyhow::anyhow!("project slug is required unless --clear is passed")
                })?;
                let project = projects::get_project(config, &state_dir, &raw_slug)?
                    .ok_or_else(|| anyhow::anyhow!("project `{raw_slug}` not found"))?;
                Some(project.slug)
            };

            let (daemon_message, resolved_conv_id) = match ipc::request(
                socket,
                &Request::TagConversationProject {
                    conversation_id,
                    project_slug: target_slug.clone(),
                },
            )
            .await
            {
                Ok(Reply::Ok { message }) => {
                    let resolved = conversation_id
                        .or_else(|| parse_conversation_id_from_tag_message(&message));
                    (message, resolved)
                }
                Ok(other) => return unexpected(other),
                Err(e) if e.downcast_ref::<NotRunning>().is_some() => {
                    let conv_id = if let Some(id) = conversation_id {
                        id
                    } else if let Some(last) = store::load_last_for_lane(&state_dir, None)? {
                        store::get_turn(&state_dir, last.id)?
                            .map(|t| t.conversation_id)
                            .unwrap_or(last.id)
                    } else {
                        anyhow::bail!("no active conversation found; pass --conversation-id <ID>");
                    };
                    let n = store::tag_conversation_project(
                        &state_dir,
                        conv_id,
                        target_slug.as_deref(),
                    )?;
                    let message = match target_slug.as_deref() {
                        Some(slug) => format!(
                            "tagged conversation #{conv_id} with project `{slug}` ({n} turn(s))"
                        ),
                        None => {
                            format!("cleared project tag on conversation #{conv_id} ({n} turn(s))")
                        }
                    };
                    (message, Some(conv_id))
                }
                Err(e) => return Err(e),
            };

            if let Some(slug) = target_slug {
                let (trusted, untrusted) =
                    projects::render_project_turn_context(config, &state_dir, &slug)?;
                if json {
                    println!(
                        "{}",
                        serde_json::to_string(&json!({
                            "conversation_id": resolved_conv_id,
                            "project_slug": slug,
                            "message": daemon_message,
                            "trusted_context": trusted,
                            "untrusted_vault": untrusted,
                        }))?
                    );
                } else {
                    if let Some(cid) = resolved_conv_id {
                        println!("switched conversation #{cid} to project `{slug}`");
                    } else {
                        println!("{daemon_message}");
                    }
                    if !trusted.is_empty() {
                        println!("\n{trusted}");
                    }
                    if !untrusted.is_empty() {
                        println!("\n{untrusted}");
                    }
                }
            } else if json {
                println!(
                    "{}",
                    serde_json::to_string(&json!({
                        "conversation_id": resolved_conv_id,
                        "project_slug": serde_json::Value::Null,
                        "message": daemon_message,
                    }))?
                );
            } else if let Some(cid) = resolved_conv_id {
                println!("cleared project tag on conversation #{cid}");
            } else {
                println!("{daemon_message}");
            }
            Ok(ExitCode::SUCCESS)
        }
        ProjectsCommand::Rename { old, new } => {
            projects::rename_project(config, &state_dir, &old, &new)?;
            notify_projects_reload(socket).await;
            println!("renamed project `{old}` -> `{new}`");
            Ok(ExitCode::SUCCESS)
        }
        ProjectsCommand::Memory { action } => match action {
            ProjectMemoryCommand::Show { slug, json } => {
                let snapshot = projects::inspect_project_memory(config, &state_dir, &slug)?;
                if json {
                    println!("{}", serde_json::to_string(&snapshot)?);
                } else {
                    println!(
                        "Project `{slug}` memory: {} ({})",
                        memory::format_memory_budget(
                            snapshot.target_used_chars,
                            snapshot.max_chars
                        ),
                        snapshot.target_file.display()
                    );
                    if snapshot.target_content.is_empty() {
                        println!("(empty)");
                    } else {
                        println!("{}", snapshot.target_content);
                    }
                }
                Ok(ExitCode::SUCCESS)
            }
            ProjectMemoryCommand::Set { slug, file } => {
                let content = match file {
                    Some(path) => {
                        let bytes = std::fs::read(&path)
                            .with_context(|| format!("reading {}", path.display()))?;
                        if bytes.len() > memory::MAX_MEMORY_WRITE_BYTES {
                            anyhow::bail!("project memory file exceeds maximum size");
                        }
                        String::from_utf8(bytes)
                            .with_context(|| format!("{} is not valid UTF-8", path.display()))?
                    }
                    None => read_memory_entry_input(true, Vec::new()).await?,
                };
                if transport.is_remote() {
                    match transport
                        .request(&Request::ProjectMemoryWrite {
                            slug: slug.clone(),
                            content,
                        })
                        .await?
                    {
                        Reply::MemoryWritten {
                            total_chars,
                            max_chars,
                            ..
                        } => {
                            println!(
                                "saved project `{slug}` memory ({total_chars}/{max_chars} chars)"
                            );
                            return Ok(ExitCode::SUCCESS);
                        }
                        other => return unexpected(other),
                    }
                }
                let outcome =
                    projects::write_project_memory(config, &state_dir, &slug, &content, true)?;
                println!(
                    "saved project `{slug}` memory ({}/{} chars)",
                    outcome.target_used_chars, outcome.max_chars
                );
                Ok(ExitCode::SUCCESS)
            }
            ProjectMemoryCommand::Add {
                slug,
                section,
                entry,
            } => {
                let text = read_memory_entry_input(entry.is_empty(), entry).await?;
                let outcome = projects::append_project_memory(
                    config,
                    &state_dir,
                    &slug,
                    section.as_deref(),
                    &text,
                    true,
                )?;
                if outcome.deduplicated {
                    println!(
                        "already in project `{slug}` memory ({}/{} chars)",
                        outcome.target_used_chars, outcome.max_chars
                    );
                } else {
                    println!(
                        "added to project `{slug}` memory ({}/{} chars)",
                        outcome.target_used_chars, outcome.max_chars
                    );
                }
                Ok(ExitCode::SUCCESS)
            }
        },
        ProjectsCommand::Doctor { json } => {
            let report = projects::doctor(config, &state_dir)?;
            if json {
                println!("{}", serde_json::to_string(&report)?);
            } else if report.is_clean() {
                println!(
                    "OK: {} project(s) checked, no issues found",
                    report.project_count
                );
            } else {
                println!("Checked {} project(s):", report.project_count);
                for dup in &report.duplicate_slugs {
                    println!(
                        "  [error] duplicate slug `{}`: {}",
                        dup.slug,
                        dup.hub_rel_paths.join(", ")
                    );
                }
                for err in &report.parse_errors {
                    println!(
                        "  [error] frontmatter parse error in {}: {}",
                        err.rel_path, err.error
                    );
                }
                for f in &report.invalid_folders {
                    println!(
                        "  [error] invalid folder `{}` in {} ({}): {}",
                        f.folder, f.hub_rel_path, f.slug, f.reason
                    );
                }
                for slug in &report.missing_completed_at {
                    println!("  [warn] done project `{slug}` is missing `completed_at`");
                }
                for orphan in &report.orphaned_state_dirs {
                    println!(
                        "  [warn] orphaned state dir `{}` at {}",
                        orphan.slug,
                        orphan.path.display()
                    );
                }
                for w in &report.warnings {
                    println!("  [warn] {w}");
                }
            }
            let has_errors = !report.duplicate_slugs.is_empty()
                || !report.parse_errors.is_empty()
                || !report.invalid_folders.is_empty();
            Ok(if has_errors {
                ExitCode::FAILURE
            } else {
                ExitCode::SUCCESS
            })
        }
    }
}

fn print_coding_payload(payload: &serde_json::Value, as_json: bool) -> Result<()> {
    if as_json {
        println!("{}", serde_json::to_string(payload)?);
        return Ok(());
    }
    if let Some(arr) = payload
        .as_array()
        .or_else(|| payload.get("sessions").and_then(|v| v.as_array()))
    {
        if arr.is_empty() {
            println!("No orchestrated coding sessions");
            return Ok(());
        }
        for item in arr {
            let id = item.get("id").and_then(|v| v.as_str()).unwrap_or("-");
            let cli = item.get("cli").and_then(|v| v.as_str()).unwrap_or("-");
            let status = item.get("status").and_then(|v| v.as_str()).unwrap_or("-");
            let owner = item.get("owner").and_then(|v| v.as_str()).unwrap_or("-");
            let title = item.get("title").and_then(|v| v.as_str()).unwrap_or("");
            let cwd = item.get("cwd").and_then(|v| v.as_str()).unwrap_or("");
            println!("{id}  [{cli} / {status} / {owner}]  {title}  ({cwd})");
            if let Some(msg) = item
                .get("pending_question")
                .and_then(|pq| pq.get("message"))
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                println!("  Pending question: {msg}");
            }
        }
        return Ok(());
    }
    if let Some(id) = payload.get("id").and_then(|v| v.as_str()) {
        let cli = payload.get("cli").and_then(|v| v.as_str()).unwrap_or("-");
        let status = payload
            .get("status")
            .and_then(|v| v.as_str())
            .unwrap_or("-");
        let owner = payload.get("owner").and_then(|v| v.as_str()).unwrap_or("-");
        let title = payload.get("title").and_then(|v| v.as_str()).unwrap_or("");
        println!("{id}  [{cli} / {status} / {owner}]  {title}");
        if let Some(pq) = payload.get("pending_question").and_then(|v| v.as_object()) {
            let msg = pq
                .get("message")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim();
            if !msg.is_empty() {
                println!("Pending question: {msg}");
            } else {
                println!("Pending question:");
            }
            if let Some(questions) = pq.get("questions").and_then(|v| v.as_array()) {
                for q in questions {
                    let key = q.get("key").and_then(|v| v.as_str()).unwrap_or("");
                    let header = q
                        .get("header")
                        .and_then(|v| v.as_str())
                        .filter(|s| !s.is_empty());
                    let qtext = q.get("question").and_then(|v| v.as_str()).unwrap_or("");
                    let multi = q
                        .get("multi_select")
                        .and_then(|v| v.as_bool())
                        .unwrap_or(false);
                    let multi_tag = if multi { " [multi-select]" } else { "" };
                    match header {
                        Some(h) => println!("  [{key}] {h}: {qtext}{multi_tag}"),
                        None => println!("  [{key}] {qtext}{multi_tag}"),
                    }
                    if let Some(opts) = q.get("options").and_then(|v| v.as_array()) {
                        for opt in opts {
                            let label = opt.get("label").and_then(|v| v.as_str()).unwrap_or("");
                            let desc = opt
                                .get("description")
                                .and_then(|v| v.as_str())
                                .filter(|s| !s.is_empty());
                            match desc {
                                Some(d) => println!("    - {label}: {d}"),
                                None => println!("    - {label}"),
                            }
                        }
                    }
                    if q.get("custom_key").and_then(|v| v.as_str()).is_some() {
                        println!("    (or provide custom free-text)");
                    }
                }
            }
            println!(
                "Answer with: hey-computer coding answer {id} <answer> (or --answers-json / --decline / --cancel)"
            );
        }
        if let Some(summary) = payload
            .get("last_summary")
            .and_then(|v| v.as_str())
            .filter(|s| !s.trim().is_empty())
        {
            println!("{summary}");
        }
        if let Some(err) = payload
            .get("last_error")
            .and_then(|v| v.as_str())
            .filter(|s| !s.trim().is_empty())
        {
            println!("Error: {err}");
        }
        return Ok(());
    }
    if let Some(session) = payload.get("session") {
        print_coding_payload(session, false)?;
        if let Some(pane) = payload
            .get("window")
            .and_then(|w| w.get("tmux_pane_id"))
            .and_then(|v| v.as_str())
        {
            println!("tmux pane: {pane}");
        }
        return Ok(());
    }
    println!("{}", serde_json::to_string_pretty(payload)?);
    Ok(())
}

async fn coding_cmd(
    config: &Config,
    transport: &transport::Transport,
    action: Option<CodingCommand>,
) -> Result<ExitCode> {
    let action = action.unwrap_or(CodingCommand::List {
        limit: 30,
        query: None,
        include_terminal: false,
        target: None,
        json: false,
    });
    let state_dir = config.state_dir()?;
    match action {
        CodingCommand::List {
            limit,
            query,
            include_terminal,
            target,
            json,
        } => {
            let (sessions, warnings) = match transport
                .request(&Request::CodingList {
                    limit: Some(limit),
                    query: query.clone(),
                    include_terminal,
                    target: target.clone(),
                })
                .await
            {
                Ok(Reply::CodingList { sessions, warnings }) => (sessions, warnings),
                Ok(other) => return unexpected(other),
                Err(e) if e.downcast_ref::<NotRunning>().is_some() => (
                    coding::discover_coding_sessions(&state_dir, limit, query.as_deref())?,
                    Vec::new(),
                ),
                Err(e) => return Err(e),
            };
            if json {
                println!(
                    "{}",
                    serde_json::to_string(&serde_json::json!({
                        "sessions": sessions,
                        "warnings": warnings,
                    }))?
                );
                return Ok(ExitCode::SUCCESS);
            }
            for w in &warnings {
                eprintln!("warning: {w}");
            }
            if sessions.is_empty() {
                println!("{}", crate::copy::shared().empty.coding_sessions);
                return Ok(ExitCode::SUCCESS);
            }
            for s in sessions {
                let live = if s.is_live { "*" } else { " " };
                let pane = s
                    .tmux_pane_id
                    .as_deref()
                    .map(|p| format!(" {p}"))
                    .unwrap_or_default();
                let proj = s
                    .project_slug
                    .as_deref()
                    .map(|p| format!(" [{p}]"))
                    .unwrap_or_default();
                let target_label = if let Some(ref name) = s.target_host_name {
                    format!(" @{name}")
                } else if !s.target_host.is_empty() && s.target_host != "local" {
                    format!(" @{}", s.target_host)
                } else {
                    String::new()
                };
                let sb_label = s
                    .sandbox_id
                    .as_deref()
                    .map(|sb| format!(" ({sb})"))
                    .unwrap_or_default();
                let status = match s.status {
                    coding::DiscoveredSessionStatus::Running => "running",
                    coding::DiscoveredSessionStatus::Idle => "idle",
                    coding::DiscoveredSessionStatus::Background => "background",
                    coding::DiscoveredSessionStatus::HandedOff => "handed_off",
                    coding::DiscoveredSessionStatus::NeedsAttention => "needs_attention",
                    coding::DiscoveredSessionStatus::Stopped => "stopped",
                    coding::DiscoveredSessionStatus::Failed => "failed",
                };
                println!(
                    "{live} {:<6} {:<15} {}{target_label}{sb_label}{pane}{proj}  {}  ({})",
                    s.cli.as_str(),
                    status,
                    s.session_id,
                    s.title,
                    s.cwd
                );
            }
            Ok(ExitCode::SUCCESS)
        }
        CodingCommand::Jump {
            tool,
            id,
            pane,
            cwd,
            bg_id,
            pos_tool,
            pos_id,
        } => {
            let cli_arg = tool.or(pos_tool);
            let target_id = id.or(pos_id).ok_or_else(|| {
                anyhow::anyhow!("provide --id <UUID> (or positional <TOOL> <ID>)")
            })?;
            let discovered = coding::discover_coding_sessions(&state_dir, 200, Some(&target_id))
                .unwrap_or_default();
            let mut session = if let Some(found) = discovered.into_iter().find(|s| {
                (cli_arg.is_none() || Some(s.cli) == cli_arg.map(CodingCliArg::into_coding_cli))
                    && (s.session_id == target_id
                        || s.bg_job_id.as_deref() == Some(target_id.as_str())
                        || s.managed.as_ref().is_some_and(|m| m.id == target_id))
            }) {
                found
            } else {
                let cli = cli_arg.map(CodingCliArg::into_coding_cli).ok_or_else(|| {
                    anyhow::anyhow!(
                        "session `{target_id}` not found in discovery; specify --tool <claude|agy>"
                    )
                })?;
                coding::DiscoveredCodingSession {
                    cli,
                    session_id: target_id.clone(),
                    title: target_id,
                    cwd: cwd
                        .as_deref()
                        .map(|p| p.to_string_lossy().into_owned())
                        .unwrap_or_default(),
                    status: if pane.is_some() {
                        coding::DiscoveredSessionStatus::Idle
                    } else if bg_id.is_some() {
                        coding::DiscoveredSessionStatus::Background
                    } else {
                        coding::DiscoveredSessionStatus::Stopped
                    },
                    is_live: pane.is_some() || bg_id.is_some(),
                    is_background_job: bg_id.is_some(),
                    bg_job_id: bg_id.clone(),
                    pid: None,
                    tmux_session_id: None,
                    tmux_session_name: None,
                    tmux_window_id: None,
                    tmux_window_name: None,
                    tmux_pane_id: pane.clone(),
                    updated_at_ms: store::unix_timestamp_ms(),
                    project_slug: None,
                    managed: None,
                    target_host: "local".to_string(),
                    target_host_name: None,
                    sandbox_id: None,
                }
            };
            if let Some(p) = pane {
                session.tmux_pane_id = Some(p);
                session.is_live = true;
            }
            if let Some(c) = cwd {
                session.cwd = c.to_string_lossy().into_owned();
            }
            if let Some(bg) = bg_id {
                session.is_background_job = true;
                session.bg_job_id = Some(bg);
            }
            let outcome = coding::jump_to_session(&session, &config.coding)?;
            println!(
                "{}{}",
                outcome.action,
                outcome
                    .tmux_pane_id
                    .as_deref()
                    .map(|p| format!(" ({p})"))
                    .unwrap_or_default()
            );
            Ok(ExitCode::SUCCESS)
        }
        CodingCommand::Start {
            cwd,
            target,
            repo,
            cli,
            project,
            title,
            model,
            turn_id,
            json,
            prompt,
        } => {
            if cwd.is_none() && repo.is_none() && project.is_none() {
                anyhow::bail!(
                    "coding start requires --cwd <PATH>, --repo <URL_OR_SLUG>, or --project <SLUG>"
                );
            }
            if let Some(ref t) = target {
                protocol::CodingTarget::parse(t)?;
            }
            let prompt_text = text_or_stdin(prompt).await?;
            if prompt_text.trim().is_empty() {
                anyhow::bail!("coding session prompt must not be empty");
            }
            let from_agent_turn = std::env::var_os("HEY_COMPUTER_AGENT_TURN")
                .is_some_and(|v| !v.is_empty() && v != "0");
            let req = Request::CodingStart {
                cli: cli.map(|c| c.as_str().to_string()),
                cwd,
                prompt: prompt_text,
                project_slug: project,
                title,
                model,
                target,
                repo,
                parent_turn_id: turn_id,
                from_agent_turn,
            };
            match transport.request(&req).await? {
                Reply::CodingResult { payload } => {
                    print_coding_payload(&payload, json)?;
                    Ok(ExitCode::SUCCESS)
                }
                other => unexpected(other),
            }
        }
        CodingCommand::Send { id, json, prompt } => {
            let prompt_text = text_or_stdin(prompt).await?;
            if prompt_text.trim().is_empty() {
                anyhow::bail!("coding turn prompt must not be empty");
            }
            match transport
                .request(&Request::CodingSend {
                    id,
                    prompt: prompt_text,
                })
                .await?
            {
                Reply::CodingResult { payload } => {
                    print_coding_payload(&payload, json)?;
                    Ok(ExitCode::SUCCESS)
                }
                other => unexpected(other),
            }
        }
        CodingCommand::Answer {
            id,
            answers_json,
            decline,
            cancel,
            json,
            text,
        } => {
            let action = if decline {
                "decline"
            } else if cancel {
                "cancel"
            } else {
                "accept"
            };
            let answers = match answers_json {
                Some(raw) => {
                    let parsed: serde_json::Value =
                        serde_json::from_str(&raw).context("parsing --answers-json as JSON")?;
                    if !parsed.is_object() {
                        anyhow::bail!(
                            "--answers-json must be a JSON object mapping question keys to answers"
                        );
                    }
                    Some(parsed)
                }
                None => None,
            };
            let joined = text.join(" ");
            let text_opt = (!joined.trim().is_empty()).then_some(joined);
            if action == "accept" && answers.is_none() && text_opt.is_none() {
                anyhow::bail!("provide answer text, --answers-json, --decline, or --cancel");
            }
            match transport
                .request(&Request::CodingAnswer {
                    id,
                    action: action.to_string(),
                    answers,
                    text: text_opt,
                })
                .await?
            {
                Reply::CodingResult { payload } => {
                    print_coding_payload(&payload, json)?;
                    Ok(ExitCode::SUCCESS)
                }
                other => unexpected(other),
            }
        }
        CodingCommand::Status { id, json } => {
            match transport
                .request(&Request::CodingStatus { id: id.clone() })
                .await
            {
                Ok(Reply::CodingResult { payload }) => {
                    print_coding_payload(&payload, json)?;
                    Ok(ExitCode::SUCCESS)
                }
                Ok(other) => unexpected(other),
                Err(e) if e.downcast_ref::<NotRunning>().is_some() => {
                    let payload = if let Some(target_id) = id.as_deref() {
                        let Some(record) = store::get_coding_session(&state_dir, target_id)? else {
                            eprintln!("hey-computer: coding session `{target_id}` not found");
                            return Ok(ExitCode::FAILURE);
                        };
                        serde_json::to_value(coding::CodingSessionView {
                            record,
                            driver_attached: false,
                        })?
                    } else {
                        let rows = store::list_coding_sessions(&state_dir, None, true)?;
                        let views: Vec<coding::CodingSessionView> = rows
                            .into_iter()
                            .map(|record| coding::CodingSessionView {
                                record,
                                driver_attached: false,
                            })
                            .collect();
                        serde_json::to_value(views)?
                    };
                    print_coding_payload(&payload, json)?;
                    Ok(ExitCode::SUCCESS)
                }
                Err(e) => Err(e),
            }
        }
        CodingCommand::Wait {
            ids,
            poll_secs,
            json,
        } => {
            match transport
                .request(&Request::CodingWait {
                    ids: ids.clone(),
                    timeout_ms: None,
                    caller_turn_id: None,
                })
                .await
            {
                Ok(Reply::CodingResult { payload }) => {
                    let matched: Vec<serde_json::Value> = payload
                        .get("sessions")
                        .and_then(|v| v.as_array())
                        .or_else(|| payload.as_array())
                        .cloned()
                        .unwrap_or_default();
                    if json {
                        println!("{}", serde_json::to_string(&matched)?);
                    } else {
                        for item in &matched {
                            print_coding_payload(item, false)?;
                        }
                    }
                    return Ok(ExitCode::SUCCESS);
                }
                Ok(Reply::Error { message }) => {
                    eprintln!("hey-computer: {message}");
                    return Ok(ExitCode::FAILURE);
                }
                Ok(other) => return unexpected(other),
                Err(e) if e.downcast_ref::<NotRunning>().is_some() => {}
                Err(e) => return Err(e),
            }

            let interval = if poll_secs.is_finite() {
                poll_secs.clamp(0.2, 30.0)
            } else {
                2.0
            };
            let interval = std::time::Duration::from_secs_f64(interval);
            loop {
                let rows = store::list_coding_sessions(&state_dir, None, true)?;
                let items: Vec<serde_json::Value> = rows
                    .into_iter()
                    .map(|record| {
                        serde_json::to_value(coding::CodingSessionView {
                            record,
                            driver_attached: false,
                        })
                    })
                    .collect::<std::result::Result<Vec<_>, _>>()?;

                let mut matched = Vec::with_capacity(ids.len());
                let mut missing = Vec::new();
                for target_id in &ids {
                    if let Some(item) = items
                        .iter()
                        .find(|v| v.get("id").and_then(|s| s.as_str()) == Some(target_id.as_str()))
                    {
                        matched.push(item.clone());
                    } else {
                        missing.push(target_id.as_str());
                    }
                }
                if !missing.is_empty() {
                    eprintln!(
                        "hey-computer: coding session(s) not found: {}",
                        missing.join(", ")
                    );
                    return Ok(ExitCode::FAILURE);
                }

                let still_running = matched.iter().any(|item| {
                    matches!(
                        item.get("status").and_then(|s| s.as_str()),
                        Some("spawning" | "running")
                    )
                });
                if !still_running {
                    if json {
                        println!("{}", serde_json::to_string(&matched)?);
                    } else {
                        for item in &matched {
                            print_coding_payload(item, false)?;
                        }
                    }
                    return Ok(ExitCode::SUCCESS);
                }

                tokio::time::sleep(interval).await;
            }
        }
        CodingCommand::Takeover { id, json } => {
            match transport.request(&Request::CodingTakeover { id }).await? {
                Reply::CodingResult { payload } => {
                    print_coding_payload(&payload, json)?;
                    Ok(ExitCode::SUCCESS)
                }
                other => unexpected(other),
            }
        }
        CodingCommand::Attach { id } => coding_attach_cmd(config, transport, &id).await,
        CodingCommand::Handback {
            id,
            pane,
            prompt_flag,
            json,
            prompt,
        } => {
            let final_prompt = prompt_flag
                .filter(|s| !s.trim().is_empty())
                .or_else(|| (!prompt.is_empty()).then(|| prompt.join(" ")));
            let is_remote_or_node = transport.is_remote() || config.is_remote_mode();
            if is_remote_or_node {
                let session_id = resolve_handback_id_without_db(id.as_deref(), pane.as_deref())?;
                match transport
                    .request(&Request::CodingHandback {
                        id: session_id,
                        prompt: final_prompt,
                    })
                    .await?
                {
                    Reply::CodingResult { payload } => {
                        print_coding_payload(&payload, json)?;
                        Ok(ExitCode::SUCCESS)
                    }
                    other => unexpected(other),
                }
            } else {
                let local_socket = transport
                    .local_socket()
                    .ok_or_else(|| anyhow::anyhow!("local socket unavailable for handback"))?;
                let payload = coding::handback_pane(
                    &state_dir,
                    local_socket,
                    pane.as_deref(),
                    id.as_deref(),
                    final_prompt,
                )
                .await?;
                print_coding_payload(&payload, json)?;
                Ok(ExitCode::SUCCESS)
            }
        }
        CodingCommand::Stop { id, json } => {
            match transport.request(&Request::CodingStop { id }).await? {
                Reply::CodingResult { payload } => {
                    print_coding_payload(&payload, json)?;
                    Ok(ExitCode::SUCCESS)
                }
                other => unexpected(other),
            }
        }
        CodingCommand::Output {
            id,
            tail,
            path,
            json,
        } => {
            match transport
                .request(&Request::CodingOutput {
                    id: id.clone(),
                    tail,
                })
                .await
            {
                Ok(Reply::CodingOutput {
                    text,
                    last_output_path,
                    truncated,
                }) => {
                    if json {
                        println!(
                            "{}",
                            serde_json::to_string(&serde_json::json!({
                                "id": id,
                                "text": text,
                                "last_output_path": last_output_path,
                                "truncated": truncated,
                            }))?
                        );
                    } else if path {
                        if let Some(p) = last_output_path {
                            println!("{p}");
                        } else {
                            anyhow::bail!(
                                "coding session `{id}` output is served remotely without a local artifact path"
                            );
                        }
                    } else if !text.is_empty() {
                        println!("{text}");
                    }
                    Ok(ExitCode::SUCCESS)
                }
                Ok(other) => unexpected(other),
                Err(e) if e.downcast_ref::<NotRunning>().is_some() => {
                    let output = coding::read_coding_output_artifact(&state_dir, &id, tail)?;
                    if json {
                        println!("{}", serde_json::to_string(&output)?);
                    } else if path {
                        println!("{}", output.last_output_path);
                    } else if !output.text.is_empty() {
                        println!("{}", output.text);
                    }
                    Ok(ExitCode::SUCCESS)
                }
                Err(e) => Err(e),
            }
        }
    }
}

fn resolve_handback_id_without_db(
    explicit_id: Option<&str>,
    pane_id: Option<&str>,
) -> Result<String> {
    if let Some(id) = explicit_id.map(str::trim).filter(|s| !s.is_empty()) {
        return Ok(id.to_string());
    }
    if let Some(pane) = pane_id.map(str::trim).filter(|s| !s.is_empty()) {
        let mut cmd = std::process::Command::new("tmux");
        if let Some(tmpdir) = coding::resolve_tmux_tmpdir() {
            cmd.env("TMUX_TMPDIR", tmpdir);
        }
        if let Ok(output) = cmd
            .args(["display-message", "-p", "-t", pane, "#{@hc_session_id}"])
            .stdin(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .output()
            && output.status.success()
        {
            let tag = String::from_utf8_lossy(&output.stdout).trim().to_string();
            if !tag.is_empty() {
                return Ok(tag);
            }
        }
    }
    if let Ok(env_id) = std::env::var("HC_SESSION_ID")
        && !env_id.trim().is_empty()
    {
        return Ok(env_id.trim().to_string());
    }
    anyhow::bail!(
        "could not resolve managed coding session id (pass --id, --pane, or run inside a managed tmux pane)"
    )
}

struct TermiosGuard {
    fd: libc::c_int,
    original: libc::termios,
}

impl TermiosGuard {
    fn enter_raw(fd: libc::c_int) -> Result<Option<Self>> {
        // SAFETY: `isatty` inspects an integer fd without dereferencing memory.
        if unsafe { libc::isatty(fd) } != 1 {
            return Ok(None);
        }
        // SAFETY: zeroed `termios` immediately populated by `tcgetattr`.
        let mut original: libc::termios = unsafe { std::mem::zeroed() };
        if unsafe { libc::tcgetattr(fd, &mut original) } != 0 {
            return Err(std::io::Error::last_os_error()).context("tcgetattr failed");
        }
        let mut raw = original;
        // SAFETY: `cfmakeraw` mutates only the local `termios` copy.
        unsafe { libc::cfmakeraw(&mut raw) };
        if unsafe { libc::tcsetattr(fd, libc::TCSANOW, &raw) } != 0 {
            return Err(std::io::Error::last_os_error()).context("tcsetattr(raw) failed");
        }
        Ok(Some(Self { fd, original }))
    }
}

impl Drop for TermiosGuard {
    fn drop(&mut self) {
        // SAFETY: restores the original `termios` captured from the same fd.
        unsafe {
            let _ = libc::tcsetattr(self.fd, libc::TCSANOW, &self.original);
        }
    }
}

fn current_terminal_size() -> (u16, u16) {
    // SAFETY: zeroed `winsize` populated by `ioctl(TIOCGWINSZ)`.
    let mut ws: libc::winsize = unsafe { std::mem::zeroed() };
    for fd in [libc::STDOUT_FILENO, libc::STDIN_FILENO] {
        // SAFETY: `TIOCGWINSZ` writes into `&mut ws` for a valid TTY fd.
        if unsafe { libc::ioctl(fd, libc::TIOCGWINSZ as _, &mut ws) } == 0
            && ws.ws_col > 0
            && ws.ws_row > 0
        {
            return coding::pty::clamp_pty_size(ws.ws_col, ws.ws_row);
        }
    }
    (80, 24)
}

async fn coding_attach_cmd(
    config: &Config,
    transport: &transport::Transport,
    session_id: &str,
) -> Result<ExitCode> {
    use futures_util::{SinkExt, StreamExt};
    use tokio::io::AsyncWriteExt;
    use tokio_tungstenite::Connector;
    use tokio_tungstenite::tungstenite::Message as WsMessage;
    use tokio_tungstenite::tungstenite::client::IntoClientRequest;

    coding::validate_managed_session_id(session_id)?;
    let remote = match transport {
        transport::Transport::Remote(r) => std::sync::Arc::clone(r),
        transport::Transport::LocalSocket(_) | transport::Transport::NodeProxySocket(_) => {
            std::sync::Arc::new(transport::RemoteClient::from_config(config).context(
                "coding attach requires [client].api_url (or HEY_COMPUTER_API_URL) and enrolled mTLS credentials",
            )?)
        }
    };

    let (init_cols, init_rows) = current_terminal_size();
    let url = remote.coding_pty_ws_url(session_id, init_cols, init_rows)?;
    let ws_req = url
        .as_str()
        .into_client_request()
        .with_context(|| format!("building PTY WebSocket request for {url}"))?;
    let (ws, _) = tokio_tungstenite::connect_async_tls_with_config(
        ws_req,
        None,
        false,
        Some(Connector::Rustls(remote.tls_config())),
    )
    .await
    .with_context(|| format!("connecting to coding PTY endpoint {url}"))?;

    let _raw_guard = TermiosGuard::enter_raw(libc::STDIN_FILENO)?;
    let mut sigwinch =
        tokio::signal::unix::signal(tokio::signal::unix::SignalKind::window_change())
            .context("installing SIGWINCH handler")?;
    let mut sigterm = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        .context("installing SIGTERM handler")?;

    let (mut ws_tx, mut ws_rx) = ws.split();
    let mut stdin = tokio::io::stdin();
    let mut stdout = tokio::io::stdout();
    let mut in_buf = vec![0u8; 16 * 1024];
    let mut exit_code = ExitCode::SUCCESS;

    loop {
        tokio::select! {
            _ = sigterm.recv() => {
                let _ = ws_tx.send(WsMessage::Close(None)).await;
                exit_code = ExitCode::from(143);
                break;
            }
            _ = sigwinch.recv() => {
                let (cols, rows) = current_terminal_size();
                let ctrl = serde_json::json!({
                    "op": "resize",
                    "cols": cols,
                    "rows": rows,
                })
                .to_string();
                if ws_tx.send(WsMessage::Text(ctrl.into())).await.is_err() {
                    break;
                }
            }
            read_res = stdin.read(&mut in_buf) => {
                match read_res {
                    Ok(0) => {
                        let _ = ws_tx.send(WsMessage::Close(None)).await;
                        break;
                    }
                    Ok(n) => {
                        if ws_tx
                            .send(WsMessage::Binary(in_buf[..n].to_vec().into()))
                            .await
                            .is_err()
                        {
                            break;
                        }
                    }
                    Err(_) => break,
                }
            }
            maybe_msg = ws_rx.next() => {
                let Some(msg_res) = maybe_msg else {
                    break;
                };
                match msg_res {
                    Ok(WsMessage::Binary(data)) => {
                        if stdout.write_all(&data).await.is_err() || stdout.flush().await.is_err() {
                            break;
                        }
                    }
                    Ok(WsMessage::Text(text)) => {
                        if let Ok(val) = serde_json::from_str::<serde_json::Value>(&text) {
                            match val.get("op").and_then(serde_json::Value::as_str) {
                                Some("exit") => {
                                    let code = val
                                        .get("code")
                                        .and_then(serde_json::Value::as_i64)
                                        .unwrap_or(0);
                                    exit_code = if code == 0 {
                                        ExitCode::SUCCESS
                                    } else {
                                        ExitCode::from(u8::try_from(code).unwrap_or(1))
                                    };
                                    break;
                                }
                                Some("error") => {
                                    drop(_raw_guard);
                                    let msg = val
                                        .get("message")
                                        .and_then(serde_json::Value::as_str)
                                        .unwrap_or("PTY error");
                                    eprintln!("hey-computer: {msg}");
                                    return Ok(ExitCode::FAILURE);
                                }
                                _ => {}
                            }
                        }
                    }
                    Ok(WsMessage::Ping(payload)) => {
                        if ws_tx.send(WsMessage::Pong(payload)).await.is_err() {
                            break;
                        }
                    }
                    Ok(WsMessage::Close(_)) | Err(_) => break,
                    Ok(WsMessage::Pong(_) | WsMessage::Frame(_)) => {}
                }
            }
        }
    }

    Ok(exit_code)
}

/// Refuse a request the daemon would refuse, before connecting: its line,
/// once encoded (escaping makes it longer than the text), must fit.
pub(crate) fn request_size(request: &Request) -> Result<()> {
    let line = protocol::encode(request);
    if line.len() + 1 > MAX_REQUEST_LINE {
        anyhow::bail!(
            "the request is {} bytes, more than the {MAX_REQUEST_LINE} the daemon takes",
            line.len()
        );
    }
    if let Request::Ask { text, .. } = request {
        let encoded_text_len = serde_json::to_string(text)
            .map(|s| s.len())
            .unwrap_or(text.len());
        if encoded_text_len > MAX_PROMPT_TEXT_BYTES {
            anyhow::bail!(
                "the request text is {encoded_text_len} bytes, more than the {MAX_PROMPT_TEXT_BYTES} the daemon takes"
            );
        }
    }
    Ok(())
}

/// The words joined with spaces, or all of stdin when there are none. Stdin
/// is read only as far as a request can go.
async fn text_or_stdin(words: Vec<String>) -> Result<String> {
    if !words.is_empty() {
        return Ok(words.join(" "));
    }
    let mut bytes = Vec::new();
    tokio::io::stdin()
        .take(MAX_PROMPT_TEXT_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .await
        .context("reading the request from stdin")?;
    if bytes.len() > MAX_PROMPT_TEXT_BYTES {
        anyhow::bail!(
            "the request on stdin is longer than the {MAX_PROMPT_TEXT_BYTES} bytes the daemon takes"
        );
    }
    String::from_utf8(bytes).context("the request on stdin is not UTF-8")
}

async fn enroll_cmd(
    config: &Config,
    url: Option<String>,
    token: String,
    cert_dir: Option<PathBuf>,
    ca_cert: Option<PathBuf>,
    platform: Option<String>,
    json: bool,
) -> Result<ExitCode> {
    let dashboard_url = url
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
        .unwrap_or_else(|| config.client.dashboard_url.trim().to_string());
    if dashboard_url.is_empty() {
        anyhow::bail!("provide --url or configure [client].dashboard_url");
    }
    let state_dir = config.state_dir()?;
    let target_dir = cert_dir.unwrap_or_else(|| config.client.effective_cert_dir(&state_dir));
    let extra_ca = ca_cert.or_else(|| config.client.server_ca_cert.clone());
    let plat = platform
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(std::env::consts::OS);
    let creds = transport::enroll_device(
        &dashboard_url,
        &token,
        plat,
        &target_dir,
        extra_ca.as_deref(),
    )
    .await?;
    if json {
        println!("{}", serde_json::to_string(&creds)?);
    } else {
        println!("Enrolled device: {}", creds.device_id);
        println!("Cert dir:        {}", target_dir.display());
        println!("CA fingerprint:  {}", creds.ca_fingerprint);
        println!("Expires (ms):    {}", creds.expires_at_ms);
    }
    Ok(ExitCode::SUCCESS)
}

async fn renew_cert_cmd(
    config: &Config,
    api_url: Option<String>,
    cert_dir: Option<PathBuf>,
    ca_cert: Option<PathBuf>,
    json: bool,
) -> Result<ExitCode> {
    let effective_url = api_url
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
        .unwrap_or_else(|| config.client.api_url.trim().to_string());
    if effective_url.is_empty() {
        anyhow::bail!("provide --api-url or configure [client].api_url");
    }
    let state_dir = config.state_dir()?;
    let target_dir = cert_dir.unwrap_or_else(|| config.client.effective_cert_dir(&state_dir));
    let extra_ca = ca_cert.or_else(|| config.client.server_ca_cert.clone());
    let client = transport::RemoteClient::new(&effective_url, &target_dir, extra_ca.as_deref())?;
    let creds = client.renew_cert().await?;
    if json {
        println!("{}", serde_json::to_string(&creds)?);
    } else {
        println!("Renewed device:  {}", creds.device_id);
        println!("Cert dir:        {}", target_dir.display());
        println!("Expires (ms):    {}", creds.expires_at_ms);
    }
    Ok(ExitCode::SUCCESS)
}

async fn server_cmd(transport: &transport::Transport, cmd: ServerCmd) -> Result<ExitCode> {
    match cmd {
        ServerCmd::EnrollToken {
            name,
            role,
            capabilities,
            ttl,
            json,
        } => {
            let reply = transport
                .request(&Request::DeviceCreateEnrollToken {
                    name,
                    role: role.into_role(),
                    capabilities,
                    ttl_secs: ttl,
                })
                .await?;
            match reply {
                Reply::EnrollToken {
                    token,
                    device_name,
                    role,
                    expires_at_ms,
                    ca_fingerprint,
                } => {
                    if json {
                        println!(
                            "{}",
                            serde_json::to_string(&serde_json::json!({
                                "token": token,
                                "device_name": device_name,
                                "role": role,
                                "expires_at_ms": expires_at_ms,
                                "ca_fingerprint": ca_fingerprint,
                            }))?
                        );
                    } else {
                        println!("Device:         {device_name} ({})", role.as_str());
                        println!("Token:          {token}");
                        println!("Expires (ms):   {expires_at_ms}");
                        println!("CA Fingerprint: {ca_fingerprint}");
                    }
                    Ok(ExitCode::SUCCESS)
                }
                other => unexpected(other),
            }
        }
        ServerCmd::BootstrapPasskey { label, ttl, json } => {
            let reply = transport
                .request(&Request::PasskeyBootstrapCreate {
                    label,
                    ttl_secs: ttl,
                })
                .await?;
            match reply {
                Reply::PasskeyBootstrap {
                    token,
                    label,
                    expires_at_ms,
                } => {
                    if json {
                        println!(
                            "{}",
                            serde_json::to_string(&serde_json::json!({
                                "token": token,
                                "label": label,
                                "expires_at_ms": expires_at_ms,
                            }))?
                        );
                    } else {
                        println!("Label:        {label}");
                        println!("Token:        {token}");
                        println!("Expires (ms): {expires_at_ms}");
                    }
                    Ok(ExitCode::SUCCESS)
                }
                other => unexpected(other),
            }
        }
        ServerCmd::Devices { json } => match transport.request(&Request::DeviceList).await? {
            Reply::DeviceList { devices } => {
                if json {
                    println!("{}", serde_json::to_string(&devices)?);
                } else if devices.is_empty() {
                    println!("No enrolled devices");
                } else {
                    for d in devices {
                        let status = if d.revoked_at.is_some() {
                            "revoked"
                        } else if d.online {
                            "online"
                        } else {
                            "offline"
                        };
                        println!("{}  {}  {}  {}", d.id, d.name, d.role.as_str(), status);
                    }
                }
                Ok(ExitCode::SUCCESS)
            }
            other => unexpected(other),
        },
        ServerCmd::Revoke { id } => match transport.request(&Request::DeviceRevoke { id }).await? {
            Reply::DeviceRevoked { id, revoked } => {
                if revoked {
                    println!("Revoked {id}");
                    Ok(ExitCode::SUCCESS)
                } else {
                    anyhow::bail!("device `{id}` not found or already revoked");
                }
            }
            other => unexpected(other),
        },
        ServerCmd::Audit { limit, json } => {
            match transport
                .request(&Request::AuditList { limit: Some(limit) })
                .await?
            {
                Reply::AuditList { events } => {
                    if json {
                        println!("{}", serde_json::to_string(&events)?);
                    } else if events.is_empty() {
                        println!("No audit events");
                    } else {
                        for e in events {
                            println!(
                                "#{}  {}  {}  {}  {}  {}",
                                e.id,
                                e.created_at,
                                e.actor,
                                e.outcome.as_str(),
                                e.event_type,
                                e.summary
                            );
                        }
                    }
                    Ok(ExitCode::SUCCESS)
                }
                other => unexpected(other),
            }
        }
        ServerCmd::CaInfo { json } => match transport.request(&Request::ServerCaInfo).await? {
            Reply::ServerCaInfo {
                ca_cert_pem,
                ca_fingerprint,
            } => {
                if json {
                    println!(
                        "{}",
                        serde_json::to_string(&serde_json::json!({
                            "ca_cert_pem": ca_cert_pem,
                            "ca_fingerprint": ca_fingerprint,
                        }))?
                    );
                } else {
                    println!("CA Fingerprint: {ca_fingerprint}");
                    print!("{ca_cert_pem}");
                }
                Ok(ExitCode::SUCCESS)
            }
            other => unexpected(other),
        },
        ServerCmd::InitPki { .. } => unreachable!("handled before transport resolution"),
    }
}

fn export_public_ca_cert(ca_cert_pem: &str, dest: &Path) -> Result<()> {
    use std::io::Write;
    use std::sync::atomic::{AtomicU64, Ordering};

    static EXPORT_SEQ: AtomicU64 = AtomicU64::new(0);

    if !ca_cert_pem.contains("-----BEGIN CERTIFICATE-----") || ca_cert_pem.contains("PRIVATE KEY") {
        anyhow::bail!("refusing to export non-certificate PEM payload");
    }
    if dest.as_os_str().is_empty() {
        anyhow::bail!("--export-ca path must not be empty");
    }
    if let Ok(meta) = std::fs::symlink_metadata(dest) {
        if meta.file_type().is_symlink() {
            anyhow::bail!(
                "refusing to export CA cert through symlink {}",
                dest.display()
            );
        }
        if !meta.file_type().is_file() {
            anyhow::bail!(
                "refusing to export CA cert over non-file {}",
                dest.display()
            );
        }
    }
    let parent = dest
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    if let Ok(meta) = std::fs::symlink_metadata(parent) {
        if meta.file_type().is_symlink() {
            anyhow::bail!(
                "refusing to export CA cert into symlink parent {}",
                parent.display()
            );
        }
    } else {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("creating export directory {}", parent.display()))?;
    }

    let file_name = dest
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("ca.crt");
    let seq = EXPORT_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp = parent.join(format!(".{file_name}.{}.{seq}.tmp", std::process::id()));
    let write_res = (|| -> Result<()> {
        let mut f = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o644)
            .open(&tmp)
            .with_context(|| format!("creating temp CA export {}", tmp.display()))?;
        f.write_all(ca_cert_pem.as_bytes())
            .with_context(|| format!("writing temp CA export {}", tmp.display()))?;
        f.sync_all()
            .with_context(|| format!("syncing temp CA export {}", tmp.display()))?;
        // Override restrictive service UMask (e.g. 0077) so Nginx can read the
        // exported public CA cert without accessing private `ca.key`.
        f.set_permissions(Permissions::from_mode(0o644))
            .with_context(|| format!("setting 0644 permissions on {}", tmp.display()))?;
        Ok(())
    })();
    if let Err(e) = write_res {
        let _ = std::fs::remove_file(&tmp);
        return Err(e);
    }
    if let Err(e) = std::fs::rename(&tmp, dest) {
        let _ = std::fs::remove_file(&tmp);
        return Err(e).with_context(|| format!("atomically replacing {}", dest.display()));
    }
    Ok(())
}

fn server_init_pki_cmd(config: &Config, export_ca: Option<&Path>) -> Result<ExitCode> {
    let state_dir = config.state_dir()?;
    let pki_dir = config.server.effective_pki_dir(&state_dir);
    let ca = crate::server::ca::PrivateCa::load_or_init(&pki_dir)
        .with_context(|| format!("initializing private CA in {}", pki_dir.display()))?;
    if let Some(dest) = export_ca {
        export_public_ca_cert(ca.ca_cert_pem(), dest)?;
    }
    println!("CA Fingerprint: {}", ca.ca_fingerprint());
    Ok(ExitCode::SUCCESS)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cli_parses_every_subcommand() {
        for args in [
            vec!["hey-computer", "daemon"],
            vec!["hey-computer", "ask", "what", "time", "is", "it"],
            vec!["hey-computer", "ask", "--print", "--new", "--", "-5 plus 3"],
            vec!["hey-computer", "ask", "--reply-to", "42", "follow", "up"],
            vec!["hey-computer", "ask", "-p", "deep", "derive", "this"],
            vec![
                "hey-computer",
                "ask",
                "-f",
                "a.txt",
                "-i",
                "b.png",
                "explain",
            ],
            vec!["hey-computer", "ask", "--image", "shot.png"],
            vec![
                "hey-computer",
                "ask",
                "--print-id",
                "--suppress-token",
                "HEARTBEAT_OK",
                "check",
            ],
            vec![
                "hey-computer",
                "ask",
                "--reply-to",
                "42",
                "--interrupt",
                "steer",
            ],
            vec!["hey-computer", "ask", "--reply-to", "42", "-I", "steer"],
            vec!["hey-computer", "ask", "--profile", "default", "hi"],
            vec!["hey-computer", "ask", "--print"],
            vec![
                "hey-computer",
                "ask",
                "--project",
                "alpha",
                "--caller",
                "claude",
                "--cwd",
                "/tmp",
                "--json",
                "status",
            ],
            vec!["hey-computer", "view", "--project", "alpha"],
            vec!["hey-computer", "view", "--projects"],
            vec![
                "hey-computer",
                "history",
                "--project",
                "alpha",
                "--include-hidden",
            ],
            vec!["hey-computer", "recall", "--project", "alpha", "notes"],
            vec![
                "hey-computer",
                "tasks",
                "list",
                "--project",
                "alpha",
                "--include-hidden",
            ],
            vec!["hey-computer", "distill", "--project", "alpha", "--print"],
            vec!["hey-computer", "projects"],
            vec!["hey-computer", "projects", "list", "--all", "--json"],
            vec!["hey-computer", "projects", "show", "alpha", "--json"],
            vec![
                "hey-computer",
                "projects",
                "create",
                "Alpha",
                "--slug",
                "alpha",
                "--status",
                "planning",
                "--work",
                "--linear",
                "LIN-1",
                "--repo",
                "org/alpha",
                "--path",
                "/tmp/alpha",
                "--tag",
                "rust",
                "--cli",
                "claude",
                "--json",
            ],
            vec![
                "hey-computer",
                "projects",
                "set",
                "alpha",
                "--status",
                "done",
                "--pin",
                "toggle",
                "--cli",
                "agy",
                "--workflow",
                "run cargo test",
                "--add-routing-tag",
                "backend",
                "--json",
            ],
            vec![
                "hey-computer",
                "projects",
                "set",
                "alpha",
                "--pinned",
                "true",
            ],
            vec![
                "hey-computer",
                "projects",
                "switch",
                "alpha",
                "--conversation-id",
                "7",
                "--json",
            ],
            vec!["hey-computer", "projects", "rename", "alpha", "beta"],
            vec![
                "hey-computer",
                "projects",
                "memory",
                "show",
                "alpha",
                "--json",
            ],
            vec![
                "hey-computer",
                "projects",
                "memory",
                "set",
                "alpha",
                "--file",
                "/tmp/mem.md",
            ],
            vec![
                "hey-computer",
                "projects",
                "memory",
                "add",
                "alpha",
                "--section",
                "Notes",
                "uses",
                "rust",
            ],
            vec![
                "hey-computer",
                "projects",
                "memory",
                "append",
                "alpha",
                "entry",
            ],
            vec!["hey-computer", "projects", "doctor", "--json"],
            vec!["hey-computer", "coding"],
            vec![
                "hey-computer",
                "coding",
                "list",
                "--limit",
                "10",
                "--query",
                "foo",
                "--json",
            ],
            vec![
                "hey-computer",
                "coding",
                "jump",
                "--tool",
                "claude",
                "--id",
                "1234",
                "--pane",
                "%1",
                "--cwd",
                "/tmp",
                "--bg-id",
                "abcd",
            ],
            vec!["hey-computer", "coding", "jump", "agy", "1234"],
            vec![
                "hey-computer",
                "coding",
                "start",
                "--cwd",
                "/tmp",
                "--cli",
                "claude",
                "--project",
                "alpha",
                "--title",
                "fix",
                "--model",
                "sonnet",
                "fix",
                "tests",
            ],
            vec!["hey-computer", "coding", "send", "s1", "keep", "going"],
            vec!["hey-computer", "coding", "status", "--json"],
            vec!["hey-computer", "coding", "status", "s1", "--json"],
            vec![
                "hey-computer",
                "coding",
                "wait",
                "s1",
                "s2",
                "--poll-secs",
                "1.5",
                "--json",
            ],
            vec!["hey-computer", "coding", "takeover", "s1"],
            vec![
                "hey-computer",
                "coding",
                "handback",
                "--id",
                "s1",
                "--pane",
                "%1",
                "continue",
            ],
            vec![
                "hey-computer",
                "coding",
                "handback",
                "--id",
                "s1",
                "--prompt",
                "continue",
            ],
            vec!["hey-computer", "coding", "stop", "s1"],
            vec!["hey-computer", "--socket", "/tmp/s", "cancel"],
            vec!["hey-computer", "cancel", "7"],
            vec!["hey-computer", "cancel", "--id", "7"],
            vec!["hey-computer", "tasks"],
            vec![
                "hey-computer",
                "tasks",
                "list",
                "--lane",
                "all",
                "--all",
                "--json",
            ],
            vec!["hey-computer", "tasks", "list", "--lane", "thread"],
            vec!["hey-computer", "tasks", "list", "--lane", "automated"],
            vec!["hey-computer", "tasks", "list", "--lane", "caller"],
            vec!["hey-computer", "tasks", "list", "--lane", "restricted"],
            vec!["hey-computer", "tasks", "show", "3", "--json"],
            vec!["hey-computer", "tasks", "open", "3"],
            vec!["hey-computer", "tasks", "copy", "3"],
            vec!["hey-computer", "tasks", "cancel", "3"],
            vec!["hey-computer", "schedule", "edit", "foo", "--no-agent"],
            vec![
                "hey-computer",
                "schedule",
                "edit",
                "foo",
                "--no-agent=false",
            ],
            vec!["hey-computer", "recall"],
            vec!["hey-computer", "history"],
            vec![
                "hey-computer",
                "history",
                "--limit",
                "60",
                "--lane",
                "all",
                "--include-failed",
                "--json",
            ],
            vec![
                "hey-computer",
                "history",
                "--no-threads",
                "--since",
                "7d",
                "nixos",
            ],
            vec![
                "hey-computer",
                "recall",
                "--on",
                "yesterday",
                "--user-only",
                "coffee",
            ],
            vec!["hey-computer", "recall", "--id", "42"],
            vec!["hey-computer", "recall", "--thread", "42", "--plain"],
            vec!["hey-computer", "schedule", "open"],
            vec!["hey-computer", "schedule", "open", "morning-digest", "-d"],
            vec!["hey-computer", "schedule", "view", "morning-digest"],
            vec!["hey-computer", "view", "42", "--detach"],
            vec!["hey-computer", "view", "#42", "--foreground"],
            vec!["hey-computer", "view", "--schedule", "morning-digest"],
            vec!["hey-computer", "view", "--schedules"],
            vec!["hey-computer", "view", "--history"],
            vec!["hey-computer", "view", "--recall", "nixos"],
            vec!["hey-computer", "view", "--memory"],
            vec!["hey-computer", "memory"],
            vec!["hey-computer", "memory", "--json"],
            vec!["hey-computer", "memory", "show", "--json"],
            vec!["hey-computer", "memory", "path"],
            vec![
                "hey-computer",
                "memory",
                "add",
                "-s",
                "People",
                "Alice prefers tea",
            ],
            vec!["hey-computer", "memory", "add", "--stdin"],
            vec!["hey-computer", "memory", "edit"],
            vec!["hey-computer", "memory", "reload"],
            vec![
                "hey-computer",
                "recall",
                "--since",
                "7d",
                "--limit",
                "3",
                "nixos",
                "rebuild",
            ],
            vec![
                "hey-computer",
                "recall",
                "--lane",
                "restricted",
                "--json",
                "--any",
                "--full",
                "foo",
            ],
            vec!["hey-computer", "distill"],
            vec![
                "hey-computer",
                "distill",
                "--since",
                "14d",
                "--limit",
                "80",
                "--profile",
                "deep",
                "--print",
            ],
            vec!["hey-computer", "distill", "-d"],
            vec!["hey-computer", "distill", "--json"],
            vec!["hey-computer", "speak"],
            vec!["hey-computer", "speak", "--json"],
            vec!["hey-computer", "speak", "on"],
            vec!["hey-computer", "speak", "off"],
            vec!["hey-computer", "speak", "toggle", "--json"],
            vec!["hey-computer", "speak", "stop"],
            vec!["hey-computer", "speak", "status", "--json"],
            vec!["hey-computer", "view"],
            vec!["hey-computer", "view", "/tmp/answer.md"],
            vec![
                "hey-computer",
                "view",
                "--turn-id",
                "42",
                "--focus-composer",
                "/tmp/answer.md",
            ],
            vec!["hey-computer", "mcp-ui"],
            vec!["hey-computer", "mcp-threads"],
            vec!["hey-computer", "mcp-hosts"],
            vec!["hey-computer", "status", "--json"],
            vec!["hey-computer", "last"],
            vec!["hey-computer", "last", "--lane", "all", "--json"],
            vec!["hey-computer", "last", "--lane", "restricted"],
            vec!["hey-computer", "last", "--copy"],
            vec!["hey-computer", "last", "--open"],
            vec!["hey-computer", "debug", "config"],
            vec!["hey-computer", "debug", "context"],
            vec!["hey-computer", "debug", "classify", "# heading"],
            vec!["hey-computer", "debug", "prompt", "hi"],
            vec![
                "hey-computer",
                "debug",
                "mock-agent",
                "s.json",
                "--log",
                "l",
            ],
        ] {
            Cli::try_parse_from(&args).unwrap_or_else(|e| panic!("{args:?}: {e}"));
        }
    }

    #[test]
    fn ask_keeps_words_after_the_separator_verbatim() {
        let cli = Cli::try_parse_from(["hey-computer", "ask", "--", "--new", "idea"]).unwrap();
        match cli.command {
            Command::Ask { new, text, .. } => {
                assert!(!new);
                assert_eq!(text, ["--new", "idea"]);
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn ask_rejects_reply_to_with_new_and_distill_rejects_conflicting_modes() {
        assert!(
            Cli::try_parse_from(["hey-computer", "ask", "--new", "--reply-to", "7", "hi"]).is_err()
        );
        assert!(Cli::try_parse_from(["hey-computer", "ask", "--interrupt", "hi"]).is_err());
        // Removed legacy flags (`-b` / `--foreground`) are no longer options on `ask`,
        // so `trailing_var_arg` treats them as literal prompt words.
        match Cli::try_parse_from(["hey-computer", "ask", "-b", "--print", "hi"])
            .unwrap()
            .command
        {
            Command::Ask { print, text, .. } => {
                assert!(!print);
                assert_eq!(text, ["-b", "--print", "hi"]);
            }
            other => panic!("{other:?}"),
        }
        assert!(Cli::try_parse_from(["hey-computer", "cancel", "7", "--id", "8"]).is_err());
        assert!(Cli::try_parse_from(["hey-computer", "distill", "-d", "--print"]).is_err());
        assert!(Cli::try_parse_from(["hey-computer", "distill", "-d", "--json"]).is_err());
        assert!(Cli::try_parse_from(["hey-computer", "distill", "--print", "--json"]).is_err());
    }

    #[test]
    fn last_rejects_copy_and_open_together() {
        assert!(Cli::try_parse_from(["hey-computer", "last", "--copy", "--open"]).is_err());
    }

    #[test]
    fn lane_filter_maps_all_schema_v7_lanes() {
        assert_eq!(LaneFilter::Thread.into_lane(), Some(store::Lane::Thread));
        assert_eq!(
            LaneFilter::Automated.into_lane(),
            Some(store::Lane::Automated)
        );
        assert_eq!(LaneFilter::Caller.into_lane(), Some(store::Lane::Caller));
        assert_eq!(
            LaneFilter::Restricted.into_lane(),
            Some(store::Lane::Restricted)
        );
        assert_eq!(LaneFilter::All.into_lane(), None);
    }

    #[tokio::test]
    async fn speak_works_offline_and_via_live_socket() {
        use crate::lines::{self, Line};
        use tokio::io::{AsyncWriteExt, BufReader};
        use tokio::net::UnixListener;

        let dir = std::env::temp_dir().join(format!("hc-main-speak-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let state_dir = dir.join("state");
        let cfg_path = dir.join("config.toml");
        std::fs::write(&cfg_path, format!("state_dir = {:?}\n", state_dir)).unwrap();
        let offline_sock = dir.join("offline.sock");

        // Offline toggle: false -> true -> stop (no-op) -> false -> status.
        assert!(!apply_offline_speak_action(&state_dir, false, SpeakAction::Status).unwrap());
        assert_eq!(
            speak_cmd(Some(&cfg_path), &offline_sock, SpeakAction::Toggle, false)
                .await
                .unwrap(),
            ExitCode::SUCCESS
        );
        assert!(store::load_speak_state(&state_dir, false));
        assert!(apply_offline_speak_action(&state_dir, false, SpeakAction::Stop).unwrap());
        assert!(store::load_speak_state(&state_dir, false));
        assert_eq!(
            speak_cmd(Some(&cfg_path), &offline_sock, SpeakAction::Toggle, true)
                .await
                .unwrap(),
            ExitCode::SUCCESS
        );
        assert!(!store::load_speak_state(&state_dir, true));

        // Live daemon socket takes precedence when running.
        let live_sock = dir.join("live.sock");
        let listener = UnixListener::bind(&live_sock).unwrap();
        let server = tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            let (read, mut write) = stream.into_split();
            let mut reader = BufReader::new(read);
            let Line::Text(line) = lines::read(&mut reader, MAX_REQUEST_LINE).await.unwrap() else {
                panic!("expected speak request");
            };
            let req: Request = serde_json::from_str(&line).unwrap();
            assert_eq!(
                req,
                Request::Speak {
                    action: SpeakAction::On
                }
            );
            let mut reply = protocol::encode(&Reply::SpeakStatus {
                enabled: true,
                speaking: true,
            });
            reply.push('\n');
            write.write_all(reply.as_bytes()).await.unwrap();
        });

        let code = speak_cmd(Some(&cfg_path), &live_sock, SpeakAction::On, true)
            .await
            .unwrap();
        assert_eq!(code, ExitCode::SUCCESS);
        server.await.unwrap();

        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn viewer_args_forward_config_socket_turn_id_focus_and_file() {
        let args = build_viewer_args(&ViewerLaunchArgs {
            config_path: Some(Path::new("/tmp/cfg.toml")),
            socket_path: Some(Path::new("/tmp/hc.sock")),
            file: Some(Path::new("/tmp/ans.md")),
            turn_id: Some(19),
            focus_composer: true,
            ..ViewerLaunchArgs::default()
        });
        let strings: Vec<String> = args
            .into_iter()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        assert_eq!(
            strings,
            vec![
                "--config",
                "/tmp/cfg.toml",
                "--socket",
                "/tmp/hc.sock",
                "--turn-id",
                "19",
                "--focus-composer",
                "/tmp/ans.md"
            ]
        );

        let sched_args = build_viewer_args(&ViewerLaunchArgs {
            schedule: Some("morning-digest"),
            ..ViewerLaunchArgs::default()
        });
        assert_eq!(
            sched_args
                .into_iter()
                .map(|a| a.to_string_lossy().into_owned())
                .collect::<Vec<_>>(),
            vec!["--schedule", "morning-digest"]
        );

        let resume_args = build_viewer_args(&ViewerLaunchArgs {
            resume: true,
            ..ViewerLaunchArgs::default()
        });
        assert_eq!(
            resume_args
                .into_iter()
                .map(|a| a.to_string_lossy().into_owned())
                .collect::<Vec<_>>(),
            vec!["--resume"]
        );

        let (file, tid) = resolve_view_target(Some("#42"), None, false);
        assert!(file.is_none());
        assert_eq!(tid, Some(42));
        let (file2, tid2) = resolve_view_target(Some("123"), None, false);
        assert!(file2.is_none());
        assert_eq!(tid2, Some(123));
        let (file3, tid3) = resolve_view_target(Some("/tmp/notes.md"), None, false);
        assert_eq!(file3, Some(PathBuf::from("/tmp/notes.md")));
        assert!(tid3.is_none());
        let (file4, tid4) = resolve_view_target(Some("relative-notes.md"), None, false);
        let abs_path = file4.expect("relative target resolves to a path");
        assert!(abs_path.is_absolute());
        assert!(abs_path.ends_with("relative-notes.md"));
        assert!(tid4.is_none());
    }

    #[test]
    fn voice_ask_preserves_new_and_parses_interrupt_and_print_id() {
        let cli = Cli::try_parse_from(["hey-computer", "ask", "--voice", "hello"])
            .expect("voice ask must parse");
        match cli.command {
            Command::Ask {
                voice,
                new,
                interrupt,
                print_id,
                ..
            } => {
                assert!(voice);
                assert!(!new);
                assert!(!interrupt);
                assert!(!print_id);
            }
            other => panic!("expected Ask, got {other:?}"),
        }

        let cli_new = Cli::try_parse_from(["hey-computer", "ask", "--voice", "--new", "hello"])
            .expect("voice + --new must parse");
        match cli_new.command {
            Command::Ask { voice, new, .. } => {
                assert!(voice);
                assert!(new);
            }
            other => panic!("expected Ask, got {other:?}"),
        }

        let cli_steer = Cli::try_parse_from([
            "hey-computer",
            "ask",
            "--reply-to",
            "7",
            "-I",
            "--print-id",
            "redirect",
        ])
        .expect("steer ask must parse");
        match cli_steer.command {
            Command::Ask {
                reply_to,
                interrupt,
                print_id,
                ..
            } => {
                assert_eq!(reply_to, Some(7));
                assert!(interrupt);
                assert!(print_id);
            }
            other => panic!("expected Ask, got {other:?}"),
        }

        match Cli::try_parse_from(["hey-computer", "ask", "--background", "--print", "hello"])
            .unwrap()
            .command
        {
            Command::Ask { print, text, .. } => {
                assert!(!print, "--background is no longer an option flag");
                assert_eq!(text, ["--background", "--print", "hello"]);
            }
            other => panic!("expected Ask, got {other:?}"),
        }
        assert!(
            Cli::try_parse_from(["hey-computer", "ask", "--interrupt", "hello"]).is_err(),
            "--interrupt without --reply-to must be rejected"
        );
    }

    #[test]
    fn status_text_surfaces_warnings_and_active_threads() {
        let ok_status = protocol::Status {
            agent: protocol::AgentState::Ready,
            active_threads: vec![protocol::ActiveThreadSummary {
                conversation_id: 56,
                turn_id: 56,
                status: protocol::ThreadRunState::WaitingCoding,
                profile: Some("deep".to_string()),
                project_slug: Some("hey-computer".to_string()),
                title: "Run E2E suite".to_string(),
                latest_status: Some("Waiting for coding session cs-1".to_string()),
                pending_question: None,
                elapsed_secs: 42.0,
                queued_followups: 0,
            }],
            queued_threads: 0,
            needs_attention_count: 0,
            handled: 2,
            speak: false,
            speaking: false,
            speaking_turn_id: None,
            running_schedules: vec![],
            mcp_oauth_warnings: vec![protocol::McpOAuthWarning {
                server: "metrics".to_string(),
                kind: protocol::McpOAuthWarningKind::RefreshFailed,
                detail:
                    "OAuth token refresh failed (invalid_request: refresh token rejected); re-authenticate"
                        .to_string(),
            }],
        };
        let rendered = format_status_text(&ok_status);
        assert!(
            rendered.contains("MCP OAuth warning (metrics): OAuth token refresh failed"),
            "{rendered}"
        );
        assert!(
            rendered
                .contains("  #56  [waiting (coding) 42s · deep] [hey-computer]  Run E2E suite\n"),
            "{rendered}"
        );
    }

    #[test]
    fn server_cli_parses_all_subcommands() {
        for args in [
            vec!["hey-computer", "server", "enroll-token", "--name", "laptop"],
            vec![
                "hey-computer",
                "server",
                "enroll-token",
                "--name",
                "phone",
                "--role",
                "mobile",
                "--cap",
                "push",
                "--ttl",
                "300",
                "--json",
            ],
            vec![
                "hey-computer",
                "server",
                "bootstrap-passkey",
                "--label",
                "Desk Key",
            ],
            vec!["hey-computer", "server", "devices", "--json"],
            vec!["hey-computer", "server", "revoke", "dev-123"],
            vec!["hey-computer", "server", "audit", "--limit", "25"],
            vec!["hey-computer", "server", "ca-info", "--json"],
            vec!["hey-computer", "server", "init-pki"],
            vec![
                "hey-computer",
                "server",
                "init-pki",
                "--export-ca",
                "/var/lib/hey-computer-ca/ca.crt",
            ],
            vec![
                "hey-computer",
                "enroll",
                "--url",
                "https://hc.example.com",
                "--token",
                "abc",
                "--json",
            ],
            vec!["hey-computer", "renew-cert", "--json"],
            vec!["hey-computer", "--remote", "status", "--json"],
            vec!["hey-computer", "node"],
            vec!["hey-computer", "--socket", "/tmp/node.sock", "node"],
        ] {
            assert!(Cli::try_parse_from(args).is_ok());
        }
    }

    #[test]
    fn server_init_pki_exports_public_cert_only_and_refuses_symlinks() {
        let base = std::env::temp_dir().join(format!("hc-init-pki-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();

        let cfg = Config {
            state_dir: base.join("state"),
            ..Config::default()
        };
        let export_path = base.join("public-ca/ca.crt");

        // First run creates CA and exports 0644 public cert.
        let code = server_init_pki_cmd(&cfg, Some(&export_path)).unwrap();
        assert_eq!(code, ExitCode::SUCCESS);

        let exported = std::fs::read_to_string(&export_path).unwrap();
        assert!(exported.contains("-----BEGIN CERTIFICATE-----"));
        assert!(
            !exported.contains("PRIVATE KEY"),
            "exported CA file must NEVER contain private key material"
        );
        let export_mode = std::fs::symlink_metadata(&export_path)
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(export_mode, 0o644);

        let key_path = cfg.state_dir.join("pki/ca.key");
        let key_mode = std::fs::symlink_metadata(&key_path)
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(key_mode, 0o600);

        // Second run is idempotent and preserves the exact same CA cert.
        let code2 = server_init_pki_cmd(&cfg, Some(&export_path)).unwrap();
        assert_eq!(code2, ExitCode::SUCCESS);
        assert_eq!(std::fs::read_to_string(&export_path).unwrap(), exported);

        // Symlink target is refused without modifying the target file.
        let victim = base.join("victim.txt");
        std::fs::write(&victim, "keep-me").unwrap();
        let link = base.join("ca-link.crt");
        std::os::unix::fs::symlink(&victim, &link).unwrap();
        assert!(server_init_pki_cmd(&cfg, Some(&link)).is_err());
        assert_eq!(std::fs::read_to_string(&victim).unwrap(), "keep-me");

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn foreground_viewer_command_prefers_configured_viewer_over_resolved_binary() {
        let opts = ViewerLaunchArgs {
            turn_id: Some(15),
            focus_composer: true,
            ..ViewerLaunchArgs::default()
        };
        let fallback_bin = Path::new("/fallback/hey-computer-viewer");

        // Empty `present.viewer` uses resolved binary.
        let (prog, args) = build_foreground_viewer_command(&[], fallback_bin, &opts);
        assert_eq!(prog, OsString::from("/fallback/hey-computer-viewer"));
        assert_eq!(
            args,
            vec![
                OsString::from("--turn-id"),
                OsString::from("15"),
                OsString::from("--focus-composer"),
            ]
        );

        // Configured `present.viewer` wrapped in `systemd-run --user --scope` strips
        // the transient-scope wrapper in foreground mode (avoids same-PID scope unit
        // collision when callers already use `systemd-run --user --scope`) and invokes
        // the configured `hey-computer-viewer` binary directly.
        let configured = vec![
            "/nix/store/xyz-systemd/bin/systemd-run".to_string(),
            "--user".to_string(),
            "--scope".to_string(),
            "--quiet".to_string(),
            "--collect".to_string(),
            "--".to_string(),
            "/opt/bin/hey-computer-viewer".to_string(),
            "--turn-id".to_string(),
            "{id}".to_string(),
            "{file}".to_string(),
        ];
        let (prog2, args2) = build_foreground_viewer_command(&configured, fallback_bin, &opts);
        assert_eq!(prog2, OsString::from("/opt/bin/hey-computer-viewer"));
        assert_eq!(
            args2,
            vec![
                OsString::from("--turn-id"),
                OsString::from("15"),
                OsString::from("--focus-composer"),
            ]
        );

        // Non-`systemd-run` wrapper pointing to `hey-computer-viewer` stays intact.
        let wrapped = vec![
            "/usr/bin/env".to_string(),
            "FOO=1".to_string(),
            "/opt/bin/hey-computer-viewer".to_string(),
            "{file}".to_string(),
        ];
        let (prog_wrap, args_wrap) = build_foreground_viewer_command(&wrapped, fallback_bin, &opts);
        assert_eq!(prog_wrap, OsString::from("/usr/bin/env"));
        assert_eq!(
            args_wrap,
            vec![
                OsString::from("FOO=1"),
                OsString::from("/opt/bin/hey-computer-viewer"),
                OsString::from("--turn-id"),
                OsString::from("15"),
                OsString::from("--focus-composer"),
            ]
        );

        // Custom launcher without placeholders forwards viewer args cleanly.
        let mac_app = vec![
            "/usr/bin/open".to_string(),
            "-a".to_string(),
            "Hey Computer".to_string(),
            "--args".to_string(),
        ];
        let (prog3, args3) = build_foreground_viewer_command(&mac_app, fallback_bin, &opts);
        assert_eq!(prog3, OsString::from("/usr/bin/open"));
        assert_eq!(
            args3,
            vec![
                OsString::from("-a"),
                OsString::from("Hey Computer"),
                OsString::from("--args"),
                OsString::from("--turn-id"),
                OsString::from("15"),
                OsString::from("--focus-composer"),
            ]
        );
    }

    #[test]
    fn tasks_from_history_feed_merges_active_and_past_turns_with_filters() {
        let active = vec![
            store::HistoryActiveThread {
                id: 30,
                conversation_id: 30,
                lane: store::Lane::Thread,
                status: store::TurnStatus::Running,
                profile: "deep".to_string(),
                project_slug: Some("demo".to_string()),
                created_at_ms: 3000,
                started_at_ms: Some(3010),
                elapsed_secs: 5,
                title: "Active".to_string(),
                request: "run build".to_string(),
                origin: store::TurnOrigin::Cli,
                root_origin: None,
                schedule_id: None,
                schedule_name: None,
                latest_status: None,
                pending_question: None,
            },
            store::HistoryActiveThread {
                id: 25,
                conversation_id: 25,
                lane: store::Lane::Automated,
                status: store::TurnStatus::Queued,
                profile: String::new(),
                project_slug: None,
                created_at_ms: 2500,
                started_at_ms: None,
                elapsed_secs: 1,
                title: "Queued".to_string(),
                request: "nightly digest".to_string(),
                origin: store::TurnOrigin::Schedule,
                root_origin: None,
                schedule_id: Some(1),
                schedule_name: None,
                latest_status: None,
                pending_question: None,
            },
        ];
        let items = vec![
            // Duplicate of id=30 should be deduplicated cleanly.
            store::HistoryItem {
                id: 30,
                conversation_id: 30,
                turn_count: 1,
                lane: store::Lane::Thread,
                status: store::TurnStatus::Running,
                origin: store::TurnOrigin::Cli,
                root_origin: None,
                profile: "deep".to_string(),
                schedule_id: None,
                schedule_name: None,
                created_at_ms: 3000,
                created_local: String::new(),
                created_date: String::new(),
                relative_time: String::new(),
                title: "Active".to_string(),
                request_preview: "run build".to_string(),
                answer_preview: String::new(),
                widget_count: 0,
                has_answer: false,
                error_preview: None,
                project_slug: Some("demo".to_string()),
                unseen: false,
                failed: false,
            },
            store::HistoryItem {
                id: 20,
                conversation_id: 20,
                turn_count: 1,
                lane: store::Lane::Thread,
                status: store::TurnStatus::Completed,
                origin: store::TurnOrigin::Cli,
                root_origin: None,
                profile: String::new(),
                schedule_id: None,
                schedule_name: None,
                created_at_ms: 2000,
                created_local: String::new(),
                created_date: String::new(),
                relative_time: String::new(),
                title: "Done".to_string(),
                request_preview: "check tests".to_string(),
                answer_preview: "all green".to_string(),
                widget_count: 0,
                has_answer: true,
                error_preview: None,
                project_slug: None,
                unseen: false,
                failed: false,
            },
        ];

        // All lanes, newest id first, deduplicated.
        let all = tasks_from_history_feed(active.clone(), items.clone(), None, None, 10);
        let ids: Vec<u64> = all.iter().map(|r| r.id).collect();
        assert_eq!(ids, vec![30, 25, 20]);

        // Lane filter excludes automated active thread.
        let thread_only = tasks_from_history_feed(
            active.clone(),
            items.clone(),
            Some(store::Lane::Thread),
            None,
            10,
        );
        assert_eq!(
            thread_only.iter().map(|r| r.id).collect::<Vec<_>>(),
            vec![30, 20]
        );

        // Status filter narrows to running only.
        let running =
            tasks_from_history_feed(active, items, None, Some(store::TurnStatus::Running), 10);
        assert_eq!(running.iter().map(|r| r.id).collect::<Vec<_>>(), vec![30]);
    }

    #[tokio::test]
    async fn tasks_uses_transport_and_view_detached_validates_without_local_db() {
        use crate::lines::{self, Line};
        use tokio::io::{AsyncWriteExt, BufReader};
        use tokio::net::UnixListener;

        let dir = std::env::temp_dir().join(format!(
            "hc-tv-{}-{:x}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.subsec_nanos())
                .unwrap_or_default()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let state_dir = dir.join("empty-state");
        std::fs::create_dir_all(&state_dir).unwrap();

        let viewer_log = dir.join("viewer-args.txt");
        let mock_viewer = dir.join("hey-computer-viewer");
        std::fs::write(
            &mock_viewer,
            format!(
                "#!/bin/sh\nprintf '%s\\n' \"$*\" > '{}'\n",
                viewer_log.display()
            ),
        )
        .unwrap();
        std::fs::set_permissions(&mock_viewer, Permissions::from_mode(0o755)).unwrap();

        let cfg_path = dir.join("config.toml");
        std::fs::write(
            &cfg_path,
            format!(
                "state_dir = {state_dir:?}\n\
                 [present]\n\
                 viewer = [{mock_viewer:?}]\n"
            ),
        )
        .unwrap();
        let cfg = Config::load(Some(&cfg_path)).unwrap();

        let sock = dir.join("node.sock");
        let listener = UnixListener::bind(&sock).unwrap();

        let sample_turn = store::TurnRecord {
            id: 42,
            lane: store::Lane::Thread,
            status: store::TurnStatus::Completed,
            profile: "fast".to_string(),
            session_id: None,
            conversation_id: 42,
            created_at_ms: 1_700_000_000_000,
            started_at_ms: None,
            finished_at_ms: None,
            request: "check status".to_string(),
            answer: "Everything looks good.".to_string(),
            denied: Vec::new(),
            attachments: Vec::new(),
            fail_reason: None,
            error_message: None,
            suppressed_token: None,
            widgets: Vec::new(),
            origin: store::TurnOrigin::Cli,
            schedule_id: None,
            hidden: false,
            caller: None,
            project_slug: None,
            status_notes: Vec::new(),
            pending_question: None,
            tool_icons: Vec::new(),
            thread_hop: 0,
            origin_device_id: None,
            origin_host: None,
            origin_platform: None,
            origin_location: None,
            started_by_action: None,
            asked_by_person: false,
            widget_states: Default::default(),
        };
        let turn_for_server = sample_turn.clone();

        let server = tokio::spawn(async move {
            for _ in 0..5 {
                let (stream, _) = listener.accept().await.unwrap();
                let (read, mut write) = stream.into_split();
                let mut reader = BufReader::new(read);
                let Line::Text(line) = lines::read(&mut reader, MAX_REQUEST_LINE).await.unwrap()
                else {
                    panic!("expected request line");
                };
                let req: Request = serde_json::from_str(&line).unwrap();
                let reply = match req {
                    Request::HistoryFeed { .. } => Reply::HistoryFeed {
                        now_ms: 1_700_000_001_000,
                        items: vec![store::HistoryItem {
                            id: 42,
                            conversation_id: 42,
                            turn_count: 1,
                            lane: store::Lane::Thread,
                            status: store::TurnStatus::Completed,
                            origin: store::TurnOrigin::Cli,
                            root_origin: None,
                            profile: "fast".to_string(),
                            schedule_id: None,
                            schedule_name: None,
                            created_at_ms: 1_700_000_000_000,
                            created_local: String::new(),
                            created_date: String::new(),
                            relative_time: String::new(),
                            title: "check status".to_string(),
                            request_preview: "check status".to_string(),
                            answer_preview: "Everything looks good.".to_string(),
                            widget_count: 0,
                            has_answer: true,
                            error_preview: None,
                            project_slug: None,
                            unseen: false,
                            failed: false,
                        }],
                        active_threads: Vec::new(),
                        older_unseen: Vec::new(),
                    },
                    Request::TurnGet { id: 42 } => Reply::Turn {
                        turn: Some(Box::new(turn_for_server.clone())),
                    },
                    Request::TurnGet { id: 999 } => Reply::Turn { turn: None },
                    Request::Cancel { id: Some(42), .. } => Reply::Cancelled { id: Some(42) },
                    other => panic!("unexpected request: {other:?}"),
                };
                let mut encoded = protocol::encode(&reply);
                encoded.push('\n');
                write.write_all(encoded.as_bytes()).await.unwrap();
            }
        });

        let transport = transport::Transport::LocalSocket(sock.clone());

        // 1. `tasks list` over transport (no local history.db needed).
        assert_eq!(
            tasks(&cfg, &transport, None).await.unwrap(),
            ExitCode::SUCCESS
        );
        // 2. `tasks show 42` over transport.
        assert_eq!(
            tasks(
                &cfg,
                &transport,
                Some(TasksCommand::Show { id: 42, json: true })
            )
            .await
            .unwrap(),
            ExitCode::SUCCESS
        );
        // 3. `tasks cancel 42` over transport.
        assert_eq!(
            tasks(&cfg, &transport, Some(TasksCommand::Cancel { id: 42 }))
                .await
                .unwrap(),
            ExitCode::SUCCESS
        );
        // 4. `view --detach 999` with no local history.db validates via transport and exits FAILURE.
        assert_eq!(
            view_cmd(
                Some(&cfg_path),
                Some(&sock),
                false,
                Some("999"),
                None,
                None,
                false,
                None,
                false,
                false,
                None,
                false,
                false,
                false,
                true,
                false,
            )
            .await
            .unwrap(),
            ExitCode::FAILURE
        );
        // 5. `view --detach 42` with no local history.db validates via transport and launches viewer.
        assert_eq!(
            view_cmd(
                Some(&cfg_path),
                Some(&sock),
                false,
                Some("42"),
                None,
                None,
                false,
                None,
                false,
                false,
                None,
                false,
                false,
                false,
                true,
                false,
            )
            .await
            .unwrap(),
            ExitCode::SUCCESS
        );

        server.await.unwrap();
        let vlog = std::fs::read_to_string(&viewer_log).unwrap();
        assert!(vlog.contains("--turn-id 42"), "{vlog}");

        // 6. Offline fallback when socket is absent uses local SQLite cleanly.
        let offline = transport::Transport::LocalSocket(dir.join("absent.sock"));
        assert_eq!(
            tasks(
                &cfg,
                &offline,
                Some(TasksCommand::Show {
                    id: 42,
                    json: false
                })
            )
            .await
            .unwrap(),
            ExitCode::FAILURE
        );

        let _ = std::fs::remove_dir_all(&dir);
    }
}
