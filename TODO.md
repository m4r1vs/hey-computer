# `hey-computer` TODOs

> **Tags:** `[Upstream]` = `hey-computer` repo, `[Config]` = `~/NixConfig` / desktop setup, `[Tool]` = own flake tool, `[npu-dictate]` = dictation frontend, `[Research]` = exploration / spike, `[Obsidian]` = vault organization
> **UI naming:** Use **"Ask Computer"** (not "Ask Hey Computer") in user-facing prompts, launchers, keybind descriptions, and UI labels.
> **Trust policy:** No confirmation/permission prompts — trust the agent to act directly; add permission prompts later only if needed. (Previously disregarded: vault Git auto-backup, `permissions.ask` confirmation tier, `hey-computer log`, env-var filtering.)

---

## Standing Guardrail

*Applies across every `[Config]` wave below; verify `yannix` evaluation after each NixConfig batch.*

- [ ] `[Config]` **Maintain downstream host (`yannix`) gating for all new NixConfig integrations.**
  - Keep all new dev/work/personal integrations (keybinds, Rofi actions, shell/editor hooks) gated behind `hasHeyComputer` or `host.isDev` per `NixConfig/CLAUDE.md`.

---

## Wave 1 — Structural Unlockers & Foundations *(Medium-Low Scope)*

*Do these first so later waves are unblocked and don't get refactored twice. **Parallelism:** `rofi-ask.nix`, Obsidian structuring, and the upstream Rust parts of memory editing / `"carbon"` can run in parallel; serialize Nix consolidation with the Nix-module edits for `defuddle`, memory editing, and `"carbon"`.*

- [x] `[Upstream]` `[Config]` **Consolidate Nix definitions into `hey-computer`.**
  - Move `hey-computer`-related Nix definitions currently living in `~/NixConfig` into the `hey-computer` repository where it makes sense. *(Establishes the upstream vs. `NixConfig` boundary before adding Wave 2–3 integrations.)*
- [x] `[Config]` **Context-attached `rofi-ask` (`rofi-ask.nix`).** *(Unblocks Wave 2a: `screenshot.nix`, `tmux.nix`, `yazi/default.nix`.)*
  - Extend `home-manager/scripts/rofi-ask.nix` to read `HEY_COMPUTER_ATTACH_FILE` (newline/colon-separated paths → repeatable `-f`), `HEY_COMPUTER_ATTACH_IMAGE` (paths → repeatable `-i`), and `HEY_COMPUTER_PROMPT_PREFIX` (contextual placeholder) so screenshots, Tmux panes, and Yazi can invoke a universal **"Ask Computer about *this*"** popup.
- [x] `[Upstream]` `[Config]` **Add `defuddle` to `hey-computer`.** *(Enabler for Wave 3 web extraction: Tornqvist Coffee, Morning Brief local news.)*
  - Integrate `defuddle` for cleaner web page extraction.
- [x] `[Upstream]` `[Config]` **Support editing `hey-computer` memory directly (and map `"lumms"` → Elsa).**
  - Add a straightforward way to edit/manage `hey-computer` memory entries directly, and record that `"lumms"` is Elsa (Marius's sister).
- [x] `[Upstream]` **Add third model `"carbon"` for even deeper thoughts.**

---

## Wave 2 — Independent Desktop, Shell, Editor & Viewer Integrations *(Medium-Low Scope)*

*Highest-parallelism wave — nearly every item touches a disjoint file. Serialize only the shared wiring into `desktop-scripts/SKILL.md` / `extraPackages` (`kdeconnect`, Yazi open-from-agent, `defuddle`, and later `spotify_player` / `newsboat-unread`).*

### 2a. Blocked on `rofi-ask.nix` *(all 3 parallelizable once Wave 1 `rofi-ask.nix` lands)*

- [x] `[Config]` **One-click "Ask Computer" toast action on `screenshot.nix` (`SUPER+s` / `SUPER+SHIFT+s`).**
  - Add `--action="ask=Ask Computer"` to `screenshot.nix`'s SwayNC toast to launch `rofi-ask` with `HEY_COMPUTER_ATTACH_IMAGE="$OUTPUT"` (pairs with Swappy annotations).
- [x] `[Config]` **Tmux pane snapshot → `hey-computer` (`tmux.nix`).**
  - Bind `prefix + a` to dump `tmux capture-pane -p -S -150` to a temp file and open `rofi-ask` with `HEY_COMPUTER_ATTACH_FILE` (works inside SSH sessions and TUIs).
- [x] `[Config]` **Yazi integration (`yazi/default.nix`, `rofi-launch.nix`).**
  - Automatically attach hovered/selected files or directory context from a live Yazi instance on the active workspace when opening `rofi-ask` (`SUPER + a`), without changing any Yazi keybinds.
  - Add `hey-computer view --detach %s1` as an opener for `*.md` files.
  - Add the ability for `hey-computer` to open Yazi (e.g., at a target path/file for Google Drive upload, drag-and-drop, or quick file handoff).

### 2b. Completely Independent *(parallelizable with Wave 1 and each other)*

- [x] `[Config]` **Replace ChatGPT browser fallback with inline AI answers in `rofi-calculator.nix` (`SUPER+c`).**
  - Keep Wolfram `"No short answer available"` opening `wolframalpha.com`, and route Wolfram|Alpha misses plus `SKIP_WOLFRAM=1` inputs (`How`/`paste`/`Paste`/`.`) inline in Rofi via `hey-computer ask --profile fast --new --print` (gated behind `hasHeyComputer`), caching the full answer in `$XDG_RUNTIME_DIR/rofi-calculator` for exact Copy / Type & Exit / Type rows, wrapped `nonselectable` preview lines, `Open in Viewer`, and an offline `Open in ChatGPT` row.
- [x] `[Config]` **Context-aware LLM mode in `rofi-translate.nix` (`SUPER+SHIFT+t`).**
  - Keep `translate-shell` (`trans -b`) for fast single-word and `lang:word` lookups, and add smart prefixes (`polish:`, `slack:`, `formal:`, `casual:`, `short:`, `bullets:`, `<lang>!:`, `!:`, plus empty-body prefixes applying to clipboard and a `Polish Clipboard` quick row) and multi-sentence routing via `hey-computer ask --profile fast --new --print` with `trans -b` offline fallback (gated behind `hasHeyComputer`).
- [x] `[Config]` **Quick brief toast action in `open-linear-ticket.nix` (`SUPER+SHIFT+x`).**
  - Accept an optional positional ticket argument falling back to clipboard, open the Linear URL immediately, and (when `hasHeyComputer` is true) spawn a non-blocking `--action="brief=Brief in Computer"` toast calling `hey-computer ask --background --new` (fetching the ticket, linked GitLab MRs, and Slack mentions) + Waybar `USR1` wake.
- [x] `[Config]` **Phone bridge via KDE Connect (`kdeconnect.nix`, `hey-computer.nix`).**
  - Behind `services.configured.kdeconnect.enable`, expose `kdeconnect-cli` in `extraPackages` + a `phone` wrapper in `desktopScripts` (`status`/`battery`, `ring`, `ping`, `share`, `text`/`share-text`, `clipboard`, `notifications`, `list` with DBus `device.type == "phone"` disambiguation and `org.kde.kdeconnect.device.battery` readout), documented in `desktop-scripts/SKILL.md` and `instructions.extra`.
- [x] `[Config]` **Zsh helpers & inline command generator (`zsh/default.nix`, `zsh/init.nix`, superseding `atai`).**
  - Gated behind `hasHeyComputer`: add `??` / `ask` (`noglob` aliases + piped stdin `-f <tmp>` attachment, printing inline to raw stdout with `--ui`/`--view` and `-b`/`--background` opt-ins), `wtf` (early `precmd` exit status + `fc -ln -1` + `$PWD` + ~60 lines of `tmux capture-pane`), `@` (`noglob` command generator pushing onto the next prompt via `print -rz` on interactive TTYs or stdout when piped), and ZLE `Alt+a` (`^[a`) inline command generator inside `zvm_after_init_commands` via `hey-computer ask --profile fast --new --print`; remove `atai`.
- [x] `[Config]` **Neovim integration (`neovim/nvim/lua/plugins/hey-computer.lua`, `lua/hey-computer/`, `which-key.lua`).**
  - Gated on `vim.fn.executable("hey-computer") == 1` via a `lazy.nvim` `virtual = true` spec (keeping `lazy-lock.json` untouched), add `<leader>a` ("Ask Computer") group and shortcuts: `<leader>aa` (Ask Computer), `<leader>ah` (Explain This / Hover+), `<leader>ad` (Diagnose & Fix LSP Error), `<leader>af` (Follow-up via `--reply-to`), and `<leader>ag` (Review Git Hunk / Diff) handing off to desktop toast + `hey-computer-viewer`, `<leader>ab` (Ask in Background), `<leader>ao` (Open Last Answer in Viewer), `<leader>ar` (Rewrite / Transform In-Place with `--profile fast --new --print`, fence stripping, `b:changedtick` guard, and single-undo splice across charwise `v`, linewise `V`, and visual-block `<C-v>`/`\22` via `vim.fn.getregion` / `getregionpos`), and `<leader>sa` (Telescope recall picker over `hey-computer recall --json --plain`, defaulting to `--user-only` with `<C-a>` toggle, `<CR>` insert, `<C-y>` yank, `<C-o>` open in viewer, `<C-f>` follow-up, and `<C-s>` live FTS5 re-query).
  - *Planned extraction:* Keep cleanly structured under `lua/hey-computer/` with `-- TODO: Move this plugin into a standalone repository: nvim-hey-computer` for future extraction into a standalone `nvim-hey-computer` repository.

---

## Wave 3 — Content Helpers, External Tools & Proactive Workflows *(Medium-Low Scope)*

*Build standalone helpers/tools in parallel first (3a), then wire Morning Brief enrichments and shared prompt/proactive Nix files sequentially or in one clean batch (3b).*

### 3a. Standalone Tools, Helpers & Proactive Workflows *(parallelizable)*

- [x] `[Tool]` `[Config]` **Soccer matchday awareness (`golazo`).**
  - Added `golazo table` (`standings` alias), `MockStandings`, `--status`/`--timeout` on `golazo matchday`, `WaitContext` + BiDi live-time sanitization in `golazo`, zero-LLM `hey-computer-proactive matchday` pre-collector (`matchday.json` cache), and `golazo/SKILL.md` + `extraPackages` wiring in `hey-computer.nix` (morning brief prompt wiring reserved for Wave 3b).
- [x] `[Config]` **Newsboat RSS integration (`newsboat.nix`).**
  - Kept `~/.config/newsboat/urls` mutable (opt-in `starterUrls` activation only when missing, gated on `host.isDev` for `yannix`), added `newsboat-ctl` (`add`/`remove`/`feeds`/`reload` with autodiscovery, YouTube channel resolution & lock-PID checks + `?mode=ro` SQLite `unread`/`items`/`search`/`show`), wired `newsboat/SKILL.md` (`yt-dlp` & `defuddle` chaining), and seeded NDR Hamburg live in `~/.config/newsboat/urls` + `cache.db`.
- [x] `[Config]` `[Obsidian]` **Tornqvist Coffee integration.** *(Benefits from Wave 1 `defuddle`.)*
  - Added `tornqvist-seasonal` scraping & serialization script for `https://seasonal.tornqvistcoffee.com/` (`S-YY.MM` normalization, German/typo `Index` normalization, `--no-brew`), `coffee/SKILL.md` (`defuddle` roaster enrichment, idempotent German `Templates/Kaffee Template.md` injection with blank picture & empty `Notizen`), and `tornqvist-monthly` scheduler (`15 10,16 1-7,25-31 * *`) starting on the 25th of the prior month and automatically stopping once imported via `mark-tornqvist-imported`.
- [x] `[Config]` **Zero-token pre-meeting dossier (`waybar-gcal` cache).**
  - Added 5-minute 0-token `collect-pre-meeting` reading `$XDG_RUNTIME_DIR/waybar-gcal/events.tsv` locally (0 API calls, 5–11m lookahead, filtering 10:00 Daily/`Arbeit`/`Focus:`/`[hey-computer:day-plan:...]`/routine blocks, `pre-meeting-seen.json` dedup), `preMeeting` prompt with strict personal vs work privacy boundary, `pre-meeting` (`profile = "fast"`) job, and Rofi schedule/history icons.
- [x] `[Config]` **End-of-day journal & task wrap-up.**
  - Added `work_windows`-aware `evening-wrapup` job (`collect-evening-wrapup`) + on-demand `evening-wrapup/SKILL.md` (*"wrap up my day"*), `gather-evening-wrapup` (`git-common-dir`-deduped daily commits, bounded `recall --on today`, `day-plan` & journal diff), and atomic `write-evening-wrapup` updating `## Evening Wrap-Up` idempotently (plain `- ` bullets only to prevent rollover duplication) while stamping shared state and cancelling remaining `day-plan-checkin-*` jobs.

### 3b. `spotify_player` & Morning Brief Wiring *(serialize edits to `hey-computer-prompts.nix` / `hey-computer-proactive.nix`)*

- [x] `[Config]` `[Upstream]` **`spotify_player` integration & Spotify info shortcut.**
  - Added `spotify-ctl` (`ensure-device` keeping active device unless none active, `now` with `playerctl` fallback, `taste` avoiding broken `u8` keys), `spotify/SKILL.md` + `extraPackages` (`spotify-player`), and command icons (`spotify_player`, `spotify-ctl`, `random-album-of-the-day`, `newsboat-ctl`, `golazo`) in `src/icons.rs`.
  - Added `SUPER + SHIFT + F8` (`spotify-info` contextual `rofi-ask` with `HEY_COMPUTER_DEFAULT_PROMPT`/`LABEL`, fixed stale `random-album` label in `xdg.nix`, hardened `F8` `launch-once`, and strictly kept `"Ask Computer"` naming).
  - [x] *Related prerequisite:* Updated/verified `spotify_player` fork (`4fb3d8f`, `v0.25.2` + `queue` CLI already merged & locked in `NixConfig`).
  - [x] *Unblocks:* Seeded `@theneedledrop`, Bandcamp Daily, Pitchfork (Reviews & Features), The Quietus, and Stereogum in Newsboat (`host.isDev`-gated + live `~/.config/newsboat/urls`), smoothed YouTube RSS/snippets (`--no-shorts`, `FAV TRACKS`/score preservation), and grounded music discovery in live `spotify-ctl taste`.
- [x] `[Config]` **Include local news in Morning Brief.** *(Benefits from Wave 1 `defuddle`.)*
  - Added `hey-computer-proactive local-news`, `newsboat-reload` scheduler cron (`0 6,12,18 * * *`), NDR TV/audio clip & cross-day dedup (`news-seen.json`), day-off `#longread`/`#weekend`/`#music-reads` expansion, and strict direct-link anti-flattening rules + `Journal/` sync without checkboxes.
- [x] `[Config]` **Pull *Album of the Day* into the Morning Brief.**
  - Evolved `random-album-of-the-day` into a shared cross-platform (`worknix` + `nixbook`) state-backed engine (`album-of-the-day.json`, Mon–Fri newest unseen / Sat–Sun random unseen, `?page=N` rotation, `data-player-infos` hydration, fielded 2-pass Spotify match), wired parallel `collect-morning-digest` (`matchday` St. Pauli + marquee + `local-news` + `album`), and added native `album_of_the_day` card in `hey-computer` viewer with 0-LLM **Play on Spotify** & live **Spin Another**.

---

## Wave 4 — Research Spikes *(Huge Scope — parallelizable with Waves 2–3)*

*Zero code contention; run early so architectural decisions inform Wave 5 before building heavy stateful features. Also start the architecture spike for the `nixner` server split (Wave 5 Track 4) here.*

- [ ] `[Research]` **Obsidian memory sync / RAG integration.** *(Informs Wave 5 Track 3 scoped projects.)*
  - Research whether syncing `hey-computer` memory to Obsidian or adding a RAG-style layer makes sense for deeper vault integration.
- [ ] `[Research]` **Browser extension (Chromium / Firefox) for live browser context.**
  - Research a browser extension so `hey-computer` better understands active browser pages and context.

---

## Wave 5 — Huge Scope Epics

*Multi-component epics, security/protocol boundary redesigns, and ML/audio/hardware work requiring upfront design planning. The 4 tracks below are independent subsystems and can run in parallel, with strict ordering inside Tracks 1 and 3.*

### Track 1 — Messaging Write-Access *(strictly sequential)*

- [ ] `[Upstream]` **1. WhatsApp message-to-self replies.** *(Solve `baileys-reader` write path, JID write-locking, and sent-ID echo suppression with smallest blast radius first.)*
  - Allow the agent to respond to Marius's own messages via WhatsApp (evaluate whitelisting self-chat so outbound write is enabled strictly for self-messages — requires breaking `baileys-reader`'s strictly read-only invariant, JID write-locking, and sent-ID echo suppression).
- [ ] `[Upstream]` **2. Enable write access for suggested replies (WhatsApp/Signal).** *(Depends on Track 1.1.)*

### Track 2 — Voice Frontend *(independent repo — parallelizable with any track)*

- [ ] `[npu-dictate]` `[Config]` **Hotword detection & TTS barge-in.**
  - Always-on, local detection of `"Hey Computer"`, then recording until silence (VAD) and transcribing with the existing `npu-dictate` backend.
  - Evaluate small wake-word models such as `openWakeWord` (custom phrase training) running on CPU or NPU; likely belongs in `npu-dictate` rather than `hey-computer`, with no daemon dependencies.
  - Requirements: keep audio strictly local until the hotword fires; visible Waybar mic indicator; mute toggle; pause while another app holds the mic (calls) or while media is playing to avoid false triggers.
  - **TTS barge-in:** Interrupt active TTS playback immediately once speaking/wake-word fires via `hey-computer cancel` / `quiet-speech` (post-turn TTS cancellation and push-to-talk key-down silence are already wired; gate hotword barge-in via PipeWire `module-echo-cancel` / headphones or wake-word-only detection during TTS playback to avoid speaker self-triggers).
  - Measure the false-accept rate on real German and English speech before trusting it.

### Track 3 — Scoped Context & Coding-CLI Orchestration

*Refers to `claude-code` and plain `agy` collectively as **"coding CLIs"**.*

- [ ] `[Upstream]` `[Config]` `[Obsidian]` **Support for projects with scoped context.** *(Best after Wave 1 memory editing & Wave 4 Obsidian RAG spike.)*
  - **Human-facing Obsidian project folder & canonical frontmatter:**
    - Every project has a dedicated Obsidian directory with a main project note whose YAML frontmatter is the **sole canonical source** for all human-facing metadata (`status`: `planning`/`active`/`done`/`archived`, `pinned: true`, `completed_at`, `slug`, Linear project / ticket(s), GitHub/GitLab repo(s), local path(s), tags, etc.) — queried mechanically from frontmatter without duplicating it in private state.
    - `hey-computer` updates the Obsidian project automatically as plans, reports, and milestones occur, keeping the main project note concise by placing detailed documents (plans, reports, deep dives) in separate pages inside the project's Obsidian directory and linking them from the main page.
  - **Private agent-facing datastructure (`hey-computer`-scoped, outside the vault):**
    - Exclusively for agent-facing data the user doesn't need to manage manually: per-project scoped `memory.md`, agent-only routing tags/hints, collected reference docs/material, internal turn/session links, preferred coding CLI (`agy` by default, `claude` for work-related projects — decided at project creation), and repo/worktree workflow instructions (adopted from the repo's `CLAUDE.md`/`AGENTS.md` or user preference during project setup — no enforced isolation).
    - Explore storage format before implementing (mode `0600` under `<state_dir>/projects/<slug>/`):
      - *Candidate A (Hybrid — strong default to evaluate):* Agent-only metadata (`agent.yaml` / `index.json` or SQLite `project_links` in `history.db` for turns & coding sessions) + per-project `memory.md` (reusing `src/memory.rs` atomic `0600` writer & budget accounting) + optional `docs/` subfolder for collected reference documentation.
      - *Candidate B (Single Markdown + YAML frontmatter):* One `<slug>.md` file per project; easy for LLMs to read/grep, requires frontmatter parsing for structured updates.
      - *Candidate C (Pure JSON / YAML):* Strongly typed for index reads, noisier for prose memory updates/diffs.
  - **Scoped memory & maintenance instructions:** Every project has its own scoped memory; instruct the `hey-computer` agent to always keep project memory (and linked Obsidian project notes) up to date whenever decisions are made, reports or plans are added, side-effects occur, or progress is made.
  - **Default-instance visibility & context switching:**
    - Plain (unscoped) `hey-computer` sees `planning`, `active`, and recent `done` projects by default (read mechanically from Obsidian frontmatter, excluding `done` projects finished >30 days ago unless marked `pinned`, and excluding `archived`), combined with selected agent-facing tags so it can connect incoming tasks to relevant projects without polluting context.
    - Plain `hey-computer` can query information about/from one or multiple projects at once (including older/archived ones on demand), and can switch its entire session context into a chosen project by **re-tagging the current thread with a project badge** (visible in `hey-computer-viewer` and `rofi-hey-computer-history`).
  - **Rofi project picker (`rofi-hey-computer-projects.nix`, `hasHeyComputer`-gated, no dedicated Hyprland keybind — Rofi / XDG launcher):**
    - Rofi menu modelled on `rofi-hey-computer-history.nix` listing projects (`planning` and `active` shown by default, with a quick toggle/filter to show all statuses).
    - Default `Enter` action **opens the project in `hey-computer-viewer`**; secondary/submenu actions cover pre-scoped `rofi-ask`, Obsidian note, project memory, pin toggle, and status change.
- [ ] `[Upstream]` `[Config]` **Bidirectional coding-CLI (`claude-code` / `agy`) integration.** *(Can run in parallel with scoped projects, though knowing the project-scoping model first makes `~/Projects` orchestration cleaner.)*
  - **Coding CLI → `hey-computer`:**
    - **Transport:** CLI via Bash (`hey-computer ask --print --caller claude|agy ...`) — no extra MCP server schemas added to coding CLIs.
    - Terminal-launched `claude-code` and `agy` know about `hey-computer`, can query `hey-computer`'s agent for information (e.g. project context, Obsidian TODOs/notes, Slack), and can instruct it to perform actions under **full trust** (matching the top-of-file trust policy) without polluting the coding CLI's context (consider moving Slack out of coding CLIs too).
    - Pass caller metadata (`--caller claude|agy`, `cwd`, active project) so `hey-computer`'s agent knows it is being queried by a coding CLI and responds concisely without desktop UI/TTS side-effects.
    - Add explicit instructions in `claude-code.nix` (`CLAUDE.md`) and `antigravity-cli.nix` (rules/skills) teaching coding CLIs *when* to query `hey-computer` (e.g. project context, Obsidian TODOs, Slack) and instructing them to **proactively** update project memory via `hey-computer` on major decisions, milestones, and progress.
    - **Hidden from user history:** `hey-computer` sessions started by coding CLIs must not appear in `hey-computer` history (add a dedicated `turns.origin` value / `hidden` visibility flag in `src/store.rs` schema `v5 -> v6`, excluded by default from `hey-computer history`, `rofi-hey-computer-history`, `recall`, and `distill`).
  - **`hey-computer` → coding CLIs (parallel orchestration, takeover & handback):**
    - Let `hey-computer` spawn and orchestrate multiple `claude-code` / `agy` sessions in parallel (in `~/Projects`, `~/NixConfig`, etc.), using the project's private-memory CLI choice (**global default `agy`**, **`claude` for work-related projects**, decided at project creation) and repo/worktree workflow rules (**no enforced isolation** — adopt repo `CLAUDE.md`/`AGENTS.md` or user choice during project setup and save in private project memory).
    - **Bidirectional takeover & handback:** Easy one-step takeover into `tmux` (*"open this session"*) marks the session *"handed off to user"* so `hey-computer` stops steering (passively capturing outcome on exit), **and supports handing the session back to `hey-computer`** to resume orchestration.
    - *Orchestration substrate — deep exploration required before deciding (prior art & options):*
      - *Option 1 — Hidden `tmux` session (`hc-coding`) + `tmux move-window` (bidirectional):* Prior art: `smtg-ai/claude-squad`, `any-context/lazyclaude`, `asheshgoplani/agent-deck`. Interactive `claude` / `agy -i` windows inside detached `hc-coding`; takeover = `move-window` into main session + focus `ghostty.default`, **handback** = `move-window` back to `hc-coding`. Identical zero-restart mid-turn UX for both CLIs; pair with structured hooks/watchers (Claude `Stop` hook + `.jsonl` tailing; `agy` state/transcript watcher) to avoid brittle PTY scraping.
      - *Option 2 — Unified ACP (`agy acp` + `@agentclientprotocol/claude-agent-acp`) reusing `src/acp.rs`:* Prior art: Zed, OpenHands, `hey-computer` itself. Identical JSON-RPC 2.0 structured events (`session/new`, `session/prompt`, `session/cancel`, ACP `session/resume`) and clean `nixner` server compatibility; takeover/handback swaps cleanly at turn boundaries via `--resume <id>` ↔ ACP `session/resume` (no mid-keystroke TUI attach; adds `claude-agent-acp` dependency).
      - *Option 3 — Native bidirectional `stream-json` + `--resume`:* Prior art: `albertorsesc/claude-code-remote`, Claude Agent SDK (`claude-agent-sdk`). Both `claude` and `agy` natively support `-p --input-format stream-json --output-format stream-json` with zero third-party adapters; same turn-boundary `--resume` swap for takeover/handback.
      - *Option 4 — Native background / remote daemons (`claude --bg`/`attach`, `agy` `ConversationService` / `remote-control` / Python SDK):* `claude --bg` gives `claude agents --json`, `logs`, `stop`, and native live `claude attach <id>` (detach hands control back cleanly), but forces `.claude/worktrees/` isolation by default (conflicts with no-enforced-isolation unless opt-out exists) and `agy` lacks a matching local terminal `attach` command.
      - *Option 5 — Daemon-owned attachable PTY supervisor (`portable-pty` / `dtach`-style socket):* Prior art: `kbwo/ccmanager`, `BloopAI/vibe-kanban`, `dtach`/`abduco`. `hey-computer` owns each PTY master and exposes `hey-computer coding attach <id>` over a Unix socket so any `tmux` window can attach (takeover) and detach (handback) mid-turn uniformly across both CLIs without `tmux` server coupling (also `nixner`-friendly), at the cost of custom Rust PTY/resize plumbing.
  - **Coding history Rofi script & XDG desktop entry (`rofi-coding-history.nix`, `xdg.nix`, `hasHeyComputer`-gated):**
    - Add an XDG desktop entry (`Hey Computer Coding History` / `Ask Computer Coding History`) launching a Rofi picker listing all `claude` and `agy` sessions (both running and past) with jump-in support and focusing the main Ghostty window (`hyprctl dispatch focuswindow class:^ghostty\.default$`, or launching Ghostty if none exists).
    - *Session discovery (verified):* Claude sessions from `claude agents --json --all` (live interactive + background) and `~/.claude/projects/<encoded-cwd>/<uuid>.jsonl` / `~/.claude/history.jsonl`; `agy` sessions from `~/.gemini/antigravity-cli/conversation_summaries.db`, `agy conversations list`, and `~/.gemini/antigravity-cli/history.jsonl` (already cleanly isolated from `hey-computer`'s own `agy acp --gemini-dir {agent_dir}` daemon sessions).
    - *Jump-in behavior:*
      - **Stopped / past sessions:** Open a new `tmux` window in the session's `cwd` running `claude --resume <session-id>` (`-r`) or `agy --resume <conversation-id>` (`-r`) *(note: `-c`/`--continue` only resumes the most recent session in `cwd` without taking an ID)*.
      - **Running sessions:** Match live PIDs (`claude agents --json` / `agy` process tree) against `tmux list-panes -a` (`#{pane_pid}`) to `select-window`/`select-pane` directly if already in the main session, `tmux move-window` if hosted in `hc-coding`, or open a new tmux window running `claude attach <id>` for detached `claude --bg` sessions.
  - **GitLab MR review & pipeline diagnosis (`rofi-gitlab-search.nix`):** Add actions on `SUPER+SHIFT+g` (Summarize & Review MR with diff/risks/Linear context/unresolved threads, and Diagnose Failed Pipeline from CI logs) powered by the `claude-code` / `agy` coding integration.

### Track 4 — Server Split & Satellites *(research spike can start in Wave 4)*

- [ ] `[Upstream]` `[Research]` **Move background work to a server application hosted on `nixner`.**
  - [ ] *Unblocks:* Raspberry Pi or similar low-powered (possibly ARM-based) satellite device with on-device hotword detection, STT, and TTS models — research viable hardware and models.
  - [ ] *Unblocks:* Phone support (and potentially wearables / ITO).

---

## Deferred

*Temporarily deferred for now.*

- [ ] `[Obsidian]` **Structure `hey-computer` ideas better in Obsidian.**
  - Organize `hey-computer` notes/ideas into a cleaner structure inside the vault.
- [ ] `[Upstream]` **Auto-fix failed widget creations before rendering.**
  - When widget creation fails, render/validate it and auto-fix any errors before displaying it instead of showing an error.
- [ ] `[Config]` **Disable `hey-computer` in super-light performance mode.**
  - Pause/stop `hey-computer` when switching into super-light power/performance mode.
- [ ] `[Upstream]` **Share / export answers in multiple formats.**
  - Add ability to share/export answers as Markdown (and other formats), including via a keyboard shortcut.
  - Export formats: Markdown (`.md`), standalone HTML (`.html`), Plain Text (`.txt`), and PDF (`.pdf`), saved directly to `~/Downloads` (with clipboard/handoff actions).
- [ ] `[Config]` **Webcam-aware meeting mode (`webcam-privacy.nix`).**
  - On `/dev/video*` open, immediately run `waybar-hey-computer quiet-speech` and pause `hey-computer speak` so TTS never talks over a call; optionally enable SwayNC DND; if `location == "home"`, bump `Marius' Room` `Desk` Hue lamp brightness and restore state on camera close.
- [ ] `[Tool]` `[Config]` **Extract Neovim integration into standalone `nvim-hey-computer` repository.**
  - Move `lua/hey-computer/` and the virtual plugin spec out into a dedicated `nvim-hey-computer` repo and consume it via `lazy.nvim`.

---

## Completed

- [x] `[Upstream]` **Hide all remaining system-generated prompts in the `hey-computer` viewer UI.**
  - Extended prompt hiding across `src/viewer/loader.rs`, `src/viewer/mod.rs`, `assets/viewer.js`, and `assets/widgets.js` so all synthetic/system prompts (interactive widget actions like `day_plan` `confirm_plan`/`draft_reply`, distill, scheduled/collector, notification triage/enrichment, and routing triage) stay hidden both live and on reload while stripping system wrappers from genuine user prompts.
- [x] `[Upstream]` `[Config]` **Toggle a dedicated workspace for `hey-computer` on `Super+Ctrl+A`.**
  - Placed `hey_computer.answer` on Hyprland's `special:hey_computer` workspace with a `window.open` reveal safety net and updated `toggleHeyComputerViewer` (`SUPER + CTRL + a`) to toggle the special workspace without closing the viewer window so live thinking/streaming continues uninterrupted.
- [x] `[Upstream]` `[Config]` **Use tabs instead of two spaces for nested Markdown checkboxes / TODOs.**
  - Indent nested TODOs and checkboxes in general with proper tabs (`\t`) rather than two spaces (`src/viewer/mod.rs`, `skills/day-plan/SKILL.md`, `assets/viewer.css`, and `~/NixConfig/home-manager/modules/hey-computer.nix`).
- [x] `[Config]` **Deduplicate proactive prompt files in `~/NixConfig`.**
  - Verified `morningDigest` and `preDaily` prompts are centralized in `home-manager/modules/hey-computer-prompts.nix` (`programs.configured.hey-computer.proactive.prompts`) and consumed by both `home-manager/modules/hey-computer.nix` and `home-manager/scripts/hey-computer-proactive.nix` with no remaining duplicates.
- [x] `[Config]` **Smart ticket extraction in `open-linear-ticket.nix` (`SUPER+SHIFT+x`).**
  - Extract `[A-Z]{2,10}-[0-9]+` (including lowercase git branch names normalized to uppercase) from branch names, URLs, or surrounding clipboard text.
- [x] `[Upstream]` **Hide system prompts in the GTK viewer for scheduled & notification runs.**
  - Morning brief and other scheduled/repeating actions display the full system prompt covering most of the screen when opened in the GTK viewer — hide it entirely for scheduled/repeating runs.
  - Notification-acting has the same issue: a simple notification shows the full `<notification_task>` + `<untrusted_notification>` + `<untrusted_chat_context>` prompt wrapper (see Obsidian note `[[Hey Computer Notification Prompt Bug]]`).
- [x] `[Upstream]` `[Config]` **Fix notification hold-and-enrich timing and audio sync.**
  - The drafted reply is not always ready before the hold-back window expires — either always use an extremely fast model for notification triage/drafting or slightly increase the hold window.
  - The notification sound for a held-back notification currently plays immediately; bring it back in sync with when the notification is actually released.
- [x] `[Config]` **Fix Waybar `background` state styling.**
  - When `hey-computer` background work is active (`waybar-hey-computer` `background` class), the module renders with an ugly background in Waybar.
- [x] `[Config]` `[Upstream]` **Do not persist `hey-computer` notifications in SwayNC history.**
  - Prevent `hey-computer` notifications from staying persisted in SwayNC's notification panel.
- [x] `[Upstream]` **Fix clipboard clearing when closing the GTK visualizer.**
  - Copying text and then closing the visualizer clears the clipboard (likely Wayland clipboard ownership); resolved by routing viewer copies (including native `Ctrl+C`) through `present.clipboard` (`wl-copy`) with GTK fallback.
- [x] `[Upstream]` `[Config]` **Quick-reopen shortcut & persistent viewer window (`Ctrl+Super+A`).**
  - Implemented `hey-computer view --resume` / `hey-computer-viewer --resume` persisting last viewed thread/schedule and exact scroll position in `<state_dir>/viewer_last.json` (`0600`), and bound `SUPER + CTRL + a` to it in `~/NixConfig/home-manager/modules/hyprland.nix`.
  - *(Optional medium-low follow-ups)* Consider making `Cmd+Q` / `Esc` hide the GTK app instead of closing it, and evaluate a dedicated Hyprland special workspace.
- [x] `[Upstream]` `[Config]` **`plan-my-day` workflow.**
  - Especially for workdays: build a *"roter Faden"* for the day with concrete tasks and sub-TODOs, periodically reassess progress throughout the day, and optionally block time in Google Calendar for specific tasks.
- [x] Add `hey-computer` to the Whisper glossary.
- [x] Add `playerctl` support to `hey-computer`.
- [x] Investigate duplicate Morning Brief appearing twice.
