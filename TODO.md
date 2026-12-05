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

- [x] `[npu-dictate]` `[Config]` **Hotword detection & TTS barge-in.** *(v1 shipped: `npu-dictate` `6833b3a`, `hey-computer` `1858325`; personal voice/dialect fine-tuning enrolled and benchmarked at 24/24 recall, 0/8 negative false triggers.)*
  - Always-on, local Option A `openWakeWord` 8-phrase DE/EN detection (`Hey/Moin/Hallo/Hi Computer`, `Hey/Hallo/Moin/Ey Puter`) with `Silero VAD` endpointing, `WeSpeaker` (`wespeaker_en_voxceleb_CAM++`) speaker verification, 3 s pre-roll ring buffer for zero-pause fluent utterances, and bottom-center `zwlr_layer_shell_v1` Siri/Hey-Google glowing visualizer overlay inside `npu-dictate`.
  - PipeWire `libpipewire-module-echo-cancel` (`aec/libspa-aec-webrtc`, `monitor.mode = true`, `priority.session = 500`) pinned to the integrated laptop microphone (`hey_computer_aec.source`) so music/YouTube on any speaker stays playing while listening; auto-pauses when another app holds the mic (calls); manual toggle (`npu-dictate wake toggle` / Hyprland bind) closing capture cleanly for Waybar's `privacy` indicator.
  - **Voice conversation & TTS barge-in:** `hey-computer` `--voice` defaults to background + new thread + `fast`-by-default routing with automatic escalation, speaks lead summaries alongside auto-opened `hey-computer-viewer` visualizations (`mediaDuck = "lower"`), supports live AEC + speaker-verified barge-in during TTS (`Request::Cancel`), and keeps a 5 s wakeword-free follow-up window with DE/EN stop phrases.
  - [x] *Follow-up:* Ran `npu-dictate wake enroll` (32 clips: 24 wake takes + 4 voiceprint + 4 hard negatives), fixed speech-island transient trimming, 2.0 s streaming warm-up, real-voice negative calibration, and Stage-2 Whisper dialect prefix stripping (`npu-dictate` `6833b3a`), achieving **24/24 (100%)** positive recall and **0/8 (0%)** false triggers (max negative peak `0.1001`).

### Track 3 — Scoped Context & Coding-CLI Orchestration

*Refers to `claude-code` and plain `agy` collectively as **"coding CLIs"**.*

- [x] `[Upstream]` `[Config]` `[Obsidian]` **Support for projects with scoped context.** *(v1 shipped in `hey-computer` `0e6834b` + `NixConfig` `f98e03c`; see `CODING_USER_STORIES.md` & `CODING_TECHNICAL_DETAILS.md`.)*
  - **Human-facing Obsidian project folder & canonical frontmatter:**
    - Every project has a dedicated Obsidian directory with a main project note whose YAML frontmatter is the **sole canonical source** for all human-facing metadata (`status`: `planning`/`active`/`done`/`archived`, `pinned: true`, `completed_at`, `slug`, Linear project / ticket(s), GitHub/GitLab repo(s), local path(s), tags, etc.) — queried mechanically via `src/projects/frontmatter.rs` + mtime-cached `src/projects/scan.rs` without duplicating it in private state.
    - `hey-computer` updates the Obsidian project automatically as plans, reports, and milestones occur, keeping the main project note concise by placing detailed documents (plans, reports, deep dives) in separate pages inside the project's Obsidian directory and linking them from the main page.
  - **Private agent-facing datastructure (`hey-computer`-scoped, outside the vault):**
    - Implemented Candidate A Hybrid (`<state_dir>/projects/<slug>/{agent.toml, memory.md, docs/}` mode `0600`/`0700` + `turns.project_slug` & `coding_sessions` in `history.db` Schema v6), with independent `project_memory_max_chars = 6000` budget and partitioned `distill --project <slug>`.
  - **Scoped memory & maintenance instructions:** Bundled `skills/projects/SKILL.md` + `hey-computer.nix` instructions keeping project `memory.md` and Obsidian hub/sub-pages updated on decisions, reports, plans, side-effects, and progress.
  - **Default-instance visibility & context switching:**
    - Plain (unscoped) `hey-computer` receives a lean Active Projects Index (`planning`, `active`, and `done` <30d or `pinned: true`; `archived` excluded), can query 1 or multiple projects on demand, and switches context mid-session by atomically re-tagging the entire thread (`TagConversationProject` + project badge pill in `hey-computer-viewer` and `rofi-hey-computer-history.nix`).
  - **Rofi project picker (`rofi-hey-computer-projects.nix`, `hasHeyComputer`-gated, XDG entry `Ask Computer Projects`, no Hyprland keybind):**
    - Defaults to `planning` + `active` (`Alt+a` toggles all statuses); `Enter` opens the dedicated Project View in `hey-computer-viewer` (`hey-computer view --project <slug>`), with `Alt+r` pre-scoped `rofi-ask`, `Alt+o` Obsidian, `Alt+p` pin toggle, and `Alt+m` Actions Submenu.
- [x] `[Upstream]` `[Config]` **Bidirectional coding-CLI (`claude-code` / `agy`) integration.** *(v1 shipped in `hey-computer` `0e6834b` + `NixConfig` `f98e03c`; Slack MCP intentionally kept enabled on coding CLIs until tested at work.)*
  - **Coding CLI → `hey-computer`:**
    - CLI via Bash (`hey-computer ask --print --caller claude|agy ...`), full trust, dedicated isolated `caller` lane in `src/conductor.rs` (zero Waybar/SwayNC/TTS/interactive-thread interference, recursion guards `HEY_COMPUTER_AGENT_TURN` / `HEY_COMPUTER_DEPTH >= 2` / `LanePolicy::caller`, deferred `ReloadMemory` during follow-up windows).
    - Wired proactive instructions + `autoMode.environment` + permission allow rules in `claude-code.nix` and `antigravity-cli.nix` (`hasHeyComputer`-gated).
    - **Hidden from user history:** `SCHEMA_V6` (`turns.hidden`, `turns.caller`, rebuilt `recallable_turns` + all 3 `turns_fts` triggers, filtered across all 13 reader sites, opt-in `--include-hidden`).
    - [ ] *Follow-up after testing at work:* Move Slack MCP off coding CLIs on `worknix` via `mcp.slack.exposeToCodingClis` + `hey-computer.nix` direct merge (see `CODING_TECHNICAL_DETAILS.md` Section 5.2).
  - **`hey-computer` → coding CLIs (parallel orchestration, takeover & handback):**
    - Implemented Unified ACP / structured turn-boundary drivers (`AgyAcpDriver` via `agy acp --process-per-session` + `session/resume` with model re-apply, `ClaudeStreamDriver` via native `claude -p --input-format stream-json --output-format stream-json` + `--resume`) with per-project `preferred_cli` (`agy` default, `claude` for work) and `workflow_instructions` (no enforced isolation), plus bidirectional takeover (`hey-computer coding takeover`) and handback (`Prefix + H` in `tmux.nix`, voice, or `hey-computer coding handback`).
  - **Coding history Rofi script & XDG desktop entry (`rofi-coding-history.nix`, `xdg.nix`, `hasHeyComputer`-gated):**
    - XDG entry **`Ask Computer Coding History`** powered by fast Rust `hey-computer coding list --json` (`rusqlite` `?mode=ro` on `conversation_summaries.db`, `/proc/<pid>/fd/*` → `presence/<uuid>.lock` live `agy` pane matching, `~/.claude/sessions/*.json` `procStart`, depth-2 64 KB tail seek on `.jsonl`) + `hey-computer coding jump` (Hyprland Lua `hl.dsp.focus` / `hl.dsp.workspace.toggle_special`, atomic `tmux switch-client`, `direnv`-aware `zsh -ic` resume).
  - **GitLab MR review & pipeline diagnosis (`rofi-gitlab-search.nix`):** Upgraded to `helpers.mkScript` + `ROFI_INFO` dispatch with `hasHeyComputer`-gated **`Summarize & Review MR`** and **`Diagnose Failed Pipeline`** actions (read-only on dirty checkouts, respecting `meetovo/CLAUDE.md`).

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

## Backlog

- [ ] `[Config]` **Add a quick-toggle floating `hey-computer` prompt/chat bind (like the old `ALT + d` Google Gemini floating popup window) using `hey-computer` itself.**
	- Old `ALT + d` binding launched/toggled a centered floating window (`1790x1144`) of Google Gemini via Chromium `--app=https://gemini.google.com` using `launch-once` with `toggle = true` (press once to open/focus, press again to close/hide); removed as part of the Brave -> Zen Browser refactor.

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
