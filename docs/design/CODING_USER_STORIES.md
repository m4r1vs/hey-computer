# Projects & Coding-CLI Integration — User Stories

> **Historical design notes.** This document was written before hey-computer was centralized into a server, host nodes and clients. It is kept for context and is not a description of the current system (for example, it refers to history schema v5/v6; the current schema is v13). For how things work now, see [README.md](../../README.md) and [docs/CENTRALIZED_ARCHITECTURE.md](../CENTRALIZED_ARCHITECTURE.md).

> **Scope:** Wave 5, Track 3 of `TODO.md` — first-class **Projects** in `hey-computer` and bidirectional **Coding CLI** (`claude-code` and plain `agy`) integration.
> **POV:** All scenarios are written from Marius's first-person point of view on his Hyprland / Rofi / Ghostty / `tmux` / Obsidian / Linear / GitLab / Slack setup.
> **UI Naming:** User-facing launchers and labels use **"Ask Computer"** (`Ask Computer Projects`, `Ask Computer Coding History`).
> **Companion Document:** See `CODING_TECHNICAL_DETAILS.md` for version-matched CLI findings, storage schemas, pitfalls, and orchestration substrate trade-offs.

---

## Aligned Design Principles

These product decisions are baked into every scenario below:

1. **Canonical Obsidian Frontmatter vs. Strictly Agent-Facing Private Data:** Every project has an Obsidian folder/hub note whose YAML frontmatter is the **sole canonical source** of human-facing metadata (`status`: `planning` | `active` | `done` | `archived`, `pinned`, `completed_at`, `slug`, Linear project/tickets, repos, local paths, tags). Private `hey-computer` state (`<state_dir>/projects/<slug>/`) stores **exclusively** agent-facing data (scoped `memory.md`, agent-only routing tags, collected docs/references, preferred coding CLI, repo workflow/isolation rules, internal turn/session links).
2. **Automatic Obsidian Maintenance with Linked Sub-Pages:** `hey-computer` updates Obsidian automatically as plans, reports, and milestones occur — keeping the main project note concise and placing detailed artifacts in separate pages inside the project's Obsidian directory linked from the hub note.
3. **Visibility Rules:**
   - **Plain (unscoped) `hey-computer`:** Sees `planning`, `active`, and recent `done` projects (excluding `done` projects finished >30 days ago unless `pinned: true`, and excluding `archived`), with lightweight frontmatter metadata + selected agent routing tags.
   - **Rofi Project Picker (`Ask Computer Projects`):** Shows `planning` and `active` by default (with a quick filter toggle for all statuses), **no dedicated Hyprland keybind** (XDG/Rofi launcher), and **`Enter` opens the project in `hey-computer-viewer`**.
4. **Mid-Session Context Switching:** Switching an unscoped session into a project **re-tags the existing thread with a project badge** across `hey-computer-viewer` and `rofi-hey-computer-history`.
5. **Coding CLI → `hey-computer`:** Invoked via **CLI over Bash** (`hey-computer ask --print --caller claude|agy ...`), operating under **full trust**, **proactively** logging major decisions/milestones/progress to project memory, and **completely hidden** from user-facing `hey-computer` history, Rofi history, `recall`, and `distill`.
6. **`hey-computer` → Coding CLIs:** Global default coding CLI is **`agy`**, with **`claude` for work-related projects** (decided at project creation and saved in private project data). **No enforced worktree isolation** — project setup adopts the repo's `CLAUDE.md`/`AGENTS.md` workflow (or Marius's choice) and records it in private project data. Live takeover hands the session to Marius (pausing orchestration and passively capturing exit outcomes) **and supports handing the session back to `hey-computer`** to resume orchestration. *(Low-level orchestration substrate remains under exploration; see `CODING_TECHNICAL_DETAILS.md`.)*

---

## Part 1 — Projects in `hey-computer`

### Scenario 1.1: Spinning Up a Project, Automatic Obsidian Sub-Pages & Proactive Scoped Memory

**Goal:** Create a new work project in `planning`, transition it to `active`, and have Ask Computer maintain both the human-facing Obsidian project folder and its private scoped memory automatically as decisions and side-effects happen.

**Narrative**
1. Monday morning at work, I kick off a multi-week webhook delivery rework for Meetovo. I press `SUPER + a` (**Ask Computer**) and type:
   > *"Start a new project `Webhook Delivery v2` in planning, linked to Linear project `Webhook v2`, GitLab repo `meetovo/meetovo`, and `~/Projects/meetovo/meetovo`. Tags: webhooks, backend, queues."*
2. Acting directly with no confirmation prompts, Ask Computer creates both layers of the project:
   - **Human-facing Obsidian folder & hub note** (`Projects/Webhook Delivery v2/Webhook Delivery v2.md`) with canonical YAML frontmatter (`type: project`, `slug: meetovo-webhook-v2`, `status: planning`, `pinned: false`, `completed_at:`, `linear_project`, `linear_issues: []`, `repos`, `paths`, `tags`) and a clean summary/links/TODOs hub.
   - **Private agent-facing directory** (`<state_dir>/projects/meetovo-webhook-v2/`, mode `0600`) recording strictly agent-facing defaults: `preferred_cli = "claude"` (since it's a work project), repo workflow rules adopted from `~/Projects/meetovo/meetovo/CLAUDE.md` (`dev worktree add` only when requested, never `git worktree` or Claude's built-in worktrees), routing tags, and an empty scoped `memory.md`.
3. On Tuesday, I edit `status: active` directly in Obsidian's Properties panel (frontmatter is the sole source of truth, so `hey-computer` picks up the change mechanically on next read with zero manual sync).
4. Inside the project context, I ask:
   > *"/deep Based on the Grafana timeouts and what we discussed in `#backend` on Slack, draft a retry/backoff plan, create two Linear tickets for the DLQ worker and idempotency key migration, and record the open questions."*
5. Ask Computer reads the Slack thread and Grafana logs, creates the Linear tickets (`DEV-412`, `DEV-413`), and automatically updates both stores cleanly:
   - Writes the detailed architecture & retry plan to a **dedicated sub-page** (`Projects/Webhook Delivery v2/Retry and Backoff Plan.md`), links it from the concise main hub note alongside the new Linear tickets (`DEV-412`, `DEV-413` also added to frontmatter), and adds human-facing open questions.
   - Proactively updates private `<state_dir>/projects/meetovo-webhook-v2/memory.md` with the architectural decisions (exponential backoff capped at 6h + Postgres-backed DLQ), Grafana bottleneck metrics, and ticket IDs — without bloating my global `memory.md`.

**Acceptance Criteria Exercised**
- Canonical YAML frontmatter in Obsidian (`status`, `pinned`, `completed_at`, Linear/repo/path metadata) edited freely in Obsidian without private-store duplication.
- Automatic Obsidian updates moving detailed plans/reports into separate linked pages inside the project's Obsidian directory.
- Private store strictly scoped to agent-facing data (`memory.md`, routing tags, `preferred_cli`, repo workflow rules, collected docs).
- Work-project creation automatically selecting `claude` as preferred coding CLI and adopting `meetovo/meetovo`'s `CLAUDE.md` workflow.

---

### Scenario 1.2: Unscoped Prompt Auto-Connection & Mid-Session Context Switch

**Goal:** Ask a casual question in plain `hey-computer` without naming a project, let it connect the question via lightweight metadata + agent routing tags, and switch the active thread into that project with a project badge.

**Narrative**
1. Wednesday evening while tweaking audio settings, I press `SUPER + a` (or hold `SUPER + ALT + v` voice push-to-talk) in a **plain, unscoped** Ask Computer session and ask:
   > *"Wait, did we decide PipeWire echo-cancel is good enough for TTS barge-in, or did we say headphones-only for the first pass?"*
2. Plain `hey-computer` includes only a lean index of visible projects (`planning`, `active`, and recent/pinned `done`) combining frontmatter metadata with selected agent routing tags (`voice`, `pipewire`, `tts`, `barge-in`, `openWakeWord`). It immediately connects my question to `npu-dictate-hotword` (`planning`), reads its private `memory.md` on demand, and answers concisely with the exact prior decision.
3. Motivated to scope the benchmark now, I reply within the follow-up window:
   > *"Nice — switch this session into `npu-dictate-hotword` and draft a German/English false-accept benchmark plan."*
4. Ask Computer switches the entire active session into `npu-dictate-hotword`:
   - **Re-tags the entire existing conversation thread** with the `npu-dictate-hotword` **project badge** (immediately visible in `hey-computer-viewer` and `rofi-hey-computer-history`).
   - Loads the project's full private `memory.md`, `agent.toml` (`preferred_cli = "agy"`, local path `~/Projects/npu-dictate`), collected docs, and Obsidian hub note into turn context.
   - Drafts the benchmark plan into a linked Obsidian sub-page (`Benchmark Plan.md`), links it from the project's main note, and proactively logs the agreed corpus and target false-accept threshold into `npu-dictate-hotword/memory.md`.

**Acceptance Criteria Exercised**
- Plain `hey-computer` connects unscoped prompts to projects via lightweight frontmatter + agent routing tags without loading every project's memory up front.
- Mid-session switch re-tags the entire existing thread with a project badge (rather than forking a disconnected thread) and keeps follow-ups scoped to that project.

---

### Scenario 1.3: Multi-Project Query, 30-Day `done` Decay, `pinned` Override & On-Demand Archive Recall

**Goal:** Query across multiple projects simultaneously from plain `hey-computer`, verify that `done` projects decay out of default context after 30 days unless `pinned: true` (while `archived` is always excluded), and still retrieve older/archived projects on demand.

**Narrative**
1. Across my vault, my project frontmatter spans all four lifecycle states:
   - `hey-computer-projects` — `status: active` (**visible by default**)
   - `meetovo-webhook-v2` — `status: done`, `completed_at: 2026-11-20` (12 days ago → **visible by default**)
   - `nix-darwin-migration` — `status: done`, `completed_at: 2026-08-15`, `pinned: true` (>30 days ago, pinned → **stays visible by default**)
   - `golazo-matchday-v2` — `status: done`, `completed_at: 2026-10-10`, `pinned: false` (>30 days ago, unpinned → **decayed out of default context**)
   - `atai-zsh-helper` — `status: archived` (**excluded from default context**)
2. On Friday afternoon, I open plain `SUPER + a` and ask across multiple projects at once:
   > *"/deep Compare how we structured zero-LLM caches and state files across `hey-computer-projects`, `meetovo-webhook-v2`, and any macOS path quirks from `nix-darwin-migration`."*
3. Plain `hey-computer` already sees all three in its default roster, queries all three projects' scoped memories in parallel, and produces a clean comparative answer.
4. Next, I reach into decayed and archived history:
   > *"Also, how did we sanitize BiDi timestamps in `golazo-matchday-v2`, and why did we drop `atai`?"*
5. Even though neither project was in the default prompt roster, Ask Computer queries the full project index on demand, retrieves both private memories, and answers accurately without permanently re-injecting them into default context.
6. Wrapping up, I say: *"Pin `meetovo-webhook-v2` so its runbook doesn't decay out next month, and archive `golazo-matchday-v2`."* Ask Computer surgically patches only `pinned: true` and `status: archived` in each Obsidian note's YAML frontmatter (preserving all formatting/comments for Obsidian Sync).

**Acceptance Criteria Exercised**
- All four statuses (`planning`, `active`, `done`, `archived`), `completed_at` 30-day decay, and `pinned: true` exemption.
- Multi-project simultaneous queries and on-demand retrieval of decayed `done` / `archived` projects.
- Surgical Obsidian YAML frontmatter updates as the sole canonical metadata layer.

---

### Scenario 1.4: Navigating Projects via the Rofi Project Picker (`Ask Computer Projects`)

**Goal:** Launch the Rofi project picker (no dedicated Hyprland keybind — via XDG/Rofi launcher), browse `planning` + `active` projects by default, press `Enter` to open a project in `hey-computer-viewer`, and toggle all statuses when needed.

**Narrative**
1. I'm shifting from Nix tweaks back to `hey-computer` development. I open my app launcher (`SUPER + d`), type `projects`, and select **`Ask Computer Projects`** (`rofi-launch projects`, gated behind `hasHeyComputer`, no dedicated Hyprland keybind).
2. Rofi opens in milliseconds with the same visual language as `Ask Computer History` (`rofi-hey-computer-history.nix`):
   - By default, it lists only **`planning` and `active`** projects (pinned and most recently active first), showing status badge, project name, repo/tag hint, and last activity.
3. I type `hc`, highlight `hey-computer-projects [active]`, and press **`Enter`**.
4. **`hey-computer-viewer` opens directly to the `hey-computer-projects` Project View** on `special:hey_computer`, showing:
   - Canonical frontmatter chips (status, pin toggle, Linear links, repos, local paths).
   - The concise Obsidian hub note plus clickable links to sub-pages inside the project directory (previewable in-viewer or jumpable in Obsidian).
   - The inline scoped `memory.md` editor (with its own character budget bar separate from global memory) and agent-facing summary (`preferred_cli: agy`, routing tags, collected `docs/`).
   - Project-badged conversation threads and linked coding CLI sessions.
   - A scoped **"Ask in `hey-computer-projects`"** composer bar at the bottom.
5. Later, I want to revisit the archived `golazo-matchday-v2` project. I open **`Ask Computer Projects`** again, press the quick filter toggle to show **all statuses** (`planning`, `active`, `done`, `archived`), highlight `golazo-matchday-v2`, and either press `Enter` to inspect it in `hey-computer-viewer` or press `Alt+m` for quick actions (Ask in Project, Open Obsidian Note, Toggle Pin, Change Status).

**Acceptance Criteria Exercised**
- XDG desktop entry **`Ask Computer Projects`** (`hasHeyComputer`-gated, no Hyprland keybind).
- Default filter shows `planning` + `active` with a fast in-place toggle for `done` and `archived`.
- `Enter` opens the dedicated Project View in `hey-computer-viewer`; secondary actions handle pre-scoped `rofi-ask`, Obsidian note, pin, and status transitions.

---

## Part 2 — Coding CLI (`claude-code` / plain `agy`) → `hey-computer`

### Scenario 2.1: Querying Slack & Project Context from `claude-code` (Dropping Slack MCP from Coding CLIs)

**Goal:** Let terminal-launched `claude-code` pull Slack decisions and scoped project notes via `hey-computer` over Bash, removing Slack MCP from coding CLIs on `worknix` while keeping the query completely hidden from `hey-computer` history.

**Narrative**
1. In Ghostty + `tmux` at `~/Projects/meetovo/meetovo`, I'm running `claude` (`opus[1m]`, `auto` mode) on a `bookings` anonymizer change. Because Slack MCP has been moved off coding CLIs on `worknix` (staying exclusively on `hey-computer`), Claude has zero Slack tool schemas cluttering its context.
2. Mid-investigation, I tell Claude:
   > *"Before changing the `bookings` anonymizer, check what backend decided on Slack last week about funnel attribution IDs and whether we noted any edge cases in the anonymization project."*
3. Guided by `~/.claude/CLAUDE.md` (configured in `claude-code.nix`, with `hey-computer` declared as trusted in `autoMode.environment` and `permissions.allow`), Claude runs a clean CLI invocation over Bash:
   ```bash
   hey-computer ask --print --new --caller claude --cwd /home/mn/Projects/meetovo/meetovo <<'EOF'
   Find last week's #backend Slack decision on funnel attribution IDs in the bookings anonymizer and any related constraints in the Meetovo anonymization project memory/notes.
   EOF
   ```
4. `hey-computer` recognizes `--caller claude` and routes it onto its dedicated hidden `caller` lane:
   - Suppresses desktop UI/TTS/Waybar/viewer side-effects (`allow_mcp_ui = false`), never disturbs my interactive thread.
   - Searches Slack and the matching active project's memory/Obsidian pages, then prints a terse, structured 6-line brief on `stdout`.
5. Claude folds those constraints straight into its implementation plan. When I later hit `SUPER + SHIFT + a` (`Ask Computer History`) or run `hey-computer recall`, that Slack lookup from Claude is completely absent.

**Acceptance Criteria Exercised**
- Bash CLI transport (`hey-computer ask --print --caller claude ...`) with zero extra MCP servers added to coding CLIs.
- Slack MCP cleanly removed from coding CLIs on `worknix` while remaining active inside `hey-computer` (and untouched on hosts without `hey-computer`).
- Caller-aware terse formatting, zero desktop UI/Waybar noise, and hidden-turn exclusion from history and recall.

---

### Scenario 2.2: Reading & Updating Today's Obsidian TODOs from Plain `agy`

**Goal:** Delegate reading and mutating today's Obsidian daily note (`Journal/<date>.md`) from plain `agy` to `hey-computer` under full trust so vault formatting rules stay intact and the turn remains hidden from history and `evening-wrapup`.

**Narrative**
1. In Ghostty + `tmux` at `~/Projects/hey-computer`, I'm running plain `agy` to implement the `store.rs` `v5 -> v6` migration. I tell `agy`:
   > *"Check my Obsidian TODOs for today for anything about the `store.rs` migration, check off the `hidden` column subtask now that tests pass, and add a TODO to verify `recall` and Rofi filtering."*
2. Guided by `~/.gemini/GEMINI.md` / `hey-computer` skill (configured in `antigravity-cli.nix`), `agy` delegates to `hey-computer ask --print --new --caller agy --cwd /home/mn/Projects/hey-computer` instead of raw-editing `Journal/<date>.md`.
3. Operating under **full trust**, `hey-computer` reads `Journal/<date>.md` and linked project notes, toggles the exact `- [ ]` subtask to `- [x]` preserving `\t` tab indentation, appends the new `- [ ]` TODO in the right section without touching `## Morning Brief` or `## Day Plan`, and returns a crisp summary plus any relevant migration note it spotted.
4. Both edits persist cleanly in Obsidian, while the `agy → hey-computer` turn itself stays invisible in `hey-computer history`, `rofi-hey-computer-history`, Neovim `<leader>sa`, and `evening-wrapup`'s `recall --on today`.

**Acceptance Criteria Exercised**
- Plain `agy` knows via Nix-managed rules/skills to delegate Obsidian TODO reads and writes to `hey-computer`.
- Full trust execution with zero confirmation prompts; persistent vault side-effects with complete hidden-turn isolation.

---

### Scenario 2.3: Proactive Project Memory Logging & Scheduling from `claude-code` / `agy`

**Goal:** Have coding CLIs **proactively** log architectural decisions, milestones, and notable side-effects to canonical `hey-computer` project memory (reconciling Claude's local-memory ban) without waiting to be asked.

**Narrative**
1. In `~/NixConfig`, I finish wiring `hasHeyComputer` gating with `claude` so `nix flake check` and Darwin (`nixbook`) eval stay green, and we settle on a specific Nix module split (`mcp.slack.exposeToCodingClis` + internal `serverConfig`).
2. My `CLAUDE.md` keeps Claude's built-in local auto-memory (`~/.claude/projects/*/memory/`) strictly disabled, while explicitly instructing Claude (and `GEMINI.md` instructing `agy`) to **proactively** report major architectural decisions, milestones, and progress updates to `hey-computer`'s shared project memory.
3. As soon as `nix flake check` passes and we wrap up the change, Claude automatically calls `hey-computer ask --print --new --caller claude --cwd /home/mn/NixConfig` with a concise distilled update (decision, affected files, verification status).
4. `hey-computer` matches the active project (`hey-computer-coding-cli`), atomically appends the decision to `<state_dir>/projects/hey-computer-coding-cli/memory.md` (without touching global `memory.md` or wiping my active 90s voice follow-up window!), and updates the Obsidian project note if a milestone completed.
5. Overnight `distill` skips the hidden coding-CLI turn completely, yet the next morning when I ask plain `hey-computer` *"How did we keep Slack MCP working for you while removing it from Claude?"*, it answers immediately from project memory.

**Acceptance Criteria Exercised**
- Proactive project memory updates from coding CLIs (no manual prompt required).
- Clean reconciliation with Claude Code's *"Never add built-in local memory on your own"* policy.
- Hidden turn excluded from `distill` and `history`, while persisted project memory is immediately queryable across `hey-computer`, `claude`, and `agy`.

---

### Scenario 2.4: Fast Isolated Pre-Flight Check Without Clobbering an Active Interactive Thread

**Goal:** Let plain `agy` (or `claude`) query `hey-computer` for fast multi-source context (Calendar + Slack + Obsidian) while an interactive voice/Rofi `hey-computer` thread is active, without preempting or contaminating it.

**Narrative**
1. Earlier in the afternoon, I asked `hey-computer` via `SUPER + a` about tonight's FC St. Pauli lineup and still have that thread hot in my 90-second follow-up window.
2. Back in Ghostty + `tmux` at `~/Projects/meetovo/meetovo`, I tell plain `agy`:
   > *"Before we run `dev up` and touch the `chart/ci/` fixtures, ask Computer if anything came up in yesterday's infra sync about a `chart/` freeze and how much time I have before my next meeting."*
3. `agy` runs `hey-computer ask --print --new --caller agy --profile fast --cwd /home/mn/Projects/meetovo/meetovo ...`.
4. Inside the daemon, the dedicated `caller` lane runs concurrently without:
   - Cancelling any active voice/Rofi turn or killing TTS playback,
   - Flashing Waybar's robot or background-task (`󱚣`) indicator,
   - Touching `self.conversation` or `viewer_last.json`.
5. Within seconds, `agy` receives a 4-line brief (staging tests clear; production `chart/` merges paused until Thu 14:00; 42 min until *Architecture Sync*) and proceeds safely. Two minutes later, I hit `SUPER + a` and ask *"And who's ref tonight?"* — my St. Pauli thread continues seamlessly, completely untouched.

**Acceptance Criteria Exercised**
- Full lane, conversation, Waybar, TTS, and `viewer_last.json` isolation for concurrent coding-CLI queries.
- Multi-source delegation (local `waybar-gcal` + Obsidian + Slack) without loading those tools into coding CLIs.

---

## Part 3 — `hey-computer` → Coding CLIs & Coding History

### Scenario 3.1: Parallel Cross-Repo Orchestration Respecting Per-Project CLI & Workflow Rules

**Goal:** Launch parallel coding CLI sessions across different projects/repos from a single Ask Computer request, automatically picking each project's configured CLI (`agy` default vs `claude` for work) and repo workflow rules (no forced worktrees) while keeping project memory updated.

**Narrative**
1. Reviewing my morning plan, I hold `SUPER + ALT + v` (or press `SUPER + a`) and say:
   > *"Kick off two coding tasks in parallel: for the `hey-computer` project, implement the `v5 -> v6` hidden-column migration in `~/Projects/hey-computer`, and for `meetovo-webhook-v2`, draft the retry backoff unit tests in `~/Projects/meetovo/meetovo`. Report back when each finishes."*
2. `hey-computer` reads each project's private `agent.toml` + `memory.md` and acts immediately:
   - `hey-computer` (personal project) → spawns **`agy`** in `~/Projects/hey-computer` using its recorded repo workflow (no forced worktree).
   - `meetovo-webhook-v2` (work project) → spawns **`claude`** in `~/Projects/meetovo/meetovo` respecting `meetovo/CLAUDE.md` (explicitly disabling forced `.claude/worktrees/` isolation).
   - Both child sessions receive recursion guards (`HEY_COMPUTER_DEPTH=1`, `HEY_COMPUTER_ORCHESTRATED_SESSION_ID=...`) so they can still call back to `hey-computer` for project/Obsidian context without risking recursive coding-CLI spawning.
3. Both run in parallel out of sight of my active `tmux` workspace. As each session finishes (detected via structured hooks/watchers), `hey-computer` updates the respective project's `memory.md` and Obsidian sub-pages/hub with touched files, test results, and open items, and surfaces a consolidated summary in `hey-computer-viewer` on `special:hey_computer` with one-click session handoff actions.

**Acceptance Criteria Exercised**
- Parallel orchestration across both `agy` and `claude` simultaneously.
- Per-project CLI selection (`agy` global default, `claude` for work) and per-project repo/worktree workflow rules (no enforced isolation).
- Automatic project memory & Obsidian updates as orchestrated sessions progress and complete.

---

### Scenario 3.2: Seamless Live Takeover AND Handback Between Marius and `hey-computer`

**Goal:** Take over a running orchestrated coding session into my main `tmux` session inside `ghostty.default` (stopping `hey-computer` steering), steer it manually for a few turns, and then hand it **back** to `hey-computer` to finish orchestration.

**Narrative**
1. Partway through the orchestrated `claude` session in `~/Projects/meetovo/meetovo`, I get a notification (or check `hey-computer-viewer` on `SUPER + CTRL + a`) that Claude hit a subtle domain trade-off I want to steer interactively.
2. I say *"Open the meetovo webhook session"* (or click **Open in tmux** in `hey-computer-viewer` / Rofi).
3. `hey-computer` atomically flips the session's owner to **`User`** (stopping all automated steering/prompts), moves/opens the session into my main `tmux` session, dismisses `special:hey_computer`, and focuses `ghostty.default` on Workspace 2.
4. I land right inside the live `claude` session with full conversation context intact. I steer two quick turns, verify the edge case, and confirm the test design.
5. Now only mechanical cleanup, full test runs, and updating the PR description remain — I don't want to babysit it. I trigger **handback** (via a tmux handback keybind like `Prefix + H` or telling Ask Computer *"Take back the meetovo webhook session and finish running the suite + summarizing"*).
6. `hey-computer` reclaims ownership (`owner = Orchestrator`), moves the session back out of my active tmux workspace (or resumes programmatic control cleanly), ingests what I changed while steering, drives the remaining verification steps to completion, updates `meetovo-webhook-v2`'s `memory.md` and Obsidian note, and notifies me when done. *(If instead I had simply exited the CLI while handed off, `hey-computer` would passively capture the exit summary into project memory and close the session.)*

**Acceptance Criteria Exercised**
- One-step takeover into main `tmux` + `ghostty.default` focus with immediate steering pause.
- Passive exit-summary capture if completed manually by the user.
- Bidirectional **handback** returning the live session to `hey-computer` orchestration cleanly.

---

### Scenario 3.3: Jumping Into Running & Past Sessions via `Ask Computer Coding History`

**Goal:** Use the new XDG desktop entry & Rofi picker (**`Ask Computer Coding History`**) to browse all `claude` and `agy` sessions across repos, jump directly into an already-running session, and resume a past/stopped session inside `ghostty.default`.

**Narrative**
1. **Part A — Jumping into a running session:** While reading a message on Workspace 1, I want to jump back into an `agy` session running in `~/NixConfig` (or an active `claude` session). I open `SUPER + d`, type `coding`, and launch **`Ask Computer Coding History`** (`rofi-coding-history.nix`, `hasHeyComputer`-gated).
2. In under 50 ms, Rofi lists every `claude` (``) and `agy` (`󱜙`) session discovered locally (excluding `hey-computer`'s isolated `agy acp` daemon conversations and subagent transcripts). Live sessions sit pinned at the top with live status (`busy` / `waiting` / `idle`), followed by historical sessions with repo/cwd, title, and relative age.
3. I filter `NixConfig`, select the live `agy` session, and press `Enter`. Using exact live-pane matching (Claude `sessions/<pid>.json` + `agy` `presence/<uuid>.lock` matched against `tmux list-panes -a`), the script switches my active `tmux` client directly to that pane (`tmux switch-client -t %<pane_id>`), dismisses any active Hyprland special workspace, and focuses the exact `ghostty.default` window on Workspace 2.
4. **Part B — Resuming a past/stopped session:** Later, I want to revisit a stopped `claude` session from Tuesday in `~/Projects/meetovo/meetovo` about a Postgres migration lock. I launch **`Ask Computer Coding History`**, filter `migration`, select the stopped session, and press `Enter`.
5. Seeing no live process, it opens a new window in my main `tmux` session at `~/Projects/meetovo/meetovo` (falling back gracefully with a toast if an old worktree directory was deleted), loads `zsh` + `direnv`, runs `claude --resume <session-id>` (or `agy --resume <conversation-id>` for a stopped `agy` session), and focuses (or launches) `ghostty.default`. When I later exit the CLI, I drop cleanly into an interactive `zsh` shell in that repo instead of losing the window.

**Acceptance Criteria Exercised**
- XDG desktop entry **`Ask Computer Coding History`** (`hasHeyComputer`-gated) listing both `claude` and `agy` running + past sessions cleanly isolated from `hey-computer` daemon chats.
- Instant jump-in to running panes (`tmux switch-client` / takeover from background) and `direnv`-aware `--resume <id>` for stopped sessions, always activating `ghostty.default`.

---

### Scenario 3.4: GitLab MR Review & Failed Pipeline Diagnosis from `SUPER + SHIFT + g`

**Goal:** Trigger deep, non-blocking MR reviews and failed CI pipeline diagnoses directly from `SUPER + SHIFT + g` (`rofi-gitlab-search.nix`), delegating to the coding CLI integration without mutating a dirty local checkout.

**Narrative**
1. **Part A — Summarize & Review MR:** During my review block, I press `SUPER + SHIFT + g` (`rofi-gitlab-search`), pick a teammate's `meetovo/meetovo` MR (``), and choose **`Summarize & Review MR`** from the action menu.
2. Rofi closes immediately and shows a subtle toast. Behind the scenes, `hey-computer` dispatches a read-only `claude` session anchored at `~/Projects/meetovo/meetovo` (respecting work-project CLI choice **4b** and never touching my dirty working tree or auto-creating disallowed `.claude/worktrees/` per **4c** and `meetovo/CLAUDE.md`).
3. Claude fetches the MR diff, unresolved threads, and linked Linear ticket (`DEV-*`) via GitLab/Linear MCP + read-only `git fetch` / `git show origin/<branch>:...`, checks repo `CLAUDE.md` rules, and queries `hey-computer` quietly (hidden turn) if Slack/project context helps.
4. `hey-computer-viewer` surfaces a structured review (intent vs. Linear acceptance criteria, risk hotspots, unresolved threads, CI status) linked to that `claude` session. Spot-checking a concurrency edge case, I trigger **Takeover** into `ghostty.default` so Claude can run a full local reproduction in a proper `dev worktree add` or post agreed draft notes.
5. **Part B — Diagnose Failed Pipeline:** Next, I hit `SUPER + SHIFT + g`, pick one of my own MRs (``) with a red pipeline, and choose **`Diagnose Failed Pipeline`**.
6. `hey-computer` dispatches a read-only `claude` session following `meetovo/meetovo`'s `.claude/skills/investigate-pipeline/SKILL.md`: it pulls failed CI job logs via GitLab MCP, maps stack traces back to the MR branch's code (skipping local reproduction safely if my local `HEAD != pipeline.sha`), distinguishes a real regression from an infra flake, and posts the root cause + proposed fix in `hey-computer-viewer` — ready for one-step live takeover into `ghostty.default` to apply the fix or retry the job.

**Acceptance Criteria Exercised**
- `SUPER + SHIFT + g` (`rofi-gitlab-search.nix`, `hasHeyComputer`-gated) offering **`Summarize & Review MR`** and **`Diagnose Failed Pipeline`** powered by the coding CLI integration.
- Safe handling of dirty local checkouts and full compliance with `meetovo/CLAUDE.md` (`dev worktree add` rule, never forced `.claude/worktrees/`).
- Structured viewer report with one-step live takeover into `ghostty.default` as the natural confirmation boundary for write actions (posting MR comments, retrying CI, applying fixes).
