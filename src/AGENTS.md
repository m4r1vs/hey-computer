# src/

- Read a module's `//!` header before changing the module. Invariants and the reasons for them
  live there. When you find or create one, write it there (why, not what).
- Every `Request` enters through `daemon::dispatch_request` with the `CallerTrust` of the surface
  it arrived on. Do not give a new surface its own way in.
- Several headers record what agy was measured to do, with the agy version, and the code depends
  on it. Do not simplify around such a note without measuring again (`tests/AGENTS.md` has the
  rules for that).
- A new `tracing` call at `info` or above carries ids, sizes, timings and kinds, never text a
  person or the agent wrote.
- `schemars::JsonSchema` derives feed `docs/openapi.json` and nothing else: no attribute that
  changes what serde does for the schema's sake.
- `src/copy.rs` embeds `assets/copy.json` as the single source of truth for branding, fail
  headlines, and shared UI strings; update `assets/copy.json` rather than hardcoding shared copy.
- `hey-computer debug --help` lists commands that run one part on its own (configuration,
  instructions, presentation, one prompt, the mock agent). Prefer them to starting a daemon.
