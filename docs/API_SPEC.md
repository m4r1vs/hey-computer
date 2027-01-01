# hey-computer device API

Behaviour of the device API that [`openapi.json`](openapi.json) cannot state. Message shapes live
only in `openapi.json`, generated from the Rust wire types (never edit it):
`cargo run --quiet -- debug openapi > docs/openapi.json`. Where a schema's received form differs
from its sent form, the received copy has the suffix `Out`. Placeholder hosts:
`api.hc.example.com` (device API), `hc.example.com` (dashboard).

## Listeners and authentication

| Listener | Config | Device use |
| :--- | :--- | :--- |
| Device API | `server.api_listen` | Everything after enrollment; client certificate mandatory |
| Dashboard | `server.dashboard_listen` | Only `POST /api/v1/enroll`; the rest is the internal web app |

With `server.{api,dashboard}_tls_cert`/`_key` the server terminates TLS itself (TLS 1.3 only, ALPN
`http/1.1`). Otherwise a listener must bind loopback, and the device API also needs
`server.trust_proxy_mtls_headers = true`: a local reverse proxy verifies the client certificate and
forwards `X-SSL-Client-Verify: SUCCESS` plus the percent-encoded PEM in `X-SSL-Client-Cert`.

Verify the listener's certificate as for any HTTPS server (the CLI uses web PKI roots plus an
optional `client.server_ca_cert`). The private CA returned at enrollment signs **client**
certificates only; it is not the trust anchor for the listener.

Every request and WebSocket upgrade on the device API is checked in this order; a rejected
certificate is audited and answered `{"type":"error","message":"mTLS authentication failed"}`:

1. The certificate parses, is not a CA, is within validity and verifies against the private CA,
   else `401` (behind the proxy, missing or invalid headers are also `401`).
2. Its serial belongs to an enrolled device. Otherwise `403` if the device it was issued to has been
   deleted, `401` if that device now has another certificate (`500` if the lookup fails).
3. The device is not revoked, else `403`.
4. Its SHA-256 fingerprint equals the stored one, else `401`.

A WebSocket is authenticated once, at the upgrade; afterwards only revocation closes it.

### Device roles

`DeviceRole` is fixed by the enrollment token and kept across renewals.

| Role | Behaviour |
| :--- | :--- |
| `host_node` | Registers as a node on `/v1/ws`; may send all node frames. `coding_start` may only target `auto`, `sandbox`, `local` or `local:<itself>`; session-scoped coding requests are refused for sessions on another host. |
| `mobile` | Registers as a node on `/v1/ws`; may send `node_presence` and `node_rpc_response`. Receives phone `node_rpc_request`s and, with `phone_notify`, `push_event`s (see Delivery). |
| `cli` | Any number of parallel `/v1/ws` connections; no node frames. |
| `web` | Passkey bootstrap only; cannot enroll a device. |

Nodes (`host_node`, `mobile`) keep one live socket per device: a newer connection replaces the
older one, which is closed without a close code and whose pending node calls fail. Advertised
capabilities are intersected with the role's allowed set and, if non-empty, the token's
`capabilities`.

**Refused for every device** (a `Reply` of type `error`, audited): `device_create_enroll_token`,
`device_revoke`, `passkey_bootstrap_create`, all `host_*` and all `phone_*` requests (local socket
only; the latter two families back the agent's tools). `device_list`, `audit_list` and
`server_ca_info` are allowed. Other internal requests (`thread_*`, `notify_hold`, `*_reload`) and
the `ask` fields `caller`, `caller_cwd`, `depth`, `orchestrated_session_id`, `thread_hop`,
`distill`, `schedule_id`, `automated`, `suppress_token` are not refused but are for internal
callers: leave them unset (`automated: true` runs the turn on the API-key agent; `caller` hides it
from `attach`). The server overwrites `origin.device_id` and fills `origin.host`/`platform` from the
device record.

## Enrollment, renewal, revocation

**Token.** The operator mints one with `hey-computer server enroll-token --name <n> --role
<host-node|mobile|cli> [--cap <c>]… [--ttl <s>]` on the server's local socket, or in the dashboard
with step-up. Name 1..=64 bytes; lifetime default `server.enrollment_ttl_secs` (600 s), clamped to
60..=3600 s. Shown once with `ca_fingerprint`; stored only as a hash.

**Enroll.** Generate a key pair and PKCS#10 CSR on the device (bundled clients use ECDSA P-256), then
`POST https://hc.example.com/api/v1/enroll` with `EnrollRequest`; no client certificate, the token is
the credential. The server keeps only the CSR's public key and sets `CN=<device id>`, `OU=<role>`,
no SANs, `clientAuth` EKU, a random serial, validity from 5 min ago to `server.cert_validity_days`
(default 90, 1..=365). Checks in order: rate limit (`429`), empty token (`400`), **claim the token**
(single use; `401 invalid or expired enrollment token`), `web` token (`400`), CSR
(`400 invalid CSR: …`). The claim consumes the token, so any later failure burns it. Each enrollment
creates a new device `dev-<32 hex>`. Store the private key and the `EnrollResponse`;
`GET /v1/whoami` with the new certificate confirms mTLS works.

**Renew.** `POST /v1/cert/renew` with `CertRenewRequest` (CSR for a new key), authenticated with the
current, still-valid certificate; returns an `EnrollResponse` for the same device. The stored serial
and fingerprint are replaced before the response is sent, so the old certificate gets `401` from
then on: persist the new key before sending and the certificate on arrival; a lost response means
re-enrolling. Open WebSockets survive. The host node renews when fewer than
`node.cert_renew_before_days` (default 14, 1..=60) remain.

**Revoke** (`server revoke`, dashboard, or local `device_revoke`) is immediate and final: HTTP gets
`403`; open `/v1/ws` and PTY sockets close with `4403 device revoked` (the PTY's terminal is
terminated first); a node's pending calls fail. Stop reconnecting on `403` or `4403`. A revoked
device keeps its name until it is deleted in the dashboard; its certificate gets `403` after that too.

## Transports

| Route | Use | Notes |
| :--- | :--- | :--- |
| `POST /v1/rpc` | One result | Returns the **last** `Reply` as one object. Refuses `ask` with `stream: true`, `attach`, `widget_action`, `read_aloud`, `notify_hold` (`400`). |
| `POST /v1/rpc/ndjson` | One streaming request | `application/x-ndjson`, one `Reply` per line; the body ends when the request finishes. |
| `GET /v1/ws` | Many requests per connection | Frame protocol below. |

Errors before a request runs (auth, a body that is not a valid `Request`) are HTTP errors. Once the
daemon runs it, refusals are a `Reply` of type `error`: status `200` on `/v1/rpc`, a line on NDJSON,
a `reply` frame on `/v1/ws`.

**Compatibility.** `Request` and nested types with `additionalProperties: false` reject unknown
fields: an unknown field or `type` is a parse error (`400 invalid request JSON: …`, or an `error`
frame with the `req_id` of the request). A server with a `protocol_version` below `3` leaves the
`req_id` out of that frame, so nothing tells which request it means: do not end the others for it.
The only version on the wire is that `protocol_version` in the WebSocket `hello` (currently `3`),
and `Reply` and frames have no catch-all variant: to survive a newer server, ignore unknown
properties and treat unknown `type`/`op` values as opaque.

### Lifecycle of an `ask`

| Mode | Replies |
| :--- | :--- |
| neither `wait` nor `stream` | `accepted {id}`; the answer is delivered by presentation (see Delivery) |
| `wait: true` | `accepted`, then `answer` or `failed` |
| `stream: true` (wins over `wait`) | `accepted`, any of `progress`, `chunk`, `widget`, `status_note`, `question`, `question_cleared`, `inbox_queued`, `reset`, then `answer` or `failed` |

- Refused before it starts: one `error`, no `accepted` (e.g. JSON-encoded `text` over 256 KiB,
  `new` with `reply_to`, `caller` without `wait`/`stream`, unknown profile, bad attachment).
- `accepted.id` is the **turn** id; the conversation id is in `answer`, `question`,
  `thread_snapshot` and `history_feed`. `reply_to: <id>` continues a conversation; `new: true`
  forces a new one.
- `progress` with `taken {turn_id, as}`: turn `turn_id`, which was running, took this follow-up in,
  as the `answer` to its question or `absorbed` from its inbox (read any other word as `absorbed`).
  It comes once, and before any text: the rest of the stream, to its `answer` or `failed`, repeats
  what the streams of `turn_id` say.
- `reset {id}`: discard the chunks and widgets streamed so far for that turn.
- `question`: answer with `answer_question {conversation_id, answer}`; then `question_cleared`. An
  `ask` with `reply_to` that conversation is its answer too, also with `interrupt: true`: while a
  question is open nothing can be nudged, so do not offer it.
- `inbox_queued` and `thread_snapshot.queued_messages`: a message with a `turn_id` waits for its
  turn, and `cancel {id: turn_id}` takes it back. One from another thread has none.
- A cancelled turn ends with `failed` reason `cancelled`; a server shutdown with `agent_down`.

**Disconnecting** (closing the NDJSON response or the WebSocket, or `cancel_request`) closes the
reply channel. `ask` with `wait: true`, or with `stream: true` and `caller`: the turn is cancelled
and coding sessions it started stop. `ask` with `stream: true` and no `caller`: the turn keeps
running and is presented as if asked without `wait`. `attach`: the observer leaves. `read_aloud`:
speech stops.

**Cancelling.** `cancel {id}` with a turn or conversation id replies `cancelled {id}` (`id: null` if
nothing matched); coding sessions started by the turn stop unless `keep_coding: true`. `cancel`
without `id` only stops the server's speech output.

**Re-attaching.** `attach {conversation_id}` (NDJSON or WebSocket) replies `thread_snapshot`, then
live updates until `answer` or `failed`. The stream can also end without a terminal reply; then look
the turn up again. Errors: `thread #N is not active`, `… is not currently running`, `… cannot be
observed` (hidden, restricted or `caller` turns). `history_feed.active_threads` lists up to 20
running, queued or `needs_attention` turns; finished results come from `turn_get` or
`conversation_get`.

**Lists.** `history_feed` answers with `active_threads` (questions, then running, then queued),
`items`, the newest `limit` conversations that are over, the newest first, and `older_unseen`, up to
20 older ones with the mark `unseen`. That one is left out when it is empty, and always for a `query`
and with `no_threads`. Two marks are left out when they are false:

- `unseen: true`: the conversation has an answer that nobody has opened on any device. Show it after
  the active ones and before the days, together with `older_unseen`. An item is in its place by time,
  so move it yourself. A new answer of a schedule takes the mark from that schedule's earlier runs.
- `failed: true`: the turn that ended last has failed. It stays in its place by time. Without
  `include_failed` the item is then about the newest turn with an answer, and a conversation that
  has none is missing. With it the item is about the newest turn, whose `status` can also be
  `cancelled`.

The apps of this repository show the same state in the same way. Only what is active has a mark in
front of the title, so the titles of each group begin below each other:

| State | Mark | Second line |
| :--- | :--- | :--- |
| a question is open | `?` in front of the title; the row is filled with the color for what needs somebody | the question, in bold; a yes-or-no question has its two answers below it, as wide as the row |
| running | a moving shape in front | the newest step |
| queued | a small gray dot in front | `list.queued` |
| failed | no shape: a red `!` in front of the second line | `turn.failed`, in the error color |
| stopped | none | `turn.cancelled` |
| `unseen` | a dot in the primary color at the end, the title in bold | the beginning of the answer |
| else | none | the beginning of the answer |

**Composer.** One button, by what is there. While a question is open it is empty: dictate; with text:
send the text as the answer (`turn.sendAnswer`, in words where there is room). While a turn runs it is
empty: stop; with text: queue it. Else it is empty: dictate; with text: send. Whenever a turn is open
and the button does not stop it, stopping is in a second place, such as the menu of the conversation.

**Seen.** Send `turn_seen {id}` (on `POST /v1/rpc` too) with the newest turn that a person has on the
screen: when a conversation is opened, and when an answer ends in the one that is open while the app
is in front. The reply is `ok`, also if nothing was unseen. It counts for that turn and all that its
conversation said before, on all devices; an answer that came later stays unseen. An open stream,
`turn_get`, `conversation_get` and a notification count for nothing, since nobody may look. Two things
need no call: a request with `wait: true`, and a person's next message in the conversation. Failed,
cancelled and suppressed turns are never unseen, nor is what was finished before the server knew this
call. A server that does not know it answers with an error: leave the mark out then. On a WebSocket
send it only to a server with `protocol_version` `3` or newer (see Compatibility).

**Long conversations.** `conversation_get {id, limit}` returns the newest `limit` completed turns,
oldest first, and `has_more` if there are older ones. For those, ask again with `before` set to the id
of the first turn received. Without `limit` it returns all. A reply whose turns would be longer than
16 MiB of JSON has fewer of them and `has_more`, also without `limit`, and always at least one.

**Keep-alive.** Turns can be silent for minutes, so no short read timeouts on streams. `/v1/ws` answers
`ping {ts_ms}` with `pong`, and WebSocket pings as every endpoint does. The server sends WebSocket
pings to `host_node` devices only, every 15 s, and closes such a connection when nothing at all
arrived from it for 45 to 60 s: answer pings (most libraries do while the socket is read) and never
stop reading for that long. Connections of other roles are not pinged and have no idle timeout.

### Limits

| Limit | Value |
| :--- | :--- |
| HTTP body, both listeners | 24 MiB (`MAX_REQUEST_LINE`), else plain-text `413` |
| `/v1/ws` message | 24 MiB, in one frame or several; larger ends the connection, no `error` frame |
| `ask.text`, JSON-encoded | 256 KiB (`MAX_PROMPT_TEXT_BYTES`) |
| Attachments per `ask` | 8; text 512 KiB UTF-8; image 10 MiB (PNG/JPEG/WebP/GIF by magic bytes); 16 MiB raw total |
| In-flight requests per `/v1/ws` | 32 (`MAX_CONCURRENT_WS_REQUESTS`) |
| `req_id` | 1..=128 bytes, not blank |

Send attachments inline (`text` or `data_base64`) with `path` empty: a non-empty `path` is read from
the server's own file system. `name` is cut to its last component, at most 128 characters.

## `/v1/ws` frame protocol

JSON **text** frames, `WsClientFrame` / `WsServerFrame`, tagged by `op`. The server first sends
`hello {protocol_version, device_id, role}`.

- **Requests.** `request {req_id, request}` → `reply {req_id, reply}`…, then one `done {req_id}`.
  Use a fresh `req_id` per request: an id leaves the in-flight set only when its task finishes,
  which can be just after `done`.
- **`cancel_request {req_id}`** closes that reply channel (effects above) and is answered by `done`;
  an unknown or finished `req_id` is ignored.
- **Errors** are `error {req_id?, message}` frames; the connection stays open and no `done` follows.
  `req_id` is set for an invalid, duplicate in-flight or over-cap `req_id`; absent for invalid JSON,
  unknown `op`, an unparsable `Request`, a binary frame, or a node frame the role may not send.
- **Node frames.** Client→server `node_presence`, `node_rpc_response` (nodes), `dismiss_event`,
  `coding_event` (`host_node` only); server→client `node_rpc_request`, `push_event`.
- **Closing.** A client close stops every in-flight request as `cancel_request` would. Revocation:
  `4403 device revoked`. Replacement by a newer connection: closed without a code. A silent
  `host_node` (see Keep-alive): the connection just ends.

## PTY: `GET /v1/coding/{id}/pty`

WebSocket to the terminal of a running **sandbox** coding session; any role. `{id}` must match
`^[A-Za-z0-9][A-Za-z0-9_-]*$`, 1..=64 bytes. `cols`/`rows` (default 80×24) are clamped to 1..=500 and
1..=200. Refusals before the upgrade carry a JSON `error` body: `400` invalid id or not a sandbox
session; `404` no such session or sandbox not active; `409` session transitioning or a terminal
already attached (one per session); `502` reading the session failed; `503` no PTY or sandbox
backend.

**Attaching takes the session over**: the orchestrator's agent connection closes, the terminal
resumes the CLI's conversation, and the session becomes owner `user`, status `handed_off`. If there
is no conversation id yet or the terminal fails to open, the previous state is restored and the
client gets an `error` frame and close `1011`.

**Frames.** Binary: raw terminal bytes (input written with a 5 s timeout; output in chunks of up to
16 KiB). Text: `PtyClientControl` (`resize {cols, rows}`, clamped) and `PtyServerControl`
(`exit {code}`, `error {message}`). A bad control frame or failed resize gets `error`; the socket
stays open. A frame over 64 KiB (`MAX_PTY_FRAME_BYTES`) gets `error` and close `1009`; messages over
128 KiB end the connection without an `error`.

| Event | Client sees |
| :--- | :--- |
| Terminal exits | `exit {code}` (`-1` if unknown within 2 s), close `1000` |
| Session stopped | Close `1000`, no `exit` |
| Device revoked | Terminal terminated, close `4403` |
| Write failed or exceeded 5 s | `error`, connection ends |
| Client closes | Terminal terminated |

## Errors and rate limiting

Handler errors and daemon refusals are `ReplyError`: `{"type":"error","message":"…"}`. Device API
statuses: `200` (success and every daemon refusal), `400` (invalid body, streaming request on
`/v1/rpc`, `invalid CSR:`, PTY), `401`/`403` (certificate rejected / revoked), `404` (`whoami`
record or PTY session missing), `409`/`502`/`503` (PTY), `413`, `500` (device lookup failed,
`/v1/rpc` produced no reply, renewal not stored). Framework rejections are plain text: `400` (bad
upgrade or query, malformed JSON on `/api/v1/enroll`), `413`, `415` and `422` (wrong content type
or shape on `/api/v1/enroll`), `426`. `/v1/rpc`, `/v1/rpc/ndjson` and `/v1/cert/renew` parse bodies
themselves (JSON `400`, any `Content-Type`).

The device API has no rate limit. `/api/v1/enroll` shares the dashboard's auth limiter:
`server.auth_rate_limit_per_min` (default 20, 1..=1000) per client IP in a sliding 60 s window,
`429 rate limit exceeded`; at most 4096 IPs are tracked and new IPs are refused while the table is
full. The client IP is the TCP peer, unless `trust_proxy_mtls_headers` is set and the peer is
loopback: then the rightmost address of the last `X-Forwarded-For`, else a single `X-Real-IP`.
Responses carry `Cache-Control: no-store` unless the handler set its own.

## Delivery and known gaps

**Delivery** of answers not returned on the request's connection (`ask` without `wait`/`stream`, or
a detached stream; `src/server/routing.rs`):

- Turns from a `mobile` device that has connected since server start: completions, questions and
  failures go to it as `push_event`, buffered per device (32 events, 24 h) and flushed when it sends
  `node_presence` with `phone_notify`. Scheduled-turn completions and schedule notices go to every
  online `mobile` with `phone_notify`; the last 32 (24 h) are replayed on reconnect.
- Otherwise (scheduled turns too) fast or voice completions and failures go to the origin
  `host_node`; slower ones, questions and drafts to the most active unlocked `host_node`. Status goes
  only to the origin, dropped if offline. Everything but status and dismissals is a
  `node_rpc_request` (`present`); if a node fails it, the next one is tried.
- An item no `host_node` can take waits in memory (64 items, 24 h, the latest per conversation) until
  one is unlocked and has `present`. A `cli` client gets nothing unsolicited: hold a stream or poll
  (`history_feed`, `turn_get`).
- `item` arrives finished: show `title` and `body`, copy `text` (or `body` if absent), and offer
  those `actions` whose `id` you know. New fields and ids can appear; ignore them.

**Untyped fields** (any JSON): `ReplyCodingResult.payload`, `ReplyPhoneResult.data`,
`NodeRpcResultPhoneJson.data`, `RequestCodingAnswer.answers`, `NodeRpcCodingAnswer.answers`,
`CodingPendingQuestion.requested_schema`, `WidgetSpec.data` (per `kind`), `AuditEvent.meta`.

**Cards**: draw `WidgetSpec.view` (a `Card`), not `data`. An older daemon sends none: show the title.
A newer one may send elements, actions, icons and tones that the schema does not name: draw the
children of an unknown element, disable a control with an unknown action, and decode `view` apart from
the reply, so that a tree you cannot read costs one card. `tests/fixtures/widgets` has examples.

**`cover`, `course` and `stepper`** (`weather`, `recipe`) have `children` that say the same with older
elements, for a client that does not know them. If you draw the element, leave its `children` out. A
`cover` that comes first takes the place of the card's `title` and `subtitle`. The `cover` of a point
of a `course` takes the place of the card's while the point is chosen, which is never sent. An item
with a `portion` shows `amounts[value - min]` and `units[value - min]` of the stepper named in `of`
(without `of` the only entry) in front of its title, and no `meta`.

**The picture of a `cover`** is an https address (`url`) that you load yourself, or a file of the
owner's vault: then there is no `url` but `stored: true`, with `alt`. Ask for it by the card, never by
a name: `widget_picture {turn_id, widget_id, rev, etag?}` with the `WidgetSpec.rev` of the card you
show. One `widget_picture` answers, on `POST /v1/rpc` too. `outcome: sent` has `mime`, `data_base64`
(at most 10 MiB decoded) and `etag`; send that one the next time, and `unchanged` says that your copy
is still right. `missing`, or an outcome you do not know: there is no such card, it has changed, or the
file is not there now. Draw the card without a picture then, as you do until the picture is there, and
do not ask again for this drawing of it. Ask again when the card is opened again: a photo can come
later than its note. `turn_id` is the id that brought you the card, also that of a message which a
running turn took in. Keep the picture only in the app's own cache. Who may read the turn may ask; a sandbox may not.

**Placing cards**: a line `::widget[<name>]` in the Markdown of an answer is the place of a card, not
text. A card takes the free line with its name (`slot`, or `id` without one), or else the first free
one with its `kind`. Cards without a line go below the answer, and a line without a card shows
nothing. `tests/fixtures/widget-slots.json` has the cases.

**Cards that are over**: the inputs are read-only if `state` is not `active`. Of the cards of one
`group` in a conversation only the newest is live: disable the controls of the older ones.

**Using a card**: a control whose action is `host` (or `submit`, which only an older server sends) is `widget_action {turn_id, widget_id,
rev, control, values, action_id}`. `rev` is the `WidgetSpec.rev` of the card you show, `values` holds
every input of the card, and `action_id` (8 to 64 of `A-Za-z0-9_-`) is new for each press; send the
same one again only if the answer was lost. An action without a turn answers with one
`widget_action_result`. One that starts a turn (`sends`) answers like `ask` with
`stream: true`, and if it changed the card, a `widget_action_result` with `started_turn` and the new
card comes just before `answer`; a refusal is one `widget_action_result` instead of `accepted`.
`repeated: true` means that it was done before, and no stream follows. Replace your cards with those
in `widgets`. `reason: changed` or `superseded`: show the card again and let the person decide.
`prompt`, `compose` and `url` are yours to carry out. Dashboard sessions and sandboxes are refused.

**Strings with a closed value set**: `RequestCodingAnswer.action` (`accept`, `decline`, `cancel`),
`TurnRecord.fail_reason` (a `FailReason`), `RequestCodingStart.target`/`RequestCodingList.target`
(`auto`, `sandbox`, `local`, `local:<host or device id>`), `DeviceRecord.capabilities`
(`NodeCapabilities` flag names), `ReplyDraftResumed.status`.

**Not expressible in OpenAPI**: NDJSON framing (the `Reply` schema is one line, not the body); the
two WebSocket protocols (path prose plus the `x-websocket` extension naming the frame schemas);
which `Reply` types answer which `Request`.
