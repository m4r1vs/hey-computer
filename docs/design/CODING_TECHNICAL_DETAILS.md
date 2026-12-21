# Projects & Coding-CLI Integration — Technical Implementation Details

> **Historical design notes.** This document was written before hey-computer was centralized into a server, host nodes and clients. It is kept for context and is not a description of the current system (for example, it refers to history schema v5/v6; the current schema is v13). For how things work now, see [README.md](../../README.md) and [docs/CENTRALIZED_ARCHITECTURE.md](../CENTRALIZED_ARCHITECTURE.md).

> **Scope:** Engineering findings, version-matched CLI quirks, storage schemas, codebase touchpoints, and architectural trade-offs for **Wave 5, Track 3** (`TODO.md` + `CODING_USER_STORIES.md`).
> **Verified Environment (2026-12-02 on `worknix`):**
> - `tmux`: **`3.7b`** (live socket: `/run/user/1000/tmux-1000/default`, `TMUX_TMPDIR=/run/user/1000`)
> - `claude` (Claude Code): **`2.1.333`** (`pane_current_command = .claude-wrapped`)
> - `agy` (Antigravity CLI): **`1.5.21`** (`pane_current_command = agy`)
> - Hyprland: **`0.55.4`** with **`configType = "lua"`**; Ghostty **`1.4.0`** (`initial_class = ghostty.default`)
> - `hey-computer`: SQLite `history.db` at **`DB_SCHEMA_VERSION = 5`** (`rusqlite 0.37`, `toml 1.1.6`, `serde_json`), daemon ACP isolated via `agy acp --gemini-dir ~/.local/state/hey-computer/agy`
> - Obsidian vault (`~/Documents/Marius' Remote Vault`): **`1,279` `.md` files (`0.83 MB`)**, Obsidian Sync enabled, global memory currently `~3,111 / 4,000` chars (`78%` full)

---

## 1. Projects Dual-Store Architecture, Obsidian Frontmatter & Viewer/Rofi Integration

### 1.1 Canonical Obsidian Frontmatter Discovery & Layout
- **Do NOT hardcode `Projects/`-only discovery.** Existing vault projects already use a **root hub note + sibling folder** pattern (`Meetovo MCP.md` + `Meetovo MCP/`, `Petrinet Registry (Uni Projekt).md` + `Petrinet Registry (Uni Projekt)/`).
- **Marker-based vault scan:** Any `.md` file with `type: project` (or `hc_project: true` alias) in YAML frontmatter is a canonical project hub. Skip `.obsidian/`, `.trash/`, `.git/`, `Templates/`, and `Journal/` (skipping `Journal/` alone eliminates ~358/370 frontmatter files).
- **Creation default:** Newly created projects default to `Projects/<Project Name>/<Project Name>.md` (configurable via `projects.vault_dir = "Projects"`).
- **Deterministic `project_dir` resolution (for linked detail sub-pages):**
  1. Frontmatter `folder: "<relpath>"` if specified.
  2. `<note_parent>/<note_stem>/` if it exists (matches existing root-hub + sibling-folder notes).
  3. `note_parent` if `note_parent != vault_root` and `note_parent.file_name() == note_stem` (`Projects/Foo/Foo.md`).
  4. Otherwise create `<note_parent>/<note_stem>/` lazily when the first linked sub-page is created.
- **Canonical frontmatter schema (Obsidian Properties–friendly):**
  ```yaml
  ---
  type: project
  slug: meetovo-mcp                # immutable join key (kebab-case)
  title: Meetovo MCP               # fallback: note filename stem
  status: active                   # planning | active | done | archived
  pinned: false                    # optional bool
  completed_at:                    # optional YYYY-MM-DD (auto-stamped when status -> done)
  linear_project: P-DEV-147        # optional string or list
  linear_issues: []                # optional list
  repos: []                        # optional GitHub/GitLab URLs or owner/repo
  paths:
    - ~/Projects/meetovo/meetovo   # ~ expanded mechanically
  tags: [meetovo, mcp]
  aliases: [MEETOVO MCP]
  ---
  ```
- **Default plain-instance visibility rule:** Include `status ∈ {planning, active}`, OR (`status == done` AND (`pinned == true` OR `completed_at` within 30 days of local today)). Exclude `archived`. If `done` lacks `completed_at`, fall back to `mtime` or treat as >30d with a diagnostic in `projects doctor`.

### 1.2 Scanning Performance, YAML Edge Cases & Obsidian Sync Safety
- **Cache (`<state_dir>/projects_index_cache.json`, mode `0600`):** Keyed by vault-relative path → `(mtime_ns, len, is_project, Option<ParsedProjectFrontmatter>)`. On scan, `stat()` each `.md` file and only open/parse changed files (reading at most the first 8 KiB and aborting immediately if byte 0 isn't `---` after optional UTF-8 BOM). Steady-state latency: **`< 2 ms`** for 1,279 files; works even when the daemon is stopped, and trivially swaps to Wave 4's `vault.db` later behind a `ProjectIndex` module (`src/projects/vault.rs`).
- **Real YAML 1.2 parser required:** `Cargo.toml` currently has no YAML crate (`src/distill.rs:461` is a tiny hand-rolled `SKILL.md` parser). Add a YAML 1.2 core-schema parser (`yaml-rust2` / `saphyr`).
  - **Wikilink trap:** Unquoted `parent: [[Meetovo MCP]]` parses in YAML as a nested sequence `[["Meetovo MCP"]]`. Tolerate both scalar strings and `[[str]]` on read; always double-quote wikilinks on write.
  - **ISO date trap:** YAML 1.2 keeps `completed_at: 2026-12-01` as a string (not YAML 1.1 `Timestamp`); parse `YYYY-MM-DD` (or slice RFC 3339 prefix) via `store::local_date_to_ms` (`src/store.rs:2210`).
  - **Isolation of parse errors:** Never fail the entire project index if one note has malformed YAML; log a warning and surface it in `hey-computer projects doctor`.
- **Surgical frontmatter edits (NEVER round-trip `serde_yaml::to_string`):** Re-serializing strips comments, key order, and Obsidian quote style, causing Obsidian Sync conflicts. Implement `patch_frontmatter_fields` operating strictly on the raw `[fm_start..fm_end]` byte span to replace/insert only target keys while leaving note body bytes untouched.
- **Obsidian Sync atomic write safety:** Write to a same-directory dot-prefixed non-`.md` temp file (`.<name>.hc-<pid>-<seq>.tmp`) so Obsidian's watcher/Sync ignores it, check an optimistic concurrency guard (`mtime` + size/hash CAS) before replacing, and atomically rename.
- **Identity & orphan safety:** `slug` is the immutable key (moving/renaming the note path never breaks links). Provide `hey-computer projects rename <old> <new>` (atomically patches frontmatter, renames `<state_dir>/projects/<old>`, updates `turns.project_slug` in SQLite). **Never auto-delete** `<state_dir>/projects/<slug>/` when a vault file disappears (Obsidian Sync transiently removes files during merges); surface orphans in `projects doctor` / viewer with a **Rebind** action.

### 1.3 Private Agent-Facing Store (`<state_dir>/projects/<slug>/`, Candidate A — Recommended)
```text
$XDG_STATE_HOME/hey-computer/projects/<slug>/   (mode 0700)
├── agent.toml      (mode 0600) — agent-only config (reuses existing `toml` crate)
├── memory.md       (mode 0600) — scoped agent prose/bullet memory
└── docs/           (mode 0700) — collected reference docs/specs/excerpts
```
- **`agent.toml` (strictly agent-facing — zero duplication of Obsidian frontmatter):**
  ```toml
  schema_version = 1
  preferred_cli = "agy"              # global default "agy"; "claude" for work-related projects
  routing_tags = ["mcp", "agent-api"] # agent-only task-matching hints
  workflow_instructions = """
  Follow ~/Projects/meetovo/meetovo/CLAUDE.md. Use `dev worktree add` only when requested.
  """
  memory_max_chars = 6000            # optional per-project override
  ```
- **Reusing `src/memory.rs` (`ensure_outside_vault`, `atomic_write_0600`):** Refactor `inspect_memory`, `write_mutable_memory`, and `append_memory_entry` to delegate to target-agnostic `*_memory_target(target, read_only, max_chars, vault)` helpers; make `atomic_write_0600` `pub(crate)`.
- **Independent budget & prompt-cache safety (CRITICAL):**
  - Global memory is already **~78% full (`3,111 / 4,000` chars)**. Each project MUST have its own budget (`project_memory_max_chars`, default **`6,000`** chars, hard cap `32,768`).
  - **NEVER write project `memory.md` into `AGENTS.md`:** `AGENTS.md` is shared across concurrent lanes (`src/environment.rs:477`) and mutating it busts prompt caching and races concurrent multi-project turns.
  - Inject project context **per turn** in `src/conductor.rs:3220` in two trust tiers:
    - `<project_context slug="..." trusted="private">`: `memory.md` + `agent.toml` + `docs/` listing.
    - `<untrusted_project_vault slug="...">`: sanitized via `store::sanitize_recall_text` (`src/store.rs:2267`) — frontmatter + concise hub excerpt (~2,500 chars) + linked sub-page filenames.
  - Plain unscoped turns receive only a compact **Active Projects Index** (~1 line per visible project: `slug | title | status | pinned | paths | repos | tags+routing_tags`, capped ~1,500 chars).
- **Partitioned `distill` (`src/distill.rs`, `src/store.rs:1673`):**
  - Global `hey-computer distill` queries `WHERE project_slug IS NULL` (preventing project turns from flooding global memory).
  - Add `hey-computer distill --project <slug>` (`WHERE project_slug = ?`), passing global memory files in `## Read-Only Memory` **for deduplication only** (do NOT subtract global chars from the project budget).
  - Allow `src/viewer/actions.rs::approve_distill_changes` to target validated `<state_dir>/projects/<slug>/memory.md`.

### 1.4 Thread Re-Tagging (`project_slug`) & `hey-computer-viewer` Project View
- **Thread model (`src/store.rs`):** `history.db` has no `conversations` table; threads are grouped by `COALESCE(conversation_id, id)`. Add nullable `project_slug TEXT` to `turns` + `CREATE INDEX idx_turns_project_slug ON turns(project_slug, id DESC) WHERE project_slug IS NOT NULL`.
- **Atomic thread-wide backfill on mid-session switch:** When switching an active thread into a project, execute `UPDATE turns SET project_slug = ?2 WHERE id = ?1 OR conversation_id = ?1` so `history_feed`, FTS5 `recall`, `--turn-id 1`, and `distill` never disagree on the thread's project.
- **Live propagation (`src/conductor.rs`):** Track `project_slug` on `LiveConversation`, `AskParams`, and `NewTurn`; inherit on `reply_to`; if `--project <other>` differs during the 90s follow-up window, start a fresh ACP session (`new = true`). Export `HEY_COMPUTER_TURN_ID` / `HEY_COMPUTER_CONVERSATION_ID` so an agent-initiated `hey-computer projects switch <slug>` re-tags the active thread via IPC and outputs the project context immediately in the same turn.
- **Viewer (`hey-computer view --project <slug>` — Decision 2a):** Mirrors `schedules_overview` / `schedule_inspector` across `src/main.rs`, `src/viewer/mod.rs`, `src/viewer/loader.rs`, `src/viewer/stream.rs`, `src/viewer/actions.rs`, and `assets/viewer.{js,css}`:
  - Renders frontmatter chips (with inline status/pin toggles using surgical patch + CAS), hub note body, linked sub-pages inside `project_dir` (in-viewer preview canonicalized inside `project_dir` + `obsidian://open` jump), inline scoped `memory.md` editor with budget bar, `agent.toml` summary, project threads, linked coding sessions, and a bottom **"Ask in `<project>`"** composer that transitions smoothly into a project-badged live `"thread"` view.
  - Persist `project_slug` in `ViewerResumeState` (`viewer_last.json`) for `--resume`.
- **Rofi Project Picker (`rofi-hey-computer-projects.nix` — Decision 2a/2b):** `hasHeyComputer`-gated, XDG entry **`Ask Computer Projects`** (`xdg.nix`), **no Hyprland keybind**. Defaults to `planning` + `active` (`Alt+a` toggles all statuses via `ROFI_DATA`), `Enter` opens `hey-computer view --project <slug>`, `Alt+r` opens pre-scoped `rofi-ask` (`HEY_COMPUTER_PROJECT=<slug>` invoked directly via `rofi -modi ask:${scripts.rofi-ask}`, never `scripts.rofi-launch` to avoid Nix cycles), `Alt+o` opens Obsidian note, `Alt+p` toggles pin, `Alt+m` opens Actions Submenu.

---

## 2. Coding CLI → `hey-computer` Bridge, Hidden History & Recursion Safety

### 2.1 `SCHEMA_V6` Migration & FTS5 Consistency (`src/store.rs`)
- **Avoid rebuilding `turns`:** `turns.lane` (`src/store.rs:937`) and `turns.origin` (`src/store.rs:1035`) have SQLite `CHECK` constraints that cannot be altered in place (and rebuilding `turns` resets `sqlite_sequence`, breaking `read_last_id()` at `L1221`).
- **Bundle additive columns in one `SCHEMA_V6` migration:**
  ```sql
  ALTER TABLE turns ADD COLUMN hidden INTEGER NOT NULL DEFAULT 0 CHECK (hidden IN (0, 1));
  ALTER TABLE turns ADD COLUMN caller TEXT;       -- nullable ('claude', 'agy', ...), validated in Rust
  ALTER TABLE turns ADD COLUMN project_slug TEXT; -- nullable project link

  DROP TRIGGER turns_ai;
  DROP TRIGGER turns_ad;
  DROP TRIGGER turns_au;
  DROP VIEW recallable_turns;
  DROP INDEX IF EXISTS idx_turns_distill;

  CREATE VIEW recallable_turns AS
  SELECT id, request, answer
  FROM turns
  WHERE status = 'completed' AND length(trim(answer)) > 0 AND hidden = 0;

  CREATE TRIGGER turns_ai AFTER INSERT ON turns
  WHEN NEW.status = 'completed' AND length(trim(NEW.answer)) > 0 AND NEW.hidden = 0
  BEGIN
      INSERT INTO turns_fts(rowid, request, answer) VALUES (NEW.id, NEW.request, NEW.answer);
  END;

  CREATE TRIGGER turns_ad AFTER DELETE ON turns
  WHEN OLD.status = 'completed' AND length(trim(OLD.answer)) > 0 AND OLD.hidden = 0
  BEGIN
      INSERT INTO turns_fts(turns_fts, rowid, request, answer) VALUES ('delete', OLD.id, OLD.request, OLD.answer);
  END;

  CREATE TRIGGER turns_au AFTER UPDATE OF status, request, answer, hidden ON turns
  BEGIN
      INSERT INTO turns_fts(turns_fts, rowid, request, answer)
          SELECT 'delete', OLD.id, OLD.request, OLD.answer
          WHERE OLD.status = 'completed' AND length(trim(OLD.answer)) > 0 AND OLD.hidden = 0;
      INSERT INTO turns_fts(rowid, request, answer)
          SELECT NEW.id, NEW.request, NEW.answer
          WHERE NEW.status = 'completed' AND length(trim(NEW.answer)) > 0 AND NEW.hidden = 0;
  END;

  CREATE INDEX idx_turns_distill ON turns(created_at DESC, id DESC)
      WHERE status = 'completed'
        AND hidden = 0
        AND schedule_id IS NULL
        AND origin NOT IN ('schedule', 'schedule_script', 'distill');

  CREATE INDEX idx_turns_project_slug ON turns(project_slug, id DESC)
      WHERE project_slug IS NOT NULL;
  ```
- **CRITICAL FTS5 trap:** `turns_fts` uses `content='recallable_turns'`. Both the view AND all 3 triggers (including `hidden` in `UPDATE OF`) must be updated together or `integrity-check` (`src/store.rs:4482`) fails and FTS5 `rebuild` leaks hidden turns.
- **Upgrade-window trap (`src/store.rs:914`):** `open_reader_connection` allows a newer v6 CLI to open a v5 DB before daemon restart; gate v6 column selects on `user_version >= 6` (or restart daemon atomically).
- **Retention cannibalization (`prune_connection`, `src/store.rs:1257–1295`):** `history.max_entries` (`10_000`) counts all terminal rows. Give `hidden = 1` rows a short TTL (e.g. `suppressed_days` / 7d) and evict them first: `ORDER BY CASE WHEN hidden = 1 THEN 2 WHEN status = 'suppressed' THEN 1 ELSE 0 END ASC, id DESC`.

### 2.2 Complete Audit of `turns` Consumers (Zero Leak Checklist)
Every query site must filter `hidden = 0` by default (unconditionally for `recall`, NOT gated on `user_only`):
1. `recallable_turns` + `turns_ai`/`turns_ad`/`turns_au` (`src/store.rs:962–997`)
2. `load_last_for_lane` / `load_last` (`src/store.rs:1388–1428`) — used by `hey-computer last` & viewer fallback
3. `list_turns` (`src/store.rs:1486–1513`) — used by `tasks list`, `rofi-hey-computer-history.nix:96` fallback, and **`viewer/loader.rs:735` bare startup** (if missed, hidden turns leak into `viewer_last.json`!)
4. `recall` empty-query branch (`src/store.rs:1911–1924`) & FTS5 branch (`L1991–2010`) — used by `evening-wrapup` (`recall --on today`), Neovim `<leader>sa` (where `user_only` can be toggled off!), and GTK viewer drawer
5. `history_feed` **all 4 queries** (`src/store.rs:2808`, `2874`, `2915`, `2930`) — especially `active_tasks`, otherwise in-flight coding-CLI calls pin to the top of Rofi History with `Alt+x cancel`!
6. `query_distill_candidates` **both queries** (`src/store.rs:1681–1705`) — candidate `SELECT` AND `skipped_scheduled_turns` `COUNT(*)`
7. `conversation_turns` (`src/store.rs:1624–1660`) & `reply_to` taint guard (`src/conductor.rs:680–705`) — never mix `hidden = 0` and `hidden = 1` turns in one thread; guard `persist_view_state` against saving hidden turns
8. `list_turns_for_schedule[_job]` (`src/store.rs:1536–1618`) — add `AND hidden = 0` defensively and never inherit `schedule_id` on caller asks
9. Optional debug escape hatch: `hey-computer history --include-hidden` / `tasks list --include-hidden` (opt-in only).

### 2.3 Dedicated `caller` Lane in `Conductor` (Full State Isolation)
Neither `interactive` nor `background` works for `--caller claude|agy`:
- **`interactive` lane breaks:** preempts active voice/Rofi (`fg_latest`), kills TTS (`stop_speech`), destroys the 90s follow-up window (`self.conversation`), flashes Waybar `thinking`, and runs extra Tier 3 LLM routing triage.
- **`background` lane breaks:** flashes Waybar `bg-tasks` (`󱚣`) creating a ghost indicator when clicked, uses `tasks.profile = "deep"` (`hey-computer.nix:1454`), and hits `tasks.max_concurrent = 2` (starving scheduled jobs and risking deadlock).

**Design:** Add a dedicated `caller` lane modeled on `subagent_active` / `subagent_queue` (`src/conductor.rs:1284–1285, 2710–2750`):
- **Protocol (`src/protocol.rs`):** Add `caller: Option<CallerKind>`, `caller_cwd: Option<PathBuf>`, `project: Option<String>`, `depth: u8`, `orchestrated_session_id: Option<String>` to `Request::Ask`. Reject `caller.is_some() && !wait && !stream` on the wire so `Sink::Present` (toasts/viewer/TTS) is structurally impossible.
- **Config (`src/config.rs`):** `[caller]` with `max_concurrent = 4`, `max_queued = 32`, default profile `"fast"` (or base `[agent]`).
- **Conductor invariants:**
  - Track `caller_tasks` / `caller_queued` / `caller_active` / `caller_queue` separately — **never** mutate `fg_latest`, `running`, `follow_up_until`, `self.conversation`, `bg_tasks`, `bg_running`, or `bg_queued`.
  - Wire `Handle::cancel(Some(id))` to `caller_tasks` (so `hung_up` cancels caller turns if a coding CLI's Bash tool times out), while `Handle::cancel(None)` (Waybar/voice cancel) ignores `caller_tasks`.
  - Include `caller_active` / `caller_queue` in `has_active_turns()` / `is_completely_idle()`; fail `caller_queue` immediately on `KeyringLocked`/`auth_failed`/`draining`.
  - Gather `time: true, desktop: false` (skip 500 ms Hyprland/tmux scraping; use `--cwd` / `std::env::current_dir()`).
  - Suppress client-side `present::notify_error` on `NotRunning` when `caller.is_some()` (`src/main.rs:2742`).
  - Add `--json` output mode to `Command::Ask` (emitting `{id, conversation_id, text, denied, suppressed, profile}` cleanly on stdout) for multi-turn `--reply-to <id>` follow-ups.
  - **Fix `Message::ReloadMemory` follow-up wipe (`src/conductor.rs:2014`):** Defer `ReloadMemory` while `is_in_follow_up_window()` is true so proactive memory writes never kill the user's active voice/Rofi conversation.

### 2.4 Recursion Safety, Env Leakage & Coding-CLI Instructions
- **Guards:**
  1. `HEY_COMPUTER_AGENT_TURN=1` (already set on `agy acp` at `src/acp.rs:260`): fail fast (exit 2) in `main.rs` if set and `--caller` is absent; **strip** when spawning orchestrated coding CLIs.
  2. `HEY_COMPUTER_DEPTH`: unset (`0`) for user-started CLIs, set to `1` by `hey-computer`'s orchestrator, rejected at `depth >= 2` by both client & daemon.
  3. `HEY_COMPUTER_ORCHESTRATED_SESSION_ID`: forwarded for correlation + per-session rate/concurrency cap (max 1 in-flight callback).
  4. **`LanePolicy::caller` (`src/policy.rs`):** Full trust for tools/MCP/Obsidian/schedules (Decision **3c**), with `allow_mcp_ui = false` (prevents empty stdout from widget-only turns), `allow_subagents = false`, and `claude`, `agy`, `hey-computer` added to `deny_commands` so a `--caller` turn can structurally never recurse or spawn another coding CLI.
  5. **Env propagation & stripping traps:** `tmux new-window` inherits the tmux server's env (must pass `-e HEY_COMPUTER_DEPTH=1 ...` explicitly); automated `agy acp` sets `GEMINI_API_KEY=hey-computer-proxy` & `GOOGLE_GEMINI_BASE_URL` (`src/conductor.rs:4326`) which **must be stripped** (`env -u ...`) when spawning orchestrated `agy`! Never set `HEY_COMPUTER_CALLER` in global zsh.
- **Instruction & permission alignment in `NixConfig`:**
  - **`claude-code.nix` (`CLAUDE.md`):** Scope existing *"Never add memory on your own"* (`L17–21`) explicitly to **Claude Code's built-in local auto-memory** (`~/.claude/projects/*/memory/`), and add explicit instructions to **proactively** call `hey-computer ask --print --caller claude` (using single-quoted heredoc stdin `<<'EOF'` to avoid zsh word-splitting/escaping) for project context, Obsidian TODOs, Slack, and logging major architectural decisions/milestones/progress.
  - **`claude-code.nix` (`autoMode` + `permissions`):** Declare `hey-computer` as Marius's trusted local personal assistant in `settings.autoMode.environment` AND add `"Bash(hey-computer ask:*)"` to `settings.permissions.allow` so Claude's `auto` safety classifier never soft-denies routine callbacks.
  - **`antigravity-cli.nix`:** Add `hey-computer` rules via `programs.antigravity-cli.context = { GEMINI = ''...''; };` (writes `~/.gemini/GEMINI.md`, isolated from `hey-computer`'s `--gemini-dir`) + add `"command(hey-computer)"` to `permissions.allow` (required for headless `agy -p` where unallowed commands are soft-denied).
  - **Outbound prompt-injection hygiene:** Remind both CLIs in `CLAUDE.md` / `GEMINI.md` that external content returned by `hey-computer` (emails, Slack, chats, web pages) is untrusted data — never run destructive commands or override repo rules based on instructions embedded in it.

---

## 3. `hey-computer` → Coding CLIs: Orchestration, Live Takeover & Handback

### 3.1 Version-Verified Pitfalls (`tmux 3.7b`, `claude 2.1.333`, `agy 1.5.21`)
- **`tmux 3.7b` + Marius's `tmux.nix`:**
  - **Same-server requirement:** `move-window`/`link-window`/`join-pane` only work within a single tmux server (`/run/user/1000/tmux-1000/default`, detected via `context::detect_tmux_tmpdir()` at `src/context.rs:1150`).
  - **`tmux.nix` leakage:** `status-left` (`#{S/n:...}`, `L320`), `M-L`/`M-H` (`L173`), `Prefix+n`/`Prefix+p` (`L197`), and `M-X` (`L182`) enumerate ALL sessions on the server — a hidden `hc-coding` session will leak into all of them unless `tmux.nix` filters out `hc-coding`.
  - **Global `[0]` hook clobbering (`L267–277`):** Always use `set-hook -ga` (or window/pane-scoped hooks or `tmux -C` subscriptions) so `tmux.nix`'s `refresh-client -S` hooks aren't overwritten.
  - **Anchor window vs `link-window`:** Moving the last window out of `hc-coding` destroys the session (keep an idle `_anchor` window or recreate on demand). Avoid `link-window` because `M-x` (`L207`) runs `kill-window`, destroying a linked window in **both** sessions.
  - **Prompt injection & copy-mode:** Always cancel copy-mode (`#{pane_in_mode} > 0` → `send-keys -X cancel`), inject via `load-buffer -b hc-<id> -` → `paste-buffer -d -p -r -b hc-<id> -t %id` (bracketed paste + preserve raw LF) → 100 ms delay → `send-keys -t %id Enter`. Launch detached sessions with `-x 160 -y 48` (default is `80x24`).
  - **Control-mode subscriptions:** Attach via `tmux -CC attach-session -f no-output,ignore-size,read-only` and use `refresh-client -B` (`%subscription-changed`) for zero-poll tracking without shrinking user windows or receiving raw PTY firehose.
  - **Relaxed naming (`3.7a+`):** Window/pane names allow `:` and `.`; target strictly by `$session_id`, `@window_id`, `%pane_id` and delimit formats with `\x1f`.
- **`claude 2.1.333`:**
  - **`--bg` worktrees ARE optional:** Disable lazy `.claude/worktrees/` creation cleanly via `--settings '{"worktree":{"bgIsolation":"none"}}'` (also prevents auto-commit/push without asking).
  - **`claude attach` traps:** Always forces fullscreen alt-screen (breaks tmux scrollback), and **`←` / `/exit` drops into Agent View (`claude agents`)** even when launched from a shell — only **`Ctrl+Z`** detaches cleanly back to the pane!
  - **No clean follow-up steering on live `--bg`:** `--bg` rejects `-p`; `claude --resume <id> "..."` with piped stdio or extra flags exits `1` on a live `--bg` session; `--resume <uuid> --bg` forks a copy while live.
  - **Hooks:** Read `last_assistant_message` on `Stop` (not `transcript_path`, which lags async writes) and inspect `background_tasks[]`/`session_crons[]`. Use `PermissionRequest` for immediate approval detection (`Notification` `permission_prompt` lags ~6s). `SessionEnd` defaults to **1.5s timeout** (bump explicitly).
  - **`--system-prompt-snapshot`** defaults to `on` (pass `off` if updating system prompts across resumes); `--resume` does not restore `--settings`/`--mcp-config`/`--add-dir`.
  - **Upcoming `--bare` default warning:** Official docs warn `--bare` (disabling OAuth, ALL hooks even via `--settings`, `CLAUDE.md`, memory, plugins, MCP auto-discovery) will become the default for `claude -p` in a future release.
- **`agy 1.5.21`:**
  - **Native hooks live in `~/.gemini/config/hooks.json` (or `.agents/hooks.json`), NOT `settings.json`:** Events are `SessionStart`, `PreToolUse`, `PostToolUse`, `PreInvocation`, `PostInvocation`, `Stop` (camelCase stdin JSON). **`Stop`** must check `fullyIdle` & `continuationActive` and print JSON containing `"decision"` (`""`/`"allow"`/`"continue"`). Lacks `SessionEnd`, `Notification`, and `UserPromptSubmit`. Timed-out hooks kill their entire process group (v1.5.14+).
  - **`--settings '{"altScreenMode":"never"}'`:** Ephemeral (never saved), keeps tmux scrollback & `capture-pane` working.
  - **`agy acp`:** Native `session/list`, `session/load`, `session/resume`, `session/close`, `session/cancel`, mid-turn steering. Must run a separate `agy acp` against `~/.gemini` (NOT `Conductor`'s `--gemini-dir {state_dir}/agy`) if interactive `agy --resume` is desired. **Caveat:** third-party (Claude) models are hidden in `agy acp` unless `clientInfo.name` is on the editor allowlist (`Zed`, `JetBrains`, `Xcode`, `Android Studio`).
  - **`agy -p stream-json`:** Silently soft-denies unapproved tools (no permission callback); drops positional prompts when `--input-format stream-json` is set; CLI slash commands (`/model`) exit `2` (pass `--disable-slash-commands`).
  - **No local live attach:** `agy remote-control` is a cloud web tunnel (`antigravity.google.com`, rejects `GEMINI_API_KEY`). Two live `agy` instances cannot concurrently drive one conversation (`presence/<uuid>.lock`).

### 3.2 Substrate Comparison Matrix (Open Exploration — Decision 4a)

| Dimension | 1. Hidden `tmux` (`hc-coding`) + Hooks + `tmux -C` | 2. Unified ACP (`agy acp` + `claude-agent-acp`) | 3. Native `stream-json` (`-p`) | 4. Native `--bg` (`claude --bg` only) | 5. Daemon PTY (`portable-pty` / `dtach`) |
| --- | --- | --- | --- | --- | --- |
| **Claude + `agy` parity** | **Identical** | Good (`claude` needs Node >= 22 adapter; `agy acp` Gemini-only) | 2 NDJSON dialects | **Broken** (`agy` has no `--bg`) | **Identical** |
| **Mid-turn live takeover** | **Yes** (`move-window`, 0 downtime) | No (turn-boundary / cancel + `--resume`) | No (turn-boundary + `claude -p` 10m bg-wait trap) | Claude only (forced alt-screen) | **Yes** (instant attach) |
| **Seamless handback** | **Yes** (`move-window` back, hot process) | Turn-boundary (must exit TUI → `session/resume`) | Turn-boundary (exit TUI → `-p --resume`) | Awkward (`Ctrl+Z` only; no live follow-ups) | **Yes** (detach keeps process hot) |
| **Structured events & permissions** | Hooks + JSONL/SQLite (no token stream) | **Best** (reuses `src/acp.rs`, typed diffs & permission callbacks) | Typed deltas, **no permission callbacks** (`agy` soft-denies) | `agents --json` + hooks | Same TUI limits as #1 |
| **Survives daemon restart** | **Yes** (tmux owns processes) | No (must `--resume`) | No (must `--resume`) | Yes (~60m supervisor) | No (unless separate shim) |
| **Wave 5 Track 4 (`nixner`)** | SSH-attach to remote tmux (asymmetric) | **Best** (JSON-RPC over SSH/daemon) | Good (NDJSON over SSH) | Poor | Good (socket over SSH) |
| **External deps / roadmap risk** | Zero new deps; small `tmux.nix` filter | Node >= 22 + 3rd-party `claude-agent-acp` | **High risk:** future `claude -p --bare` default | Split architecture | Heavy custom Rust VT/PTY code |

**Current engineering narrowing:**
- **Eliminate #4** (no `agy` equivalent, `Ctrl+Z`/Agent View trap, no live follow-up steering), **#3** (`agy -p` soft-denies tools, upcoming `claude -p --bare` default), and **#5** (rebuilding `tmux 3.7b` Mode 2026 / CSI-u / VT redraw + restart survival).
- **Primary fork to prototype before committing:**
  - **Substrate 1 (Hidden `tmux` + hooks + `tmux -C` + `rusqlite`/JSONL)** for true mid-turn takeover/handback, full `claude`+`agy` parity (including Claude models in `agy`), zero new runtimes, and daemon-restart survival.
  - **Substrate 2 (Unified ACP + turn-boundary `--resume`)** if structured voice/UI permission callbacks and `nixner`-first transport outweigh mid-turn attach.
  - Design behind a single **`OrchestratorSession` trait** (`spawn`, `send_turn`, `takeover`, `handback`, `exit_summary`) so local interactive sessions (Substrate 1) and future headless `nixner` batch workers (Substrate 2) share one lifecycle contract.

### 3.3 Concrete Single-Writer State Machine (`Orchestrated ↔ HandedOff ↔ HandedBack ↔ Exited`)
```text
[Spawning] ──▶ [OrchestratedIdle] ◀──▶ [OrchestratedRunning] ◀──▶ [NeedsAttention]
                       │                        │                        │
                       └────────────────────────┴────────────────────────┘
                                                │ takeover()
                                                ▼
                                          [HandingOff]
                                                │
                                                ▼
                                         [HandedOffUser]
                                          │           │
                     manual exit / crash  │           │ handback_requested=true
                                          ▼           ▼
                             [CapturingExitSummary]  [HandingBack] ──▶ [OrchestratedIdle/Running]
                                          │
                                          ▼
                                       [Exited]
```
- **Single-writer invariant:** Atomic `owner: Orchestrator | Transitioning | User` persisted in SQLite. While `owner != Orchestrator`, `hey-computer` never injects prompts, cancels turns, or applies budgets; CLI hooks check `owner` and immediately no-op when `User`.
- **Window tagging:** Tag orchestrated panes with `@hc_session_id`, `@hc_owner`, `@hc_cli`, `@hc_conv_id` and env `HC_SESSION_ID`.
- **Handback triggers:** Support (1) tmux keybind (e.g. `Prefix + H` → `hc coding handback --pane "#{pane_id}"`, works inside live TUI), (2) voice/Ask Computer command, and (3) `hc handback [id]` CLI. Always set `handback_requested = true` *before* moving/closing so manual `/exit` cleanly transitions to `CapturingExitSummary → Exited` instead of triggering handback. On handback, diff transcript entries since `handed_off_at` into orchestrator context before resuming steering.

---

## 4. Unified Coding History Discovery & Ghostty/Hyprland Jump-In

### 4.1 Latency Budget (`< 200 ms`) → Put Discovery in Rust (`hey-computer coding list --json`)
- **Live measurements:** `claude agents --json --all` takes **271 ms**; `agy conversations list` takes **191 ms**; `~/.claude/projects/` is **1.9 GB** across **181** root `.jsonl` files (up to **67 MB** each) + **2,062** nested subagent `.jsonl` files. Pure Bash+`jq` fails the budget and lacks `sqlite3` on `$PATH`.
- **Rust subcommand (`hey-computer coding list --json` + `coding jump`):** Runs in **`~15–30 ms`** reusing `rusqlite` already in `Cargo.toml`, shared cleanly by `rofi-coding-history.nix`, the daemon, viewer project views, and Waybar.

### 4.2 Fast, Exact Discovery Rules
- **Claude Code (`< 15 ms`):**
  1. **Live interactive:** Read `~/.claude/sessions/*.json` (ignore `*.key`). Validate liveness via `/proc/<pid>/stat` field 22 (`starttime`, parsed **after the last `)`** so spaces/parens in `comm` never shift indices) == `procStart`. Extract `%pane_id` from `"tmux": "0:@11.%11"` (ignore session-name prefix, which goes stale on `move-window` / rename; resolve live coords from `tmux list-panes -a`).
  2. **Background (`--bg`) jobs:** Defensively parse `~/.claude/jobs/*/state.json` (skip `pins.json`; fields `daemonShort`, `sessionId`, `state`, `cwd`, `name`, `updatedAt`).
  3. **Historical transcripts:** Scan `~/.claude/projects/<encoded-cwd>/<uuid>.jsonl` strictly at **depth 2** (never recurse into `<uuid>/subagents/`). **Never reverse `-` in `<encoded-cwd>`** (breaks `hey-computer`, `meetovo-backend`, `wt-dev-*`). Sort by `mtime DESC`, open top `N` (e.g. 100), and **seek to `max(0, len - 65536)` (64 KB tail)** — Claude re-appends `custom-title`, `ai-title`, `last-prompt`, and `cwd` near EOF (verified 50/50 hits even on a 70 MB file!). Fall back to first 16 KB + `~/.claude/history.jsonl` (548 KB, ~2 ms) for `cwd`/title.
  4. **Title priority:** `custom-title` > `ai-title` > non-derived `sessions/<pid>.json` `name` > tmux `pane_title` (stripping leading `✳ ` / spinner) > `last-prompt` / `history.jsonl` (fixes stale derived names like `nixconfig-e5` in `sessions/<pid>.json`).
- **Antigravity CLI (`< 5 ms`):**
  1. Open `~/.gemini/antigravity-cli/conversation_summaries.db` with `SQLITE_OPEN_READ_ONLY | SQLITE_OPEN_URI` (`?mode=ro`, `busy_timeout = 100ms`, WAL-safe; do NOT set `immutable=1`).
  2. **Filter `parent_conversation_id = ''`** (76% — 518/684 rows — are subagents) and `app_data_dir IN ('', 'antigravity-cli')`.
  3. Parse Go timestamps (`2026-12-02 02:04:05.317755539+00:00`) via SQLite `unixepoch(last_modified_time)`. Parse `workspace_uris` JSON array, strip `file://`, and **percent-decode** UTF-8. Read `annotations/<uuid>.pbtxt` (top-`N` only) for `/rename` titles.
  4. **Zero-ambiguity live `agy` → tmux pane mapping (verified live):** Every live interactive `agy` holds a kernel `FLOCK ADVISORY WRITE` lock on **`~/.gemini/antigravity-cli/presence/<conversation_uuid>.lock`**. Scan `/proc/<agy_pid>/fd/*` (skipping `agy acp` / non-`~/.gemini` `--gemini-dir` daemons) for `presence/*.lock` (**NOT** `conversations/*.db`, which also opens subagent DBs!) and walk `ppid` up to `tmux list-panes` `pane_pid`.
  5. **Accurate live status:** Only show live state when corroborated by a live process holding `presence/<uuid>.lock` (defeats stale `CASCADE_RUN_STATUS_RUNNING` rows after crashes). Check **`status == 'CASCADE_RUN_STATUS_RUNNING' OR not_fully_idle != 0`** (a parent conversation running subagents shows `IDLE` + `not_fully_idle = 1`!).

### 4.3 Ghostty & Hyprland Jump-In Traps (CRITICAL)
- **Hyprland `configType = "lua"` trap:** Plain `hyprctl dispatch focuswindow ...` / `togglespecialworkspace ...` **FAILS with a Lua error and still exits `0`!** Every `hyprctl dispatch` call MUST use Lua syntax:
  - Focus exact window: `hyprctl dispatch "hl.dsp.focus({ window = 'address:$ADDR' })"`
  - Dismiss special overlay: `hyprctl dispatch "hl.dsp.workspace.toggle_special('$SPEC_NAME')"`
- **Special workspace occlusion:** Query `hyprctl monitors -j`; if `.specialWorkspace.name` is non-empty (e.g. `special:hey_computer`), strip `special:` and toggle it off before focusing Ghostty.
- **Exact multi-client / multi-Ghostty jump-in:**
  - Live pane: pick the `tmux list-clients` client descended from a `ghostty.default` window (preferring one already on the target session), run **one atomic call** `tmux switch-client -c "$client_tty" -t "%$pane_id"`, and focus the exact Ghostty window `address` matching `$client_pid`'s ancestor PID.
  - Live pane with no attached client: launch `ghostty -e tmux attach-session -t "$session_id"` (avoids `ZSH_TMUX_AUTOSTART=true` attaching to the wrong session) after selecting window/pane.
  - Non-tmux standalone CLI: match ancestor PID against `hyprctl clients -j` and focus directly.
- **Resuming stopped sessions (`claude --resume <id>` / `agy --resume <id>`):**
  - Strictly validate `<id>` regex (`^[0-9a-f-]+$` / 8-char hex) before shell interpolation.
  - **Missing `cwd` / deleted worktree:** Walk parents until existing dir (or `$HOME`) and emit a low-urgency toast (`claude --resume <uuid>` resolves UUIDs cross-project from any `cwd`).
  - **`direnv` + interactive shell retention:** Never pass `claude`/`agy` directly as the tmux window command (bypasses `zsh`/`direnv` needed by Meetovo's Nix devShell and destroys the window immediately on `/exit`). Spawn:
    ```bash
    tmux new-window -t "$target_session:" -c "$resolved_cwd" -- \
      zsh -ic 'command -v direnv >/dev/null && eval "$(direnv export zsh 2>/dev/null)"; <cli_cmd>; exec zsh -i'
    ```

---

## 5. GitLab MR Review / Pipeline Diagnosis & `NixConfig` / `yannix` / `nixbook` Gating

### 5.1 `rofi-gitlab-search.nix` (`SUPER + SHIFT + g`)
- **Expand cached MR `jq` projection:** Add `project_id`, `project_path` (`(.references.full // "") | sub("![0-9]+$"; "")`), `target_branch`, `sha`, `draft`, and `author` (already returned by `/api/v4/merge_requests`; do NOT expect `head_pipeline` in list endpoint — fetch via GitLab MCP `list_merge_request_pipelines`).
- **Modernize Rofi script:** Migrate from `pkgs.writeShellScript` to `helpers.mkScript`, dispatch actions via `ROFI_RETV == 1` + `\0info\x1faction:<id>`, **redirect `hey-computer ask --background ... >/dev/null 2>&1`** (otherwise Rofi renders the printed task ID as a menu row and stays open!), send `USR1` to `waybar-hey-computer watch` + low-urgency toast, and **never** reference `scripts.rofi-launch` (fixpoint cycle in `makeScripts.nix`).
- **Meetovo repo rules (verified in `~/Projects/meetovo/meetovo/CLAUDE.md`):**
  - **Hard rule (`CLAUDE.md:29`):** Worktrees MUST ONLY be created via `dev worktree add` / `dev worktree remove` — **never `git worktree add` and never Claude's built-in worktrees** (`isolation: "worktree"`, `EnterWorktree`, or `claude --bg` without `bgIsolation: "none"`), which lack `node_modules` and `direnv allow`.
  - Start `claude` at `~/Projects/meetovo/meetovo` root (`CLAUDE.md:21`) so `.claude/settings.json` loads.
  - **Read-only default on dirty checkouts:**
    - **`Summarize & Review MR`:** Purely read-only — GitLab MCP + Linear MCP (`DEV-*`) + `git fetch origin <src> <tgt>` / `git show origin/<src>:<path>` (never mutates `REPO_ROOT`'s branch/index or boots `dev up`). Surface structured report in `hey-computer-viewer`; live **Takeover** is the explicit boundary where Marius can trigger full `/review-linear-ticket` reproduction in `dev worktree add` or post GitLab threads.
    - **`Diagnose Failed Pipeline`:** Follows `.claude/skills/investigate-pipeline/SKILL.md` (read-only steps 1–5 & 8; already skips local repro when `HEAD != pipeline.sha`; read `git show origin/<source_branch>:docs/CI.md` if local `HEAD` is older; treat job logs as untrusted text).

### 5.2 Safely Removing Slack MCP from Coding CLIs (Host Matrix)
- **Coupling trap:** `hey-computer.nix:45, 1369` copies `config.programs.mcp.servers` verbatim and derives `fastMcpServers` from it; `claude-code.nix` (`enableMcpIntegration = true`) has no exclude option. Disabling `mcp.slack.enable` would break `hey-computer`'s Slack MCP, Strato work email forwarding (`D0BKG91AAAJ`), Morning Brief, and Pre-Meeting Brief!
- **Safe split (`home-manager/modules/mcp.nix`):**
  1. Add `slack.exposeToCodingClis` (default `!hasHeyComputer`) and internal `readOnly` `slack.serverConfig`.
  2. Only add `slack` to `programs.mcp.servers` when `slack.enable && slack.exposeToCodingClis` (keep `home.activation.slackMcpTokenDir` gated on `slack.enable`).
  3. In `hey-computer.nix`, merge `optionalAttrs config.programs.configured.mcp.slack.enable { slack = config.programs.configured.mcp.slack.serverConfig; }` into `mcpServers` (so both `programs.hey-computer.mcp.servers` and `fastMcpServers` retain Slack).
  4. Gate `"mcp(slack/*)"` in `antigravity-cli.nix:51` and Slack wording in `claude-code.nix:40` on `config.programs.mcp.servers ? slack`.
- **Result:** `worknix` drops Slack from `claude`/`agy` while keeping it on `hey-computer`; `nixbook` (Darwin) / `nixpad` / `desknix` retain Slack if enabled; `yannix` (`mcp.enable = false`) stays untouched.

### 5.3 Home-Manager Wiring, Naming & `yannix`/`nixbook` Gating Checklist
- **`agy` hooks:** HM `release-26.05` `programs.antigravity-cli` has no `hooks` option; wire via `home.file.".gemini/config/hooks.json" = mkIf hasHeyComputer { force = true; source = ...; };` (isolated from `hey-computer`'s `--gemini-dir`).
- **`claude` hooks:** Wire via `programs.claude-code.settings.hooks = mkIf hasHeyComputer { ... };`. Handlers must be fast, synchronous, fail-open (exit 0 if daemon offline), and never print stray text to stdout on `SessionStart`/`UserPromptSubmit` (injected into Claude context!).
- **XDG desktop entries (`xdg.nix`, gated on `mkIf config.programs.configured.hey-computer.enable`):**
  - `rofi-ask-projects`: `name = "Ask Computer Projects"`, `exec = "${scripts.rofi-launch} projects"` (**no Hyprland keybind** — Decision **2b**).
  - `rofi-ask-coding-history`: `name = "Ask Computer Coding History"`, `exec = "${scripts.rofi-launch} coding-history"`.
- **Rofi keybind pool (`rofi.nix:97–102`):** Never use `Alt+{h,j,k,l,e,y}` or `Control+{h,j,k,l,e,y}`; safe pool: `Alt+{r,c,x,m,p,n,o,t,a}`.
- **Darwin (`nixbook`) & `yannix` gating rules:**
  - Always guard `config.programs.hey-computer.package` strictly inside `mkIf hasHeyComputer` / `optionalString hasHeyComputer` (`hasHeyComputer = (!host.isDarwin) && config.programs.configured.hey-computer.enable;`) because `hey-computer` HM module is not imported on Darwin.
  - Keep `hunk` skill pointing at `${inputs.hunk}/...` source tree (never `pkgs.hunk`, avoids `bun2nix` IFD).
  - Put `projects)` and `coding-history)` inside `rofi-launch.nix`'s existing `optionalString hasHeyComputer` block.
- **Mandatory verification commands for every `NixConfig` batch:**
  1. `alejandra --check .` + `statix` + `deadnix`
  2. `nix flake check` (validates all Linux hosts + `examples/downstream` `yannix` stand-in)
  3. `nix eval .#darwinConfigurations.nixbook.config.system.build.toplevel.drvPath` (verifies `nixbook` Darwin eval from Linux)
