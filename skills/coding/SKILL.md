---
name: coding
description: Starts, steers, monitors, hands over (live tmux takeover), reclaims (handback), lists, jumps into, and stops parallel coding-CLI sessions (`agy` and `claude`) via `hey-computer coding`. Use when the user asks to delegate coding work, review an MR/PR or failed pipeline, inspect running or recent coding sessions, jump into a live or historical session, or hand control back and forth between the assistant and interactive Ghostty/tmux.
---

# Coding-CLI Orchestration & Session Jump-In (`hey-computer coding`)

`hey-computer coding` orchestrates parallel headless `agy` (Antigravity CLI via `agy acp`) and `claude` (Claude Code via ACP using `claude-agent-acp`) sessions in the daemon, supports unified fast discovery across live + historical sessions, and cleanly hands live sessions over to Ghostty/tmux and back without losing conversation state.

## Choosing the Right CLI & Workflow Rules

1. **Respect the project's `preferred_cli`:**
   - Default to **`agy`** for personal/general projects.
   - Use **`claude`** for work projects (e.g. Meetovo) or whenever the project's `agent.toml` sets `preferred_cli = "claude"` or the user explicitly asks for Claude Code.
2. **Respect each project's `workflow_instructions` (NO forced worktrees!):**
   - Never assume or create `git worktree add` or Claude built-in worktrees (`isolation: "worktree"`) unless the project explicitly asks for it, and keep MR/PR reviews and pipeline investigations read-only by default.
   - If `git worktree list` already shows a clean checkout/worktree on the target branch where repo config (such as `.claude/settings.json`) is present, prefer passing that existing worktree as `--cwd` so `HEAD` matches the MR/PR branch; otherwise start at the repo root so project config loads cleanly.
3. **Never touch a session owned by the user:**
   - Each managed session enforces a single-writer owner (`orchestrator` | `transitioning` | `user`).
   - While `owner == "user"` (`handed_off`), do **not** send follow-up turns or interfere until the user hands it back.

## Commands

```bash
# Start a new orchestrated coding session (returns session id immediately; runs asynchronously)
hey-computer coding start \
  --cli agy \
  --cwd ~/Projects/hey-computer \
  --project hey-computer \
  --title "Fix parser edge case" \
  "Investigate and fix the edge case in src/render.rs and run cargo test."

# For multi-line prompts, prefer a single-quoted stdin heredoc (prompt args omitted -> reads stdin;
# pass --turn-id from `[Turn metadata: ...]` when running in concurrent threads)
hey-computer coding start \
  --cli agy \
  --cwd ~/Projects/hey-computer \
  --project hey-computer \
  --turn-id <turn_id> \
  --title "Verify & fix changes" <<'EOF'
Multi-line instructions with `backticks` and quotes stay literal and readable.
EOF

# Start a work session on Claude Code (optional --model override)
hey-computer coding start \
  --cli claude \
  --cwd ~/Projects/meetovo/meetovo \
  --project meetovo-mcp \
  "Summarize MR !142 read-only using GitLab MCP and git show; do not modify the working tree."

# Send a follow-up prompt to an idle orchestrated session (owned by orchestrator)
hey-computer coding send <session-id> "Also add a regression test for empty input."

# Inspect status of all orchestrated sessions or one specific session
hey-computer coding status
hey-computer coding status <session-id>

# Read the full final Markdown report saved for a completed coding session (works offline)
hey-computer coding output <session-id> [--tail 80] [--path] [--json]

# Wait for coding sessions from inside an assistant turn:
# ALWAYS use the `threads` MCP tool `wait_coding_sessions` (never poll in a loop
# or background `hey-computer coding wait` via `run_command`):
#   call_mcp_tool(ServerName="threads", ToolName="wait_coding_sessions",
#                 Arguments={"ids": ["<id1>", "<id2>"], "caller_turn_id": <turn_id>})
# - Optional `timeout_secs` sets a short inline grace wait (default 30s; explicit values
#   clamp to <= 120s; 0 checks and yields immediately).
# - If all sessions finish within the grace window, results return inline (`waiting_async: false`).
# - If any session is still running, it returns `waiting_async: true` — end the step now
#   with the exact token `WAIT_CODING` alone (no extra text or tool calls). The daemon watches
#   the sessions and automatically wakes this conversation with `<coding_sessions_completed>`
#   once all finish (zero polling, works for arbitrarily long coding sessions).
#
# CLI fallback (for interactive terminals or scripts outside an assistant turn):
hey-computer coding wait <id1> [id2 ...] [--poll-secs 2.0] [--json]

# Answer a pending AskUserQuestion prompt on a coding session in `needs_attention`
hey-computer coding answer <session-id> "Option label or free-text answer"
hey-computer coding answer <session-id> --answers-json '{"question_0":"Option A","question_1_custom":"Details"}'
hey-computer coding answer <session-id> --decline   # skip question
hey-computer coding answer <session-id> --cancel    # cancel tool call

# Hand live control to the user (flushes transcript, opens `claude/agy --resume` in tmux, focuses Ghostty)
hey-computer coding takeover <session-id>

# Reclaim control from interactive tmux back to the orchestrator (optionally with a follow-up prompt)
hey-computer coding handback --id <session-id>
hey-computer coding handback --id <session-id> --prompt "Run the full test suite and summarize."
hey-computer coding handback --pane "%11"

# Stop and cleanly shut down an orchestrated session
hey-computer coding stop <session-id>

# Fast unified discovery across live + historical Claude Code & Antigravity CLI sessions
hey-computer coding list --json
hey-computer coding list --limit 30 --query meetovo --json

# Jump into any live tmux pane, standalone CLI window, or resume a stopped session in Ghostty/tmux
hey-computer coding jump <cli> <conv-id>

# Targets and server sandboxes (from `--help` alone, not run against a real server):
# `--target auto|local|local:<host>|sandbox` chooses where the session runs; `--repo <URL_OR_SLUG>`
# names a repository URL or a `[coding.sandbox.repos.<slug>]` key; `--cwd` is optional for a sandbox when `--repo` or `--project` is given.
hey-computer coding start --target sandbox --repo my-repo --cli claude "Run the test suite and report failures."
hey-computer coding start --target local:workstation-a --cwd ~/Projects/hey-computer "Fix the failing test."
hey-computer coding list --target sandbox --json

# Interactive terminal into a server sandbox session (from `--help` alone): needs an enrolled device
# and `[client].api_url`; it puts the terminal in raw mode, so run it from an interactive terminal, not from inside an assistant turn. There is no browser terminal.
hey-computer coding attach <session-id>
```

## Orchestration Best Practices

- **Think briefly to scope; don't pre-solve:** A short sanity-check before spawning coding children is encouraged — verify the right `cwd`/existing worktree/branch (`git worktree list`), decide read-only vs. mutating boundaries, partition independent tasks cleanly, and give each child exact anchors (MR/PR/issue IDs, thread quotes, constraints, output format). However, **do not** perform deep architectural or code-level problem-solving in your own thinking trace before spawning the children — let the coding sessions inspect the repository and do the deep reasoning, then review their returned reports.
- **Start narrow and verifiable:** Give each coding session a clear goal, exact `cwd`, `--project <slug>` (when relevant), and explicit verification instructions (`cargo test`, read-only review, etc.).
- **Parallelize independent work & use async yield-and-wake waits:** You can run multiple sessions in parallel up to `[coding].max_concurrent` (default 4) across different repos or tasks (passing `--turn-id <turn_id>` from `[Turn metadata: ...]` so cancelling the parent thread cleanly cascades to its coding sessions), then wait via `threads` `wait_coding_sessions(ids, caller_turn_id)` (never poll in a loop or background `hey-computer coding wait` via `run_command`). Omitting `timeout_secs` waits briefly inline for 30 s (explicit values clamp to `<= 120` s; `0` checks and yields immediately). If it returns `waiting_async: true`, reply with the exact token `WAIT_CODING` alone (no extra text or tool calls) to yield — the thread releases its compute slot with zero polling, works for arbitrarily long coding sessions, and the daemon automatically wakes the conversation with `<coding_sessions_completed>` once all watched sessions finish. Stop finished sessions you no longer need (`hey-computer coding stop <id>`) to free `max_concurrent` slots before launching another wave.
- **Targets (`--target`, `--repo`):** Omit `--target` unless the user names a place; the default comes from `[coding.routing]` (`default_target = "auto"`, and with `prefer_local_when_repo_exists` an online desktop host node that has the repo is preferred, else the server sandbox when enabled). `sandbox` requires `[coding.sandbox]` to be enabled and the repository to be allowed there; `local:<host>` requires that host node to be online. Sandbox sessions cannot start further coding sessions. The user reaches a sandbox session's terminal with `hey-computer coding attach <id>`; `takeover`/`handback` are the tmux path for local sessions. This paragraph comes from `--help` and the code's routing logic, not from a run against a real server.
- **Full output retrieval (`last_output_path` / `coding output`):** `last_summary` is only a 600-char preview; read full child reports directly via `read_file` on `last_output_path` from `wait_coding_sessions` / `<coding_sessions_completed>` (or `hey-computer coding output <id>`), and never scrape `~/.claude/projects/.../*.jsonl` by hand.
- **Transient network failure recovery:** If a session returns `status: "failed"` with a transient DNS/API error (`EAI_AGAIN`, network banner, timeout) and `conv_id` is present, verify `git status` (for mutating tasks) and resume it **in place** with `hey-computer coding send <id> "..."` rather than starting a brand-new session (preserving its prior context and prompt cache).
- **Answering `needs_attention` questions (`AskUserQuestion`):** When `wait_coding_sessions` / `<coding_sessions_completed>` returns a session in `needs_attention` with `pending_question`, answer it via `hey-computer coding answer <id> ...` (either directly if known from context, or after asking the user with `ask_user`), then call `wait_coding_sessions` and yield with `WAIT_CODING` again.
- **Smooth takeover & handback:**
  - When the user says *"let me take over"* or *"open that in my terminal"*, call `hey-computer coding takeover <id>` — the daemon closes the headless driver cleanly first so SQLite/JSONL flushes, then opens `<cli> --resume <conv_id>` in the user's tmux + Ghostty.
  - When the user says *"take it back and finish tests"* (or presses the tmux handback keybind), `hey-computer coding handback` closes the TUI cleanly, captures a summary of what the user did interactively, and resumes the exact conversation ID under the orchestrator.
- **Recursion safety:** Orchestrated coding CLIs run with `HEY_COMPUTER_DEPTH=1` and may call `hey-computer ask --print --caller <cli>` for personal context (Obsidian, Linear, Slack), but `hey-computer` itself must never spawn nested coding sessions from inside a `--caller` turn.
