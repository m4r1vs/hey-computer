# dashboard/

- Before committing a change here: `npm run check && npm test && npm run build` (svelte-check and
  tsc, vitest, Vite). `nix flake check` runs the same three offline.
- `npm run build` writes `dashboard/build` (gitignored). The committed `dashboard/dist` is a
  placeholder page and stays one: a plain `cargo build` embeds it, the flake replaces it with the
  real build.
- A new npm dependency changes the dashboard's `npmDepsHash` in `flake.nix`.
- This app manages integrations and devices only. It must not get a way to send requests to the
  agent: no RPC, no WebSocket, no terminal. It polls same-origin REST through `src/lib/api.ts`,
  which adds `X-HC-CSRF` to mutations.
