# src/server/

- Authentication is per handler, not middleware. Read the header of `http.rs` before adding or
  changing a route, and update `openapi.rs` by hand afterwards.
- The dashboard must stay unable to reach the agent: no dashboard handler dispatches a `Request`.
- `http.rs`, `ca.rs`, `oauth.rs`, `pairing.rs` and `health.rs` contain no `tracing` call at all.
  Keep it that way: they handle tokens, keys, codes and cookies (`SEC-10`).
- Everything sent to a host node goes through `NodeRegistry::call_rpc` (lane check, deny floor,
  capability, timeout), and the node checks the same again (`src/node/exec.rs`). Keep both.
- The `SEC-n` ids used in comments and tests are defined in the header of `mod.rs`.
