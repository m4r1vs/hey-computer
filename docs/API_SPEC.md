# hey-computer device API: prose companion

This document explains how a client (a phone app, the CLI, a host node) talks to a
hey-computer server: authentication, enrollment, transports, stream lifecycles, close
codes, limits and the known gaps in the contract. The message shapes themselves are in
[`openapi.json`](openapi.json); this file names the component schemas instead of
repeating their fields.

Examples use invented values and the placeholder hosts `api.hc.example.com` (device API
listener) and `hc.example.com` (dashboard listener).

---

## 1. Scope and how to read this document

### 1.1 The two artifacts

| File | Content |
| :--- | :--- |
| `docs/openapi.json` | OpenAPI 3.1.0 description of the device API: seven paths (`POST /v1/rpc`, `POST /v1/rpc/ndjson`, `GET /v1/ws`, `GET /v1/coding/{id}/pty`, `GET /v1/whoami`, `POST /v1/cert/renew`, and `POST /api/v1/enroll` on the dashboard listener) plus the component schemas generated from the Rust wire types. Generated; do not edit by hand. |
| `docs/API_SPEC.md` | This file: the behaviour a schema cannot state. Written by hand. |

Most functionality goes through one envelope: a `Request` object (discriminated by
`type`) answered by one or more `Reply` objects (also discriminated by `type`). The two
WebSocket protocols are described in the OpenAPI file through the vendor extension
`x-websocket` (`clientFrame` / `serverFrame`) on their paths.

### 1.2 Regenerating `openapi.json` and what guards it

`src/server/openapi.rs` assembles the document: component schemas come from the wire
types through `schemars`; paths, status codes and their descriptions are written by hand
from the handlers. Regenerate with

```sh
cargo run --quiet -- debug openapi > docs/openapi.json
```

(`hey-computer debug openapi` prints the same document from an installed binary.)

Tests in `src/server/openapi.rs` and `tests/server.rs` fail when:

- the committed file differs from the generator output (`openapi_spec_is_current`), which
  happens after any change to a wire type;
- a `$ref` dangles, or a discriminator mapping does not match its `oneOf` members
  (`document_structure_is_consistent`);
- a serialized sample value has a property its variant schema does not declare
  (`serialized_values_match_their_schemas`);
- a documented path is no longer routed (`openapi_paths_are_routed`).

They do not catch a route that is added to a router but not to `openapi.rs`, nor status
codes or descriptions that no longer match a handler. This file is not checked by any
test.

### 1.3 Compatibility rules for clients

- **Do not send fields the server does not know.** `Request` and the types inside it that
  carry `additionalProperties: false` (for example `Attachment`, `OriginContext`) are
  deserialized with `deny_unknown_fields`. An unknown field or an unknown `type` is a
  parse error: `400` with a message starting `invalid request JSON:` on the HTTP routes,
  and on `/v1/ws` an `error` frame **without** `req_id` (message starting
  `invalid WebSocket frame:`), so the client cannot tell which request failed and no
  `done` follows. A client built against a newer schema must therefore only send fields
  the server it talks to knows.
- **What the server guarantees about its output: nothing formal.** `Reply` and the
  WebSocket frames have no catch-all variant, and there is no negotiated API version. The
  only version on the wire is `protocol_version` in the WebSocket `hello` frame
  (`WS_PROTOCOL_VERSION`, currently `2`); the HTTP routes carry none. `info.version` in
  `openapi.json` is the server package version. A client that should survive a newer
  server has to ignore unknown object properties and treat an unknown `Reply` type or
  frame `op` as opaque instead of failing.
- **Absent versus `null`.** Many optional fields are omitted when empty rather than sent
  as `null`; the received schemas (below) say which.

### 1.4 Schema conventions

- **Sent and received forms.** Schemas are generated once for what a client sends and
  once for what it receives, because fields with a default are optional when sent but
  always present when received (or the reverse for fields skipped when empty). Where the
  two forms differ, the received copy carries the suffix `Out` (for example
  `DiscoveredCodingSessionOut`, `NodeCapabilitiesOut`).
- **Tagged unions.** Every internally tagged enum is a `oneOf` of named
  `<Enum><Variant>` components with a `discriminator` (`type` for `Request`/`Reply`,
  `op` for frames, `kind` for node types): `RequestAsk`, `ReplyAnswer`,
  `WsClientFrameRequest`, and so on.
- **Integers.** Rust unsigned integers are published with OpenAPI's registered formats:
  64-bit, 32-bit and pointer-sized ones as `int64`, 16- and 8-bit ones as `int32`, each
  with `minimum: 0`; 16- and 8-bit ones also carry their `maximum` (65535, 255). Ids and
  timestamps are therefore `int64`.

---

## 2. Listeners, authentication and device roles

### 2.1 Two listeners

| Listener | Config | What a device uses it for |
| :--- | :--- | :--- |
| Device API (`https://api.hc.example.com`) | `server.api_listen` | Everything after enrollment. A client certificate from the server's private CA is mandatory. |
| Dashboard (`https://hc.example.com`) | `server.dashboard_listen` | Only `POST /api/v1/enroll`. All other dashboard routes serve the bundled web app (section 11). |

Both listeners speak TLS 1.3 only, with ALPN `http/1.1`, when the server terminates TLS
itself (`server.api_tls_cert`/`server.api_tls_key`, `server.dashboard_tls_cert`/
`server.dashboard_tls_key`). Without a certificate and key a listener must bind a
loopback address, and the device API listener also requires
`server.trust_proxy_mtls_headers = true`: a reverse proxy on the same host terminates TLS,
verifies the client certificate and forwards it in `X-SSL-Client-Verify: SUCCESS` plus the
percent-encoded PEM certificate in `X-SSL-Client-Cert`.

**Verifying the server.** The listener presents whatever certificate the operator
configured (or the proxy's). Verify it as for any HTTPS server; the bundled CLI uses the
public web PKI roots plus an optional extra PEM from `client.server_ca_cert`. The private
CA returned at enrollment (`ca_cert_pem`, `ca_fingerprint`) signs **client**
certificates; it is not the trust anchor for the listener's certificate.

### 2.2 What is checked on every request

With direct TLS, the handshake already rejects a missing certificate or one not signed by
the private CA, so those cases never reach HTTP. Then, for every HTTP request and every
WebSocket upgrade, in both modes:

1. The certificate must parse, must not be a CA certificate, must be inside its validity
   window, and its signature must verify against the private CA. Otherwise `401`.
2. Its serial number must belong to an enrolled device. Otherwise `401`.
3. That device must not be revoked. Otherwise `403`.
4. The SHA-256 fingerprint of the certificate must equal the one stored for the device
   (constant-time comparison). Otherwise `401`.

All these failures answer `{"type":"error","message":"mTLS authentication failed"}`; a
failed device lookup answers `500`. Behind the trusted proxy, missing or invalid proxy
headers (no certificate) also get `401`. Rejected certificates are recorded in the audit
log.

A WebSocket is authenticated once, at the upgrade; afterwards only revocation closes it
(section 3.4).

### 2.3 Trust levels

The server knows three kinds of caller (`CallerTrust` in `src/daemon.rs`):

| Trust level | Who | Notes |
| :--- | :--- | :--- |
| `LocalUnix` | A process on the server host using the daemon's Unix socket (mode `0600`). | The only level allowed to create enrollment or passkey-bootstrap tokens, revoke devices, and use the `host_*` action requests. |
| `MtlsDevice` | Every request on the device API listener, whatever the device role. | Subject to the refusals in section 6.1. |
| `SandboxCaller` | A coding sandbox holding a per-session bearer token on the separate caller socket. | Limited to `ask` and `coding_status` for its own session. Not part of this API. |

The dashboard listener maps to none of these: a browser session cannot send a `Request`.

### 2.4 Device roles

`DeviceRole` (in `DeviceRecord.role` and the `hello` frame) is fixed by the enrollment
token and kept across renewals.

| Role | Differences on the device API |
| :--- | :--- |
| `host_node` | Its `/v1/ws` connection registers it as a host node: it may send `node_presence`, `node_rpc_response`, `dismiss_event` and `coding_event`, and it receives `node_rpc_request` and `push_event` frames. Only one live socket per device: a newer connection replaces the older one, which is closed without a close code and whose pending node calls fail. Coding requests are narrower than for other roles: `coding_start` may only target `sandbox`, `auto`, `local` or `local:<this host>`, and `coding_output`, `coding_send`, `coding_answer`, `coding_takeover`, `coding_handback` and `coding_stop` are refused for a session that runs on another host. The enrollment token's `capabilities` list, if non-empty, caps the capabilities the node may advertise. |
| `mobile` | May register phone-control presence over `/v1/ws` (`node_presence` with `phone_clock`, `phone_device`, `phone_notifications`, `phone_ui`, `phone_notify`, `clipboard_copy`, `open_url`, capped by the enrollment token's `capabilities` list when non-empty), answer typed `node_rpc_request` frames with `node_rpc_response` (`Human`/`Thread` lane only), and receive `push_event` frames (`present`/`dismiss`) for its own detached turns and scheduled notifications when advertising `phone_notify` (with a bounded TTL reconnect replay buffer). Never receives desktop `present`, `exec`, `gather_context`, or `coding` frames. `dismiss_event` and `coding_event` are refused. Coding requests carry no target restriction. See [`android/README.md`](../android/README.md) for the bundled Android client. |
| `cli` | No node registration, any number of parallel `/v1/ws` connections, no node frames. Coding requests carry no target restriction. |
| `web` | Reserved for passkey bootstrap tokens. Such a token cannot enroll a device (section 3.2). |

No `Request` type is allowed for one of `mobile`/`cli`/`host_node` and refused for
another, apart from the coding target scope above.

---

## 3. Enrollment, renewal and revocation

### 3.1 Obtaining an enrollment token

Only the operator can mint a token, in one of two ways:

- on the server host, over the local socket:
  `hey-computer server enroll-token --name <name> --role mobile` (roles `host-node`,
  `mobile`, `cli`; `--ttl <secs>`, `--cap <capability>`, `--json`). With `--remote` the
  request travels over mTLS and is refused (section 6.1);
- in the dashboard, with a passkey session and a fresh step-up
  (`POST /api/v1/devices/enroll-token`).

The device name must be 1 to 64 bytes after trimming. The lifetime defaults to
`server.enrollment_ttl_secs` (600 s) and is clamped to 60..=3600 s. The token is shown
once, together with `ca_fingerprint` (`ReplyEnrollToken`); the server stores only its
SHA-256 hash.

### 3.2 Enrolling

1. **Generate a key pair and a CSR on the device.** The private key never leaves the
   device. The server parses the PEM PKCS#10 CSR, verifies its signature (proof of
   possession) and keeps only the public key. It overwrites everything else: subject
   `CN=<device id>, OU=<role>`, no subject alternative names, not a CA, key usage
   `digitalSignature`, extended key usage `clientAuth`, a random serial, validity from
   five minutes ago to `server.cert_validity_days` (default 90, range 1..=365) from now.
   What the CSR's subject says does not matter. The bundled clients generate ECDSA P-256
   keys (`PKCS_ECDSA_P256_SHA256`); other key types are not exercised by the code base.
2. **`POST https://hc.example.com/api/v1/enroll`** with `Content-Type: application/json`
   and an `EnrollRequest` body. No client certificate is needed; the token is the
   credential.

   ```json
   {"token": "<enrollment token>", "csr_pem": "-----BEGIN CERTIFICATE REQUEST-----\n…", "platform": "android"}
   ```

   `platform` is optional, trimmed and cut to 32 characters. The server then, in order:
   applies the rate limit (section 8.3), rejects an empty token (`400`), **claims the
   token** (single use, must be unexpired; otherwise `401`
   `invalid or expired enrollment token`), rejects a `web` token (`400`), checks the CSR
   (`400`, message starting `invalid CSR:`), and stores the new device.

   **The token is consumed as soon as it is claimed**, so a request with a valid token
   but a bad CSR, or with a `web` token, uses the token up; the operator has to mint a
   new one.
3. **Store the `EnrollResponse`:** the private key, `cert_pem` (the client certificate),
   `device_id`, `expires_at_ms`, `ca_cert_pem` and `ca_fingerprint` (hex SHA-256 of the
   DER CA certificate). `ca_fingerprint` is the same value the operator was shown when
   minting the token and that `server_ca_info` returns; the server never asks a client to
   present it, and the bundled clients store it without checking it. Each enrollment
   creates a new device with a new id (`dev-<32 hex digits>`).
4. **`GET https://api.hc.example.com/v1/whoami`** with the new certificate returns the
   `DeviceRecord` and confirms that mTLS works.

### 3.3 Renewing the certificate

`POST /v1/cert/renew` with a `CertRenewRequest` (`{"csr_pem": "…"}` for a **new** key),
authenticated with the current certificate. The answer is an `EnrollResponse` for the
same device id, role, name, platform and capabilities, with a fresh validity of
`server.cert_validity_days`.

- The server replaces the stored serial and fingerprint before it answers. The old
  certificate stops authenticating at once: the next request made with it gets `401`.
  WebSockets opened with the old certificate stay open (they were authenticated at the
  upgrade); new connections must use the new certificate.
- If the response is lost, the device holds no certificate the server accepts and has to
  enroll again. Write the new key before sending the request and the new certificate as
  soon as it arrives.
- Renewal needs a certificate that is still valid: an expired one is rejected in the TLS
  handshake or with `401`, and the device has to enroll again. The bundled host node
  renews when fewer than `node.cert_renew_before_days` (default 14, range 1..=60) remain.

### 3.4 Revocation

The operator revokes a device with `hey-computer server revoke`, the dashboard
(`POST /api/v1/devices/{id}/revoke`) or a local `device_revoke` request. Revocation is
immediate and final for that device id:

| Where | What the client sees |
| :--- | :--- |
| Any HTTP request | `403` with `mTLS authentication failed` |
| Open `/v1/ws` | Close frame with code `4403`, reason `device revoked`; in-flight requests are stopped as on any close (section 4.4) |
| Open PTY WebSocket | The terminal process is terminated, then close code `4403` |
| Host node | Removed from the node registry; its pending node calls fail |

A client should stop reconnecting on `403` or close code `4403` and ask the user to
enroll again.

---

## 4. Choosing a transport

### 4.1 The three request transports

| Transport | Use for | Notes |
| :--- | :--- | :--- |
| `POST /v1/rpc` | Requests with a single result. | Answers with the **last** `Reply` the server produced, as one JSON object. Refuses `ask` with `stream: true`, `attach`, `read_aloud` and `notify_hold` with `400` (`streaming request requires /rpc/ndjson or WebSocket`). An `ask` with `wait: true` blocks until the turn ends and returns its `answer` or `failed`. |
| `POST /v1/rpc/ndjson` | One streaming request per HTTP request. | `Content-Type: application/x-ndjson`; every line is one `Reply` (the schema describes one line), in order; the body ends when the request is finished. Accepts every request type. |
| `GET /v1/ws` | Several requests, streaming or not, over one connection. | Frame protocol in section 5; up to 32 requests in flight. |

Errors detected before a request runs (authentication, a body that is not a valid
`Request`) are ordinary HTTP errors with an `error` body. Once the daemon runs a request,
refusals arrive as a `Reply` of type `error`: with status `200` on `/v1/rpc`, as a line on
`/v1/rpc/ndjson`, and as a `reply` frame on `/v1/ws`.

### 4.2 Lifecycle of an `ask`

`ask` (`RequestAsk`) starts or continues a conversation. Its replies depend on `wait` and
`stream`:

| Mode | Replies |
| :--- | :--- |
| neither | `accepted {id}`, then the request is finished. The answer is delivered by presentation (section 10.3). |
| `wait: true` | `accepted`, then one `answer` or `failed`. |
| `stream: true` (takes precedence over `wait`) | `accepted`, then any number of `progress`, `chunk`, `widget`, `status_note`, `question`, `question_cleared`, `inbox_queued` and `reset`, then one `answer` or `failed`. |

- `answer` and `failed` are terminal; on `/v1/ws` a `done` frame follows.
- A request the server refuses before it starts produces a single `error` and no
  `accepted`: for example empty text without attachments, `text` longer than 256 KiB
  once JSON-encoded (`MAX_PROMPT_TEXT_BYTES`), `new` together with `reply_to`, `caller`
  without `wait` or `stream`, an unknown profile, or an invalid attachment.
- `accepted.id` is the **turn** id. The **conversation** id arrives in
  `answer.conversation_id`, in `question`, in `thread_snapshot`, and in `history_feed`.
- `reset {id}` tells the client to discard the chunks and widgets streamed so far for
  that turn.
- `question` means the turn is waiting for the user (`PendingQuestion`). Answer with
  `answer_question {conversation_id, answer}` (reply `ok`); the stream then shows
  `question_cleared`.
- `failed.reason` is a `FailReason`. A cancelled turn ends with `failed` whose reason is
  `cancelled`; when the server shuts down mid-turn, the stream ends with `failed` and
  reason `agent_down`.
- `reply_to: <turn id>` continues an earlier conversation; `new: true` forces a new one.

A streamed turn in conversation 40 on `/v1/rpc/ndjson` (one line each):

```json
{"type":"accepted","id":42}
{"type":"progress","id":42,"status":"Reading calendar"}
{"type":"chunk","id":42,"text":"You have two meetings "}
{"type":"chunk","id":42,"text":"tomorrow."}
{"type":"answer","id":42,"text":"You have two meetings tomorrow.","conversation_id":40}
```

### 4.3 Other streaming requests

- `attach {conversation_id}`: `thread_snapshot`, then the same incremental replies as a
  streamed `ask`, normally ending with `answer` or `failed` (section 4.6).
- `read_aloud {text}`: `speak_started`, then `speak_finished`. It speaks on the server's
  own audio output; closing the connection stops the speech.
- `notify_hold`: internal (section 6.2).

### 4.4 Disconnecting mid-request

Closing an NDJSON response, closing the WebSocket, or sending `cancel_request` for the
request all close the request's reply channel. The server then acts as follows:

| Request | Effect of a closed reply channel |
| :--- | :--- |
| `ask` without `wait`/`stream` | None; the request already finished with `accepted`. |
| `ask` with `wait: true`, without `stream` | The turn is cancelled, and coding sessions started by it are stopped. |
| `ask` with `stream: true`, without `caller` | The turn keeps running; its result is presented as if it had been asked without `wait` (section 10.3). |
| `ask` with `stream: true` and `caller` | The turn is cancelled, and coding sessions started by it are stopped. |
| `attach` | The observer goes away; the turn is not affected. |
| `read_aloud` | Speech stops. |

How quickly the server notices a dropped HTTP connection is up to the HTTP library; on
`/v1/ws` a close or a `cancel_request` takes effect at once.

### 4.5 Cancelling a turn

Send `cancel {id}` (`RequestCancel`) with a turn id or a conversation id; the reply is
`cancelled {id}`, with `id: null` when nothing matched. The turn's streams and observers
end with
`failed` (reason `cancelled`). Coding sessions started by the cancelled turn are stopped
unless `keep_coding: true`. A `cancel` **without** `id` only stops the server's speech
output; it cancels no turn. `cancel_request` on `/v1/ws` is not a cancel: it only closes
the reply channel (section 4.4).

### 4.6 Re-attaching after a reconnect

To pick up a running turn after a reconnect, send `attach {conversation_id}` over
`/v1/rpc/ndjson` or `/v1/ws`. The first reply is `thread_snapshot` (`ReplyThreadSnapshot`):
the turn id, its state (`ThreadRunState`: `running`, `needs_attention`, `waiting_coding`,
`queued`), the request text, `text_so_far`, the latest progress, status notes, widgets,
a pending question and queued inbox messages. Live updates follow until `answer` or
`failed` (a cancelled turn arrives as `failed` with reason `cancelled`); the stream can
also end without a terminal reply when the server drops the observer, so treat the end
of the stream as "look the turn up again". An observer never owns the turn:
disconnecting does not affect it.

`attach` answers with `error` when the conversation has no live thread
(`thread #N is not active`), when it has no running or coding-wait turn
(`thread #N is not currently running`), or when the turn is hidden, restricted or a
`caller` turn (`thread #N cannot be observed`).

To find the conversation id of a running turn, use `history_feed`: its `active_threads`
(`HistoryActiveThread`) list up to 20 stored turns in state `needs_attention`, `running`
or `queued` (hidden ones only with `include_hidden`, filtered by `project_slug` when
given) with their `conversation_id` and pending question. If the turn finished while
the client was away, read the result with `turn_get {id}` (turn id from `accepted`) or
`conversation_get`.

### 4.7 Keep-alive and timeouts

The server sends no keep-alive data: no blank NDJSON lines and no WebSocket pings of its
own. Between two replies of a turn (a tool call, a coding wait) the connection can be
silent for a long time, so a client must not apply a short read timeout to a streaming
request. On `/v1/ws` a client can keep intermediaries awake with the application-level
`ping` frame (answered by `pong`); WebSocket protocol pings are answered by the
WebSocket library (axum). The `/v1/ws` handler has no idle timeout.

### 4.8 Limits

| Limit | Value |
| :--- | :--- |
| HTTP body, both listeners | 24 MiB (`MAX_REQUEST_LINE`); larger bodies get `413` from the framework |
| `ask.text`, JSON-encoded | 256 KiB (`MAX_PROMPT_TEXT_BYTES`) |
| Attachments per `ask` | 8 (`MAX_ATTACHMENTS`) |
| One text file attachment | 512 KiB (`MAX_FILE_BYTES`), UTF-8, no NUL bytes |
| One image attachment | 10 MiB (`MAX_IMAGE_BYTES`), PNG, JPEG, WebP or GIF, detected from the bytes |
| All attachments of one `ask` | 16 MiB raw (`MAX_TOTAL_RAW_BYTES`) |
| Requests in flight per `/v1/ws` connection | 32 (`MAX_CONCURRENT_WS_REQUESTS`) |
| `req_id` | 1 to 128 bytes |
| `/v1/ws` message | 24 MiB (`MAX_REQUEST_LINE`); single WebSocket frame 16 MiB (library default) |
| PTY WebSocket | section 7 |

Send attachments inline: a `file` with `text` (or `data_base64`), an `image` with
`data_base64`, and `path` left empty. The server reads a non-empty `path` from its own
file system, which a remote client has no use for. `name` is reduced to its last path
component and cut to 128 characters.

---

## 5. The `/v1/ws` frame protocol

Every WebSocket message is a JSON **text** frame: `WsClientFrame` from the client,
`WsServerFrame` from the server, both discriminated by `op`.

**Hello.** Right after the upgrade the server sends `hello` (`WsServerFrameHello`) with
`protocol_version` 2 and the device's id and role:

```json
{"op":"hello","protocol_version":2,"device_id":"dev-0123456789abcdef0123456789abcdef","role":"mobile"}
```

**Requests.** The client chooses a `req_id` (1 to 128 bytes, unique among its in-flight
requests) and sends a `request` frame. Each reply comes back as a `reply` frame with the
same `req_id`; when the request has finished, one `done` frame follows:

```json
{"op":"request","req_id":"r7","request":{"type":"ask","text":"Summarise my inbox","stream":true}}
{"op":"reply","req_id":"r7","reply":{"type":"accepted","id":42}}
{"op":"reply","req_id":"r7","reply":{"type":"chunk","id":42,"text":"Three new messages"}}
{"op":"reply","req_id":"r7","reply":{"type":"answer","id":42,"text":"Three new messages …","conversation_id":40}}
{"op":"done","req_id":"r7"}
```

A request leaves the in-flight set only after its task has finished, which can be just
after its `done` frame was sent; use a fresh `req_id` for every request (a counter or a
UUID) rather than reusing one.

**Cancel.** `cancel_request {req_id}` stops delivering replies for that request (with the
server-side effect in section 4.4) and is answered by `done`. An unknown or finished
`req_id` is ignored and gets no `done`.

**Ping.** `ping {ts_ms}` is answered by `pong` with the same `ts_ms`.

**Errors.** Problems with a frame are reported as an `error` frame
(`WsServerFrameError`); the connection stays open and no `done` follows:

| Problem | `req_id` in the `error` frame |
| :--- | :--- |
| Not valid JSON, unknown `op`, or a `request` whose `Request` does not parse | none |
| `req_id` empty or longer than 128 bytes | the given `req_id` |
| `req_id` already in flight | the given `req_id` |
| 32 requests already in flight | the given `req_id` |
| Binary frame | none |
| `node_presence` / `node_rpc_response` from `cli`, or `dismiss_event` / `coding_event` from a role other than `host_node` | none |

**Node frames.** Host nodes (`host_node`) use all node frames: `node_presence`,
`node_rpc_response`, `dismiss_event`, and `coding_event` (client to server) and
`node_rpc_request` and `push_event` (server to client). Mobile devices (`mobile`) may send
`node_presence` and `node_rpc_response` and receive typed phone/device `node_rpc_request`
frames plus `push_event` frames (`present`/`dismiss`) when advertising `phone_notify`
(never desktop `exec`, `present`, `gather_context`, or `coding` frames). Only `cli` apps
can ignore these frames and their schemas (`NodePresence`, `NodeRpc`, `NodeRpcResult`,
`PushEvent`, `NodeCodingEvent`) completely.

**Closing.**

| Event | What happens |
| :--- | :--- |
| Client closes | Every in-flight request is stopped as by `cancel_request`. |
| Device revoked | Close code `4403`, reason `device revoked`. |
| Host node replaced by a newer connection of the same device | The older connection ends without a close code. |
| Message over 24 MiB or frame over 16 MiB | The WebSocket layer ends the connection. No `error` frame is sent; do not rely on a particular close code. |

---

## 6. Request types by audience

### 6.1 Refused for device callers

These requests answer with a `Reply` of type `error` for any `MtlsDevice` caller,
whatever its role (status `200` on `/v1/rpc`). Each refusal is written to the audit log.

| Request | Condition |
| :--- | :--- |
| `device_create_enroll_token`, `device_revoke`, `passkey_bootstrap_create` | Only the server's local socket (`LocalUnix`; `… requires the server's local socket`). |
| `host_list` | Refused for every device (`host listing is denied for mTLS device callers`). |
| `host_probe_context`, `host_exec`, `host_present`, `host_clipboard_copy`, `host_open_url` | Only the local socket (`… is only permitted via local daemon socket`). |

`device_list`, `audit_list` and `server_ca_info` are **not** refused: every enrolled
device can list devices, read the audit log and fetch the CA certificate.

In addition, `/v1/rpc` refuses the streaming requests listed in section 4.1, and
`host_node` devices are limited in their coding targets (section 2.4).

### 6.2 Internal plumbing an app can ignore

| Requests | Purpose |
| :--- | :--- |
| `thread_notify`, `thread_list`, `thread_read`, `thread_attach`, `thread_send_message`, `thread_check_inbox`, `thread_cancel`, `thread_wait_coding` | Backends of the agent's own `mcp-threads` tools, tied to the agent turn that makes the call (`caller_turn_id`). |
| `host_*` | Backends of the agent's `mcp-hosts` tools (refused for devices, section 6.1). |
| `notify_hold` | Hook of the desktop notification daemon; streams `notify_accepted` and `notify_release`. |
| `schedule_reload`, `memory_reload`, `projects_reload` | Wake the scheduler or reload memory files / project index after a change made outside the server. |

Fields of `ask` that serve internal callers and that an app should leave unset:
`caller`, `caller_cwd`, `depth`, `orchestrated_session_id`, `thread_hop`, `distill`,
`schedule_id`, `automated`, `suppress_token`. They are not refused for devices:
`automated: true` runs the turn as automated work on the API-key agent, and `caller`
puts it into a hidden lane that `attach` cannot observe. `origin` may be sent; the server
always overwrites `origin.device_id` with the caller's device id and fills `host` and
`platform` from the device record when they are missing.

### 6.3 Requests that matter to a phone app

Request on the left, reply type(s) on the right; the schemas are `Request<Name>` and
`Reply<Name>` in `openapi.json`.

| Family | Requests → replies |
| :--- | :--- |
| Conversation | `ask` → section 4.2; `answer_question` → `ok`; `cancel` → `cancelled`; `attach` → `thread_snapshot` + updates |
| History | `history_feed` → `history_feed`; `turn_get` → `turn`; `conversation_get` → `conversation`; `last_get` → `last_answer`; `recall_search` → `recall_hits` |
| Schedules | `schedule_list` → `schedule_list`; `schedule_get` → `schedule_detail`; `schedule_add`, `schedule_set_enabled` → `schedule`; `schedule_remove`, `schedule_run` → `ok` |
| Drafts | `draft_list` → `draft_list`; `draft_get` → `draft`; `draft_resume` → `draft_resumed` |
| Projects | `projects_list` → `projects_list`; `project_get` → `project_detail`; `project_memory_write` → `memory_written`; `tag_conversation_project` → `ok` |
| Memory | `memory_inspect` → `memory_snapshot`; `memory_write`, `memory_append` → `memory_written` |
| Coding sessions | `coding_list` → `coding_list`; `coding_output` → `coding_output`; `coding_start`, `coding_status`, `coding_send`, `coding_answer`, `coding_wait`, `coding_takeover`, `coding_handback`, `coding_stop` → `coding_result`; terminal: section 7 |
| Status | `status` → `status`; `speak` → `speak_status` and `read_aloud` → `speak_started`/`speak_finished` (both act on the server's own speech output) |
| Devices | `device_list` → `device_list`; `audit_list` → `audit_list`; `server_ca_info` → `server_ca_info` |

Every request can also be answered by `error`.

---

## 7. The coding terminal route `GET /v1/coding/{id}/pty`

A WebSocket attached to the terminal of a running **sandbox** coding session.

**Who.** Any enrolled device; the route checks no role.

**Before the upgrade.** `{id}` must match `^[A-Za-z0-9][A-Za-z0-9_-]*$` and be at most 64
bytes. Query parameters `cols` and `rows` (unsigned 16-bit, default 80 × 24) are clamped
to 1..=500 and 1..=200. The request is refused with a JSON `error` body when:

| Status | Reason |
| :--- | :--- |
| `400` | Invalid session id, or the session is not a sandbox session (an invalid upgrade or query string gets a plain-text `400` from the framework) |
| `404` | No such session, or its sandbox is not active |
| `409` | The session is being handed over, or already has a terminal attached (one attachment per session) |
| `502` | Reading the session failed |
| `503` | The server has no PTY backend, or no sandbox backend is configured |

**Opening the terminal takes the session over.** After the upgrade the server closes the
orchestrator's agent connection for the session, keeps the CLI's conversation id, opens
the terminal resuming that conversation, and records the session with owner `user` and
status `handed_off`. If the session has no conversation id yet or the terminal cannot be
opened, the previous state is restored and the client gets an `error` frame and close
code `1011`.

**Frames.**

- Binary frames carry raw terminal bytes: client to server is input (written with a
  5-second timeout), server to client is output (in chunks of up to 16 KiB).
- Text frames carry JSON control frames: `PtyClientControl` from the client (only
  `{"op":"resize","cols":132,"rows":44}`, clamped like the query parameters) and
  `PtyServerControl` from the server (`exit {code}` or `error {message}`).
- An invalid control frame or a failed resize gets an `error` frame; the connection stays
  open.

**Limits.** A binary or text frame over 64 KiB (`MAX_PTY_FRAME_BYTES`) gets an `error`
frame and close code `1009` (`WS_CLOSE_MESSAGE_TOO_BIG`). Messages over 128 KiB are
refused by the WebSocket layer, which ends the connection without an `error` frame.

**Closing.**

| Event | What the client sees |
| :--- | :--- |
| Terminal process exits | `exit {code}` (`-1` if the exit code could not be read within 2 seconds), then close code `1000` |
| Coding session stopped | Close code `1000`, no `exit` frame |
| Device revoked | Terminal terminated, close code `4403` |
| Attach failed after the upgrade | `error`, close code `1011` |
| Terminal read error | `error`, then a close frame without code |
| Write failed or took over 5 seconds | `error`, then the connection ends |
| Client closes | The terminal process is terminated |

Terminal bytes are never logged; the audit log records only attach and detach metadata
(session id, size, detach reason, exit code).

---

## 8. Errors and limits

### 8.1 Error bodies

Every JSON error from a handler, and every refusal by the daemon, has the shape
`ReplyError`:

```json
{"type":"error","message":"human-readable reason"}
```

Some rejections come from the HTTP framework before a handler runs and have a
**plain-text** body: `400` (not a valid WebSocket upgrade, an invalid query string, or
malformed JSON on `/api/v1/enroll`), `413` (body over 24 MiB), `415` (no
`Content-Type: application/json` on `/api/v1/enroll`), `422` (JSON that does not match
`EnrollRequest`) and `426` (connection cannot be upgraded). `/v1/rpc`,
`/v1/rpc/ndjson` and `/v1/cert/renew` parse the body themselves, so for them a bad body
is a JSON `400` with a message starting `invalid request JSON:`, whatever the
`Content-Type`.

### 8.2 Status codes on the device API

| Status | Where | Meaning |
| :--- | :--- | :--- |
| `200` | all | Success, and also every refusal by the daemon (`Reply` of type `error`) |
| `400` | rpc routes, renew, PTY | Body is not a valid `Request`/`CertRenewRequest`; streaming request on `/v1/rpc`; `invalid CSR:`; PTY reasons in section 7 |
| `401` | all | Certificate rejected (section 2.2) |
| `403` | all | Device revoked |
| `404` | whoami, PTY | Device record or coding session not found |
| `409`, `502`, `503` | PTY | Section 7 |
| `413` | all with a body | Body over 24 MiB |
| `500` | all | Device lookup failed; `/v1/rpc` produced no reply; renew could not store the certificate |

### 8.3 Rate limiting

The device API listener has no rate limit. On the dashboard listener, `POST
/api/v1/enroll` and the routes marked "rate limit" in section 11 share one limiter:
`server.auth_rate_limit_per_min` requests (default 20, range 1..=1000) per client IP in a
sliding 60-second window, answered with `429` `rate limit exceeded`. Only requests that
reach the handler count (for `/api/v1/enroll`, only those whose JSON body parsed), and a
refused request is not counted. At most 4096 client IPs are tracked; when that table is
full and no entry has expired, requests from new IPs are refused. The client IP is the
TCP peer; only when `server.trust_proxy_mtls_headers` is set and the peer is loopback
does the server use the rightmost address of the last `X-Forwarded-For` header, or else a
single `X-Real-IP`.

### 8.4 Response headers

Every response from both listeners carries `X-Content-Type-Options: nosniff`,
`X-Frame-Options: DENY`, `Referrer-Policy: no-referrer`, and `Cache-Control: no-store`
unless the handler set its own `Cache-Control`.

---

## 9. Generating a Kotlin client

Observations from one run of the nixpkgs `openapi-generator-cli` against
`docs/openapi.json`; not guarantees:

- The `kotlin` generator with its default serializer does not produce discriminated
  sealed types for the `oneOf` unions.
- With `--additional-properties serializationLibrary=kotlinx_serialization,library=jvm-retrofit2,generateOneOfAnyOfWrappers=true`
  it generated sealed interfaces with discriminator-driven serializers for `Request`,
  `Reply`, `WsClientFrame`, `WsServerFrame` and the other tagged unions.
  `PtyClientControl`, a union with a single variant, was not generated as a union.
- The generated serializers throw on an unknown tag. An app that should keep working
  against a newer server needs its own fallback for unknown `type`/`op` values
  (section 1.3).
- The generator logs an error about the unsupported `mutualTLS` security scheme. It does
  not affect model generation; the client certificate has to be configured on the HTTP
  client by hand.

---

## 10. Known gaps in the contract

### 10.1 Untyped and loosely typed fields

Fields whose schema accepts any JSON value:

| Field | Content |
| :--- | :--- |
| `ReplyCodingResult.payload` | Result object of the coding request; shape depends on the request |
| `RequestCodingAnswer.answers`, `NodeRpcCodingAnswer.answers` | Answers to a coding CLI's structured question |
| `CodingPendingQuestion.requested_schema` | JSON Schema of the answer the coding CLI asked for |
| `WidgetSpec.data` | Widget payload; shape depends on `WidgetSpec.kind` |
| `AuditEvent.meta` | Metadata of an audit event; shape depends on `event_type` |

Fields published as plain strings although only certain values are meaningful:

| Field | Values |
| :--- | :--- |
| `RequestCodingAnswer.action` | `accept` (default), `decline`, `cancel` |
| `TurnRecord.fail_reason` | a `FailReason` value |
| `ReplyDraftResumed.status` | a status word, for example `claimed`, `expired`, `already_used` |
| `RequestCodingStart.target`, `RequestCodingList.target` | `auto`, `local`, `local:<host name or device id>`, `sandbox` |
| `DeviceRecord.capabilities` | names of `NodeCapabilities` flags (meaningful for host nodes) |
| `RequestNotifyHold.urgency` | desktop notification urgency (internal request) |

### 10.2 What OpenAPI cannot express here

- **NDJSON framing.** `/v1/rpc/ndjson` declares `application/x-ndjson` with the `Reply`
  schema; that schema describes one line, not the body.
- **The two WebSocket protocols.** They appear only in the path descriptions and in
  `x-websocket`, a vendor extension of `/v1/ws` and `/v1/coding/{id}/pty` that names the
  frame schemas.
- **Which replies answer which request.** `Request` and `Reply` are independent unions;
  the pairing is in sections 4 and 6.3 only.

### 10.3 Delivery to devices that are not host nodes

The server pushes notifications only to connected **host nodes**. An answer that is not
returned on the request's own connection (an `ask` without `wait`/`stream`, or a streamed
`ask` whose client disconnected) is presented as follows (`src/server/routing.rs`):

- A device-originated turn always has the device as its origin. A completion that comes
  back quickly (or was spoken) and a failed turn are pushed to the origin device **if it
  is a connected host node**. Otherwise, and for slower completions, completions of
  detached streams, questions (`ask_user`) and drafts, the item goes to the most active
  unlocked connected host node that advertises `present`.
- When no such host node is online, the item is put into a bounded in-memory queue
  (`MAX_OFFLINE_QUEUE_LEN` = 64, oldest dropped first). **Nothing delivers that queue**:
  it is lost on restart and never sent to a phone.
- Status updates addressed to an origin device that is not a connected host node are
  dropped.
- Items without a device origin (for example scheduled turns), notices and errors go to
  the server's own local presenter while no host node at all is connected, and are
  routed as above otherwise.

A phone app connected to `/v1/ws` therefore receives only `hello`, `reply`, `done`,
`pong` and `error` frames: replies to its own requests and nothing unsolicited. To learn
about results, questions and finished background work it has to hold a stream
(`ask` with `stream: true`, `attach`) or poll (`history_feed` with its `active_threads`
and pending questions, `turn_get`, `last_get`, `coding_list`).

---

## 11. Dashboard REST routes (internal)

These routes serve the bundled web app on the dashboard listener. **They are not part of
the device contract, are not in `docs/openapi.json`, and may change without notice.** A
device uses only `POST /api/v1/enroll` (section 3.2).

Requirements, as checked by each handler:

- **session**: a valid passkey session cookie, else `401` `authentication required`;
- **origin+CSRF**: `Origin` equal to `server.rp_origin` and a valid `X-HC-CSRF` header,
  else `403`;
- **step-up**: a passkey re-verification within `server.step_up_ttl_secs`, else `403`;
- **rate limit**: the shared limiter of section 8.3;
- **body ≤ N**: the handler rejects larger bodies with `413`.

| Method | Path | Requires | Purpose |
| :--- | :--- | :--- | :--- |
| `POST` | `/api/v1/enroll` | rate limit; enrollment token in the body | Device enrollment (section 3.2) |
| `GET` | `/api/v1/auth/status` | — | Whether a passkey exists, session and step-up state, CSRF token |
| `POST` | `/api/v1/auth/register/start` | rate limit; passkey bootstrap token, or session + origin+CSRF + step-up | Begin passkey registration |
| `POST` | `/api/v1/auth/register/finish` | rate limit; bootstrap challenge, or session + origin+CSRF + step-up | Complete passkey registration |
| `POST` | `/api/v1/auth/login/start` | rate limit | Begin passkey login |
| `POST` | `/api/v1/auth/login/finish` | rate limit | Complete login, set the session cookie |
| `POST` | `/api/v1/auth/step-up/start` | rate limit, session, origin+CSRF | Begin step-up verification |
| `POST` | `/api/v1/auth/step-up/finish` | rate limit, session, origin+CSRF | Complete step-up verification |
| `POST` | `/api/v1/auth/logout` | session, origin+CSRF | End the session |
| `GET` | `/api/v1/devices` | session | List enrolled devices |
| `POST` | `/api/v1/devices/enroll-token` | session, origin+CSRF, step-up | Mint an enrollment token (section 3.1) |
| `POST` | `/api/v1/devices/{id}/revoke` | session, origin+CSRF, step-up | Revoke a device (section 3.4) |
| `GET` | `/api/v1/audit` | session | Audit log (`?limit=`, default 100, 1..=500) |
| `GET` | `/api/v1/integrations/health` | session | Integration health (`?refresh=`) |
| `POST` | `/api/v1/integrations/agy/login/start` | session, origin+CSRF, step-up | Start an agent login |
| `POST` | `/api/v1/integrations/agy/login/finish` | session, origin+CSRF, step-up | Submit the agent login code |
| `POST` | `/api/v1/integrations/agy/login/cancel` | session, origin+CSRF, step-up | Cancel the agent login |
| `POST` | `/api/v1/integrations/claude/token` | session, origin+CSRF, step-up | Store a Claude token |
| `POST` | `/api/v1/integrations/{platform}/pair/start` | session, origin+CSRF, step-up | Start WhatsApp or Signal pairing |
| `GET` | `/api/v1/integrations/{platform}/pair/stream` | session, step-up | Pairing progress as server-sent events |
| `POST` | `/api/v1/integrations/{platform}/pair/cancel` | session, origin+CSRF, step-up | Cancel pairing |
| `POST` | `/api/v1/integrations/google-workspace/oauth/start` | rate limit, session, origin+CSRF, step-up, body ≤ 4 KiB | Start Google Workspace authorization |
| `POST` | `/api/v1/integrations/google-workspace/oauth/finish` | rate limit, session, origin+CSRF, step-up, body ≤ 16 KiB | Finish Google Workspace authorization (callback URL or code) |
| `POST` | `/api/v1/integrations/spotify/credentials` | rate limit, session, origin+CSRF, step-up, body ≤ 24 KiB | Store Spotify credentials |
| `POST` | `/api/v1/integrations/tablet/pair-code` | session, origin+CSRF, step-up | Generate a tablet pairing code |
| `POST` | `/api/v1/integrations/tablet/register` | rate limit, session, origin+CSRF, step-up, body ≤ 4 KiB | Register a tablet with a one-time code |
| `POST` | `/api/v1/integrations/vpn-gitlab/login/start` | rate limit, session, origin+CSRF, step-up, body ≤ 1 KiB | Start the VPN/GitLab sign-in |
| `POST` | `/api/v1/oauth/{provider}/start` | rate limit, session, origin+CSRF, step-up, body ≤ 1 KiB | Start OAuth (`google_workspace`/`google-workspace`, `linear`, `spotify`) |
| `GET` | `/api/v1/oauth/{provider}/callback` | — | OAuth redirect target; returns an HTML page that posts to `finish` |
| `POST` | `/api/v1/oauth/{provider}/finish` | rate limit, session, origin+CSRF, body ≤ 16 KiB | Exchange the authorization code |
| `GET`, `HEAD` | any other path | — | Static files of the web app (`index.html` for paths without an extension); unknown `/api/…` and `/v1/…` paths answer `404` JSON, other methods `405` |
