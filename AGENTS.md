# AGENTS.md

`CLAUDE.md` is the canonical guide for this repository (architecture, commands, `brainix`
deployment, ACP/agy invariants, testing, and logging/security rules). Read the relevant
sections of `CLAUDE.md` before making non-trivial changes — `CLAUDE.md` exceeds the 24 KB
per-file rule cap, so this file only carries the turn-1 essentials.

## Essentials

- **Public repository**: never commit credentials, tokens, private keys, or recorded agy logs
  (they contain account/session IDs and private content). Hand-write all test fixtures.
- **Checks**: `nix flake check` is the gate (`cargo test`, `cargo clippy --all-targets
  --all-features -- -D warnings`, `cargo fmt --check`, `alejandra -q flake.nix nix/*.nix`,
  dashboard checks, and NixOS/Home-Manager module checks). Flakes only see git-tracked files
  (`git add -N` new files before building). Regenerate `docs/openapi.json` via
  `cargo run --quiet -- debug openapi > docs/openapi.json` whenever wire types change.
- **Central server (`brainix`)**: reached over IAP SSH (`gcloud`), so always wrap SSH in
  `(cd ~/NixConfig && nix develop -c ssh brainix ...)` (`cd ~/NixConfig` first so its
  `git-hooks.nix` `shellHook` does not install hooks into this repo). Never compile Rust on
  `brainix` (2 vCPUs); build the closure locally and `nix copy` it first (see `CLAUDE.md`).
- **Android companion app (`android/`)**: see `android/README.md` for emulator, S24 Ultra /
  ADB, persistent keystore signing, and architecture. `nix build .#android` runs the offline
  APK build + 9 JVM test suites (including `OpenApiContractTest` against `docs/openapi.json`);
  use `nix run .#android-emulator` and `nix run .#android-install`.

## Inspecting a thread (`#<id>`)

1. **CLI (works from any enrolled workstation):**
   - `hey-computer tasks show <id> --json` — returns `request`, `answer`, `session_id`,
     `status_notes`, `origin_host`, and timings.
   - `hey-computer history --no-threads --all --include-hidden --json -n 60`
   - `hey-computer server audit --limit 50`
   - Local host-node `exec` audit trail:
     `journalctl --user -u hey-computer-node.service --since "1 hour ago" --no-pager | grep "conversation_id=<id>"`
2. **Full DB & AGY tool-call transcript on `brainix` (read-only via `sudo -n`):**
   - SQLite DB: `/var/lib/hey-computer/state/history.db`
     (`sudo -n sqlite3 -readonly -json /var/lib/hey-computer/state/history.db "SELECT * FROM turns WHERE conversation_id=<id> ORDER BY id;"`)
   - Full AGY transcript (tool calls, arguments, results, thinking):
     `/var/lib/hey-computer/state/agy/antigravity-cli/brain/<session_id>/.system_generated/logs/transcript_full.jsonl`
     (stream back with `sudo -n cat ...` and inspect locally with `jq`; spooled large tool
     outputs live in `.../.system_generated/steps/<N>/output.txt`).
   - Server artifacts: `/var/lib/hey-computer/state/artifacts/`
   - Server logs: `sudo -n journalctl -u hey-computer.service --since "1 hour ago" --no-pager`
