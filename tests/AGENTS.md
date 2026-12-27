# tests/

- The integration tests run the daemon in-process (for server mode a real server on ephemeral
  ports with a scratch CA) against a scripted agent, the hidden `debug mock-agent SCRIPT`. The
  script format is at the top of `src/mock.rs`; `present::Recorder` captures what would have been
  shown.
- Fixtures and mock scripts are written by hand, never recorded from a real session.
- Sandbox tests run on `FakeSandboxBackend`: real `bwrap` isolation is not tested here.
- `tests/dashboard_backend.rs` pins the dashboard's exact route set. Changing it is a decision
  about what a browser session may do, not a test fix.
- `openapi_spec_is_current` fails when a wire type changed: regenerate `docs/openapi.json`, never
  edit it.
- In `tests/cli.rs`, every refusal of an `ask` without `--print` must be a notification: a voice
  front end has nobody watching stderr.

## Real agy runs

They spend the owner's quota and run commands without confirmation.

- Harmless prompts only: one word, arithmetic, `hyprctl version`, a note in a scratch vault.
- A scratch `state_dir`, a socket of your own (`--socket` or `HEY_COMPUTER_SOCKET`), and a
  recording script as `present.notifier` and `present.viewer`.
- Never point a run at a real vault. The `obsidian` shim talks to a running Obsidian over
  `$XDG_RUNTIME_DIR/.obsidian-cli.sock`: keep it and the obsidian-cli skill out unless the runtime
  directory is a scratch one.
- The programs for music and lights are real in a binary from `target/` that you start by hand with
  a config of its own: give such a run a `PATH` without `random-album-of-the-day` and `openhue`.
- Anything that opens a window belongs in a nested or headless compositor, not the user's session.
