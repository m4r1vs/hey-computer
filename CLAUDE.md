# CLAUDE.md

This file provides guidance to Claude Code (claude.ai/code) when working with code in this repository.

## What this is

A user daemon (Rust, edition 2024, tokio) that keeps one ACP agent process (`agy acp`, the
Antigravity CLI) warm and runs user requests concurrently as non-superseding threads:
`hey-computer ask` hands it a request, usually a speech transcript; the agent works on it
with tools; short answers or runtime `ask_user` questions use per-thread notifications (plus
optional DE/EN sentence-streamed TTS when asked via `--voice`), fast rich/widget answers
auto-open in the native GTK4 + WebKitGTK 6.0 viewer (`hey-computer-viewer`), and slower rich
answers show a focus-safe `#<id>` completion notification. README.md is the user-facing reference: command line, socket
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
cargo test --test daemon a_newer_request        # one integration test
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
  instead of leaking into final answers. `ask_user` pauses the turn in `NeedsAttention`,
  releases the compute slot, suspends `inactivity_timeout_secs`/`max_turn_secs` up to
  `threads.question_timeout_secs`, and resumes on `AnswerQuestion` or `--reply-to`. Supports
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
  `attach_to_thread`, `list_threads`, `read_thread`, `send_thread_message`, `check_inbox`, and
  `cancel_thread` over concurrent per-call tasks so `ask_user` never blocks `notify_user` or
  `list_threads`. Per-profile `mcp_servers` allowlists and per-lane MCP/threads boundaries are
  enforced on `call_mcp_tool` / `mcp_*` permission requests in `policy.rs`.
- `environment`: the agent's private `--gemini-dir` (settings.json, linked skills;
  the API-key agent's under `<state_dir>/automated/` with `modelProvider = "gemini"`),
  `restricted-workspace/`, `restricted-enrich-workspace/`, `subagent-workspace/`, `projects/`,
  the `0700` `artifacts/` scratch dir (age-pruned alongside `history_days`), and `workspace/`
  with the generated `AGENTS.md` (including `THREADS_INSTRUCTIONS` strictly for
  `Credential::OAuth`, `## Turn budgets`, and live `MEMORY: <used> / <max>` capacity header
  across `memory_file` + `memory_files`, automatically refreshed when idle if memory files
  change, or immediately via `Request::MemoryReload`). Rewritten before every agent start.
- `memory`: durable memory inspection (`inspect_memory`), atomic `0600` rewrites
  (`write_mutable_memory`), and deduplicated section-aware bullet appending
  (`append_memory_entry`) shared by `hey-computer memory` and the viewer's
  Memory Editor drawer (`--memory`), reusing `distill`'s path/budget/vault checks
  and never logging memory contents at any tracing level.
- `context`: opt-in per-turn ambient time (`localtime_r`), Hyprland active
  window/workspace, focused terminal/editor `/proc` CWD, live `tmux`
  session/window/pane metadata, and privacy-filtered browser context prepended inside
  `<untrusted_desktop_context>`, alongside `<untrusted_threads_context>` (active + 4 h recent
  visible threads), `<untrusted_conversation_history>` cold-replay blocks, `<modality
  source="voice">`, `<caller ...>`, project context/vault excerpts, and `<budget>` headers.
- `store`: private `0600` SQLite WAL + FTS5 database at
  `<state_dir>/history.db` (schema v7 with `turns`, `schedules`, `draft_checkpoints`, and
  `coding_sessions`; `turns` stores `lane IN ('thread', 'automated', 'caller', 'restricted')`,
  `needs_attention` status, `status_notes_json`, `pending_question_json`, `tool_icons_json`,
  `thread_hop`, `hidden`, `caller`, and `project_slug`; `PRAGMA secure_delete = ON`, automatic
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
  dismissed cleanly via `DismissThreadQuestion`), and `ThreadComplete` routing: short plain
  answers update the slot (`Reply`/`Copy`/`Open`), rich/long/widget turns within
  `threads.fast_return_secs` (or voice+widgets) auto-open `hey-computer-viewer` (`"Answer
  opened"` toast), and delayed rich completions show a focus-safe `#<id> · <headline>` notice
  (`THREAD_HEADLINE_MAX_CHARS = 90`, `Open`/`Reply`/`Copy`), while `Cancelled` quietly dismisses
  the slot. `Recorder` captures presentations in tests. `to_markup` cuts code spans out before
  pairing `**`, and `disarm_html` sanitizes HTML/images before rendering.
- `viewer`: native GTK4 + WebKitGTK 6.0 `hey-computer-viewer` (`src/viewer/`), using
  `spawn_attach_stream` (`Request::Attach`) on active/`needs_attention` threads to stream
  `ThreadSnapshot`, chunks, status notes, and `ask_user` prompts without cancelling on close;
  bottom composer supports `queue_prompt` (`Enter`), `steer_prompt` (`Ctrl+Shift+Enter` /
  **Steer now** with `interrupt: true`), inline `answer_question`, thread cancel, and slide-over
  History/Schedules/Projects/Memory drawers.
- `coding`: `src/coding/` (`[coding]`, `hey-computer coding`) discovers Claude Code and Antigravity
  sessions and orchestrates managed sessions (`ClaudeDriver` + `AgyAcpDriver` over `agy acp
  --process-per-session`), pairing an idle watchdog (`10 s` `AGY_WATCHDOG_INTERVAL`, 2
  consecutive `is_agy_conversation_idle` confirmations past `30 s` `AGY_IDLE_SILENCE_THRESHOLD`
  to synthesize completion when `agy` drops its RPC reply) with tmux `takeover`/`handback` and
  startup orphan reconciliation in `store`.
- `mock`: a scripted ACP agent, run as the hidden `debug mock-agent SCRIPT`, so the package
  installs one binary. Script format and log lines are documented at the top of `mock.rs`.
- `debug`: hidden commands that check one part at a time (`config`, `instructions`, `context`,
  `prepare`, `classify`, `present`, `prompt`, `mock-agent`).
- `nix/home-manager.nix`: the module (agent PATH including `cfg.package`,
  obsidian shim, `recall.enable`, `threads.*`, `projects.*`, `caller.*`, `coding.*`,
  `mcp.servers` lowering `{ file = ...; }` to `env_files`/`header_files`, skills, viewer
  launched via `systemd-run --user --scope`, service with `NoNewPrivileges`).
  `nix/module-check.nix` evaluates it in a minimal Home Manager configuration (`checks.module`).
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
  it, `session/new` succeeds silently with 0 tools for that server);
  `agent.mcp_oauth_tokens_file` symlinks an existing token store into the private agent dir.
  Lazy `call_mcp_tool` permission requests arrive with `name: "call_mcp_tool"`,
  `kind: "execute"`, and `rawInput: {ServerName, ToolName, Arguments}` (so `acp::tool_command`
  explicitly excludes `call_mcp_tool`, and `LanePolicy` gates `ServerName`). Stdio MCP
  children persist across `session/close` until `agy` exits (cleaned up by `Connection`'s
  process-group kill).

## Testing

- `tests/daemon.rs` runs `daemon::serve(config, socket, Arc<Recorder>, shutdown)` in-process,
  with the agent command `[CARGO_BIN_EXE_hey-computer, "debug", "mock-agent", script.json,
  "--log", mock.log]`. Covered: streamed chunks, an allowed permission, a deny-list refusal
  with the daemon's own message, follow-ups inside and outside the window, cancellation by a
  newer request, `cancel`, a client that hangs up, crash and restart, inactivity timeout,
  malformed and oversized agent lines, malformed requests, a second client, a second daemon,
  a missing login (mock, in agy's words), a login that appears later without restarting the
  daemon, a missing agent, cold start, idle stop, a shutdown
  during a turn and during a hanging start (both must end within 2 s), a correction while the
  agent starts (one start, not two), a config out of range, a file at the socket path. The
  mock's `init_delay_ms` makes a slow start. `tests/cli.rs` runs the binary as a voice front
  end would: every refusal of an `ask` without `--print` must be a notification.
- The late-chunk check in `a_newer_request_cancels_the_running_one` fails every time when
  neither `cancel_turn` nor `drain_stale` reads the cancelled turn's last update; keep the
  run loop `biased` (inbox first), or it passes by luck.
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
Request text, answer text, memory file contents, ambient desktop context (window titles),
tool call arguments, attachment contents/base64, recall queries/answers, MCP secret values,
and the agent's stderr when it dies mid-request (it can quote the request). `info` carries
ids, sizes, timings and tool kinds (`tool call (execute)`, `refused a sudo command`). Keep it
that way: requests are spoken words and answers can quote the user's notes; base64 payloads,
memory contents, and MCP secrets are never logged even at `trace`.

## Conventions

As in npu-dictate: comments explain why, not what; `tracing` for logs; hidden `debug …`
subcommands for checking one part on its own; `#[serde(default, deny_unknown_fields)]` on
every config section; few dependencies.
