# CLAUDE.md

This file provides guidance to Claude Code (claude.ai/code) when working with code in this repository.

## What this is

A user daemon (Rust, edition 2024, tokio) that keeps one ACP agent process (`agy acp`, the
Antigravity CLI) warm and runs user requests concurrently as non-superseding threads:
`hey-computer ask` hands it a request, usually a speech transcript; the agent works on it
with tools; short answers or runtime `ask_user` questions use per-thread notifications (plus
optional DE/EN sentence-streamed TTS when asked via `--voice`), fast rich/widget answers
auto-open in the native GTK4 + WebKitGTK 6.0 viewer (`hey-computer-viewer`), and slower rich
answers show a focus-safe completion notification. README.md is the user-facing reference: command line, socket
protocol, configuration, Home Manager module, permission model. Keep it, `Config` in
`src/config.rs`, and the module's options in `nix/home-manager.nix` in sync when adding a key.

The repository is public. Never commit local paths, host names, personal names, e-mail
addresses (git's author field aside), credentials, or recorded agy logs: they carry account
and session identifiers. Test fixtures and mock scripts are written by hand with invented
values.

## Commands

Inside `nix develop` (cargo, clippy, rustfmt, rust-analyzer, alejandra, jq, socat,
notify-send; `RUST_LOG=hey_computer=debug,info`):

```sh
cargo test                                      # unit + integration tests (mock agent)
cargo test --test daemon a_newer_request_runs_concurrently_without_cancelling_the_running_one
cargo clippy --all-targets --all-features -- -D warnings
cargo fmt --check
alejandra -q flake.nix nix/*.nix                # Nix formatting (never `nix fmt` without a path)
nix build                                       # ./result
nix flake check                                 # build+tests, clippy, rustfmt+alejandra, module
```

`nix flake check` is the gate; every commit should pass it. Flakes only see git-tracked
files: `git add` new files before building.

## Architecture

One workspace, two packages, three binaries: `packages.default` ships `hey-computer` (`daemon`,
`ask`, `cancel`, `status`, `speak`, `distill`, `memory`, `view`, `history`, `last`, `tasks`,
`recall`, `schedule`, `draft`, `projects`, `coding`, `browser`, internal `mcp-ui`,
`mcp-subagent`, `mcp-threads`, and `debug` — pure Rust, never linking GTK4/WebKitGTK at runtime)
and `hey-computer-viewer` (native GTK4 + WebKitGTK 6.0 viewer with `application_id =
"hey_computer.answer"`, `NON_UNIQUE`); `packages.messenger-bridge` ships `hey-computer-bridge`
wrapped with `hey-computer-baileys-reader` (Node 22 + Baileys v7) and `signal-cli` for strictly
read-only WhatsApp & Signal context and phone self-chat. `daemon` owns the socket; every other
subcommand is a client.

- `protocol`, `ipc`: the JSON-lines socket protocol (documented at the top of
  `protocol.rs` and in README) and the client side. `lines`: bounded line reading shared by
  both ends.
- `daemon`: binds `$XDG_RUNTIME_DIR/hey-computer.sock` (0600) **before** preparing the agent
  directory, so a second daemon is refused without touching the first one's files; then
  serves clients (`Ask`, `Attach`, `AnswerQuestion`, `Cancel`, `Status`, `Speak`, internal
  `Thread*`, `Delegate`, `Projects*`, `Coding*`, etc.) and hands requests to the conductor.
  For non-`caller` `Ask { stream: true }` clients (such as `hey-computer-viewer`), client
  disconnect or write failure detaches passively (`detach_to_present = true`, draining any
  raced terminal fallback via `detach_stream_rx`) so the turn completes via background
  desktop presentation rather than cancelling; non-streaming `wait: true` and hidden
  `--caller` streams still cancel on disconnect.
- `conductor`: runs a **unified non-superseding concurrent thread pool** on the shared warm
  `agy acp` process (`[threads]`: `max_concurrent`, `max_queued`), executing multiple user
  threads concurrently keyed by `conversation_id`. Completed human turns stay warm in an LRU
  ACP session pool (`threads.warm_sessions`, `threads.warm_ttl_secs`, switching profiles in
  place via `session/set_config_option`); when evicted or restarted, `--reply-to <id>`
  transparently seeds a fresh session with sanitized `<untrusted_conversation_history>` from
  `history.db` (up to 12 turns / 24 KiB). Sending `--reply-to` on an active thread queues
  into its inbox by default (delivered via `check_inbox` / `notify_user` / `ask_user` replies
  or on the next queued turn), whereas `interrupt = true` (`-I`/`--interrupt`) steers via
  `session/cancel` without closing the session. Pre-tool plain text within
  `threads.narration_max_chars` is promoted to `StatusNoteKind::Narration` + live status
  instead of leaking into final answers. Standalone `WAIT_BG` (pausing for a backgrounded
  `run_command`) and `WAIT_CODING` (yielding for daemon-watched coding sessions) wait sentinels
  are held back and silently stripped across thought, tool, and finalization boundaries; bare
  `<SYSTEM_MESSAGE>` / `<task_notification>` protocol
  blocks outside fenced code blocks trigger `TurnAbort::FabricatedProtocolTag` (aborting
  before hallucination-driven tool calls fire and marking the ACP session `broken = true` for
  recycling). Interactive silent completion
  (`present.allow_silent_completion`, `SILENT_OK`) lets visible human apparent-action turns
  complete without notifications or TTS: `could_be_suppressed_prefix` holds back streamed
  chunks/TTS only while buffered text can still match `SILENT_OK`, safety guards refuse
  suppression if any command was denied or any widget was emitted, and it is disabled on
  `automated`, `restricted`, `caller`, scheduled, or explicit-`suppress_token` turns; matched
  turns keep their warm session, persist as `Completed`, and emit `ThreadSilentComplete`.
  Detached `Sink::Stream` turns continue running and finish through focus-safe background
  presentation (`fast_return_secs = 0.0`). `ask_user` pauses the turn in `NeedsAttention`,
  releases the compute slot, suspends `inactivity_timeout_secs`/`max_turn_secs` up to
  `threads.question_timeout_secs`, and resumes on `AnswerQuestion` or `--reply-to`.
  Similarly, `wait_coding_sessions` (`Request::ThreadWaitCoding`) waits briefly inline
  (default `30 s`, clamped to `<= 120 s` below `agy`'s `3m0s` MCP ceiling) and, if any watched
  session is still active, arms `pending_coding_wait` so an ACP `WAIT_CODING` yield suspends
  the same logical turn (`turn_id`, `history.db` row kept `'running'`, `LiveTurnBuffer`,
  viewer streams, and cancel-cascade linkage) in `LiveThread.waiting_coding`
  (`ThreadRunState::WaitingCoding`), releasing its compute slot while pinning its warm ACP
  session and watching `CodingManager::wait_sessions` in a background task; once all watched
  sessions leave active states, `Message::CodingWaitReady` re-queues the turn on the warm
  session (or replays from SQLite if `agy` restarted) with `<coding_sessions_completed>` (and if a
  watched child failed with a transient network error or the woken turn hits a soft `agy` network
  banner / transient RPC error, `ConnectivityProbe` defers wakeup in `waiting_coding` with capped
  backoff up to `threads.network_recovery_timeout_secs`, deduping `<coding_sessions_completed>` on
  warm sessions while replaying it verbatim on cold restarts). Soft `agy` network banners and
  transient RPC outages classify as `FailReason::NetworkError` without flushing streamed chunks/TTS,
  preserve warm sessions, skip Tier-2 escalation, and never cascade-stop child coding sessions. Supports
  silent `attach_to_thread` session merging (rejected on `--new`, `reply_to`, `thread_hop > 0`,
  or once side-effect tools run) and cross-thread `send_thread_message` (`thread_hop <= 1` on
  `wake_if_idle`). Automated work (`Actor::Automated`: scheduler, notification/messenger
  enrichment and triage, phone self-chat, distill, their subagents, replies to them) runs in a
  **second isolated conductor instance** with its own `agy acp` signed in with a Gemini API key
  (`[automation]`, `Credential::ApiKey`, `config.automated_config()`: `threads.warm_sessions = 0`,
  `fast_return_secs = 0.0`, `allow_threads = false`); `Handle` routes by actor and shares IDs,
  `Shared`, and the store. `auth = "api_key"` without `base_url`/`api_key_file` refuses
  automated work (`FailReason::Unconfigured`) rather than running it on the OAuth login; the
  rule is one-way and must stay so (Google's terms forbid OAuth for automated use). `Cancel`
  with `id: None` stops TTS speech only; `id: Some` cancels the matching thread/turn.
- `acp`: hand-written ACP client (newline-delimited JSON-RPC, protocol 1) over
  the child's stdio, split into `Connection` (process lifecycle) + cloneable
  `Client` + per-`sessionId` RAII `SessionSubscription` demuxed inside
  `read_loop`. Outbound trace logging redacts attachment payloads, file bodies,
  and `mcpServers` secrets. `AgentEnv`/`build_command` give each agent its own
  environment: the OAuth agent never gets `GEMINI_API_KEY`/`GOOGLE_API_KEY`/
  `GOOGLE_GEMINI_BASE_URL`, both get `HEY_COMPUTER_ACTOR`. `tool_command()` is scoped to `execute` /
  `run_command` so MCP tool calls with a `command` argument are not misparsed
  as shell commands. Hand-written on purpose: agy sends fields outside the
  specification, and the official crate's interoperability with it was unproven.
- `attachments`: zero-dependency loader for `--file` (UTF-8 embedded
  `TextResourceContents`) and `--image` (magic-byte verified PNG/JPEG/WebP/GIF
  with RFC 4648 base64 encoding), enforcing `O_NONBLOCK | O_NOCTTY` regular-file
  checks and size caps (`8` files, `512 KiB` text, `10 MiB` image, `16 MiB`
  total raw bytes).
- `mcp`: builds `<agent_dir>/config/mcp_config.json` (mode `0600`) from
  `[mcp.<name>]` stdio/HTTP/SSE definitions (reserving `"mcp-ui"`, `"subagents"`, and
  `"threads"` for internal stdio servers), loading `env_files` / `header_files` at prepare time
  (trimmed, `16 KiB` cap, skipping servers with missing secret files without logging secret
  values). Internal `mcp-threads` exposes `notify_user`, blocking `ask_user`,
  `attach_to_thread`, `list_threads`, `read_thread`, `send_thread_message`, `check_inbox`,
  `cancel_thread`, and `wait_coding_sessions` (routed to `Request::ThreadWaitCoding`, clamping
  `timeout_secs` to `<= 120 s` with a `30 s` default inline grace wait and returning
  `waiting_async: true` to arm a daemon-side `CodingManager::wait_sessions` watch barrier for
  `WAIT_CODING` yield-and-wake; `Request::CodingWait` stays for the interactive CLI) over
  concurrent per-call tasks so blocking calls never stall `notify_user` or `list_threads`.
  Explicit `Cancel` and
  `ThreadCancel` requests cascade-stop live `Orchestrator`-owned coding sessions associated
  with cancelled `parent_turn_id`s (opt-out via `cancel --keep-coding`; user-owned takeover
  sessions and steer/attach redirects are never stopped). Per-profile `mcp_servers` allowlists
  and per-lane MCP/threads boundaries are enforced on `call_mcp_tool` / `mcp_*` permission
  requests in `policy.rs`.
- `environment`: the agent's private `--gemini-dir` (settings.json, managed custom agent
  `config/agents/hey-computer.md` restricting built-in tools to `read_file`/`write_file`/
  `edit_file`/`run_command`/`search_web` + auto `manage_task`/lazy MCP while dropping
  unused built-in tools, skills, `<slash_commands>`, and `<subagents>`, linked skills, and
  optional `mcp_oauth_tokens.json` symlink shared across both OAuth and ApiKey agents;
  the API-key agent's under `<state_dir>/automated/` with `modelProvider = "gemini"`),
  the empty `session/` working directory (used as `cwd` for `agy acp` and every
  `session/new` when `_meta.antigravity.systemPrompt.append` is advertised, preventing
  single-process `agy acp` cross-workspace `AGENTS.md` leakage), plus legacy fallback
  `triage-workspace/`, `restricted-workspace/`, `restricted-enrich-workspace/`,
  `subagent-workspace/`, `workspace/` (with generated `AGENTS.md`), `projects/`, and
  the `0700` `artifacts/` scratch dir (age-pruned alongside `history_days`). Per-lane
  instructions (including `SILENT_COMPLETION_INSTRUCTIONS` when
  `present.allow_silent_completion` is enabled and `THREADS_INSTRUCTIONS` strictly for
  `Credential::OAuth`—never on `Credential::ApiKey`—plus ambient desktop/browser context
  guidance, `## Turn budgets` excluding restricted-only notification profiles, live
  `MEMORY: <used> / <max>` capacity header across `memory_file` + `memory_files`, and a
  22,000/24,000-byte size guardrail surfaced in logs, `status`, and `memory show`) are
  automatically refreshed when idle if memory files change, or immediately via
  `Request::MemoryReload`, and rewritten before every agent start.
- `memory`: durable memory inspection (`inspect_memory`), atomic `0600` rewrites
  (`write_mutable_memory`), and deduplicated section-aware bullet appending
  (`append_memory_entry`) shared by `hey-computer memory` and the viewer's
  Memory Editor drawer (`--memory`), reusing `distill`'s path/budget/vault checks
  and never logging memory contents at any tracing level.
- `projects`: dual-store in `src/projects/` pairing Obsidian vault frontmatter discovery
  (`frontmatter.rs`, `scan.rs` with mtime-cached index and `doctor` diagnostics) with private
  per-project agent state (`store.rs` under `<state_dir>/projects/<slug>/`: `agent.toml`,
  independent `memory.md` budget, `docs/`), CWD-to-project matching, turn-time context/index
  injection, and mid-turn conversation tagging.
- `browser`: pure-Rust async Unix-socket NDJSON client (`src/browser.rs`, zero new deps,
  zero-dep RFC 4648 base64 decoder, up to 32 MiB bounded lines) for `nixos-browser-bridge`
  (`$NIXOS_BROWSER_BRIDGE_DIR` or `$XDG_RUNTIME_DIR/nixos-browser-bridge`). Backs ephemeral
  ambient active-tab probes (`query_active_tab`, 150 ms / 64 KiB cap, suppressed on private
  windows) and the strictly read-only `hey-computer browser` CLI (`status`, `tabs`, `search`,
  `read`, `read-many`, `read-url`, `screenshot`, `history`, `errors`) with
  `<untrusted_browser_context>` framing, `> 16 KiB` artifact offloading, `pdftotext` PDF
  extraction, and PNG capture retention.
- `context`: opt-in per-turn ambient time (`localtime_r`), Hyprland active
  window/workspace, focused terminal/editor `/proc` CWD, live `tmux`
  session/window/pane metadata, and privacy-filtered browser context (`context.browser`:
  active tab URL and title only, suppressed on Zen Private Windows and disabled on
  restricted/caller/automated/notification lanes) prepended inside
  `<untrusted_desktop_context>`, alongside `<untrusted_threads_context>` (active + 4 h recent
  visible threads), `<untrusted_conversation_history>` cold-replay blocks, `<modality
  source="voice">`, `<caller ...>`, project context/vault excerpts, and `<budget>` headers.
- `store`: private `0600` SQLite WAL + FTS5 database at
  `<state_dir>/history.db` (schema v10 with `turns`, `schedules`, `draft_checkpoints`, and
  `coding_sessions`; `turns` stores `lane IN ('thread', 'automated', 'caller', 'restricted')`,
  `needs_attention` status, `status_notes_json`, `pending_question_json`, `tool_icons_json`,
  `thread_hop`, `hidden`, `caller`, and `project_slug`; `coding_sessions` includes `parent_turn_id`,
  `pending_question_json`, and `last_output_path` pointing to `<state_dir>/artifacts/coding-<id>.md`
  readable offline via `hey-computer coding output <id>`; `PRAGMA secure_delete = ON`, automatic
  FTS5/SQLite `maintain_connection`, dedicated `hc-store` actor thread with
  `wal_checkpoint(TRUNCATE)` on shutdown, crash recovery, startup
  `reconcile_orphaned_coding_sessions_conn`, monotonic ID seeding from `sqlite_sequence`,
  legacy `last.json` migration, safe FTS5 query sanitizer + BM25/recency ranking,
  `<untrusted_recall>` formatter, and atomic `IMMEDIATE`-transaction single-use draft
  checkpoint claims) backing `history`, `last`, `tasks`, `recall`, `schedule`, `draft`, and
  `coding`.
- `keyring`: zero-dep pure-Rust Freedesktop Secret Service (`org.freedesktop.secrets`) watcher over
  `tokio::net::UnixStream` (`DbusKeyringWatcher` + `MockKeyringWatcher`), driving `AgentState::Locked`,
  1.5 s unlock grace (`FailReason::KeyringLocked`), and queued thread drain on unlock.
- `icons`: sequential Nerd Font v3 tool and MCP server icon resolver (`IconResolver` + `IconTracker`),
  holding argument-less `agy` stubs in `Pending` until arguments arrive, suppressing internal MCP/skill
  reads and denied calls, and wiping cleanly on Tier 2 smart-routing escalation.
- `notify_filter`: deterministic `< 50 µs` Tier 2 notification pre-filter, `whatsapp-electron` prefix
  normalizer, 2FA/quiet-hours/workday/group/sender-file gate, `<untrusted_notification>` prompt builder,
  and `CONTEXT:` / `DRAFT:` / `HEARTBEAT_OK` enrichment output parser.
- `bridge`, `messenger`: separate strictly read-only WhatsApp (Baileys v7 `baileys-reader`) and Signal
  (`signal-cli` private UNIX socket) bridge supervisor + rolling LRU per-chat context cache, plus the
  daemon's `messenger.rs` subscriber (`1s..30s` backoff, 150 ms `GetContext` enrichment for `NotifyHold`,
  `UserReplied` draft auto-dismiss, verified phone self-chat routing, and `AuthRequired` desktop alerts).
- `scheduler`: SQLite-backed hybrid job scheduler (`[scheduler]`, `hey-computer schedule`)
  with local-time human/cron specs, `--script` pre-collectors (0 tokens on empty stdout),
  `--no-agent` timed notifications, `Policy::denied_word` validation, and split
  `--failure-deliver` routing (`notify` with exponential backoff, `log`, `silent`).
- `routing`: opt-in 3-tier automatic **profile-only** routing (`[routing]`,
  `TierChoice::{Fast, Deep}`, `InputSource` `--voice`/`--source`): zero-latency heuristics
  (including follow-up correction escalation), Tier 2 retry-on-failure escalation to
  `deep_profile`, and Tier 3 restricted LLM triage strictly for non-voice unsure new turns.
- `policy`: `LanePolicy` (`standard`, `restricted`, `subagent`, `caller` — with `allow_threads`
  enabled only on visible human `standard` turns) + deny list matched as command words through
  wrappers, `sh -c`, pipes and `$(…)`, and behind `systemd-run`. A courtesy, not a boundary.
- `present`: `Presenter` trait; `Desktop` manages per-thread `replaces_id` notification slots
  (`MAX_THREAD_SLOTS = 64` keyed by `conversation_id`, zero startup `"Thinking…"` popups),
  throttled (`400 ms`) tool progress / `ThreadStatus` narration toasts, persistent
  `ThreadQuestion` prompts (`yes_no` → `Yes`/`No`/`Details`, `open` → `Reply`/`Open`,
  dismissed cleanly via `DismissThreadQuestion`), `ThreadSilentComplete` (`SILENT_OK`: emits
  no completion toast, viewer window, or TTS speech, marks the turn terminal against late
  updates, and replaces an active progress popup with a brief `500 ms` transient dismissal
  toast—or no-op if none was shown), and `ThreadComplete` routing: short plain
  answers update the slot (`Reply`/`Copy`/`Open`), rich/long/widget turns within
  `threads.fast_return_secs` (or voice+widgets) auto-open `hey-computer-viewer` (`"Answer
  opened"` toast), and delayed rich completions show a focus-safe `<headline>` notice
  (`THREAD_HEADLINE_MAX_CHARS = 90`, `Open`/`Reply`/`Copy`), while `Cancelled` quietly dismisses
  the slot. `Recorder` captures presentations in tests. `to_markup` cuts code spans out before
  pairing `**`, and `disarm_html` sanitizes HTML/images before rendering.
- `render`, `highlight`: pure-Rust Markdown-to-HTML rendering (`src/render.rs`,
  `src/highlight.rs`) via `pulldown-cmark` (GFM, tables, tasklists, footnotes, callouts),
  native MathML (`pulldown-latex`), disarmed HTML/images, and `syntect` + `two-face` syntax
  highlighting into Shiki `.line` + Flexoki `.tk-*` spans (cached across streaming renders via
  `CodeHighlightCache`), plus multi-format export renderers (`ExportDocument` /
  `ExportFormat`: `.md`, standalone single-file `.html` with inlined Flexoki/print CSS and
  stripped `hc://` URIs, clean `.txt` prose, and print-ready HTML feeding headless WebKitGTK
  `.pdf`).
- `viewer`: native GTK4 + WebKitGTK 6.0 `hey-computer-viewer` (`src/viewer/`), streaming
  `ThreadSnapshot`, chunks, status notes, and `ask_user` prompts over both
  `spawn_attach_stream` (`Request::Attach`) and viewer-initiated `spawn_ask_stream`
  (`Request::Ask { stream: true }`); window close (`Esc` / `Ctrl+W` / `Ctrl+Q` / close button)
  and view switches call `detach_active_stream`, detaching cleanly to background desktop
  delivery rather than cancelling, while explicit Cancel (`send_cancel_thread`) still cancels.
  Bottom composer supports `queue_prompt` (`Enter`), `steer_prompt` (`Ctrl+Shift+Enter` /
  **Steer now** with `interrupt: true`), inline `answer_question`, and slide-over
  History/Schedules/Projects/Memory drawers. Supports multi-format answer export (`Ctrl+E` /
  Export button: focused turn or full thread as `.md`, standalone `.html`, `.txt`, or headless
  WebKitGTK `PrintOperation` `.pdf` to collision-safe `~/Downloads/YYYY-MM-DD-<slug>.<ext>`)
  and `"Read on reMarkable"` chips next to reading/news links (`present.remarkable_command`
  with `{url}`/`{dir}`/`{title}` substitution or auto-detected `remarkable-ctl send-url --dir
  <remarkable_dir> --json -- <url>`, running safe validated `http(s)://` argv execution off
  the UI thread via `gio::spawn_blocking` with a `120 s` timeout).
- `coding`: `src/coding/` (`[coding]`, `hey-computer coding`) discovers Claude Code and Antigravity
  sessions and orchestrates managed sessions via unified ACP v1 (`AcpCodingDriver` over `agy acp
  --process-per-session` and `claude-agent-acp` with `direnv`, `--chrome`, background subagent
  `Turn.deferredSettle`, mid-turn `session/cancel`, AI titles, and `AskUserQuestion` via
  `elicitation/create` → `NeedsAttention` / `CodingAnswer`), pairing an `agy`-scoped idle watchdog
  (`10 s` `AGY_WATCHDOG_INTERVAL`, 2 consecutive `is_agy_conversation_idle` confirmations past `30 s`
  `AGY_IDLE_SILENCE_THRESHOLD` to synthesize completion when `agy` drops its RPC reply) with tmux
  `takeover`/`handback` and startup orphan reconciliation in `store`.
- `mock`: a scripted ACP agent, run as the hidden `debug mock-agent SCRIPT`, so the package
  installs one binary. Script format and log lines are documented at the top of `mock.rs`.
- `debug`: hidden commands that check one part at a time (`config`, `instructions`, `context`,
  `browser-context`, `prepare`, `classify`, `present`, `prompt`, `mock-agent`).
- `nix/home-manager.nix`: the module (agent PATH including `cfg.package` and `poppler-utils`
  when `browser.enable`, obsidian shim, `recall.enable`, `browser.enable`, `context.browser`,
  `present.allowSilentCompletion`, `present.remarkableCommand`, `present.remarkableDir`,
  `threads.*`, `projects.*`, `caller.*`, `coding.*` including `claudeAcpBin`/`claudeChrome`/`direnv`, `mcp.servers` lowering `{ file = ...; }`
  to `env_files`/`header_files`, skills, viewer launched via `systemd-run --user --scope`,
  service with `NoNewPrivileges`). `nix/module-check.nix` evaluates it in a minimal Home
  Manager configuration (`checks.module`).
- `skills/{browser,coding,day-plan,defuddle,desktop-context,gh,hyprland-desktop,messenger,openhue,projects,recall,schedule,tmux,yt-dlp}`:
  bundled skills installed to `$out/share/hey-computer/skills`. Write only what has been checked
  against a real system; say so where something comes from `--help` alone.

## Facts the code depends on (agy 1.5.13, measured)

- Handshake: `initialize` → `session/new {cwd, mcpServers}` →
  `session/set_config_option` (model, thought_level; mode=default if needed) →
  `session/prompt`; answers stream as `session/update`; the prompt returns a `stopReason`.
  No `authenticate` (the login is in the keyring, reached over the session bus).
  `--model/--effort/--mode` before `acp` are ignored; model and effort are per session.
- `session/cancel` takes effect in about 10 ms; a chunk can still arrive between the cancel
  and the response, so a cancelled turn's queued updates are drained before the next one.
- In default mode a tool call arrives as `session/request_permission` with `allow_once` /
  `reject_once`. A rejected call ends the turn with **no text**, so the daemon writes the
  message itself (`failed`/`denied`).
- agy loads `AGENTS.md`, `GEMINI.md` and `.agents/` from every workspace directory as trusted
  instructions: an `AGENTS.md` in a vault passed as `additionalDirectories` made it append a
  word to every answer. The vault is therefore never a workspace directory. The agent reaches
  it like any other folder (reads and edits arrived without a permission request, `find` as an
  allowed `execute`), and the same `AGENTS.md` then had no effect, also on a follow-up after
  the agent had read and edited the vault.
- Timings: agent start 0.09–0.17 s; first session 0.8–1.2 s, later 0.02–0.06 s; a plain
  answer 1.5–2.8 s; one shell command 5–10 s (tool call to permission request alone was
  0.8 s in one run and 5.7 s in another). Hence inactivity timeouts alongside generous hard turn caps (`max_turn_secs`, `max_tool_calls`).
- agy's terminal sandbox fails on some NixOS hosts; with it on, a `hyprctl version` turn took
  16.6 s, off 6.4 s. `enableTerminalSandbox = false` and `toolPermission = "request-review"`
  are the generated defaults; both changed between the two runs.
- Under `NoNewPrivileges=yes` agy starts and answers normally, and `sudo -n true` run by the
  agent prints `The "no new privileges" flag is set, which prevents sudo from running as
  root.` (checked in a transient user unit with the module's PATH and properties). It is
  not a sandbox: `systemd-run --user …` from inside such a unit runs with `NoNewPrivs: 0`
  (checked), and so does anything the compositor or D-Bus activation starts. The README's
  permission model says so plainly; never describe NoNewPrivileges as a boundary.
- Marker: unique GApplication; with a reachable session bus a second `marker --preview`
  merges into the first window as an editor tab. Unsetting `DBUS_SESSION_BUS_ADDRESS` is not
  enough (GLib falls back to `$XDG_RUNTIME_DIR/bus`); `DBUS_SESSION_BUS_ADDRESS=disabled:`
  gives one preview window per answer. `--name=hey-computer.answer` sets the Wayland app id.
- Viewer app id: no `-` outside the last element (`hey_computer.answer`). GLib allows it,
  xdg-desktop-portal does not, and WebKitGTK puts the id into its sandbox's `.flatpak-info`;
  `hey-computer.answer` made xdg-desktop-portal 1.20.4 segfault on WebKit's `Realtime` call
  every time a viewer opened. `is_valid_app_id` checks both rules.
- Hyprland 0.55 with a Lua config: `hyprctl dispatch X` evaluates `hl.dispatch(X)`; errors
  still exit 0; a stale `HYPRLAND_INSTANCE_SIGNATURE` gives exit 4, and
  `hyprctl instances -j` finds the live instance.
- Without a login (seen with the keyring out of reach, `DBUS_SESSION_BUS_ADDRESS=disabled:`, or
  with GNOME Keyring still locked at boot), agy starts normally and fails `session/new` with
  `-32000 Authentication required` (ACP's `auth_required`). Once silent sign-in fails, that `agy
  acp` process latches its unauthenticated state and never re-reads the keyring on later
  `session/new` calls; after a 5 s keyring timeout it also writes
  `antigravity-cli/cache/antigravity-keyring-unavailable` and skips the keyring for 1 h. The
  daemon therefore clears that marker in `environment::prepare`, stops the agent on
  `auth_required` without scheduling an automatic restart (so the next request spawns a fresh
  agent), and turns the error into a message naming `agy acp --login`.
- agy's conversations, transcripts and logs (`agy/antigravity-cli/{conversations,brain,log}`)
  are pruned to `agent.history_days` before each agent start, never while agy runs.
- API-key mode (measured on agy 1.5.13 with a placeholder key against a local
  logging listener, no real key): `"modelProvider": "gemini"` in settings.json
  plus `GEMINI_API_KEY` selects it. Requests go to
  `$GOOGLE_GEMINI_BASE_URL/v1beta/models/<model>:streamGenerateContent?alt=sse`
  over plain `http://127.0.0.1` (HTTP/1.1, no `Origin`), the key as an
  `X-Goog-Api-Key` header only (never `?key=`); any non-empty key is accepted.
  `initialize` lists all `authMethods` but not which is active. Without a key
  `session/new` fails `-32000 Authentication required` even with the keyring
  reachable (no silent OAuth). `--cloud_code_endpoint http://127.0.0.1:9`
  (closed) changes nothing in this mode: no request went to it at
  `session/new` or prompt, so the daemon always passes it as a guard. An
  API error (401) arrives as an `agent_message_chunk` `⚠ agent executor error: …`
  with `stopReason: end_turn`; an unreachable base URL makes the prompt hang
  (agy retries), ended by the inactivity timeout. The default model is
  `gemini-3.1-pro` (`thought_level` low/high); `session/set_config_option`
  accepted `gemini-4-hydrogen` (low/medium/high/xhigh, checked low and
  medium), `gemini-3.8-flash` (low/medium/high) and `gemini-4-neon` (high).
  On agy 1.5.29, OAuth mode advertises `gemini-helium` (no `-4-` prefix,
  low/medium/high/xhigh), while API-key mode still rejects `gemini-helium`
  (`Unknown model ID`), so `[automation].fallback_model` (default
  `gemini-4-hydrogen`) transparently falls back on API-key sessions.
  Not yet measured with a real key: a completed turn, tool permissions,
  `call_mcp_tool`, and whether the API-key agent touches a locked keyring.
- Multi-session concurrency (measured on agy 1.5.13): default single-process `agy acp`
  executes concurrent `session/prompt` calls across distinct sessions with accurate
  `sessionId` routing on `session/update` and `session/request_permission` and isolated
  `session/cancel`. Passing `--process-per-session` regressed second-session creation from
  0.02 s to 1.06 s, so single-process mode is kept.
- Mid-conversation `session/set_config_option` (measured): works for both `model` and
  `thought_level` while preserving earlier turn context.
- Attachments (measured): `type: "image"` (including 6 MiB raw / 8 MiB base64 PNG) and
  `type: "resource"` (`TextResourceContents`) work; PDF `BlobResourceContents` is ignored
  by agy 1.5.13.
- MCP loading (measured on agy 1.5.13): servers passed in ACP `session/new` `mcpServers`
  are declared **eagerly** with `call_mcp_tool` absent; when combined schemas exceed the
  eager budget (~87 smallest tools / ~1 KB each across 197 tools), larger tools (e.g.
  `slack` `conversations_history` and `nixos` `nix`) are silently dropped. Writing servers
  to `<agent_dir>/config/mcp_config.json` (`serverUrl` for HTTP/SSE, `command`/`args`/`env`
  for stdio) and sending `mcpServers: []` on `session/new` enables `call_mcp_tool` lazy
  loading with all tools intact and schemas kept on disk. OAuth-authenticated remote HTTP
  MCP servers read tokens from `<agent_dir>/antigravity-cli/mcp_oauth_tokens.json` (without
  it, `session/new` succeeds silently with 0 tools for that server; `hey-computer status`
  surfaces `MissingToken` warnings when expected OAuth tokens are absent);
  `agent.mcp_oauth_tokens_file` symlinks an existing token store into both the OAuth and
  automated private agent dirs.
  Lazy `call_mcp_tool` permission requests arrive with `name: "call_mcp_tool"`,
  `kind: "execute"`, and `rawInput: {ServerName, ToolName, Arguments}` (so `acp::tool_command`
  explicitly excludes `call_mcp_tool`, and `LanePolicy` gates `ServerName`). Stdio MCP
  children persist across `session/close` until `agy` exits (cleaned up by `Connection`'s
  process-group kill).
- MCP tool call timeout (measured): `agy` enforces a hardcoded `3m0s` timeout on individual
  MCP tool calls regardless of server-side activity. Long-running thread waits therefore cannot
  hold an MCP tool call open indefinitely: `mcp-threads` `wait_coding_sessions` clamps its
  inline grace window to `<= 120 s` (default `30 s`) and yields via `WAIT_CODING` into a
  daemon-watched `WaitingCoding` suspended turn.
- Workspace isolation & custom `--agent` (measured on agy 1.5.21): single-process `agy acp`
  accumulates every `session/new` `cwd` (plus its startup `cwd`) permanently into its global
  `Active Workspaces` list even after `session/close`, injecting `AGENTS.md` from all visited
  workspaces into `<user_rules>` of subsequent sessions. `agy 1.5.21` advertises
  `agentCapabilities._meta.antigravity.systemPrompt.append: true`; passing per-lane prompts
  in `session/new` `_meta.antigravity.systemPrompt.append` while keeping every session's
  `cwd` on the empty `session/` directory isolates all 5 lanes cleanly without
  `--process-per-session` latency and without `AGENTS.md`'s 24 KB truncation cap (verified
  with 26.7 KB). Launching with `--agent hey-computer` (`<agent_dir>/config/agents/hey-computer.md`
  listing `tools: [read_file, write_file, edit_file, run_command, search_web]`) strips the 9
  unused/clashing built-in tools (`invoke_subagent`, `define_subagent`, `manage_subagents`,
  `run_workflow`, `swarm`, `send_message`, `schedule`, `ask_question`, `update_steps`), all
  6 built-in `agy` skills, `<slash_commands>`, and `<subagents>`, while automatically keeping
  `manage_task` and lazy MCP tools (`call_mcp_tool`, `list_resources`, `read_resource`) with
  full `session/request_permission` enforcement on `run_command` and `call_mcp_tool`.

## Testing

- `tests/daemon.rs` runs `daemon::serve(config, socket, Arc<Recorder>, shutdown)` in-process,
  with the agent command `[CARGO_BIN_EXE_hey-computer, "debug", "mock-agent", script.json,
  "--log", mock.log]`. Covered: streamed chunks, an allowed permission, a deny-list refusal
  with the daemon's own message, warm-session follow-ups inside the TTL and DB-seeded replay
  after expiry, non-superseding concurrent requests
  (`a_newer_request_runs_concurrently_without_cancelling_the_running_one`), explicit `cancel`
  by ID vs speech-only bare `Cancel`, client hangup cancelling non-streaming `wait: true` and
  hidden `--caller` requests while interactive viewer `stream: true` disconnect detaches
  cleanly to background presentation
  (`viewer_stream_disconnect_detaches_to_background_and_explicit_cancel_still_works`), silent
  completion via `SILENT_OK` (suppressing notifications/TTS, dismissing active progress,
  persisting history, and enforcing denied-command, widget, and config-toggle guards in
  `silent_completion_*`), concurrent threads / `ask_user` / inbox steering / attach / lane
  isolation (`e2e_*`), crash and restart, inactivity timeout, malformed and oversized agent
  lines, malformed requests, a second client, a second daemon, a missing login (mock, in
  agy's words), a login that appears later without restarting the daemon, a missing agent,
  cold start, idle stop, a shutdown during a turn and during a hanging start (both must end
  within 2 s), concurrent requests during cold start (one start, not two), a config out of
  range, and a file at the socket path. The mock's `init_delay_ms` makes a slow start.
  `tests/cli.rs` runs the binary as a voice front end would (every refusal of an `ask` without
  `--print` must be a notification), alongside `tests/bridge.rs`, `tests/coding.rs`, and
  `tests/projects.rs`.
- Keep `cancel_turn`'s `tokio::select!` `biased` (per-session `SessionSubscription` updates
  and permission cancellations drained ahead of the prompt response) and the conductor run
  loop `biased` (completions before inbox/timers) so late chunks from a cancelled or steered
  turn never leak into the next turn on the same session.
- Real checks against agy cost the user's quota and run commands without confirmation: use
  only harmless prompts (one word, arithmetic, `hyprctl version`, a note in a scratch vault),
  a scratch `state_dir`, an own socket (`--socket` or `HEY_COMPUTER_SOCKET`), and a recording
  script as `present.notifier` and `present.viewer`. Never point a test at a real vault.
- The obsidian shim talks to a running Obsidian over `$XDG_RUNTIME_DIR/.obsidian-cli.sock`:
  keep it (and the obsidian-cli skill) out of real agy runs unless the runtime dir is a
  scratch one.
- Anything that opens a window belongs in a nested or headless compositor, not on the
  user's session.

## Never logged above debug

The automation API key is never logged at any level (`AgentEnv`'s `Debug` prints names only).
Request text, answer text, memory file contents, ambient desktop/browser context (window
titles, browser URLs/titles/page bodies), tool call arguments, attachment contents/base64,
recall queries/answers, MCP secret values, and the agent's stderr when it dies mid-request
(it can quote the request). `info` carries ids, sizes, timings and tool kinds (`tool call
(execute)`, `refused a sudo command`). Keep it that way: requests are spoken words and
answers can quote the user's notes; base64 payloads (attachments, browser screenshots, PDFs),
memory contents, and MCP secrets are never logged even at `trace`.

## Conventions

As in npu-dictate: comments explain why, not what; `tracing` for logs; hidden `debug …`
subcommands for checking one part on its own; `#[serde(default, deny_unknown_fields)]` on
every config section; few dependencies.
