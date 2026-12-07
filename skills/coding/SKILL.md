---
name: coding
description: Starts, steers, monitors, hands over (live tmux takeover), reclaims (handback), lists, jumps into, and stops parallel coding-CLI sessions (`agy` and `claude`) via `hey-computer coding`. Use when the user asks to delegate coding work, review an MR/PR or failed pipeline, inspect running or recent coding sessions, jump into a live or historical session, or hand control back and forth between the assistant and interactive Ghostty/tmux.
---

# Coding-CLI Orchestration & Session Jump-In (`hey-computer coding`)

`hey-computer coding` orchestrates parallel headless `agy` (Antigravity CLI via `agy acp`) and `claude` (Claude Code via native `stream-json`) sessions in the daemon, supports unified fast discovery across live + historical sessions, and cleanly hands live sessions over to Ghostty/tmux and back without losing conversation state.

## Choosing the Right CLI & Workflow Rules

1. **Respect the project's `preferred_cli`:**
   - Default to **`agy`** for personal/general projects.
   - Use **`claude`** for work projects (e.g. Meetovo) or whenever the project's `agent.toml` sets `preferred_cli = "claude"` or the user explicitly asks for Claude Code.
2. **Respect each project's `workflow_instructions` (NO forced worktrees!):**
   - Never assume or create `git worktree add` or Claude built-in worktrees (`isolation: "worktree"`) unless the project explicitly asks for it.
   - For Meetovo (`~/Projects/meetovo/meetovo`), always start at the repo root so `.claude/settings.json` loads, keep MR reviews / pipeline investigations read-only by default, and only create worktrees via `dev worktree add` when explicitly requested.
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

# Wait for coding sessions from inside an assistant turn:
# ALWAYS prefer the synchronous blocking `threads` MCP tool `wait_coding_sessions`
# (blocks cleanly inside a single tool call without backgrounding a shell task):
#   call_mcp_tool(ServerName="threads", ToolName="wait_coding_sessions",
#                 Arguments={"ids": ["<id1>", "<id2>"], "caller_turn_id": <turn_id>})
#
# CLI fallback (for interactive terminals or offline polling):
hey-computer coding wait <id1> [id2 ...] [--poll-secs 2.0] [--json]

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
```

## Orchestration Best Practices

- **Start narrow and verifiable:** Give each coding session a clear goal, exact `cwd`, `--project <slug>` (when relevant), and explicit verification instructions (`cargo test`, read-only review, etc.).
- **Parallelize independent work & wait synchronously:** You can run multiple sessions in parallel up to `[coding].max_concurrent` (default 4) across different repos or tasks (passing `--turn-id <turn_id>` from `[Turn metadata: ...]` so cancelling the parent thread cleanly cascades to its coding sessions), then wait for them via the blocking `threads` MCP tool `wait_coding_sessions` (never background `hey-computer coding wait` via `run_command`). Stop finished sessions you no longer need (`hey-computer coding stop <id>`) to free `max_concurrent` slots before launching another wave.
- **Smooth takeover & handback:**
  - When the user says *"let me take over"* or *"open that in my terminal"*, call `hey-computer coding takeover <id>` — the daemon closes the headless driver cleanly first so SQLite/JSONL flushes, then opens `<cli> --resume <conv_id>` in the user's tmux + Ghostty.
  - When the user says *"take it back and finish tests"* (or presses the tmux handback keybind), `hey-computer coding handback` closes the TUI cleanly, captures a summary of what the user did interactively, and resumes the exact conversation ID under the orchestrator.
- **Recursion safety:** Orchestrated coding CLIs run with `HEY_COMPUTER_DEPTH=1` and may call `hey-computer ask --print --caller <cli>` for personal context (Obsidian, Linear, Slack), but `hey-computer` itself must never spawn nested coding sessions from inside a `--caller` turn.
