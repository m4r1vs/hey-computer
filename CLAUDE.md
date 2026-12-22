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
`src/config.rs`, the module's options in `nix/home-manager.nix` and, for server keys,
`nix/nixos-server.nix` in sync when adding a key. When a wire type in `src/protocol.rs` (or a
type it embeds, or another root `server::openapi` covers, e.g. `store::DeviceRecord`,
`http::EnrollRequest`, `pty_ws::PtyClientControl`) changes, regenerate `docs/openapi.json`
(see Commands).

One binary, several roles (README "Deployment modes"): the **local daemon** above
(`hey-computer daemon`, the original mode); the **central server**, the same `daemon` with
`[server].enabled`, which keeps the agents, `history.db`, scheduler, messenger bridge and
coding sandboxes and adds an mTLS device API and a passkey dashboard (`src/server/`); the
**host node** (`hey-computer node`, `src/node/`) on each workstation, which keeps one outbound
mTLS WebSocket to the server, executes what the server routes to that machine (notifications,
viewer, clipboard, URLs, TTS, ambient context, `exec`, coding sessions) and owns the local Unix
socket there, proxying it to the server so existing front ends work unchanged; and **clients** (every other subcommand), which reach the local socket or the server's API
through `src/transport.rs` (`--remote`, `[client]`). The native **Android companion app**
(`android/`, `nix/android.nix`) connects as an enrolled `mobile` mTLS `/v1/ws` client with a
`VoiceInteractionService` overlay, bilingual EN+DE on-device STT, local fast-path phrases,
Live Update / schedule notifications (`phone_notify`), and optional non-root phone-control RPCs
(`phone_*` via `mcp-hosts`); see [`android/README.md`](android/README.md).

The repository is public. Never commit credentials, tokens, private keys or recorded agy logs:
they carry account and session identifiers. The owner's name, employer, e-mail address, host
names and similar otherwise-public details are fine. Test fixtures and mock scripts are
written by hand, never recorded from real sessions.

## Commands

Inside `nix develop` (cargo, clippy, rustfmt, rust-analyzer, alejandra, jq, Node 22, socat,
notify-send; `RUST_LOG=hey_computer=debug,info`):

```sh
cargo test                                      # unit + integration tests (mock agent)
cargo test --test daemon a_newer_request_runs_concurrently_without_cancelling_the_running_one
cargo clippy --all-targets --all-features -- -D warnings
cargo fmt --check
alejandra -q flake.nix nix/*.nix                # Nix formatting (never `nix fmt` without a path)
nix build                                       # ./result
nix flake check                                 # build+tests, clippy, rustfmt+alejandra, module
cargo run --quiet -- debug openapi > docs/openapi.json   # after changing a wire type
(cd dashboard && npm run check && npm test && npm run build)   # svelte-check+tsc, vitest, Vite
nix build .#android                             # offline Android APK + 9 JVM tests (unfree, not in flake check)
nix develop .#android                           # Android SDK 37.2, JDK 21, Gradle 9, adb, emulator
nix run .#android-emulator                      # launch pixel_8 API 37.2 AVD (x86_64-linux)
nix run .#android-install                       # sign with persistent local keystore & adb install -r
nix run .#android-sign                          # sign APK with persistent local PKCS12 keystore
nix run .#android-update-deps                   # refresh android/deps.json offline lockfile
```

`nix flake check` is the gate; every commit should pass it. Its checks are `build` (tests in
the debug profile), `clippy`, `fmt` and, on Linux, `dashboard` (`npm run check`, `npm test`,
`npm run build` offline), `module` (`nix/module-check.nix`) and `nixos-server-module`
(`nix/nixos-server-check.nix`). Unfree Android SDK packages are isolated in `pkgsAndroidFor`
(`allowUnfree = true`, `android_sdk.accept_license = true`), so `nix flake check` and
`devShells.default` stay free-only; run `nix build .#android` explicitly when changing
`android/` or wire types. Flakes only see git-tracked files: `git add` new files (at least
`git add -N`) before building.

## Deployment (`NixConfig` & GCP `brainix`)

This repo is consumed as a flake input (`github:m4r1vs/hey-computer`) by `~/NixConfig`
(`github:m4r1vs/NixConfig`, `main`):

- **Central server (`brainix`)**: `x86_64-linux` GCP VM (`e2-standard-2`, **2 vCPU**, 8 GiB RAM,
  `europe-west1-b`, GCP project `nixner`), configured in `~/NixConfig/hosts/brainix/{default,hey-computer}.nix`
  via `inputs.hey-computer.nixosModules.server` (`packages.x86_64-linux.{server,messenger-bridge}`).
  Reached over IAP-only SSH (`ssh brainix`, which requires `gcloud` from `nix develop ~/NixConfig`).
  OS updates are activated by `comin` polling `NixConfig` `main` (with `nix.settings.max-jobs = 1`).
- **Workstations (Host Nodes)**: `worknix` (NixOS Linux, `mode = "node"`), `desknix`/`nixpad`
  (NixOS Linux), and `nixbook` (`aarch64-darwin`, `mode = "node"`, native macOS viewer), wired in
  `~/NixConfig/home-manager/modules/hey-computer.nix` via `inputs.hey-computer.homeManagerModules.default`.

**Never rely on `brainix` compiling `hey-computer` on-VM** — it only has 2 vCPUs, so Rust builds
there take forever. Always build the `brainix` system closure locally on an `x86_64-linux`
workstation and push it to `brainix` **before** pushing `NixConfig` `main` (so `comin` finds
every store path already in `/nix/store` and switches in seconds with zero compilation):

```sh
# 1. After passing `nix flake check`, committing, and pushing `hey-computer`:
cd ~/NixConfig
nix flake update hey-computer
# 2. Build brainix locally:
nix build .#nixosConfigurations.brainix.config.system.build.toplevel --out-link /tmp/brainix-toplevel
# 3. Copy the closure to brainix over IAP SSH BEFORE pushing NixConfig main:
nix develop -c nix copy --no-check-sigs --to ssh-ng://brainix /tmp/brainix-toplevel
rm -f /tmp/brainix-toplevel
# 4. Commit and push NixConfig main, then optionally trigger immediate activation:
git add flake.lock && git commit -m "flake(hey-computer): bump ..." && git push origin main
nix develop -c ssh brainix 'sudo comin fetch && comin status'
```

### Inspecting threads, transcripts & server state (`brainix`)

To inspect a thread (`#<id>`):

1. **Quick metadata & final answer (from any enrolled workstation):**
   ```sh
   hey-computer tasks show <id> --json                       # request, answer, session_id, status_notes, origin_host
   hey-computer history --no-threads --all --include-hidden --json -n 60
   hey-computer server audit --limit 50                      # metadata-only server audit log
   ```
   Local workstation Host Node `exec` audit trail (metadata only — `argv0`, `cmd_sha256`, byte counts, exit code):
   ```sh
   journalctl --user -u hey-computer-node.service --since "1 hour ago" --no-pager | grep "conversation_id=<id>"
   ```

2. **Full SQLite DB, AGY tool-call transcripts & server artifacts on `brainix` (read-only):**
   `ssh brainix` tunnels via IAP (`gcloud`), so invoke it from `~/NixConfig`'s devShell (always `cd ~/NixConfig` first so its `git-hooks.nix` `shellHook` does not write hooks into this repo):
   ```sh
   # Query turns & audit_log in history.db (state dir is owned by hey-computer; read via sudo -n):
   (cd ~/NixConfig && nix develop -c ssh brainix \
     'sudo -n sqlite3 -readonly -json /var/lib/hey-computer/state/history.db "SELECT * FROM turns WHERE conversation_id=<id> ORDER BY id;"')

   # Stream the full AGY transcript for a turn's session_id locally (inspect with jq; brainix has no python3 in root PATH):
   (cd ~/NixConfig && nix develop -c ssh brainix \
     'sudo -n cat /var/lib/hey-computer/state/agy/antigravity-cli/brain/<session_id>/.system_generated/logs/transcript_full.jsonl') \
     > /tmp/thread_<id>.jsonl
   ```
   Key server paths on `brainix` under `/var/lib/hey-computer/state/`:
   - `history.db` — SQLite store (`turns`, `audit_log`, `schedules`, `coding_sessions`, `devices`, `draft_checkpoints`).
   - `agy/antigravity-cli/brain/<session_id>/.system_generated/logs/{transcript.jsonl,transcript_full.jsonl}` — full ACP turn log (model thinking, every tool call + arguments + results); large spooled tool outputs live in `.../.system_generated/steps/<N>/output.txt`.
   - `artifacts/` — server `$HEY_COMPUTER_ARTIFACTS_DIR`.
   - Daemon logs: `(cd ~/NixConfig && nix develop -c ssh brainix 'sudo -n journalctl -u hey-computer.service --since "1 hour ago" --no-pager')`.

   Never commit or paste raw `transcript*.jsonl` payloads into the repository (public repo — they carry account/session identifiers and private content).

## Architecture

One Cargo package (no workspace), four binaries: `hey-computer` (`daemon`, `node`, `ask`,
`cancel`, `status`, `speak`, `distill`, `memory`, `view`, `history`, `last`, `tasks`, `recall`,
`schedule`, `draft`, `projects`, `coding` (incl. `coding attach`), `browser`, `enroll`,
`renew-cert`, `server` (`enroll-token`, `bootstrap-passkey`, `devices`, `revoke`, `audit`,
`ca-info`, `init-pki`), hidden `mcp-ui`, `mcp-threads`, `mcp-hosts`, `viewer-bridge` and
`debug` (incl. `debug openapi`); no WebKitGTK, and GTK4 only through the default `viewer`
feature's dark-theme probe in `viewer_core::palette`), `hey-computer-viewer` (native GTK4 +
WebKitGTK 6.0 viewer with `application_id = "hey_computer.answer"`, `NON_UNIQUE`; feature
`viewer`), `hey-computer-bridge`, and `hc-sandbox-runner` (the coding-sandbox helper). Flake
packages: `default` (Linux: all four, `hey-computer-bridge` in the `bridge` output; Darwin:
`hey-computer` alone, `--no-default-features`), Linux `server` (headless,
`--no-default-features`: `hey-computer`, `hc-sandbox-runner`, `hey-computer-bridge`),
`dashboard` (the Vite build), `messenger-bridge` (`hey-computer-bridge` wrapped with
`hey-computer-baileys-reader` (Node 22 + Baileys v7) and `signal-cli` for strictly read-only
WhatsApp & Signal context and phone self-chat) and `tts` (`tts/hey-computer-tts.cpp`, sherpa-onnx),
and Darwin `viewer` (the SwiftUI viewer in `macos/HeyComputerViewer`). Socket ownership: in
local and server mode `daemon` owns the socket; on a host node `node` owns it (`node.socket`,
default the same path) and proxies; every other subcommand is a client.

- `protocol`, `ipc`: the JSON-lines socket protocol (documented at the top of
  `protocol.rs` and in README) and the client side. `lines`: bounded line reading shared by
  both ends. The same `Request`/`Reply` also travel over the server's `POST /v1/rpc`,
  `/v1/rpc/ndjson` and `GET /v1/ws` (`WsClientFrame`/`WsServerFrame`, `WS_PROTOCOL_VERSION`,
  node frames `NodeRpc`/`NodeRpcResult`/`NodePresence`/`PushEvent`/`NodeCodingEvent`), so a
  change here is a change to the device API and to `docs/openapi.json`.
- `daemon`: binds `$XDG_RUNTIME_DIR/hey-computer.sock` (0600) **before** preparing the agent
  directory, so a second daemon is refused without touching the first one's files; then
  serves clients (`Ask`, `Attach`, `AnswerQuestion`, `Cancel`, `Status`, `Speak`, internal
  `Thread*`, `Projects*`, `Coding*`, etc.) and hands requests to the conductor.
  For non-`caller` `Ask { stream: true }` clients (such as `hey-computer-viewer`), client
  disconnect or write failure detaches passively (`detach_to_present = true`, draining any
  raced terminal fallback via `detach_stream_rx`) so the turn completes via background
  desktop presentation rather than cancelling; non-streaming `wait: true` and hidden
  `--caller` streams still cancel on disconnect.
  Every `Request`, from every surface, goes through `dispatch_request(svc, request, CallerTrust,
  reply_tx)` over the shared `DaemonServices`: `CallerTrust::LocalUnix` (the Unix socket),
  `MtlsDevice(AuthenticatedDevice)` (the server's API and WebSocket, with the enrolled
  `DeviceRole`), `SandboxCaller { session_id, sandbox_id, project_slug }` (the caller socket).
  `SandboxCaller` is a fail-closed allowlist at the top of `dispatch_request_inner`: only `Ask`
  (rewritten with forced fields — `depth: 1`, `caller_cwd: /workspace`,
  `orchestrated_session_id`, the session's project — refusing host-path attachments and a
  `reply_to` the session does not own, `CallerTokenRegistry::owns_turn_id`) and `CodingStatus`
  for its own session; anything else is refused and audited as `sandbox_caller_denied`.
  `is_admin_authorized` (true only for `LocalUnix`) gates `DeviceCreateEnrollToken`,
  `DeviceRevoke` and `PasskeyBootstrapCreate`, so over RPC these work on the local socket only
  (the dashboard has its own step-up-gated handlers for tokens and revocation).
  `authorize_coding_request` (SEC-4) builds the server-side `NodeExecAuth` for coding RPCs:
  denied for `SandboxCaller`, a `HostNode` device only on `sandbox` or its own host, and
  `LocalUnix` only from a live human thread turn or the direct human CLI. When adding a
  `CallerTrust` variant or a trust decision, list the variants explicitly as
  `is_admin_authorized`, `actor_label` and `authorize_coding_request` do, so the compiler finds
  every place to decide; do not add `_ =>` arms to trust decisions. With `[server].enabled`
  the daemon also calls `server::spawn` after binding, and the presenter it hands the
  conductor is always wrapped in `server::routing::MultiHostPresenter`.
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
  instead of leaking into final answers. Standalone `WAIT_CODING` (yielding for daemon-watched
  coding sessions) wait sentinels are held back and silently stripped across thought, tool, and
  finalization boundaries. Interactive silent completion
  (`present.allow_silent_completion`, `SILENT_OK`) lets visible human apparent-action turns
  complete without notifications or TTS: `could_be_suppressed_prefix` holds back streamed
  chunks/TTS only while buffered text can still match `SILENT_OK`, safety guards refuse
  suppression if any command was denied or any widget was emitted, and it is disabled on
  `automated`, `restricted`, `caller`, scheduled, or explicit-`suppress_token` turns; matched
  turns keep their warm session, persist as `Completed`, and emit `ThreadSilentComplete`.
  Detached `Sink::Stream` turns continue running and finish through focus-safe background
  presentation (`fast_return_secs = 0.0`). `ask_user` pauses the turn in `NeedsAttention`,
  releases the compute slot, and resumes on `AnswerQuestion` or `--reply-to` (up to
  `threads.question_timeout_secs`).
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
  enrichment and triage, phone self-chat, distill, replies to them) runs in a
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
  `[mcp.<name>]` stdio/HTTP/SSE definitions (reserving `"mcp-ui"`, `"threads"` and `"hosts"`
  for internal stdio servers; `threads` and `hosts` only on the human agent), loading
  `env_files` / `header_files` at prepare time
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
  requests in `policy.rs`. Internal `mcp-hosts` (`run_stdio_hosts_server`, `HostsToolCall`)
  exposes `list_hosts`, `probe_host_context`, `host_exec`, `host_present`,
  `host_clipboard_copy` and `host_open_url`, sent as `Request::Host*` requests that the daemon
  forwards to connected host nodes through `NodeRegistry::call_rpc` (see `server::nodes`).
- `environment`: the agent's private `--gemini-dir` (`settings.json` with credential-split
  `toolPermission` — `"always-proceed"` for `OAuth` when isolated from restricted notification
  lanes, `"request-review"` for `ApiKey` and for `OAuth` under `SameAsOAuth` with
  `notifications.enabled` — plus native `"permissions": { "deny": ["command(<w>)"] }` unioned
  after `agent.settings` merge, managed custom agent
  `config/agents/hey-computer.md` enabling native subagents/workflows alongside managed
  `config/agents/research.md`, linked skills, and optional `mcp_oauth_tokens.json` symlink
  shared across both OAuth and ApiKey agents; the API-key agent's under
  `<state_dir>/automated/` with `modelProvider = "gemini"`),
  the empty `session/` working directory (used as `cwd` for `agy acp` and every
  `session/new` when `_meta.antigravity.systemPrompt.append` is advertised, preventing
  single-process `agy acp` cross-workspace `AGENTS.md` leakage), plus legacy fallback
  `triage-workspace/`, `restricted-workspace/`, `restricted-enrich-workspace/`,
  `workspace/` (with generated `AGENTS.md`), `projects/`, and
  the `0700` `artifacts/` scratch dir (age-pruned alongside `history_days`). Per-lane
  instructions (including `SILENT_COMPLETION_INSTRUCTIONS` when
  `present.allow_silent_completion` is enabled and `THREADS_INSTRUCTIONS` strictly for
  `Credential::OAuth`—never on `Credential::ApiKey`—plus ambient desktop/browser context
  guidance and live `MEMORY: <used> / <max>` capacity header across `memory_file` +
  `memory_files`) are automatically refreshed when idle if memory files change, or
  immediately via `Request::MemoryReload`, and rewritten before every agent start.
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
  source="voice">`, `<caller ...>`, and project context/vault excerpts.
- `store`: private `0600` SQLite WAL + FTS5 database at
  `<state_dir>/history.db` (schema v13 with `turns`, `schedules`, `draft_checkpoints`,
  `coding_sessions`, and the centralization tables from `SCHEMA_V11`: `devices`,
  `enrollment_tokens` (`token_hash`, single-use), `audit_log` (metadata-only,
  `append_audit_event`), `webauthn_credentials` and `web_sessions` (`session_hash`,
  `step_up_until`); `turns` also has `origin_device_id`/`origin_host`/`origin_platform`/
  `origin_location`, `coding_sessions` `target_host` and `sandbox_id`; `turns` stores
  `lane IN ('thread', 'automated', 'caller', 'restricted')`,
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
  `coding`. Migrations live in one `migrate()` as cumulative `if version < N` steps inside one
  transaction, additive where possible (`ALTER TABLE … ADD COLUMN` guarded by
  `pragma_table_info`), ending in `user_version = DB_SCHEMA_VERSION`; a schema change bumps
  `DB_SCHEMA_VERSION` and adds a step. A database newer than the
  binary is refused (no downgrade), and read-only openers refuse an older one until the
  daemon has migrated it.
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
- `policy`: `LanePolicy` (`standard`, `restricted`, `caller` — with `allow_threads`
  enabled only on visible human `standard` turns) + deny list matched as command words through
  wrappers, `sh -c`, pipes and `$(…)`, and behind `systemd-run`. A courtesy, not a boundary.
  Host-node `exec` additionally always applies `MANDATORY_NODE_EXEC_DENY` (`sudo`, `su`, …;
  SEC-5) through `with_mandatory_node_exec_deny` / `denied_node_exec_word`, even with
  `permissions.deny = []`, on the server (`NodeRegistry::call_rpc`) and again on the node.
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
  pairing `**`, and `disarm_html` sanitizes HTML/images before rendering. The daemon wraps the
  presenter in `server::routing::MultiHostPresenter`, which passes everything through to it
  while no host node is connected.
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
  `elicitation/create` → `NeedsAttention` / `CodingAnswer`), pairing a `10 s`
  `ACP_WATCHDOG_INTERVAL` child-exit (`try_wait()`) watchdog with tmux `takeover`/`handback`
  and startup orphan reconciliation in `store`. In server mode a session has a target
  (`protocol::CodingTarget`: `auto`, `sandbox`, `local`, `local:<host>`; `coding start --target`,
  `--repo`): `CodingManager::resolve_coding_target` resolves `auto` per `[coding.routing]`
  (`CodingRoutingConfig`: probe the origin node, then the active unlocked coding desktop, with
  `NodeRpc::CodingCheckRepo` when `prefer_local_when_repo_exists`; else the sandbox when
  enabled, else the daemon itself). Node-side sessions run in `node::coding`.
- `coding::sandbox` + `hc-sandbox-runner` (`[coding.sandbox]`; README calls it a prototype):
  `SandboxBackend` with `BwrapSandboxBackend` (direct `bwrap`, local dev/fallback),
  `RunnerSocketSandboxBackend` (talks to `hc-sandbox-runner` over a Unix socket, `0660`,
  4-byte length-prefixed JSON `RunnerRequest`/`RunnerResponse`, fds passed with
  `send_fds_over_unix`) and the in-memory `FakeSandboxBackend` (real local PTY, no `bwrap`)
  that the integration tests use, so real isolation is not exercised by `cargo test`. Isolation
  per the code: `bwrap --unshare-all --unshare-net --die-with-parent --new-session`, a
  worktree at `/workspace`, allowlisted read-only binds (`reject_sensitive_bind_path`),
  `SANDBOX_FORBIDDEN_ENV` unset, secrets read-only under `/run/hc-sandbox/secrets`, the VPN
  GitLab socket only for `CredentialScope::VpnGitlab`, and cgroup v2 limits (delegated cgroup,
  else `systemd-run --user --scope`); the runner runs as a separate user only because the
  NixOS module makes it so. The sandbox calls back through the caller socket
  (`HEY_COMPUTER_CALLER_TOKEN`, `HEY_COMPUTER_CALLER_SOCKET`; see `server::caller_auth`).
- `coding::pty`, `server::pty_ws`, `coding attach`: `GET /v1/coding/{id}/pty?cols&rows` (mTLS
  only) reserves a PTY before the upgrade (`PtyAttachBackend::reserve_pty`, RAII
  `PtyReservation`; sandbox sessions only, one attach per session, else 409), then bridges
  binary frames (raw bytes, `MAX_PTY_FRAME_BYTES`) and text control frames
  (`PtyClientControl::Resize`, `PtyServerControl::{Exit, Error}`); revocation closes with
  `WS_CLOSE_REVOKED` (4403). `coding/pty.rs` opens the PTY (`open_local_pty`,
  `clamp_pty_size`). The client is `coding_attach_cmd` in `main.rs`
  (`RemoteClient::coding_pty_ws_url`, raw mode via `TermiosGuard`, resize on `SIGWINCH`).
- `server` (`src/server/`, only with `[server].enabled`): `server::spawn` binds two listeners
  next to the Unix socket and returns `ServerHandles` (bound addresses, `PrivateCa`, plus the
  node registry, caller tokens, OAuth store, pairing manager and health cache for tests).
  `http::api_router` (`server.api_listen`): `POST /v1/rpc` (non-streaming; streaming requests
  are refused by `is_streaming_http_rejected`), `POST /v1/rpc/ndjson`, `GET /v1/ws`,
  `GET /v1/coding/{id}/pty`, `POST /v1/cert/renew`, `GET /v1/whoami`, each handler calling
  `require_mtls` and dispatching as `CallerTrust::MtlsDevice`; no rate limit.
  `http::dashboard_router` (`server.dashboard_listen`): `/api/v1/auth/*` (status, login,
  register, step-up, logout), `/api/v1/devices` (+ `enroll-token`, `{id}/revoke`),
  `/api/v1/audit`, `/api/v1/integrations/*` (health, agy login, Claude token, pairing with an
  SSE `pair/stream`, Google Workspace, Spotify, tablet, VPN GitLab), `/api/v1/oauth/{provider}/*`,
  the token-gated `POST /api/v1/enroll`, and the embedded app as fallback. Auth is **per
  handler, not middleware**: `require_web_session`, `require_origin_and_csrf` on mutations,
  `require_step_up` on sensitive ones, `RateLimiter` on auth/enroll/credential routes; a new
  handler must call the right ones itself. Only the API handlers and the caller socket call
  `daemon::dispatch_request`; no `dashboard_router` handler does, so a browser session cannot
  reach the agent, and `tests/dashboard_backend.rs` pins the dashboard's route set. Both
  routers cap bodies at `MAX_REQUEST_LINE` and add `security_headers`. TLS is
  terminated here (`api_tls_cert`/`api_tls_key`, TLS 1.3, client certs verified against the CA)
  or by a reverse proxy; `ServerConfig::validate` refuses a plain API listener unless
  `trust_proxy_mtls_headers` and a loopback bind, and a plain dashboard unless loopback.
- `server::ca`: `PrivateCa` (ECDSA P-256 via `rcgen`, `ca.key` `0600` / `ca.crt` in
  `server.pki_dir`, default `<state_dir>/pki`; `server init-pki`). `sign_client_csr` keeps only
  the CSR's key and sets CN = device id, OU = `DeviceRole`, client-auth EKU, a random serial,
  validity `server.cert_validity_days`. Enrollment: `server enroll-token` (local socket) or the
  dashboard mints a single-use token stored as `token_hash`; `POST /api/v1/enroll`
  (`dashboard_enroll`, rate-limited) claims it atomically (`claim_enrollment_token`) and
  returns the signed certificate; the client writes it with `hey-computer enroll` to
  `client.cert_dir`. Renewal is `POST /v1/cert/renew` (`api_cert_renew`, mTLS, same id and role;
  `hey-computer renew-cert`, or the node by itself).
- `server::auth`: `authenticate_mtls_request` on every API request: the certificate from the
  TLS session (`PeerClientCertDer`) or, only with `trust_proxy_mtls_headers`, from
  `X-SSL-Client-Verify: SUCCESS` + `X-SSL-Client-Cert` (`extract_proxy_mtls_cert_der`); then
  CA signature and validity (`verify_client_cert_der`), the device by serial
  (`get_device_by_cert_serial`, revoked → 403) and the fingerprint, each denial audited.
  Dashboard: passkeys via `webauthn_rs` (`WebAuthnState`, single-use in-memory challenges;
  the first passkey needs a `server bootstrap-passkey` token, a `web`-role enrollment token);
  session cookie `__Host-hc_session` (`hc_session` without `cookie_secure`; `HttpOnly`,
  `SameSite=Strict`), stored only as `sha256_hex` in `web_sessions`; `verify_origin_header`
  against `rp_origin`; CSRF header `x-hc-csrf` carrying `csrf_token_for_session` (derived from
  the session token, not stored); step-up window `server.step_up_ttl_secs`; per-IP
  `RateLimiter` (`auth_rate_limit_per_min`), with `client_rate_limit_ip` trusting forwarded
  headers only behind a loopback proxy.
- `server::caller_auth`: sandbox callback tokens (`hc_ct_…`, `CallerTokenRegistry`, in memory,
  keyed by SHA-256, scoped to one session and sandbox, TTL `coding.sandbox.idle_ttl_secs`,
  revoked with the session) accepted only on the Unix socket `coding.sandbox.caller_socket`
  (started only when the sandbox is enabled; `POST /v1/caller/ask`, `/v1/caller/status`),
  never on the API listener; requests run as `CallerTrust::SandboxCaller` (see `daemon`).
- `server::ws`, `server::nodes`: `/v1/ws` sends `WsServerFrame::Hello` first, then carries
  JSON text frames (`op`-tagged; at most `MAX_CONCURRENT_WS_REQUESTS` in flight). A
  `HostNode` connection registers in `NodeRegistry` (a newer connection replaces the old) and
  may send node frames (presence, RPC responses, dismissals, coding events); other roles may
  not. `NodeRegistry::call_rpc` is the gate for everything sent to a node: SEC-4 lane check
  (`rpc_requires_human_thread`, `is_human_exec_auth`: human actor, thread lane, live turn;
  `UnauthorizedLane`), the SEC-5 exec deny floor (`DeniedCommand`), the node's capability,
  a timeout; `resolve_rpc` accepts a reply only from the owning connection, and coding events
  are attributed to the mTLS device, never a client-supplied id. Revoking a device
  (`revoked_device_tx`) closes its socket with 4403. `push_event`/`broadcast_dismiss` send
  `PushEvent`s; `active_unlocked_desktop` picks the target for routed presentations.
- `server::routing` (unrelated to the profile `routing` module): `MultiHostPresenter` wraps the
  local `Presenter`. It remembers each turn's origin device (`record_turn_origin`); with no
  origin and no connected node everything goes to the local presenter. Otherwise status goes to
  the origin only, fast or voice completions to the origin, long completions, briefs,
  `ask_user` questions and drafts to the most active unlocked desktop node; dismissals are
  broadcast. When no node can take it, `enqueue_offline` keeps it in a bounded in-memory queue
  (`MAX_OFFLINE_QUEUE_LEN = 64`, oldest dropped) that **nothing consumes**:
  `drain_offline_queue` is called only by tests.
- `server::{health, oauth, pairing}`: the connections hub's backend. `HealthCache` (10 s TTL)
  over `probe_all_integrations` (`IntegrationId`: agy, Claude, Google Workspace, Linear,
  Spotify, WhatsApp, Signal, tablet, VPN GitLab, Obsidian, Slack MCP; results secret-free,
  SEC-10). `PendingOAuthStore` (in memory, single-use `state`, PKCE S256, 5 min) for
  `OAuthProvider::{GoogleWorkspace, Linear, Spotify}` incl. Linear via MCP dynamic client
  registration; tokens written with `atomic_write_0600`. `PairingManager`: one job at a time
  (WhatsApp/Signal QR pairing streamed as `PairEvent`s over SSE, headless `agy` login, Claude
  token, tablet pairing, Spotify credentials, VPN GitLab login), child process groups killed on
  cancel or drop.
- `server::ssrf`: `validate_public_https_endpoint` (+ `_dns`) for outbound URLs taken from
  remote metadata (OAuth discovery/registration in `oauth.rs`): HTTPS only (plain HTTP to
  loopback only with `allow_loopback_http`), no
  internal/special names, every resolved address public (`is_forbidden_ipv4`/`_ipv6`), and
  `PublicIpDnsResolver` pins the request to the validated addresses (no DNS rebinding).
- `server::assets`: `EmbeddedDashboardAssets` (`rust-embed` of `dashboard/dist`) or
  `server.integrations.dashboard_dir` (confined reads, `read_confined_file`), served with
  `DASHBOARD_CSP` (`default-src 'self'`, `connect-src 'self'`, `worker-src 'none'`,
  `frame-ancestors 'none'`, …), immutable caching for `assets/*`, SPA fallback to
  `index.html`, JSON 404 under `/api` and `/v1`.
- `server::openapi`: `openapi_document()` builds `docs/openapi.json` (OpenAPI 3.1) for the
  device API plus `POST /api/v1/enroll`: paths, status codes and prose by hand, component
  schemas from the wire types via `schemars` (twice: what a client sends and what it receives;
  differing types get an `Out` copy). Printed by `debug openapi`; `REGENERATE_COMMAND` is the
  command above. Tests: `openapi_spec_is_current` (committed file = generator output),
  dangling `$ref`s, discriminator mappings, serialized values vs their schemas, and
  `tests/server.rs` `openapi_paths_are_routed`. They do **not** catch a route added to a router
  but not to the document, or status codes and prose that no longer match a handler: update
  `openapi.rs` by hand when you touch a route.
- `node` (`src/node/`, `hey-computer node`): `run` sets `PR_SET_NO_NEW_PRIVS` on Linux
  (`apply_no_new_privs`; not a sandbox), needs `[client].api_url` and an enrolled certificate,
  and keeps one mTLS WebSocket to `/v1/ws` (reconnect with jittered backoff
  `node.reconnect_base_ms`..`node.reconnect_max_ms`; `NodePresence` every
  `node.heartbeat_secs`, from `node.presence_cmd` or the macOS probe; `maybe_renew_cert`
  within `node.cert_renew_before_days`). The local compat socket (`node.socket`, `0600`) takes
  one `Request` per connection, adds origin (host, platform, `location_tag`, ambient context)
  and inlines attachments for `Ask` (`attachments::inline_all`), and forwards it as a
  `WsClientFrame::Request` (a local client hanging up sends `CancelRequest`). `handlers`
  executes `NodeRpc`s (`dispatch_node_rpc_with_coding`), each behind a `[node.capabilities]` switch:
  context, present (speech only with `tts`), dismiss, clipboard, open URL (http/https only),
  viewer, `exec`, coding.
  `exec::execute_node_command` re-checks on the node what the server checked (`allow_exec`, the
  server-sent `NodeExecAuth` lane, the mandatory deny floor) and runs `sh -c` in its own process
  group with `node.exec_timeout_secs` and `node.exec_max_output_bytes`. On macOS presentations
  go to the viewer's `viewer.sock` (fallback `osascript`), clipboard/open via `pbcopy`/`open`.
- `transport` (`src/transport.rs`): `Transport::resolve(config, socket, force_remote)` picks
  `LocalSocket`, `NodeProxySocket` (a node's compat socket: state is remote, so never fall back
  to a local `history.db`) or `Remote` (`RemoteClient`: `/v1/rpc`, `/v1/ws`, `/v1/whoami`,
  `/v1/cert/renew`, the PTY URL, `/api/v1/enroll` on `dashboard_url`), from `--remote` and
  `[client]` (`api_url` / `HEY_COMPUTER_API_URL`, `dashboard_url`, `cert_dir`,
  `server_ca_cert`, `prefer_local_socket`). `build_client_tls_config`: TLS 1.3, web PKI roots
  plus `server_ca_cert`, client certificate from `cert_dir`.
- `dashboard/`: Svelte 5 + Vite app, the connections hub: passkey login (`AuthGate`,
  `StepUpModal`) and two pages, `routes/Connections.svelte` and `routes/Devices.svelte`, which
  poll REST endpoints through `lib/api.ts` (`apiFetch`, same-origin, `X-HC-CSRF` on mutations)
  and `lib/poll.ts` (`startVisiblePolling`, only while the tab is visible); pairing progress
  arrives over SSE. Tests are vitest (`src/**/*.test.ts`). `npm run build` writes
  `dashboard/build` (gitignored); the committed `dashboard/dist` is a placeholder page, so a
  plain `cargo build` embeds the placeholder, and only the flake (`mkDashboard`, copied into
  `dashboard/dist` in `preBuild` of the Linux `default` and of `server`) or `dashboard_dir`
  serves the real app. A new npm dependency changes `npmDepsHash` in `flake.nix`.
- `android/` & `nix/android.nix`: native Kotlin + Jetpack Compose Material 3 Expressive
  companion app (`io.github.m4r1vs.heycomputer`; see [`android/README.md`](android/README.md)
  for emulator, Samsung Galaxy S24 Ultra / Wireless Debugging ADB, signing, and architecture).
  Built offline via `mitmCache` (`android/deps.json`), signed for physical devices with a
  persistent local PKCS12 keystore (`android-sign`/`android-install`). `OpenApiContractTest`
  validates wire models against `docs/openapi.json` during both `gradle testDebugUnitTest` and
  `nix build .#android`. Over mTLS `/v1/ws` as `DeviceRole::Mobile`, it advertises live
  `NodeCapabilities` (`phone_clock`, `phone_device`, `phone_notifications`, `phone_ui`,
  `phone_notify`, `clipboard_copy`, `open_url`), enforces `SEC-4` (`Actor::Human` +
  `Lane::Thread`) alongside the server and an in-app kill switch (`remoteControlEnabled`),
  and receives `PushEvent::{Present,Dismiss}` for detached/scheduled turns with reconnect
  replay. **Never** set `android:isAccessibilityTool="true"` on
  `harness_accessibility_service.xml` (Play Protect flags sideloaded APKs).
- `viewer_core`, `viewer_bridge`, `macos/`: `viewer_core` (`loader`, `stream`, `actions`,
  `palette`) is the toolkit-free viewer logic shared by `hey-computer-viewer` and the hidden
  `viewer-bridge`, a stdio NDJSON sidecar (`{"id","cmd"}` → `{"id","ok","data"|"error"}` plus
  `{"event","stream_id","data"}`) that resolves its transport like any client.
  `macos/HeyComputerViewer` is a Swift package (SwiftUI app, `hey-computer-viewer` CLI,
  `ViewerShared`) that runs `hey-computer viewer-bridge` as a child and receives node
  presentations over `viewer.sock`; built by the flake's Darwin `viewer` package.
- `nix/nixos-server.nix` (`nixosModules.server` = `default`, `services.hey-computer`): the
  server as a dedicated-user system service, optional headless keyring, messenger bridge,
  Obsidian sync, `hc-sandbox-runner` (own user, delegated cgroup slice) and
  `hey-computer-init-pki`; nginx with separate API (client certificate required, TLS 1.3) and
  dashboard hosts; `settings` rendered to TOML and checked at build time with
  `hey-computer debug config` (`checkedConfig`), so an unknown key fails the build; assertions
  on state dirs, domains, relying party, sandbox user and a read-only bridge.
  `nix/nixos-server-check.nix` (`checks.nixos-server-module`) evaluates good and deliberately
  bad configurations and runs `debug config` and `server init-pki` on the result.
- `mock`: a scripted ACP agent, run as the hidden `debug mock-agent SCRIPT`, so the package
  needs no extra binary for it. Script format and log lines are documented at the top of
  `mock.rs`.
- `debug`: hidden commands that check one part at a time (`config`, `instructions`, `context`,
  `browser-context`, `prepare`, `classify`, `present`, `prompt`, `openapi`, `mock-agent`).
- `nix/home-manager.nix`: the module (agent PATH including `cfg.package` and `poppler-utils`
  when `browser.enable`, obsidian shim, `recall.enable`, `browser.enable`, `context.browser`,
  `present.allowSilentCompletion`, `present.remarkableCommand`, `present.remarkableDir`,
  `threads.*`, `projects.*`, `caller.*`, `coding.*` including `claudeAcpBin`/`claudeChrome`/`direnv`, `mcp.servers` lowering `{ file = ...; }`
  to `env_files`/`header_files`, skills, viewer launched via `systemd-run --user --scope`,
  service with `NoNewPrivileges`; `mode = "daemon" | "node"` with `client.*` and `node.*`
  options, the node running as `systemd.user.services.hey-computer-node` on Linux or
  `launchd.agents.hey-computer-node` on macOS). `nix/module-check.nix` evaluates it in a
  minimal Home Manager configuration (`checks.module`).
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
  0.8 s in one run and 5.7 s in another). Standard turns trust `agy`'s own lifecycle without
  custom inactivity/tool-count/repeat caps; only latency-SLA lanes retain wall-clock deadlines
  (`notifications.max_turn_secs`, `notifications.triage_timeout_secs`, `routing.triage_timeout_secs`).
- agy's terminal sandbox fails on some NixOS hosts; with it on, a `hyprctl version` turn took
  16.6 s, off 6.4 s. `enableTerminalSandbox = false` is always set; `toolPermission` is
  `"always-proceed"` for `Credential::OAuth` (unless `SameAsOAuth` shares restricted
  notification lanes) and `"request-review"` for `Credential::ApiKey` (re-asserted after
  `agent.settings` merge), and `permissions.deny` is unioned natively into `settings.json`
  `"permissions": { "deny": ["command(<w>)"] }` (honored natively by `agy >= 1.5.30`; `1.5.29`
  ignores `permissions.deny` under `always-proceed`).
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
  (agy retries) until cancelled or a latency-SLA deadline expires. The default model is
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
  `cwd` on the empty `session/` directory isolates all 4 lanes cleanly without
  `--process-per-session` latency and without `AGENTS.md`'s 24 KB truncation cap (verified
  with 26.7 KB). Launching with `--agent hey-computer` (`<agent_dir>/config/agents/hey-computer.md`
  with `subagent: true`, `agents: [research.md]`, and native subagent/workflow tools alongside
  managed `research.md`) drops the default built-in `research`/`self` subagents unless explicitly
  declared in `agents:` (measured on `agy 1.5.29`), while keeping `manage_task` and lazy MCP
  tools (`call_mcp_tool`, `list_resources`, `read_resource`). Under `request-review` (`ApiKey`),
  native subagents bubble `session/request_permission` on the parent's `sessionId`.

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
  isolation (`e2e_*`), crash and restart, latency-SLA turn timeouts, malformed and oversized agent
  lines, malformed requests, a second client, a second daemon, a missing login (mock, in
  agy's words), a login that appears later without restarting the daemon, a missing agent,
  cold start, idle stop, a shutdown during a turn and during a hanging start (both must end
  within 2 s), concurrent requests during cold start (one start, not two), a config out of
  range, and a file at the socket path. The mock's `init_delay_ms` makes a slow start.
  `tests/cli.rs` runs the binary as a voice front end would (every refusal of an `ask` without
  `--print` must be a notification), alongside `tests/bridge.rs`, `tests/coding.rs`, and
  `tests/projects.rs`.
- Server-mode tests run a real server in-process (`daemon::serve_with_full_deps_and_ready` and
  siblings, ephemeral ports, a scratch CA) against the mock agent:
  `tests/server.rs`: mTLS enrollment, WebSocket, renewal and revocation, loopback-proxy
  header mode, WebAuthn login with Origin/CSRF, step-up and logout, the rate limiter, the thin
  CLI with no local state, `openapi_paths_are_routed`. `tests/dashboard_backend.rs`: assets,
  CSP and path traversal, auth/step-up gating, every OAuth flow incl. negative cases, pairing
  (SSE, lock, cancel, timeout), agy/Claude/Spotify/tablet/VPN setup, health probes with SEC-10
  secret hygiene, and the dashboard's exact route set (nothing that dispatches to the agent).
  `tests/node.rs`: a host node (`MockPlatform`) against the server — connect, presence,
  renewal, revocation, roles, the compat-socket proxy and its attachment limits, typed RPCs,
  SEC-4/SEC-5 enforced on both server and node, multi-host routing and dismissal, exec
  timeout kills. `tests/coding_dual_mode.rs`: caller-token scoping, the mTLS PTY, node ACP
  coding (`MockCodingPlatform`), the `--target auto` matrix, sandbox lifecycle on
  `FakeSandboxBackend` (no real `bwrap` or runner), cross-node scoping, and audit rows that never
  carry tokens or bodies.
- `server::openapi`'s unit tests (`openapi_spec_is_current` and the schema checks) fail when a
  wire type changes without regenerating `docs/openapi.json`; regenerate, do not edit the JSON.
- `dashboard/`: vitest (`npm test`) over `src/lib/*.test.ts` (API client, connections,
  polling, QR, security); run with `npm run check` and `npm run build` before committing a
  dashboard change (`checks.dashboard` runs all three).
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

Server side, never logged at any level and never written to `audit_log` (SEC-10): enrollment
and passkey bootstrap tokens (returned once, stored as `token_hash`), session cookies (stored
as `session_hash`) and CSRF tokens (derived, not stored), sandbox caller tokens and
`Authorization` headers, the CA key (`PrivateCa`'s `Debug` prints the fingerprint only) and
client keys, OAuth tokens, `code_verifier`s and client secrets (`PendingOAuth`'s `Debug` hides
them), pairing and tablet codes, and PTY bytes; `http.rs`, `ca.rs`, `oauth.rs`, `pairing.rs`
and `health.rs` have no `tracing` calls at all. `audit_log` and the node's
`hey_computer::audit` events are metadata only: ids, actor, lane, outcome, sizes, durations;
for node `exec` the first word and a SHA-256 of the command, never the command line, output,
prompts, clipboard text or message bodies.

## Conventions

As in npu-dictate: comments explain why, not what; `tracing` for logs; hidden `debug …`
subcommands for checking one part on its own; `#[serde(default, deny_unknown_fields)]` on
every config section; few dependencies. `schemars::JsonSchema` derives exist only to feed
`docs/openapi.json`: they must not change serde behaviour (no attribute that alters
(de)serialization for the schema's sake), and a serde attribute change on a wire type means
regenerating the document.
