# hey-computer

A Rust daemon (edition 2024, tokio) that keeps one ACP agent warm (`agy acp`, the Antigravity CLI)
and runs requests on it as concurrent threads. One binary, several roles: the local `daemon`; the
same daemon as central server (`[server].enabled`: an mTLS device API and a passkey dashboard,
`src/server/`); `node` on each workstation (`src/node/`); every other subcommand is a client.
Around it: the Android app (`android/`), the dashboard (`dashboard/`, Svelte), the macOS app
(`macos/`), the Nix modules (`nix/`) and the skills that ship to Computer (`skills/`).

`src/lib.rs` maps the modules, and each module's `//!` header states its role and its invariants.
`README.md` is the overview for users.

## Commands

`cargo` exists only inside `nix develop`:

```sh
cargo test --workspace --no-run && scripts/menus-isolated.sh cargo test --offline --workspace
                                          # unit tests, and integration tests against a mock agent
cargo test --test daemon <test_name>      # one integration test
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo fmt --check
alejandra -q flake.nix nix/*.nix          # never `nix fmt` without a path
nix flake check                           # the gate: every commit passes it
```

- The tests of `src/menus/` end the whole run with exit code 97 outside of
  `scripts/menus-isolated.sh`, because a menu looks for the daemon you use.
- A flake sees only git-tracked files: `git add -N` a new file before `nix build` or
  `nix flake check`.
- After changing a wire type (`src/protocol.rs` or a type it embeds):
  `cargo run --quiet -- debug openapi > docs/openapi.json`, then `nix build .#android`. Never edit
  the JSON.
- After adding a configuration key: document it on its field in `src/config.rs` and add its option
  to `nix/home-manager.nix` (`nix/nixos-server.nix` for `[server]` keys).

## Rules

- **Commit freely, push only on the user's go.** Focused commits of finished, checked work are
  encouraged. A push publishes to a public repository, so wait until the user asks for that push;
  an earlier go does not cover later commits.
- **The repository is public.** Never commit credentials, tokens, private keys, or recorded agy
  logs and transcripts (they carry account and session ids and private content). Test fixtures and
  mock scripts are written by hand.
- **Logging.** `info` carries ids, sizes, timings and tool kinds. Request and answer text, tool
  arguments, desktop and browser context, recall queries and the agent's stderr appear at `debug`
  only. Never, at any level: API keys, tokens, cookies, memory contents, base64 payloads, MCP
  secrets, PTY bytes. `audit_log` holds metadata only.
- **A trust decision names every `CallerTrust` variant.** No `_ =>` arm, so that a new variant
  fails to compile until each place has decided about it.
- **The deny list and `NoNewPrivileges` are not boundaries.** Never describe them as one.
- **A real agy run** spends the owner's quota and executes commands unasked: read
  `tests/AGENTS.md` before starting one.
- **`skills/` holds prompts for Computer**, not documentation for this repository: no `AGENTS.md`
  there, and write into a skill only what was checked against a real system.
- **Branding & shared copy.** The app on every host is **Hey Computer**; the AI itself is
  **Computer** (prompts say **Ask Computer…**, never `"Ask Hey Computer"` or `"Ask the Computer"`).
  Never call the app `"Viewer"` or the AI `"the assistant"` in user-facing copy or prompts.
  Canonical cross-host labels: **Conversations**, **Needs your input**, **Pause / Resume / Delete**.
  `assets/copy.json` is the single source of truth for shared user-facing copy across Rust
  (`src/copy.rs`, including the native GTK4 Linux viewer in `src/viewer/`), macOS
  (`SharedCopy.swift`), and Android (`SharedCopy.kt`); the wave lives in `assets/turn.json` and
  the face in `assets/face.json`.
  Update `assets/copy.json` first — never duplicate shared copy strings across hosts.

## Conventions

Comments say why, not what. `tracing` for logs. Few dependencies. A hidden `debug …` subcommand
for checking one part on its own.

## Where to read more

Claude Code loads a subdirectory's `AGENTS.md` only when its Read tool opens a file there, not on
`cat`, `grep` or `sed`. Read the one for the area before you work in it:

- `src/AGENTS.md`: the Rust crate. `src/server/AGENTS.md`: the server's listeners.
- `tests/AGENTS.md`: the test harness, and the rules for real agy runs.
- `assets/AGENTS.md`: shared cross-host copy (`copy.json`), the wave and the face (`turn.json`,
  `face.json`), and the Markdown styles in the Obsidian theme.
- `dashboard/AGENTS.md`, `android/AGENTS.md`, `nix/AGENTS.md`.
- `docs/OPERATIONS.md`: deploying to the server (`brainix`) and inspecting a thread there. Never
  let brainix compile; ssh to it only as that file says.
- `docs/API_SPEC.md` with `docs/openapi.json`: the device API for client authors.

## Keeping this file small

It holds what cannot be read from the code. Add a line only after the same mistake happened twice
or a review caught something this file should have said. How a module works belongs in that
module's `//!` header, never here.

Do not add a `CLAUDE.md` or `CLAUDE.local.md`: with one in this directory or above it, Claude Code
by default stops reading every `AGENTS.md` here.
