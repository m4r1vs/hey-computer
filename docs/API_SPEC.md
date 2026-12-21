# Hey Computer Protocol & API Specification

Authoritative client and Host Node integration specification for the centralized `hey-computer` server (`WS_PROTOCOL_VERSION = 2`). Every route, header, JSON tag, field name, close code, and limit in this document reflects the live Rust implementation (`src/server/*`, `src/protocol.rs`, `src/node/*`, `src/transport.rs`, `src/store.rs`).

> **Public-repo placeholders:** Examples use `<api-domain>` (`https://api.hc.example.com`), `<dashboard-domain>` (`https://hc.example.com`), `workstation-a`, and `git.internal.example`.

---

## 1. Overview & Dual-Surface Trust Model (`A1-Direct`)

The server exposes two completely separate network surfaces plus an optional internal Unix socket for coding sandboxes, with zero shared authentication boundary between them:

| Surface | Example Origin / Socket | Authentication | Intended Callers |
| :--- | :--- | :--- | :--- |
| **mTLS API** (`<api-domain>`) | `https://api.hc.example.com` | **Mandatory TLS 1.3 mTLS** against server Private ECDSA P-256 CA (`SEC-1`) | Host Nodes (`hey-computer node`), remote CLI, desktop viewers, future native macOS/Android clients |
| **Dashboard & Enrollment** (`<dashboard-domain>`) | `https://hc.example.com` | **TLS 1.3** + WebAuthn/Passkeys + `__Host-hc_session` cookie + `Origin` + `X-HC-CSRF` + fresh step-up (`SEC-2`); single-use token on `/api/v1/enroll` | Web/Mobile PWA browsers, device enrollment bootstrap |
| **Sandbox Caller Socket** | `/run/hey-computer/caller.sock` (mode `0660`, parent `0750`, symlinks rejected) | `Authorization: Bearer hc_ct_<32B-base64url>` (`SEC-7`) | Isolated server-side coding sandboxes (`POST /v1/caller/ask`, `POST /v1/caller/status`) |
| **Local Compatibility Socket** | `$XDG_RUNTIME_DIR/hey-computer.sock` (mode `0600`) | Unix UID ownership (`0600`) | Local workstation CLI/viewer proxied through `hey-computer node` |

### 1.1 TLS & Reverse-Proxy Termination Modes

- **Direct `rustls` mode** (`api_tls_cert`/`api_tls_key` or `dashboard_tls_cert`/`dashboard_tls_key` configured):
  - Enforces **TLS 1.3 only** (`rustls::version::TLS13`), ALPN `http/1.1`.
  - `<api-domain>` attaches `WebPkiClientVerifier` rooted strictly at the server's internal CA (`ca.crt`) and passes the verified leaf DER via `PeerClientCertDer`.
- **Loopback Nginx edge mode** (TLS cert/key omitted):
  - `ServerConfig::validate()` refuses non-loopback binds (`127.0.0.1` / `::1` required) and requires `trust_proxy_mtls_headers = true` for `api_listen`.
  - `<api-domain>` requires `X-SSL-Client-Verify: SUCCESS` and a percent-encoded PEM certificate in `X-SSL-Client-Cert`, which the server re-verifies cryptographically against the Private CA (`!is_ca`, validity window, ECDSA signature), matches `cert_serial` in SQLite `devices`, rejects revoked devices (`403`), and constant-time verifies `cert_fingerprint` (SHA-256 of leaf DER, `401` on mismatch).
- **Rate-limit client IP extraction:** Proxy forwarding headers are honored **only** when `trust_proxy_mtls_headers = true` **and** the direct TCP peer is loopback. If `X-Forwarded-For` is present, strictly the **last** header's **rightmost** comma-separated valid `IpAddr` is used (never walking left); otherwise a single unambiguous `X-Real-IP` is used; otherwise the TCP peer IP is used.

### 1.2 Dedicated Sandbox Caller Unix Socket (`caller.sock`)

Enabled when `[coding.sandbox].enabled = true` (`[coding.sandbox].caller_socket`, default `/run/hey-computer/caller.sock`). Serves HTTP/1.1 over Unix domain socket with two routes:

- `POST /v1/caller/ask` — Accepts `Request::Ask` (`stream: true` rejected with `400`). Server forces `wait = true`, `depth = 1`, `caller_cwd = "/workspace"`, `project = grant.project_slug`, `orchestrated_session_id = grant.session_id`, `origin = None`, and strips `profile`, `suppress_token`, `interrupt`, `thread_hop`, `distill`, `schedule_id`, `automated`. Rejects host-path attachments (`attachment.path` non-empty) and any `reply_to` turn ID not owned by `grant.session_id` with `403`. Runs strictly under `LanePolicy::sandbox_caller` (read-only, zero MCP, filesystem reads bounded to Obsidian vault + bound project paths).
- `POST /v1/caller/status` — Accepts empty/`{}` body, `{"id": "<session_id>"}`, or `Request::CodingStatus`. Strictly limited to `grant.session_id` (`403` for any other session or request variant).

Tokens (`hc_ct_<32B-base64url>`) are stored strictly as lowercase hex SHA-256 digests in `CallerTokenRegistry`, compared in constant time, never logged (`SEC-10`), and revoked immediately when the sandbox or coding session exits.

### 1.3 Global Bounds, Limits & Security Headers

| Constant / Limit | Value | Scope |
| :--- | :--- | :--- |
| `MAX_REQUEST_LINE` | `24 MiB` (`25,165,824 B`) | HTTP `DefaultBodyLimit`, multiplexed WS `max_message_size`, Unix NDJSON line limit |
| `MAX_PROMPT_TEXT_BYTES` | `256 KiB` (`262,144 B`) | JSON-encoded byte length of `Request::Ask.text` |
| `MAX_ATTACHMENTS` | `8` | Maximum attachments per `Request::Ask` |
| `MAX_FILE_BYTES` | `512 KiB` (`524,288 B`) | Single UTF-8 text file attachment (NUL bytes rejected) |
| `MAX_IMAGE_BYTES` | `10 MiB` (`10,485,760 B`) | Single raster image attachment (`PNG`, `JPEG`, `WebP`, `GIF` sniffed by magic bytes) |
| `MAX_TOTAL_RAW_BYTES` | `16 MiB` (`16,777,216 B`) | Combined raw bytes across all attachments in one request |
| `MAX_CONCURRENT_WS_REQUESTS` | `32` | Simultaneous in-flight `req_id` streams per WS connection (`req_id` `1..=128` bytes) |
| `MAX_PTY_FRAME_BYTES` | `64 KiB` (`65,536 B`) | Max binary or text frame payload on `/coding/{id}/pty` (oversized -> error + close `1009`) |
| `MAX_CODING_OUTPUT_BYTES` | `512 KiB` (`524,288 B`) | Truncation ceiling for coding output artifacts and Host Node output cache |
| `auth_rate_limit_per_min` | Default `20` (`1..=1000`) | 60-second sliding per-IP window (`MAX_RATE_LIMIT_IPS = 4096`) on `/api/v1/enroll`, `/api/v1/auth/{register,login,step-up}/{start,finish}`, `/api/v1/push/test` |
| `MAX_PENDING_CHALLENGES` | `256` (TTL `5 min`) | In-memory WebAuthn ceremony state |
| `MAX_PENDING_OAUTH` | `32` (TTL `5 min`) | In-memory OAuth2 PKCE state |
| `MAX_WEB_PUSH_SUBSCRIPTIONS` | `32` (`429` above cap) | Persisted push endpoints (`MAX_WEB_PUSH_FAILURES = 10` auto-prune) |
| `MAX_OFFLINE_QUEUE_LEN` | `64` | Bounded FIFO offline notification queue (drops oldest on overflow) |

**HTTP Security Headers** (applied to every API and dashboard response):

- `X-Content-Type-Options: nosniff`
- `X-Frame-Options: DENY`
- `Referrer-Policy: no-referrer`
- `Cache-Control: no-store` (except hashed dashboard `/assets/*` bundles: `public, max-age=31536000, immutable`; `index.html`, `sw.js`, `manifest.webmanifest`, and all API/OAuth routes remain `no-store`)
- Caller Unix socket responses set `X-Content-Type-Options: nosniff` and `Cache-Control: no-store`.

**Content-Security-Policy (exact live directives):**

- **Dashboard PWA static assets** (`assets.rs`, fallback handler for non-`/api/*` and non-`/v1/*` `GET`/`HEAD` paths; rejects path traversal `..`/`%2e`/`%2f`/`%5c`/`\`/NUL with `400`, serves `index.html` for extensionless SPA routes, and always returns `404` JSON for unknown `/api/*` or `/v1/*` paths):
  ```text
  default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data: blob:; connect-src 'self' wss://<rp-host>[:<port>]; font-src 'self'; worker-src 'self'; manifest-src 'self'; frame-ancestors 'none'; base-uri 'none'; form-action 'self'
  ```
  *(Adds `ws://<rp-host>[:<port>]` only when `rp_origin` uses `http://` for local loopback testing; falls back to `connect-src 'self'` if host validation fails.)*
- **OAuth callback interstitial** (`oauth.rs`, fresh 16-byte CSPRNG base64url nonce per response):
  ```text
  default-src 'none'; script-src 'nonce-<nonce>'; style-src 'nonce-<nonce>'; connect-src 'self'; frame-ancestors 'none'; base-uri 'none'
  ```

### 1.4 Standard Error Envelope & Status / Close Codes

All non-2xx HTTP JSON error responses share one envelope matching `Reply::Error`:

```json
{"type": "error", "message": "human-readable diagnostic (never contains secrets)"}
```

| HTTP Status | Meaning |
| :--- | :--- |
| `200 OK` | Request succeeded (RPC errors from daemon dispatch may still return `200` with `Reply::Error`, except `caller.sock` allowlist denials which map to `403`) |
| `400 Bad Request` | Malformed JSON, unknown fields (`deny_unknown_fields`), streaming request sent to `/rpc`, invalid CSR/session ID/endpoint/state |
| `401 Unauthorized` | Missing/invalid/unknown mTLS cert, missing/expired/revoked Passkey session cookie, invalid enrollment/caller token |
| `403 Forbidden` | Revoked mTLS device, invalid `Origin` or `X-HC-CSRF`, missing/expired fresh step-up, cross-session challenge/OAuth mismatch, `caller.sock` allowlist denial |
| `404 Not Found` | Unknown API path (never falls back to `index.html`), unknown device/provider/coding session/active pair job, no passkeys registered |
| `405 Method Not Allowed` | Non-`GET`/`HEAD` request on static dashboard asset route |
| `409 Conflict` | Active PTY single-writer lock held or session transitioning, concurrent `agy` login or QR pairing job already running |
| `429 Too Many Requests` | Per-IP auth/enroll/push-test rate limit exceeded, or Web Push subscription cap (`32`) reached |
| `502 Bad Gateway` | Upstream OAuth exchange, push delivery, `agy login`, or tablet pairing command failure |
| `503 Service Unavailable` | Web Push disabled, PTY backend unconfigured, or pairing helper binary unavailable |
| `504 Gateway Timeout` | `agy login`, tablet pairing command, or push endpoint DNS lookup timed out |

| WebSocket Close Code | Meaning |
| :--- | :--- |
| `1000` | Normal shutdown, PTY process exited (`{"op":"exit","code":...}` sent first), or coding session stopped |
| `1009` | Oversized PTY frame (`> 64 KiB`, preceded by `{"op":"error",...}`) |
| `1011` | Post-upgrade PTY attach/spawn failure (preceded by `{"op":"error",...}`) |
| `4401` | Dashboard WebAuthn session revoked (logout) or expired — applies to `/api/v1/ws` and `/api/v1/coding/{id}/pty` |
| `4403` | mTLS device revoked — instant disconnect on `/v1/ws` and `/v1/coding/{id}/pty` (PTY child terminated immediately) |

---

## 2. Enrollment, PKI & Certificate Rotation

### 2.1 Private CA & Device Types

The server initializes an internal ECDSA P-256 Root CA (`<state_dir>/pki`, dir `0700`, `ca.key` `0600`, `ca.crt` `0644`, `CN = "Hey Computer Internal CA"`, `BasicConstraints::Constrained(0)`, validity 3650 days).

- **`DeviceRole`** (`snake_case`): `"host_node"` | `"mobile"` | `"cli"` | `"web"` (`web` is reserved for Passkey bootstrap tokens and cannot enroll mTLS devices).
- **`DeviceRecord`** JSON schema (returned by `GET /v1/whoami`, `GET /api/v1/devices`, and `Reply::DeviceList`):
  ```json
  {
    "id": "dev-0123456789abcdef0123456789abcdef",
    "name": "workstation-a",
    "role": "host_node",
    "platform": "linux",
    "cert_serial": "1a2b3c...",
    "cert_fingerprint": "<64-char-sha256-hex>",
    "capabilities": ["gather_context", "present", "dismiss", "exec", "coding"],
    "online": true,
    "locked": false,
    "location_tag": "office",
    "last_seen_at": 1700000000000,
    "created_at": 1700000000000,
    "revoked_at": null
  }
  ```
  *(Empty `platform`, `capabilities`, `location_tag` and `null` optional fields are omitted on serialization.)*

### 2.2 Enrollment & Rotation Endpoints

| Method & Path | Surface | Auth | Request JSON (`deny_unknown_fields`) | Response JSON (`200`) |
| :--- | :--- | :--- | :--- | :--- |
| `POST /api/v1/enroll` | `<dashboard-domain>` | Rate-limited + single-use token | `{"token":"...","csr_pem":"...","platform":"linux"}` (`platform` optional, max 32 chars) | `{"device_id":"dev-...","cert_pem":"...","ca_cert_pem":"...","ca_fingerprint":"...","expires_at_ms":1700000000000}` |
| `GET /v1/whoami` | `<api-domain>` | Mandatory mTLS | — | `DeviceRecord` |
| `POST /v1/cert/renew` | `<api-domain>` | Mandatory mTLS | `{"csr_pem":"..."}` | `{"device_id":"dev-...","cert_pem":"...","ca_cert_pem":"...","ca_fingerprint":"...","expires_at_ms":1700000000000}` |

**CA Field-Overwrite Invariants (`PrivateCa::sign_client_csr`):**
Clients generate an ECDSA P-256 keypair and CSR locally; the private key never leaves the device. The server verifies the CSR proof-of-possession signature, enforces `cert_validity_days` in `1..=365` (default `90`), and **forcibly overwrites** all security-sensitive X.509 attributes regardless of CSR content:
- `CN = device_id`, `OU = role` (`host_node` / `mobile` / `cli`)
- `subject_alt_names = []` (any CSR SANs stripped)
- `BasicConstraints = NoCa` (`is_ca = false`)
- `KeyUsage = [DigitalSignature]`, `ExtendedKeyUsage = [ClientAuth]`
- Fresh 128-bit positive CSPRNG serial number; `not_before = now - 5m`, `not_after = now + cert_validity_days`

**Atomic Single-Use Enrollment Claim:** Tokens are stored strictly as SHA-256 hashes in `enrollment_tokens` (TTL `60..=3600s`, default `600s`) and claimed via SQLite `BEGIN IMMEDIATE` (`used_at IS NULL AND expires_at > now_ms`). Tokens with `role = "web"` return `400`.

**Revocation Semantics:** Revoking a device (`POST /api/v1/devices/{id}/revoke` or `Request::DeviceRevoke`) sets `revoked_at` and `online = 0`, drops it from `NodeRegistry` (failing pending `NodeRpc` calls with `offline`), and broadcasts its `device_id` on `revoked_device_tx`. Active `/v1/ws` and `/v1/coding/{id}/pty` sockets close immediately with code **`4403`**; all subsequent HTTP/WS calls on `<api-domain>` return **`403 Forbidden`**.

**Proactive Host Node Renewal:** `hey-computer node` checks `expires_at_ms - now_ms < cert_renew_before_days * 86_400_000` (default `14` days, range `1..=60`) before connecting and on each heartbeat. It generates a new ECDSA P-256 keypair + CSR, calls `POST /v1/cert/renew` over its active mTLS connection, atomically writes `client.key` (`0600`), `client.crt` (`0644`), `ca.crt` (`0644`), and `device.json` (`0600`) inside `<cert_dir>` (`0700`), rebuilds its `rustls` client, and cleanly reconnects `/v1/ws`. Retry cooldown is `5s`, escalating to `3600s` if the renewed cert fails to advance expiry or still falls within the renewal window.

---

## 3. Passkey Auth, CSRF, Step-Up, Admin & Connections/OAuth Hub (`<dashboard-domain>`)

### 3.1 Session Cookie, Origin & CSRF Rules

- **Session Cookie:**
  ```http
  Set-Cookie: __Host-hc_session=<32B-base64url>; HttpOnly; SameSite=Strict; Path=/; Max-Age=<session_ttl_secs>; Secure
  ```
  - Default `session_ttl_secs = 86400` (range `300..=604800`). Only `sha256_hex(raw_token)` is stored in `web_sessions`.
  - When `cookie_secure = false` (loopback dev only), the name becomes `hc_session` without `Secure`.
  - Logout emits `Max-Age=0` with matching attributes.
- **Origin Check:** Every state-changing HTTP request and WebSocket upgrade (`/api/v1/ws`, `/api/v1/coding/{id}/pty`) validates `Origin` (trailing `/` trimmed) in constant time against `server.rp_origin`.
- **CSRF Header (`X-HC-CSRF`):**
  ```text
  X-HC-CSRF = lowercase_hex(SHA-256("hey-computer:csrf:v1:" || raw_session_token))
  ```
  Derived server-side, returned by `GET /api/v1/auth/status` and `POST /api/v1/auth/login/finish`, held strictly in client memory (never `localStorage`), and verified in constant time on all state-changing dashboard HTTP routes.
- **Fresh Step-Up (`step_up_until > now_ms`):** Default `step_up_ttl_secs = 300` (range `60..=1800`). Granted at login and refreshed via `/api/v1/auth/step-up/{start,finish}`.
- **Dynamic WS Session & Step-Up Re-Validation:** `/api/v1/ws` subscribes to `revoked_web_session_tx` *before* checking SQLite, arms an expiry timer, and closes immediately with **`4401`** upon logout or session expiry. On **every** incoming `WsClientFrame::Request`, the server re-reads `web_sessions` in SQLite so step-up grants and expirations take effect dynamically without reconnecting.

### 3.2 Authentication Routes

| Method & Path | Gates | Request Body | Response (`200`) |
| :--- | :--- | :--- | :--- |
| `GET /api/v1/auth/status` | None | — | `{"passkey_registered":bool,"authenticated":bool,"step_up_active":bool,"step_up_until_ms"?:i64,"csrf_token"?:string,"rp_id":string}` |
| `POST /api/v1/auth/register/start` | Rate-limit; either `bootstrap_token` (`role="web"`) **or** Session + Origin + CSRF + Step-Up | `{"bootstrap_token"?:string,"label"?:string}` | `{"challenge_id":string,"options":CreationChallengeResponse}` |
| `POST /api/v1/auth/register/finish` | Rate-limit; if non-bootstrap: Session + Origin + CSRF + Step-Up + matching `session_hash` | `{"challenge_id":string,"credential":RegisterPublicKeyCredential}` | `{"ok":true,"credential_id":"<sha256-hex>","label":string}` |
| `POST /api/v1/auth/login/start` | Rate-limit | — | `{"challenge_id":string,"options":RequestChallengeResponse}` (`404` if none registered) |
| `POST /api/v1/auth/login/finish` | Rate-limit | `{"challenge_id":string,"credential":PublicKeyCredential}` | Sets session cookie + `{"authenticated":true,"step_up_active":true,"csrf_token":string,"expires_at_ms":i64,"step_up_until_ms":i64}` |
| `POST /api/v1/auth/step-up/start` | Rate-limit + Session + Origin + CSRF | — | `{"challenge_id":string,"options":RequestChallengeResponse}` |
| `POST /api/v1/auth/step-up/finish` | Rate-limit + Session + Origin + CSRF + matching `session_hash` | `{"challenge_id":string,"credential":PublicKeyCredential}` | `{"step_up_active":true,"step_up_until_ms":i64}` |
| `POST /api/v1/auth/logout` | Session + Origin + CSRF | — | Clears cookie, broadcasts `4401` WS kill + `{"ok":true}` |

### 3.3 Devices & Audit Routes

| Method & Path | Gates | Request / Query | Response (`200`) |
| :--- | :--- | :--- | :--- |
| `GET /api/v1/devices` | Session | — | `DeviceRecord[]` (sorted by `name ASC`) |
| `POST /api/v1/devices/enroll-token` | Session + Origin + CSRF + Step-Up | `{"name":"<1..=64B>","role":"host_node"\|"mobile"\|"cli"\|"web","capabilities"?:string[],"ttl_secs"?:60..=3600}` | `{"token":string,"device_name":string,"role":DeviceRole,"expires_at_ms":i64,"ca_fingerprint":string}` |
| `POST /api/v1/devices/{id}/revoke` | Session + Origin + CSRF + Step-Up | — | `{"id":string,"revoked":bool}` |
| `GET /api/v1/audit` | Session | `?limit=100` (`1..=500`) | `AuditEvent[]` newest-first: `{"id":u64,"created_at":i64,"actor":string,"device_id"?:string,"turn_id"?:u64,"event_type":string,"summary":string,"outcome":"ok"\|"denied"\|"error","meta":{}}` |

### 3.4 Integrations Health, Pairing & Two-Step `SameSite=Strict` OAuth Hub

**`GET /api/v1/integrations/health`** (Session): probes all **11** integrations concurrently (2s cap per probe, 10s TTL `HealthCache` invalidated immediately after token/OAuth/pairing writes) and returns `{"integrations": IntegrationStatus[]}` with zero secret values (`SEC-10`):

- **`id` (`IntegrationId`):** `agy`, `claude`, `google_workspace`, `linear`, `spotify`, `whatsapp`, `signal`, `tablet`, `vpn_gitlab`, `obsidian`, `mcp_slack`.
- **`state` (`IntegrationState`):** `ok` | `warn` | `auth_required` | `offline` | `unconfigured`.
- **`action_kind` (`IntegrationActionKind`):** `none` | `agy_login` | `claude_token` | `oauth` | `qr_pair` | `tablet_code` | `external_link`.
- **Entry schema:** `{"id":..., "name":string, "state":..., "summary":string, "expires_at_ms"?:i64, "action_kind":..., "action_url"?:string, "last_checked_ms":i64}`.

**Credential, Login & Read-Only Messenger Pairing Routes:**

| Method & Path | Gates | Body / Stream Format | Response |
| :--- | :--- | :--- | :--- |
| `POST /api/v1/integrations/agy/login/start` | Session + Origin + CSRF + Step-Up | — (`409` if active; spawns `agy login --no-browser` in own pgrp, 15s URL wait, 120s timeout) | `{"job_id":string,"authorize_url":string}` |
| `POST /api/v1/integrations/agy/login/finish` | Session + Origin + CSRF + Step-Up | `{"code":"<1..=4096 printable chars>"}` (piped once to stdin, buffer wiped, 30s finish timeout) | `{"ok":true}` |
| `POST /api/v1/integrations/agy/login/cancel` | Session + Origin + CSRF + Step-Up | — (kills pgrp, awaits cleanup up to 3s) | `{"ok":true,"cancelled":bool}` |
| `POST /api/v1/integrations/claude/token` | Session + Origin + CSRF + Step-Up | `{"token":"<1..=4096 non-ws printable chars>"}` (atomic `0600` write, wiped, invalidates health) | `{"ok":true}` |
| `POST /api/v1/integrations/{platform}/pair/start` | Session + Origin + CSRF + Step-Up | `platform` ∈ `whatsapp \| signal`; acquires `.pairing.lock`, spawns read-only `baileys-reader --pair-only --json-qr` or `signal-cli link` (`SEC-9`, 120s hard timeout, `409` on conflict) | `{"ok":true,"platform":string,"job_id":string}` |
| `GET /api/v1/integrations/{platform}/pair/stream` | Session + Step-Up | SSE (`text/event-stream`, 15s keep-alive, `404` if inactive). Replays latest snapshot, then streams `PairEvent` (`event:` = `started\|qr\|paired\|error\|cancelled\|timeout`): `{"type":"started","platform":"..."}`, `{"type":"qr","data":"..."}`, `{"type":"paired","detail":"..."}`, `{"type":"error","message":"..."}`, `{"type":"cancelled"}`, `{"type":"timeout"}` | SSE stream closes on terminal event |
| `POST /api/v1/integrations/{platform}/pair/cancel` | Session + Origin + CSRF + Step-Up | — (kills pgrp, removes `.pairing.lock`, awaits cleanup up to 3s) | `{"platform":string,"cancelled":bool}` |
| `POST /api/v1/integrations/tablet/pair-code` | Session + Origin + CSRF + Step-Up | — (invokes `tablet_pairing_cmd`, 10s timeout; code never logged) | `{"code":string}` |

**Two-Step `SameSite=Strict` OAuth2 PKCE S256 Flow (`provider` ∈ `google_workspace` / `google-workspace`, `linear`, `spotify`):**

1. **`POST /api/v1/oauth/{provider}/start`** (Session + Origin + CSRF + Step-Up): generates single-use CSPRNG `state` and PKCE S256 `code_verifier` bound to `session_hash` (5-min TTL, max 32 pending). Returns `{"authorize_url":string,"state":string}` (`google_workspace` appends `access_type=offline&prompt=consent`). `redirect_uri` is `<rp_origin>/api/v1/oauth/<provider>/callback`.
2. **`GET /api/v1/oauth/{provider}/callback?code=...&state=...`** (cross-site browser redirect — **zero** token exchange or state mutation on `GET`): serves a minimal CSP-nonced HTML interstitial that strips query params via `history.replaceState`, performs a same-origin `GET /api/v1/auth/status` (which carries the `SameSite=Strict` `__Host-hc_session` cookie) to obtain `csrf_token`, then submits `POST /api/v1/oauth/{provider}/finish`.
3. **`POST /api/v1/oauth/{provider}/finish`** (Session + Origin + CSRF): body `{"code":string,"state":string}` (max 4096 chars, no control chars). Atomically consumes `state` verifying `provider`, constant-time `session_hash` (`403` on mismatch), and TTL (`400` if invalid/expired/reused). Exchanges authorization code server-side (`15s` timeout, zero redirects, `64 KiB` response cap), wipes `client_secret` and `code_verifier` from memory, atomically persists `0600` token JSON, invalidates `HealthCache`, emits `DashboardEvent::HealthChanged`, and returns `{"ok":true,"provider":string,"expires_at_ms"?:i64}`.

---

## 4. RPC & Multiplexed WebSocket Protocol

### 4.1 Transport Endpoints

| Surface | Unary RPC (`Reply`) | Streaming NDJSON (`application/x-ndjson`) | Multiplexed WebSocket (JSON text frames) |
| :--- | :--- | :--- | :--- |
| `<api-domain>` (mTLS) | `POST /v1/rpc` | `POST /v1/rpc/ndjson` | `GET /v1/ws` |
| `<dashboard-domain>` (Passkey) | `POST /api/v1/rpc` (+ Origin + CSRF) | `POST /api/v1/rpc/ndjson` (+ Origin + CSRF) | `GET /api/v1/ws` (+ Origin) |

- Unary `/rpc` returns the final `Reply` JSON object and rejects streaming variants (`ask` with `stream: true`, `attach`, `read_aloud`, `notify_hold`) with `400 Bad Request`.
- `/rpc/ndjson` streams one JSON-encoded `Reply` per `\n`-terminated line until the request completes.
- WebSockets use JSON **text** frames strictly (`WS_PROTOCOL_VERSION = 2`); binary frames are rejected with `WsServerFrame::Error`.

### 4.2 WebSocket Frame Schemas

**Server → Client (`WsServerFrame`, tagged by `"op"`):**

| `op` | Fields | Notes |
| :--- | :--- | :--- |
| `hello` | `protocol_version: 2`, `device_id?: string`, `role?: DeviceRole` | Always the first frame sent after upgrade (`role: "web"` and no `device_id` on dashboard WS) |
| `reply` | `req_id: string`, `reply: Reply` | One reply event belonging to `req_id` |
| `done` | `req_id: string` | Terminal marker for `req_id` (sent after normal completion or `cancel_request`) |
| `pong` | `ts_ms?: i64` | Echoes `ts_ms` from client `ping` |
| `error` | `req_id?: string`, `message: string` | Protocol/validation error (frame size, bad JSON, duplicate `req_id`, concurrency cap, role error) |
| `node_rpc_request` | `rpc_id: string`, `rpc: NodeRpc` | Server-to-Host-Node capability RPC |
| `push_event` | `event: PushEvent` | Server-to-Host-Node presentation/dismiss push |
| `dashboard_event` | `event: DashboardEvent` | Dashboard WS only; invalidation signal: `threads_changed`, `health_changed`, `devices_changed`, `drafts_changed`, `audit_appended`, `coding_changed`, `schedules_changed`, `memory_changed` |

**Client → Server (`WsClientFrame`, tagged by `"op"`):**

| `op` | Fields | Role / Notes |
| :--- | :--- | :--- |
| `request` | `req_id: string` (`1..=128B`), `request: Request` | Up to 32 concurrent in-flight `req_id`s; duplicate active `req_id` returns `error` |
| `cancel_request` | `req_id: string` | Closes the request's reply channel (detaches interactive streams or cancels waiting turns) and emits `done` |
| `ping` | `ts_ms?: i64` | Server responds with `pong` |
| `node_presence` | `presence: NodePresence` | `host_node` role only |
| `node_rpc_response` | `rpc_id: string`, `result: NodeRpcResult` | `host_node` role only; validated against owning `(device_id, conn_id)` |
| `dismiss_event` | `conversation_id: u64`, `turn_id?: u64`, `reason?: string` | `host_node` role only; broadcasts `PushEvent::Dismiss` to all other connected nodes |
| `coding_event` | `session_id: string`, `event: NodeCodingEvent` | `host_node` role only; `NodeCodingEvent` (`"kind"` tag): `conv_id_learned {conv_id}`, `needs_attention {question}`, `turn_running`, `turn_completed {conv_id?, title?, summary, final_text, truncated}`, `turn_failed {conv_id?, title?, error}`, `stopped {conv_id?}` |

**`PushEvent` (`"kind"` tag, `deny_unknown_fields`):**
- `{"kind":"present","event_id":"...","conversation_id"?:u64,"turn_id"?:u64,"item":NodePresentation}`
- `{"kind":"dismiss","conversation_id":u64,"turn_id"?:u64,"reason":string}`
- `{"kind":"draft_dismiss","id":u64,"token":string}`
- `{"kind":"notify_ack","event_id":string}`

### 4.3 Core `Request` / `Reply` Families

Every `Request` uses `"type"` (`snake_case`) with **`deny_unknown_fields`**. Every `Reply` uses `"type"` (`snake_case`).

**1. Interactive Ask, Threads & Speech**
- **`ask`**: `{text, wait?=false, new?=false, profile?, suppress_token?, attachments?: Attachment[], source?:"cli"|"voice"|"typed", reply_to?:u64, interrupt?=false, thread_hop?:u8, stream?=false, distill?=false, schedule_id?:u64, automated?=false, project?, caller?:"claude"|"agy", caller_cwd?, depth?:u8, orchestrated_session_id?, origin?: OriginContext}`.
  - `OriginContext` (`deny_unknown_fields`): `{device_id?, host?, platform?, location?, ambient_context?}`. Server authoritatively overwrites `origin.device_id` from the authenticated mTLS cert (or clears it to `null` for `WebSession`).
  - `Attachment` (`deny_unknown_fields`): `{kind: "file"|"image", path?, name?, data_base64?, text?}`. Remote clients must send inline `text` (for `file`) or `data_base64` (for `image`/`file`) with `path` omitted.
  - **Stream lifecycle:** `accepted {id}` → zero or more `chunk {id, text}`, `progress {id, status}`, `widget {id, widget: {id, kind, title, data}}`, `status_note {id, note: {at_ms, kind:"status"|"narration"|"question", text, answer?}}`, `question {id, conversation_id, question: {question, kind:"yes_no"|"open", asked_at_ms}}`, `question_cleared {id, conversation_id, answer}`, `inbox_queued {conversation_id, message: {at_ms, from, text}}`, `reset {id}` → terminal `answer {id, text, denied?, suppressed?, widgets?, conversation_id?, profile?, tool_icons?, project_slug?, status_notes?}` or `failed {id, reason, message}`.
  - **`FailReason`:** `cancelled`, `timeout`, `limit_reached`, `agent_down`, `keyring_locked`, `agent_error`, `denied`, `empty`, `unconfigured`, `network_error`.
  - **Disconnect semantics:** For interactive (`caller == null`) `stream: true`, disconnecting detaches passively and transitions completion to background `B2-1` routing/presentation; for `wait: true, stream: false` or `caller != null`, disconnecting cancels the turn.
- **`attach {conversation_id}`** → `thread_snapshot {conversation_id, turn_id, status: "needs_attention"|"running"|"waiting_coding"|"queued", request, profile?, project_slug?, text_so_far, progress?, status_notes?, widgets?, pending_question?, queued_messages?}` followed by live stream frames (passive observer; disconnect never cancels).
- **`answer_question {conversation_id, answer}`** → `ok {message}`.
- **`cancel {id?: u64, keep_coding?: bool}`** → `cancelled {id: u64 | null}`.
- **`status`** → `status {agent: "down"|"locked"|"starting"|"ready", automated_agent?, active_threads?, queued_threads, needs_attention_count, handled, speak?, speaking?, speaking_turn_id?, running_schedules?, mcp_oauth_warnings?}`.
- **`speak {action: "on"|"off"|"toggle"|"stop"|"status"}`** → `speak_status {enabled, speaking?}`.
- **`read_aloud {text}`** → `speak_started {id}`, then `speak_finished {id}` (disconnect stops speech).

**2. History & Recall**
- `history_feed {limit?, lane?, no_threads?, include_failed?, include_suppressed?, include_hidden?, project_slug?, since_ms?, query?}` → `history_feed {now_ms, items, active_threads}` (`lane` ∈ `thread|automated|caller|restricted`).
- `turn_get {id}` → `turn {turn: TurnRecord | null}`.
- `conversation_get {id, include_hidden?, limit?}` → `conversation {turns: TurnRecord[]}`.
- `last_get {lane?}` → `last_answer {answer: LastAnswer | null}`.
- `recall_search {query?, since_ms?, until_ms?, user_only?, project_slug?, lane?, sort?:"relevance"|"recent", match_any?, full?, max_chars?, raw_fts?, limit?}` → `recall_hits {hits: RecallHit[]}`.

**3. Schedules & Drafts**
- `schedule_list {include_disabled?}` → `schedule_list {schedules}`; `schedule_get {target, recent_turns_limit?}` → `schedule_detail {schedule, recent_turns}`; `schedule_add {name, schedule_spec, prompt?, profile?, script?, no_agent?, suppress_token?, failure_deliver?:"notify"|"log"|"silent", max_runs?, expires_at?}` *(requires fresh step-up on `WebSession`)* → `schedule {schedule}`; `schedule_set_enabled {target, enabled}` → `schedule {schedule}`; `schedule_remove {target}` / `schedule_reload` / `schedule_run {target}` → `ok`.
- `draft_list {include_all?, limit?}` → `draft_list {drafts}`; `draft_get {target}` → `draft {draft}`; `draft_resume {token, action:"copy"|"paste"|"edit"|"dismiss"}` → `draft_resumed {id, turn_id?, action, status, message}`.

**4. Memory & Projects**
- `memory_inspect` → `memory_snapshot {snapshot}`; `memory_write {content}` / `memory_append {section?, text}` → `memory_written {bytes_written, total_chars, max_chars}`; `memory_reload` → `ok`.
- `projects_list {include_all?}` → `projects_list {projects}`; `project_get {slug}` → `project_detail {detail}`; `project_memory_write {slug, content}` → `memory_written`; `projects_reload` / `tag_conversation_project {conversation_id?, project_slug?}` → `ok`.

**5. Coding Orchestration** (`CodingTarget`: `"auto"`, `"local"`, `"local:<host_or_device_id>"`, `"sandbox"`)
- Mutating RPCs (`coding_start`, `coding_send`, `coding_answer`, `coding_takeover`, `coding_handback`, `coding_stop`): require fresh step-up on `WebSession`, deny `SandboxCaller`, and restrict `HostNode` callers strictly to `sandbox` or their own `local:<device_id>`.
- `coding_start {cli?, cwd?, prompt, project_slug?, title?, model?, target?, repo?, parent_turn_id?, from_agent_turn?}` → `coding_result {payload}`
- `coding_list {limit?, query?, include_terminal?, target?}` → `coding_list {sessions: DiscoveredCodingSession[], warnings?}`
- `coding_output {id, tail?}` → `coding_output {text, last_output_path?, truncated}`
- `coding_send {id, prompt}` / `coding_answer {id, action?:"accept"|"decline"|"cancel", answers?, text?}` / `coding_status {id?}` / `coding_wait {ids, timeout_ms?, caller_turn_id?}` / `coding_takeover {id}` / `coding_handback {id, prompt?}` / `coding_stop {id}` → `coding_result {payload}`

**6. Admin & Internal Host/Thread RPCs**
- Admin: `device_list` → `device_list`, `server_ca_info` → `server_ca_info`, `audit_list {limit?}` → `audit_list`. Privileged (strictly `LocalUnix` or fresh step-up `WebSession`; denied to mTLS devices): `device_create_enroll_token {name, role, capabilities?, ttl_secs?}` → `enroll_token`, `device_revoke {id}` → `device_revoked`, `passkey_bootstrap_create {label, ttl_secs?}` → `passkey_bootstrap`.
- Hosts (`mcp-hosts`): `host_list {caller_turn_id?, from_mcp?}` (denied to mTLS devices; `active_window_hint` stripped for non-MCP local CLI) → `host_list {hosts: HostSummary[]}`. Action RPCs (`host_probe_context`, `host_exec`, `host_present`, `host_clipboard_copy`, `host_open_url`) are strictly `LocalUnix`-only (agent MCP tools) and return `host_context`, `host_exec_result`, or `ok`.
- Internal `mcp-threads` (`thread_notify`, `thread_list`, `thread_read`, `thread_attach`, `thread_send_message`, `thread_check_inbox`, `thread_cancel`, `thread_wait_coding`) and legacy `notify_hold` operate on local daemon coordination paths.

### 4.4 Host Node Local Compatibility Unix Socket

`hey-computer node` binds `$XDG_RUNTIME_DIR/hey-computer.sock` (or `[node].socket`) with mode **`0600`**. Each client sends one newline-delimited JSON `Request` (10s read timeout, `<= MAX_REQUEST_LINE`) and reads newline-delimited `Reply` lines. For `Request::Ask`, the Host Node automatically populates missing `origin` fields (`host`, `platform`, `location`, local `ambient_context`) and converts path-based `Attachment` items into inline payloads before forwarding via `WsClientFrame::Request`. Client EOF immediately sends `WsClientFrame::CancelRequest`.

---

## 5. Host Node Capabilities, `NodeRpc` & `B2-1` Smart Routing

### 5.1 `NodePresence` & Fail-Closed `NodeCapabilities`

Host Nodes send `WsClientFrame::NodePresence` immediately after `Hello` and every `node.heartbeat_secs` (default `15s`, range `5..=300`):

```json
{
  "locked": false,
  "location_tag": "office",
  "idle_secs": 12,
  "active_window_hint": "Ghostty: repo",
  "capabilities": {
    "gather_context": true,
    "present": true,
    "dismiss": true,
    "clipboard_copy": true,
    "open_url": true,
    "open_viewer": true,
    "exec": true,
    "tts": true,
    "coding": true
  }
}
```

- All 9 `NodeCapabilities` booleans default to **`false`** on the wire (`deny_unknown_fields`) — missing flags fail closed.
- **Server-side allowlist intersection:** If the device's enrollment `capabilities` list is non-empty, effective capabilities are `presence.capabilities.intersect(enrollment_allowed)`. On the node, `node.allow_exec = false` forces `exec = false`.
- `location_tag` (max 64 chars) and `active_window_hint` (max 160 chars) are stripped of control characters.
- Only one live WebSocket per `device_id` is active at a time; a newer connection replaces the stale socket cleanly and fails its orphaned pending RPCs with `offline`.

### 5.2 `NodeExecAuth`, Double-Enforcement (`SEC-4`) & Mandatory Deny Floor (`SEC-5`)

```json
{
  "turn_id": 42,
  "conversation_id": 7,
  "actor": "human",
  "lane": "thread"
}
```

- **Double-enforced `SEC-4`:** Both `NodeRegistry::call_rpc` (server) and `node/{exec,coding}.rs` (Host Node) independently reject privileged RPCs (`exec`, `clipboard_copy`, `open_url`, `open_viewer`, and `coding_{start,send,answer,takeover,handback,stop,output}`) with `NodeErrorCode::UnauthorizedLane` unless `actor == "human" && lane == "thread" && turn_id > 0`.
- **`DIRECT_HUMAN_CODING_TURN_ID` (`1 << 62` = `4611686018427387904`):** Issued strictly server-side for direct human-authenticated CLI/Web/mTLS coding RPCs when no LLM turn is active. **Never** accepted for `NodeRpc::Exec` and omitted from `audit_log.turn_id`.
- **Cross-node response spoofing guard:** `NodeRegistry::resolve_rpc` accepts `NodeRpcResponse` solely from the exact `(device_id, conn_id)` that owns `rpc_id`.
- **Mandatory `SEC-5` Deny Floor (`MANDATORY_NODE_EXEC_DENY`):**
  ```text
  ["sudo", "su", "doas", "pkexec", "run0", "nixos-rebuild", "rebuild"]
  ```
  Unconditionally merged with `[permissions].deny` on **both** server and Host Node even if `[permissions].deny = []`. Command inspection parses shell wrappers (`env`, `command`, `exec`, `nohup`, `time`, `nice`, `ionice`, `stdbuf`, `timeout`, `xargs`, `setsid`, `chrt`, `taskset`, `unbuffer`, `builtin`, `systemd-run`), subshells (`sh/bash/zsh/dash/fish/ksh -c`), and POSIX prefix keywords (`!`, `if`, `then`, `else`, `elif`, `do`, `while`, `until`, `coproc`).
- **Host execution ceiling:** Linux `PR_SET_NO_NEW_PRIVS` applied at daemon start and child `pre_exec`; child runs in its own process group (`process_group(0)`), entire pgrp receives `SIGKILL` on timeout (`node.exec_timeout_secs`, default `60s`, `host_exec` clamped `1..=300s`); stdout/stderr capped at `node.exec_max_output_bytes` (default `256 KiB`, range `4 KiB..=4 MiB`). Audit records contain strictly metadata (`argv0`, `cmd_sha256`, `exit_code`, `duration_ms`, byte counts — never args or output).

### 5.3 Complete `NodeRpc` & `NodeRpcResult` Schemas

**`NodeRpc`** (`"kind"` tag, `deny_unknown_fields`):

| `kind` | Required Capability | Fields |
| :--- | :--- | :--- |
| `gather_context` | `gather_context` | `include_browser?: bool` |
| `present` | `present` | `item: {title, body, urgency:"low"\|"normal", conversation_id?, turn_id?, kind:"notification"\|"question"\|"completion"\|"draft", speak:bool}` |
| `dismiss_notification` | `dismiss` | `conversation_id: u64`, `turn_id?: u64`, `reason?: string` |
| `clipboard_copy` | `clipboard_copy` (`SEC-4`) | `text: string` |
| `open_url` | `open_url` (`SEC-4`) | `url: string` (node validates `http://` or `https://` with non-empty host, `<= 4096B`, no control chars) |
| `open_viewer` | `open_viewer` (`SEC-4`) | `turn_id?: u64`, `markdown: string`, `focus_composer?: bool` |
| `exec` | `exec` (`SEC-4` + `SEC-5`) | `command: string`, `cwd?: string`, `timeout_secs?: u64`, `auth: NodeExecAuth` |
| `coding_start` | `coding` (`SEC-4`) | `session_id`, `cli`, `cwd`, `prompt`, `project_slug?`, `title?`, `model?`, `resume_conv_id?`, `auth: NodeExecAuth` |
| `coding_send` | `coding` (`SEC-4`) | `session_id`, `prompt`, `auth: NodeExecAuth` |
| `coding_answer` | `coding` (`SEC-4`) | `session_id`, `action?` (`"accept"`), `answers?`, `text?`, `auth: NodeExecAuth` |
| `coding_takeover` | `coding` (`SEC-4`) | `session_id`, `conv_id`, `cli`, `cwd`, `auth: NodeExecAuth` |
| `coding_handback` | `coding` (`SEC-4`) | `session_id`, `conv_id`, `cli`, `cwd`, `tmux_pane?`, `model?`, `followup_prompt?`, `handed_off_at_ms?`, `auth: NodeExecAuth` |
| `coding_stop` | `coding` (`SEC-4`) | `session_id`, `auth: NodeExecAuth` |
| `coding_output` | `coding` (`SEC-4`) | `session_id`, `tail?: usize`, `auth: NodeExecAuth` |
| `coding_discover` | `coding` | `limit?: usize`, `query?: string` |
| `coding_check_repo` | `coding` | `path?: string`, `repo_slug?: string` |

**`NodeRpcResult`** (`"kind"` tag, `deny_unknown_fields`):
- `context {ambient_context?: string}`
- `ok`
- `exec_output {exit_code: i32 | null, stdout, stderr, truncated: bool, duration_ms: u64}`
- `coding_started {conv_id?: string, title?: string}`
- `coding_takeover_window {tmux_session_id, tmux_window_id, tmux_pane_id, resolved_cwd, cwd_fell_back, focused_window?}`
- `coding_handback_ok {user_turn_summary?: string}`
- `coding_output {text, last_output_path?: string, truncated: bool}`
- `coding_sessions {sessions: DiscoveredCodingSession[]}`
- `coding_repo_check {exists: bool, resolved_cwd?: string}`
- `error {code: NodeErrorCode, message: string}`

**`NodeErrorCode` (`snake_case`):** `unauthorized_lane`, `denied_command`, `offline`, `timeout`, `unsupported_capability`, `invalid_argument`, `failed`.

### 5.4 `B2-1` Active-Host Smart Routing & Bounded Offline Queue

`MultiHostPresenter` routes notifications by priority:

1. **Single-host passthrough:** If zero remote Host Nodes are connected **and** the turn has no remote `origin_device_id`, events pass directly to the local fallback presenter.
2. **Origin fast-return & transient status:**
   - `ThreadStatus` routes strictly to `origin_device_id` (dropped silently if offline; never spams other hosts).
   - `ThreadComplete` routes back to `origin_device_id` (setting `speak = is_voice`) when `fast_return_secs > 0.0` (`DEFAULT_FAST_RETURN_SECS = 30.0`; note that `config.threads.fast_return_secs` defaults to `8.0` and takes precedence for live conductor turns) **and** `(is_voice || elapsed <= fast_return_secs)`. If the origin node is offline, falls through to step 3.
   - `Failure` attempts `origin_device_id` first, then falls through to step 3.
3. **Most active unlocked desktop:** Long-horizon completions (`elapsed > fast_return_secs`), proactive/scheduled briefs (`fast_return_secs <= 0.0`), `ThreadQuestion` (`ask_user`), `DraftReady`, `Notice`, and `Error` route to the single connected node where `!locked && capabilities.present == true` with **lowest `idle_secs`** (tie-breaking on newest `last_seen_at_ms`, then lexicographic `device_id`).
4. **Bounded offline queue (`MAX_OFFLINE_QUEUE_LEN = 64`) + Web Push:** If no eligible desktop node is online/unlocked, payloads enqueue into `offline_queue` (dropping oldest on overflow) and asynchronously trigger `OfflinePushSink` (VAPID Web Push).
5. **Cross-device dismissal:** `DismissThreadQuestion` and `ThreadSilentComplete` prune matching `conversation_id`/`turn_id` entries from `offline_queue` and broadcast `PushEvent::Dismiss` to all connected Host Nodes.

---

## 6. WSS Coding PTY Takeover Protocol

Interactive terminal takeover for active **sandbox** coding sessions is exposed over WebSocket on both surfaces:

| Endpoint | Surface | Auth Gates | Query Params |
| :--- | :--- | :--- | :--- |
| `GET /v1/coding/{id}/pty` | `<api-domain>` | Mandatory mTLS | `?cols=<u16>&rows=<u16>` (defaults `80`×`24`, clamped `cols: 1..=500`, `rows: 1..=200`) |
| `GET /api/v1/coding/{id}/pty` | `<dashboard-domain>` | Passkey session + `Origin == rp_origin` + fresh step-up | `?cols=<u16>&rows=<u16>` |

- **Session ID & Target Validation:** `{id}` must match `^[A-Za-z0-9][A-Za-z0-9_-]{0,63}$` (`400` otherwise). Non-sandbox sessions return `400`; unknown or inactive sessions return `404`; missing PTY backend returns `503`.
- **`409 Conflict` Single-Writer Lock:** `reserve_pty` runs **before** the HTTP `101` upgrade without mutating SQLite or closing the ACP driver. If the session is `transitioning` or already has a live PTY attachment, HTTP `409 Conflict` is returned immediately. Inside `on_upgrade`, `attach_pty` flushes the ACP driver to capture `conv_id`, spawns/adopts the sandbox PTY, and transitions the session to `owner = user`, `status = handed_off`. Post-upgrade attach errors send `{"op":"error","message":"..."}` and close with `1011`.
- **Wire Framing (`MAX_PTY_FRAME_BYTES = 65,536 B`):**
  - **Binary frames (Client → Server):** Raw stdin bytes (`<= 64 KiB`, 5s write timeout).
  - **Binary frames (Server → Client):** Raw stdout/stderr bytes (streamed in up to `16 KiB` chunks).
  - **Text frames (Client → Server, `deny_unknown_fields`):** `{"op":"resize","cols":132,"rows":44}` (clamped `1..=500` × `1..=200`, applies `TIOCSWINSZ`).
  - **Text frames (Server → Client):** `{"op":"exit","code":0}` (followed by WS close `1000`) or `{"op":"error","message":"..."}`.
  - **Oversized frames (`> 64 KiB` binary or text):** Server sends `{"op":"error","message":"..."}` and closes immediately with RFC 6455 **`1009`** (`Message Too Big`).
- **Disconnect & Revocation:** Device revocation closes with **`4403`** and immediately kills the PTY child; dashboard session logout/expiry closes with **`4401`** and kills the PTY child; `CodingStop`/shutdown closes with **`1000`**. Raw PTY bytes are never logged or audited (`SEC-10`); only `coding_pty_attach` (`session_id`, `cols`, `rows`) and `coding_pty_detach` (`session_id`, `reason`, `exit_code`) metadata entries are written to `audit_log`.

---

## 7. Web Push (VAPID / RFC 8291) Protocol

Pure-Rust VAPID ES256 (RFC 8292, P-256 keys in `<state_dir>/vapid/{vapid.key (0600), vapid.pub (0644)}`, 12h JWT TTL) + `Content-Encoding: aes128gcm` encryption (RFC 8291 / RFC 8188 single-record framing, plaintext cap `3072 B`, `TTL: 3600`, `Urgency: normal`, `10s` per-endpoint timeout, `15s` batch cap, max `4` concurrent deliveries, zero HTTP redirects).

| Method & Path (`<dashboard-domain>`) | Gates | Request Body / Query | Response (`200`) |
| :--- | :--- | :--- | :--- |
| `GET /api/v1/push/vapid-key` | Session | — | `{"enabled":true,"public_key":"<65B-P256-b64url>"}` or `{"enabled":false,"public_key":null}` |
| `POST /api/v1/push/subscribe` | Session + Origin + CSRF | `{"endpoint":"https://...","keys":{"p256dh":"...","auth":"..."},"label"?:string}` *(also accepts flat `p256dh`/`auth`)* | `{"ok":true}` (`429` if cap of `32` exceeded; `503` if disabled) |
| `DELETE /api/v1/push/subscribe` | Session + Origin + CSRF | `{"endpoint":"https://..."}` body **or** `?endpoint=...` query | `{"ok":true,"deleted":bool}` |
| `POST /api/v1/push/test` | Rate-limit + Session + Origin + CSRF | — | `{"ok":true,"delivered":usize}` (`503` if disabled, `502` on error) |

**Subscription & SSRF Validation:**
- `endpoint`: `1..=2048 B`, strictly `https://`, no embedded credentials or control chars, no localhost/internal domains (`localhost`, `*.localhost`, `*.local`, `*.internal`, `metadata`, `instance-data`, `metadata.google.internal`).
- `p256dh`: valid 65-byte uncompressed P-256 SEC1 point (`0x04...`, max 128B base64url); `auth`: 16-byte secret (max 64B base64url); `label`: max 64 non-control chars.
- **Public-IP DNS Guard:** Validated at subscribe time (5s DNS timeout) **and** pinned at delivery time via `PublicIpDnsResolver` (eliminating DNS-rebinding TOCTOU). Rejects the entire resolution if **any** IP is non-public IPv4 (RFC 1918, loopback, link-local, CGNAT `100.64.0.0/10`, `192.0.0.0/24`, `198.18.0.0/15`, `>=240.0.0.0`, `0.0.0.0/8`, multicast/broadcast) or non-global-unicast IPv6 (anything outside `2000::/3`, plus ULA, link-local, site-local, IPv4-mapped/compat/translated, NAT64, discard, Teredo, `2001:db8::/32`, 6to4, loopback, unspecified, multicast).

**Encrypted `PushPayload` JSON Schema** (strictly secret-free, length-clamped, relative `url` starting with `/` and never `//` or `\`):

```json
{
  "event_id": "550e8400-e29b-41d4-a716-446655440000",
  "kind": "completion",
  "title": "Answer ready",
  "body": "Summary preview (<= 240 chars)",
  "conversation_id": "7",
  "turn_id": 42,
  "url": "/#/threads/7",
  "tag": "hc-completion-7"
}
```

*(Field limits: `event_id <= 64`, `kind <= 32` (`notification|question|completion|draft|test`), `title <= 120`, `body <= 240`, `conversation_id <= 64`, `url <= 256`, `tag <= 64`.)*

**Delivery & Auto-Prune Semantics:**
- `2xx`: updates `last_success_at`, resets `failure_count = 0`.
- `404 Not Found` or `410 Gone`: deletes the stale subscription immediately.
- Other non-`2xx` or transport error: increments `failure_count`; auto-deletes the subscription once `failure_count >= 10` (`MAX_WEB_PUSH_FAILURES`).

---

## 8. Client Implementation Checklist & Sequence Diagrams

### 8.1 Minimal Sequence Diagrams

**Enrollment & Proactive Certificate Renewal**

```mermaid
sequenceDiagram
  participant Admin as Dashboard (Passkey + Step-Up)
  participant Dash as hc.example.com
  participant Client as New Client / Host Node
  participant Api as api.hc.example.com (mTLS)

  Admin->>Dash: POST /api/v1/devices/enroll-token {name, role, capabilities}
  Dash-->>Admin: 200 {token, expires_at_ms, ca_fingerprint}
  Note over Client: Generate ECDSA P-256 key (0600) + CSR locally
  Client->>Dash: POST /api/v1/enroll {token, csr_pem, platform}
  Dash-->>Client: 200 {device_id, cert_pem, ca_cert_pem, ca_fingerprint, expires_at_ms}
  Client->>Api: TLS 1.3 mTLS GET /v1/ws
  Api-->>Client: {"op":"hello","protocol_version":2,"device_id":"dev-...","role":"host_node"}
  Note over Client: When remaining validity < cert_renew_before_days
  Client->>Api: POST /v1/cert/renew {new_csr_pem}
  Api-->>Client: 200 {device_id, cert_pem, ca_cert_pem, ca_fingerprint, expires_at_ms}
  Note over Client: Atomic write (0600 key) + reconnect /v1/ws
```

**Streaming Ask + `B2-1` Smart Routing & Cross-Device Dismissal**

```mermaid
sequenceDiagram
  participant NodeA as workstation-a (mTLS /v1/ws)
  participant Server as hey-computer Server
  participant NodeB as Active Unlocked Desktop (/v1/ws)
  participant Push as Web Push (PWA)

  NodeA->>Server: {"op":"request","req_id":"r1","request":{"type":"ask","text":"...","stream":true,"origin":{...}}}
  Server-->>NodeA: {"op":"reply","req_id":"r1","reply":{"type":"accepted","id":42}}
  Server-->>NodeA: {"op":"reply","req_id":"r1","reply":{"type":"chunk","id":42,"text":"..."}}
  alt Client stays connected
    Server-->>NodeA: {"op":"reply","req_id":"r1","reply":{"type":"answer","id":42,...}}
    Server-->>NodeA: {"op":"done","req_id":"r1"}
  else Client detaches or long-horizon turn / ask_user completes
    alt Active unlocked desktop online
      Server-->>NodeB: {"op":"push_event","event":{"kind":"present","item":{...}}}
    else All desktops offline or locked
      Server->>Push: RFC 8291 aes128gcm PushPayload (queued <= 64)
    end
    NodeB->>Server: {"op":"dismiss_event","conversation_id":7,"reason":"answered"}
    Server-->>NodeA: {"op":"push_event","event":{"kind":"dismiss","conversation_id":7,"reason":"answered"}}
  end
```

**OAuth2 PKCE Two-Step `SameSite=Strict` Interstitial**

```mermaid
sequenceDiagram
  participant Browser as Dashboard PWA
  participant Dash as hc.example.com
  participant IdP as OAuth Provider

  Browser->>Dash: POST /api/v1/oauth/{provider}/start (Cookie + Origin + X-HC-CSRF + Step-Up)
  Dash-->>Browser: 200 {authorize_url (PKCE S256), state}
  Browser->>IdP: Redirect to authorize_url
  IdP-->>Browser: 302 /api/v1/oauth/{provider}/callback?code=...&state=...
  Browser->>Dash: GET /api/v1/oauth/{provider}/callback (cross-site; SameSite=Strict omits cookie)
  Dash-->>Browser: 200 HTML interstitial (CSP nonce, strips URL query, zero token exchange)
  Browser->>Dash: Same-origin GET /api/v1/auth/status (carries __Host-hc_session)
  Dash-->>Browser: 200 {authenticated: true, csrf_token}
  Browser->>Dash: POST /api/v1/oauth/{provider}/finish {code, state} (Cookie + Origin + X-HC-CSRF)
  Dash->>IdP: Server-side token exchange (code + code_verifier + client_secret)
  IdP-->>Dash: OAuth tokens (persisted atomically 0600)
  Dash-->>Browser: 200 {ok: true, provider, expires_at_ms}
```

### 8.2 Security & Reliability Checklist (macOS, Android & Third-Party Clients)

- **Private Key Protection:** Store client PKI under a `0700` directory with `0600` private key (`client.key`) and `device.json` (`0644` for `client.crt` / `ca.crt`), or hardware-backed Keychain / Android Keystore. Never transmit or log private keys.
- **TLS 1.3 & mTLS Verification:** Enforce TLS 1.3 minimum, validate server certificate against system roots (or pinned `ca_fingerprint` / custom server CA), and always present the enrolled client leaf cert on `<api-domain>`.
- **Zero Persistent Web Tokens:** For browser/WebView/PWA clients, never persist session tokens, `X-HC-CSRF`, enrollment tokens, or OAuth codes in `localStorage`, `sessionStorage`, IndexedDB, or URLs. Rely strictly on `HttpOnly; SameSite=Strict; Secure` cookies and in-memory `csrf_token` from `/api/v1/auth/status`.
- **No Sensitive Logging (`SEC-10`):** Never log bearer tokens, CSRF tokens, enrollment tokens, prompt/answer bodies, memory contents, attachment base64 payloads, or raw PTY bytes.
- **Protocol Handshake & Framing:** Always wait for `WsServerFrame::Hello` and verify `protocol_version == 2` before sending requests. Keep `req_id` unique (`1..=128` bytes), stay below 32 concurrent in-flight WS requests, enforce attachment caps (`<= 8` items, `<= 512 KiB` text, `<= 10 MiB` image, `<= 16 MiB` total raw) client-side, and chunk PTY binary writes to `<= 64 KiB` (handle `1009` cleanly).
- **Host Node Presence & Backoff:** Send `WsClientFrame::NodePresence` immediately after `Hello` and on a steady heartbeat (`15s` default). Reconnect with exponential backoff + jitter (e.g. `500 ms` base → `30 s` cap, `+0..=25%` random jitter), resetting backoff after an established session.
- **Explicit Auth Close Handling:**
  - On **`4403`** (mTLS revoked) or HTTP `403` on `<api-domain>`: **stop** automatic reconnect loops, purge/mark credentials revoked, and prompt the user to re-enroll.
  - On **`4401`** (web session invalidated) or HTTP `401` on `<dashboard-domain>`: clear in-memory `csrf_token` and prompt Passkey login.
  - On HTTP **`409`** from `/coding/{id}/pty`: surface that another PTY client already owns the session instead of retrying aggressively.
