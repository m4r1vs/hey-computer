//! OpenAPI 3.1 description of the device API: the mandatory-mTLS listener
//! (`api_router`) plus the one dashboard route a device uses before it has a
//! certificate (`POST /api/v1/enroll`). `hey-computer debug openapi` prints it;
//! `docs/openapi.json` is that output, committed so app code can be generated
//! from it.
//!
//! The document is assembled here rather than derived from the router: the
//! interesting part of four of the seven routes is a JSON or frame protocol
//! that OpenAPI operations cannot express, and an OpenAPI router integration
//! would be a large dependency for seven routes. So the component schemas come
//! from the Rust wire types through `schemars`, and the paths, status codes and
//! descriptions are written by hand from the handlers in `http.rs`, `ws.rs`
//! and `pty_ws.rs`.
//!
//! Schemas are generated twice: with the deserialize contract for what a
//! client sends and with the serialize contract for what it receives, because
//! `#[serde(default)]` and `skip_serializing_if` fields are optional in one
//! direction and not the other. A type whose two schemas differ (also through
//! a type it references) is published twice; the received copy carries the
//! suffix `Out`. Internally tagged enums become `oneOf` lists of named
//! `<Enum><Variant>` components with a `discriminator`, which is what code
//! generators need to produce sealed types.
//!
//! The tests catch: the committed file drifting from the generator (any change
//! to a wire type), dangling `$ref`s, incomplete discriminator mappings,
//! serialized values with properties their variant schema does not declare,
//! and a documented path that is no longer routed. They do not catch a route
//! added to the routers but not here, nor status codes or prose that no longer
//! match a handler.

use std::collections::BTreeSet;

use schemars::generate::{SchemaGenerator, SchemaSettings};
use serde_json::{Map, Value, json};

use crate::coding::pty::{MAX_PTY_COLS, MAX_PTY_ROWS, MIN_PTY_COLS, MIN_PTY_ROWS};
use crate::protocol::{
    MAX_REQUEST_LINE, Reply, Request, WS_PROTOCOL_VERSION, WsClientFrame, WsServerFrame,
};
use crate::server::http::{CertRenewRequest, EnrollRequest, EnrollResponse};
use crate::server::pty_ws::{
    MAX_PTY_FRAME_BYTES, PtyClientControl, PtyServerControl, WS_CLOSE_MESSAGE_TOO_BIG,
    WS_CLOSE_REVOKED,
};
use crate::store::DeviceRecord;

const REF_PREFIX: &str = "#/components/schemas/";
/// Suffix of the received copy of a type whose sent and received schemas differ.
const RECEIVED_SUFFIX: &str = "Out";
const SECURITY_SCHEME: &str = "mutualTLS";

/// Command that regenerates `docs/openapi.json`.
pub const REGENERATE_COMMAND: &str = "cargo run --quiet -- debug openapi > docs/openapi.json";

/// The OpenAPI document, keys sorted at every level.
pub fn openapi_document() -> Value {
    let schemas = Schemas::generate();
    let mut doc = json!({
        "openapi": "3.1.0",
        "jsonSchemaDialect": "https://json-schema.org/draft/2020-12/schema",
        "info": info(),
        "servers": [
            {
                "url": "https://api.hc.example.com",
                "description": "Device API listener (`server.api_listen`). TLS 1.3, ALPN `http/1.1` only; the handshake requires a client certificate issued by the server's private CA."
            },
            {
                "url": "https://hc.example.com",
                "description": "Dashboard listener (`server.dashboard_listen`). A device uses it only for `POST /api/v1/enroll`."
            }
        ],
        "security": [{ SECURITY_SCHEME: [] }],
        "paths": paths(&schemas),
        "components": {
            "securitySchemes": {
                SECURITY_SCHEME: {
                    "type": "mutualTLS",
                    "description": "Client certificate issued by `POST /api/v1/enroll` or `POST /v1/cert/renew`. On a direct TLS listener the handshake fails without a certificate from the server's CA. Each request then looks the device up by certificate serial and compares the certificate's SHA-256 fingerprint with the enrolled one: an unknown serial or a mismatched fingerprint gets 401, a revoked device 403. With `server.trust_proxy_mtls_headers` a reverse proxy on loopback may terminate TLS and forward the verified certificate in headers instead; then a missing or foreign certificate also gets 401."
                }
            },
            "schemas": Value::Object(schemas.defs),
        },
    });
    sort_keys(&mut doc);
    doc
}

/// [`openapi_document`] as written to `docs/openapi.json`: two-space indent,
/// trailing newline.
pub fn to_pretty_string(doc: &Value) -> String {
    let mut out = serde_json::to_string_pretty(doc).expect("a JSON value always serializes");
    out.push('\n');
    out
}

fn info() -> Value {
    json!({
        "title": "hey-computer device API",
        "version": env!("CARGO_PKG_VERSION"),
        "license": { "name": env!("CARGO_PKG_LICENSE"), "identifier": env!("CARGO_PKG_LICENSE") },
        "description": "The API an enrolled device (phone app, CLI client, host node) uses to talk to a hey-computer server. It covers the mandatory-mTLS device listener and the enrollment route on the dashboard listener. The bundled web dashboard's own REST routes are internal to that app and not part of this contract.\n\nMost functionality goes through one envelope: a `Request` object (discriminated by `type`) answered by one or more `Reply` objects (also discriminated by `type`), sent over `POST /v1/rpc`, `POST /v1/rpc/ndjson` or the `/v1/ws` WebSocket. Some request types are refused for device callers; they answer with a `Reply` of type `error`.\n\nGenerated by `hey-computer debug openapi`; types suffixed `Out` are the received form of a type whose sent form differs (fields that are optional when sent are always present when received, or the reverse).",
    })
}

/// Component schemas for both contracts, merged under one namespace.
struct Schemas {
    defs: Map<String, Value>,
    /// Sent-side names whose received copy is published as `<name>Out`.
    renamed: BTreeSet<String>,
}

impl Schemas {
    fn generate() -> Self {
        let mut sent = generator(false);
        sent.subschema_for::<Request>();
        sent.subschema_for::<WsClientFrame>();
        sent.subschema_for::<PtyClientControl>();
        sent.subschema_for::<EnrollRequest>();
        sent.subschema_for::<CertRenewRequest>();
        let mut sent = sent.take_definitions(true);

        let mut received = generator(true);
        received.subschema_for::<Reply>();
        received.subschema_for::<WsServerFrame>();
        received.subschema_for::<PtyServerControl>();
        received.subschema_for::<EnrollResponse>();
        received.subschema_for::<DeviceRecord>();
        let mut received = received.take_definitions(true);

        for defs in [&mut sent, &mut received] {
            hoist_tagged_variants(defs);
            documented_string_enums(defs);
        }
        let mut schemas = merge(sent, received);
        schemas
            .defs
            .values_mut()
            .for_each(normalise_integer_formats);
        schemas
    }

    fn sent(&self, name: &str) -> Value {
        assert!(self.defs.contains_key(name), "no schema `{name}`");
        schema_ref(name)
    }

    fn received(&self, name: &str) -> Value {
        if self.renamed.contains(name) {
            return self.sent(&format!("{name}{RECEIVED_SUFFIX}"));
        }
        self.sent(name)
    }
}

fn generator(serialize: bool) -> SchemaGenerator {
    let settings = SchemaSettings::draft2020_12().with(|s| {
        s.definitions_path = "/components/schemas".into();
        s.meta_schema = None;
    });
    if serialize {
        settings.for_serialize().into_generator()
    } else {
        settings.for_deserialize().into_generator()
    }
}

fn schema_ref(name: &str) -> Value {
    json!({ "$ref": format!("{REF_PREFIX}{name}") })
}

/// The property name of an internally tagged enum (`#[serde(tag = "…")]`):
/// every `oneOf` member is an object requiring the same property, which holds
/// a string `const`. It is `anyOf` for an enum with an untagged variant, also
/// when that one is left out of the schema (`widget::Node`).
fn internal_tag(schema: &Value) -> Option<String> {
    let members = schema
        .get("oneOf")
        .or_else(|| schema.get("anyOf"))?
        .as_array()?;
    let mut common: Option<BTreeSet<String>> = None;
    for member in members {
        let props = member.get("properties")?.as_object()?;
        let required = member.get("required")?.as_array()?;
        let tags: BTreeSet<String> = props
            .iter()
            .filter(|(name, prop)| {
                prop.get("const").is_some_and(Value::is_string)
                    && required.iter().any(|r| r.as_str() == Some(name.as_str()))
            })
            .map(|(name, _)| name.clone())
            .collect();
        common = Some(match common {
            None => tags,
            Some(prev) => prev.intersection(&tags).cloned().collect(),
        });
    }
    let common = common?;
    (common.len() == 1).then(|| common.into_iter().next().expect("one element"))
}

fn pascal_case(snake: &str) -> String {
    snake
        .split('_')
        .map(|part| {
            let mut chars = part.chars();
            chars.next().map_or_else(String::new, |first| {
                first.to_uppercase().chain(chars).collect::<String>()
            })
        })
        .collect()
}

/// Replace the inline variants of every internally tagged enum with
/// `$ref`s to `<Enum><Variant>` components and add a `discriminator`.
fn hoist_tagged_variants(defs: &mut Map<String, Value>) {
    let enums: Vec<(String, String)> = defs
        .iter()
        .filter_map(|(name, schema)| internal_tag(schema).map(|tag| (name.clone(), tag)))
        .collect();
    for (name, tag) in enums {
        let schema = defs.get_mut(&name).expect("listed above");
        if let Some(members) = schema.as_object_mut().and_then(|s| s.remove("anyOf")) {
            schema["oneOf"] = members;
        }
        let members = schema
            .get_mut("oneOf")
            .and_then(Value::as_array_mut)
            .map(std::mem::take)
            .expect("internal_tag checked oneOf");
        let mut refs = Vec::with_capacity(members.len());
        let mut mapping = Map::new();
        let mut hoisted = Vec::with_capacity(members.len());
        for member in members {
            let value = member["properties"][&tag]["const"]
                .as_str()
                .expect("internal_tag checked the const")
                .to_string();
            let variant = format!("{name}{}", pascal_case(&value));
            refs.push(schema_ref(&variant));
            mapping.insert(value, json!(format!("{REF_PREFIX}{variant}")));
            hoisted.push((variant, ref_siblings_to_all_of(member)));
        }
        schema["oneOf"] = Value::Array(refs);
        schema["discriminator"] = json!({ "propertyName": tag, "mapping": mapping });
        for (variant, member) in hoisted {
            assert!(
                !defs.contains_key(&variant),
                "hoisted variant `{variant}` collides with an existing schema"
            );
            defs.insert(variant, member);
        }
    }
}

/// A newtype variant (`Reply::Status(Status)`) comes out as a `$ref` with the
/// tag property next to it. Valid in 2020-12, but code generators ignore one
/// of the two, so spell it as `allOf`.
fn ref_siblings_to_all_of(mut member: Value) -> Value {
    let Some(map) = member.as_object_mut() else {
        return member;
    };
    let Some(target) = map.remove("$ref") else {
        return member;
    };
    let description = map.remove("description");
    let mut out = json!({ "allOf": [{ "$ref": target }, Value::Object(std::mem::take(map))] });
    if let Some(description) = description {
        out["description"] = description;
    }
    out
}

/// A unit-only enum with doc comments on its variants comes out as `oneOf` of
/// string `const`s, which generators turn into an empty class. Spell it as a
/// plain string `enum`; the variant docs move to `x-enum-descriptions`, which
/// openapi-generator understands, and into the description.
fn documented_string_enums(defs: &mut Map<String, Value>) {
    for schema in defs.values_mut() {
        let Some(members) = schema.get("oneOf").and_then(Value::as_array) else {
            continue;
        };
        // schemars groups the undocumented variants into one `enum` member.
        let string_values = |m: &Value| -> Option<Vec<(Value, String)>> {
            let map = m.as_object()?;
            let known =
                |k: &String| matches!(k.as_str(), "type" | "const" | "enum" | "description");
            if map.get("type")?.as_str()? != "string" || !map.keys().all(known) {
                return None;
            }
            let doc = map
                .get("description")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .replace('\n', " ");
            match (map.get("const"), map.get("enum")) {
                (Some(c @ Value::String(_)), None) => Some(vec![(c.clone(), doc)]),
                (None, Some(Value::Array(values))) if values.iter().all(Value::is_string) => {
                    Some(values.iter().map(|v| (v.clone(), doc.clone())).collect())
                }
                _ => None,
            }
        };
        let Some(entries) = members
            .iter()
            .map(string_values)
            .collect::<Option<Vec<_>>>()
            .map(|groups| groups.concat())
        else {
            continue;
        };
        if entries.is_empty() {
            continue;
        }
        let (values, docs): (Vec<Value>, Vec<String>) = entries.into_iter().unzip();
        let mut description = schema
            .get("description")
            .and_then(Value::as_str)
            .map(|d| format!("{d}\n\n"))
            .unwrap_or_default();
        for (value, doc) in values.iter().zip(&docs).filter(|(_, doc)| !doc.is_empty()) {
            description.push_str(&format!(
                "- `{}`: {doc}\n",
                value.as_str().unwrap_or_default()
            ));
        }
        let map = schema.as_object_mut().expect("has oneOf, so an object");
        map.remove("oneOf");
        map.insert("type".into(), json!("string"));
        map.insert("enum".into(), Value::Array(values));
        map.insert("x-enum-descriptions".into(), json!(docs));
        map.insert("description".into(), json!(description.trim_end()));
    }
}

/// schemars marks unsigned and pointer-sized integers with formats outside the
/// OpenAPI registry (`uint64`, `uint`, `uint8`, …); openapi-generator's Kotlin
/// generator turns those into `Int`, too narrow for ids and timestamps. Use the
/// registered format wide enough for the value range; the `minimum`/`maximum`
/// schemars emits next to it keep the unsigned bound.
fn normalise_integer_formats(value: &mut Value) {
    match value {
        Value::Object(map) => {
            if let Some(format) = map.get_mut("format") {
                let wide = match format.as_str() {
                    Some("uint64" | "uint" | "int" | "uint32") => Some("int64"),
                    Some("uint16" | "uint8" | "int16" | "int8") => Some("int32"),
                    _ => None,
                };
                if let Some(wide) = wide {
                    *format = json!(wide);
                }
            }
            map.values_mut().for_each(normalise_integer_formats);
        }
        Value::Array(items) => items.iter_mut().for_each(normalise_integer_formats),
        _ => {}
    }
}

/// Rewrite `$ref`s and discriminator mappings that point at a name in
/// `renamed` to its received copy.
fn rename_refs(value: &mut Value, renamed: &BTreeSet<String>) {
    let rename = |target: &mut Value| {
        if let Some(name) = target.as_str().and_then(|s| s.strip_prefix(REF_PREFIX))
            && renamed.contains(name)
        {
            *target = json!(format!("{REF_PREFIX}{name}{RECEIVED_SUFFIX}"));
        }
    };
    match value {
        Value::Object(map) => {
            if let Some(target) = map.get_mut("$ref") {
                rename(target);
            }
            if let Some(mapping) = map
                .get_mut("discriminator")
                .and_then(|d| d.get_mut("mapping"))
                .and_then(Value::as_object_mut)
            {
                mapping.values_mut().for_each(rename);
            }
            map.iter_mut()
                .filter(|(key, _)| key.as_str() != "$ref" && key.as_str() != "discriminator")
                .for_each(|(_, v)| rename_refs(v, renamed));
        }
        Value::Array(items) => items.iter_mut().for_each(|v| rename_refs(v, renamed)),
        _ => {}
    }
}

/// Merge the two contracts. A shared name stays single when its received
/// schema, with references already redirected to received copies, equals the
/// sent one; otherwise the received schema is added as `<name>Out`. This runs
/// to a fixpoint because a difference propagates to every type referencing it.
fn merge(sent: Map<String, Value>, received: Map<String, Value>) -> Schemas {
    let mut renamed = BTreeSet::new();
    loop {
        let before = renamed.len();
        for (name, schema) in &received {
            let Some(sent_schema) = sent.get(name) else {
                continue;
            };
            if renamed.contains(name) {
                continue;
            }
            let mut redirected = schema.clone();
            rename_refs(&mut redirected, &renamed);
            if &redirected != sent_schema {
                renamed.insert(name.clone());
            }
        }
        if renamed.len() == before {
            break;
        }
    }
    let mut defs = sent;
    for (name, mut schema) in received {
        rename_refs(&mut schema, &renamed);
        if renamed.contains(&name) {
            let out = format!("{name}{RECEIVED_SUFFIX}");
            assert!(
                !defs.contains_key(&out),
                "received copy `{out}` collides with an existing schema"
            );
            defs.insert(out, schema);
        } else {
            defs.entry(name).or_insert(schema);
        }
    }
    Schemas { defs, renamed }
}

/// Sort object keys at every level, independent of whether `serde_json`'s
/// `preserve_order` feature is enabled somewhere in the dependency graph.
fn sort_keys(value: &mut Value) {
    match value {
        Value::Object(map) => {
            let mut entries: Vec<(String, Value)> = std::mem::take(map).into_iter().collect();
            entries.sort_by(|a, b| a.0.cmp(&b.0));
            for (key, mut v) in entries {
                sort_keys(&mut v);
                map.insert(key, v);
            }
        }
        Value::Array(items) => items.iter_mut().for_each(sort_keys),
        _ => {}
    }
}

fn json_content(schema: Value) -> Value {
    json!({ "application/json": { "schema": schema } })
}

fn error_response(s: &Schemas, description: &str) -> Value {
    json!({ "description": description, "content": json_content(s.received("ReplyError")) })
}

fn plain_text_response(description: &str) -> Value {
    json!({
        "description": description,
        "content": { "text/plain": { "schema": { "type": "string" } } },
    })
}

/// Responses every mTLS route can give before its handler does anything else.
fn mtls_error_responses(s: &Schemas) -> Map<String, Value> {
    let mut responses = Map::new();
    responses.insert(
        "401".into(),
        error_response(
            s,
            "The certificate was replaced by a renewal or its fingerprint does not match the enrolled device; behind a trusted proxy also a missing certificate or one not issued by the server's CA. Message: `mTLS authentication failed`.",
        ),
    );
    responses.insert(
        "403".into(),
        error_response(
            s,
            "The device has been revoked, or revoked and then deleted. Message: `mTLS authentication failed`.",
        ),
    );
    responses.insert("500".into(), error_response(s, "The device lookup failed."));
    responses
}

fn websocket_rejections(responses: &mut Map<String, Value>) {
    responses.insert(
        "400".into(),
        plain_text_response(
            "Not a valid WebSocket upgrade request (missing `Connection: upgrade`, `Upgrade: websocket`, `Sec-WebSocket-Version: 13` or `Sec-WebSocket-Key`). Rejected by the framework before authentication.",
        ),
    );
    responses.insert(
        "426".into(),
        plain_text_response("The connection cannot be upgraded. Rejected by the framework."),
    );
}

fn paths(s: &Schemas) -> Value {
    let body_limit_mib = MAX_REQUEST_LINE / (1024 * 1024);
    let pty_frame_kib = MAX_PTY_FRAME_BYTES / 1024;

    let too_large = plain_text_response(&format!(
        "The body exceeds {body_limit_mib} MiB. Rejected by the framework before authentication."
    ));
    let request_body = |description: &str, schema: Value| json!({ "description": description, "required": true, "content": json_content(schema) });

    let mut rpc_responses = mtls_error_responses(s);
    rpc_responses.insert(
        "200".into(),
        json!({
            "description": "The last reply the daemon produced for the request (for an `ask` without `wait`, `accepted`; with `wait: true`, the `answer` or `failed` reply). A request the daemon refuses, including request types not available to device callers, still answers 200 with a reply of type `error`.",
            "content": json_content(s.received("Reply")),
        }),
    );
    rpc_responses.insert(
        "400".into(),
        error_response(
            s,
            "The body is not a valid `Request` (message starts with `invalid request JSON:`), or it is a streaming request (`ask` with `stream: true`, `attach`, `widget_action`, `read_aloud`, `notify_hold`), which needs `/v1/rpc/ndjson` or `/v1/ws`.",
        ),
    );
    rpc_responses.insert("413".into(), too_large.clone());
    rpc_responses.insert(
        "500".into(),
        error_response(
            s,
            "The device lookup failed, or the daemon produced no reply (message `daemon produced no reply`).",
        ),
    );

    let mut ndjson_responses = mtls_error_responses(s);
    ndjson_responses.insert(
        "200".into(),
        json!({
            "description": "Newline-delimited JSON: every line is one `Reply` (the schema below describes one line), in the order the daemon produced them. The body ends when the daemon has finished the request. Most requests produce one line. `ask` with `wait` or `stream` produces `accepted` and ends with `answer` or `failed` (or a single `error` line when the daemon refuses it); with `stream: true`, `progress`, `chunk`, `widget`, `status_note`, `question`, `question_cleared`, `inbox_queued`, `inbox_removed` and `reset` lines come in between. `attach` produces `thread_snapshot`, then live updates, and ends with `answer` or `failed` (a cancelled turn ends with `failed`, reason `cancelled`; a `cancelled` line is only the reply to `cancel` and `thread_cancel`); the body can also end without a terminal line when the thread goes away. `widget_action` produces one `widget_action_result`; if it starts a turn, it produces `accepted` and the lines of an `ask` with `stream: true`, with a `widget_action_result` before the `answer` if the card changed. `read_aloud` produces `speak_started`, then `speak_finished`. Closing the connection early leaves an `ask` with `stream: true` running in the background (unless it sets `caller`; then it is cancelled) and cancels an `ask` with `wait: true` but without `stream`.",
            "content": {
                "application/x-ndjson": { "schema": s.received("Reply") }
            },
        }),
    );
    ndjson_responses.insert(
        "400".into(),
        error_response(
            s,
            "The body is not a valid `Request`; message starts with `invalid request JSON:`.",
        ),
    );
    ndjson_responses.insert("413".into(), too_large.clone());

    let mut ws_responses = mtls_error_responses(s);
    ws_responses.insert(
        "101".into(),
        json!({ "description": "Switching to the WebSocket frame protocol described above." }),
    );
    websocket_rejections(&mut ws_responses);

    let mut pty_responses = mtls_error_responses(s);
    pty_responses.insert(
        "101".into(),
        json!({ "description": "Switching to the PTY frame protocol described above." }),
    );
    websocket_rejections(&mut pty_responses);
    pty_responses.insert(
        "400".into(),
        json!({
            "description": "Not a valid WebSocket upgrade or query string (plain-text body from the framework, before authentication), an invalid session id, or a session that is not a sandbox session.",
            "content": {
                "application/json": { "schema": s.received("ReplyError") },
                "text/plain": { "schema": { "type": "string" } },
            },
        }),
    );
    pty_responses.insert(
        "404".into(),
        error_response(
            s,
            "No coding session with this id, or its sandbox is not active.",
        ),
    );
    pty_responses.insert(
        "409".into(),
        error_response(
            s,
            "The session is being handed over, or already has an active PTY attachment.",
        ),
    );
    pty_responses.insert(
        "502".into(),
        error_response(s, "Reading the coding session failed."),
    );
    pty_responses.insert(
        "503".into(),
        error_response(
            s,
            "The server has no PTY backend, or no sandbox backend is configured.",
        ),
    );

    let mut whoami_responses = mtls_error_responses(s);
    whoami_responses.insert(
        "200".into(),
        json!({
            "description": "The enrolled device record of the calling certificate.",
            "content": json_content(s.received("DeviceRecord")),
        }),
    );
    whoami_responses.insert(
        "404".into(),
        error_response(s, "The device record no longer exists."),
    );

    let mut renew_responses = mtls_error_responses(s);
    renew_responses.insert(
        "200".into(),
        json!({
            "description": "A new client certificate for the same device id and role. The device record now holds the new certificate's serial and fingerprint, so the previous certificate stops authenticating.",
            "content": json_content(s.received("EnrollResponse")),
        }),
    );
    renew_responses.insert(
        "400".into(),
        error_response(
            s,
            "The body is not valid JSON for `CertRenewRequest` (message starts with `invalid request JSON:`) or the CSR is invalid (message starts with `invalid CSR:`).",
        ),
    );
    renew_responses.insert("413".into(), too_large.clone());
    renew_responses.insert(
        "500".into(),
        error_response(
            s,
            "The device lookup or storing the new certificate failed.",
        ),
    );

    let enroll_responses = json!({
        "200": {
            "description": "The device is enrolled. Use `cert_pem` with the CSR's private key as the client certificate for the device API. `ca_cert_pem` (SHA-256 fingerprint `ca_fingerprint`) is the private CA that issued it; it signs client certificates only and is not the trust anchor for the server's own TLS certificate, which a client verifies like any other HTTPS certificate.",
            "content": json_content(s.received("EnrollResponse")),
        },
        "400": {
            "description": "Malformed JSON (plain-text body from the framework); or an empty token, a token for a passkey bootstrap rather than a device, or an invalid CSR (`error` body).",
            "content": {
                "application/json": { "schema": s.received("ReplyError") },
                "text/plain": { "schema": { "type": "string" } },
            },
        },
        "401": {
            "description": "The token is unknown, already used or expired. Message: `invalid or expired enrollment token`.",
            "content": json_content(s.received("ReplyError")),
        },
        "413": too_large,
        "415": plain_text_response("The request has no `Content-Type: application/json`. Rejected by the framework."),
        "422": plain_text_response("The JSON does not match `EnrollRequest` (missing or unknown field, wrong type). Rejected by the framework."),
        "429": {
            "description": "Too many requests from this client IP. The limit is `server.auth_rate_limit_per_min` (default 20) per sliding 60-second window, shared with the dashboard's passkey sign-in routes and other dashboard routes. Only requests whose body parsed count. Message: `rate limit exceeded`.",
            "content": json_content(s.received("ReplyError")),
        },
        "500": {
            "description": "Claiming the token or storing the device failed.",
            "content": json_content(s.received("ReplyError")),
        },
    });

    json!({
        "/v1/rpc": {
            "post": {
                "operationId": "rpc",
                "summary": "Run one request and return its last reply",
                "description": "Runs one `Request` through the daemon and answers with the last `Reply` it produced. Streaming requests are refused; use `/v1/rpc/ndjson` or `/v1/ws` for them.",
                "requestBody": request_body(&format!("One `Request` object, at most {body_limit_mib} MiB."), s.sent("Request")),
                "responses": rpc_responses,
            }
        },
        "/v1/rpc/ndjson": {
            "post": {
                "operationId": "rpcNdjson",
                "summary": "Run one request and stream every reply",
                "description": "Runs one `Request` through the daemon and streams each `Reply` as one line of newline-delimited JSON. Accepts every request type, including streaming ones.",
                "requestBody": request_body(&format!("One `Request` object, at most {body_limit_mib} MiB."), s.sent("Request")),
                "responses": ndjson_responses,
            }
        },
        "/v1/ws": {
            "get": {
                "operationId": "websocket",
                "summary": "Multiplexed WebSocket",
                "description": format!(
                    "Upgrades to a WebSocket that carries JSON text frames: `WsClientFrame` from the client, `WsServerFrame` from the server, both discriminated by `op`.\n\n- The server first sends `hello` with `protocol_version` {WS_PROTOCOL_VERSION} and the device's id and role.\n- `request` runs a `Request` under the client-chosen `req_id` (1 to 128 bytes, unique among the connection's in-flight requests, at most 32 in flight). Each reply arrives as a `reply` frame with that `req_id`, followed by one `done` frame when the request has finished.\n- `cancel_request` stops delivering replies for an in-flight request and answers `done`. On the server this acts like a closed `/v1/rpc/ndjson` connection: an `ask` with `stream: true` keeps running in the background (unless it sets `caller`), an `ask` with `wait: true` is cancelled. Unknown ids are ignored.\n- `ping` is answered by `pong` with the same `ts_ms`. The server sends WebSocket ping frames to host nodes only, every 15 seconds, and ends a host node's connection when nothing at all arrived from it for 45 to 60 seconds. Connections of other roles have no idle timeout.\n- `dismiss_event` and `coding_event` are accepted only from host nodes (device role `host_node`); `node_presence` and `node_rpc_response` are accepted from host nodes and mobile devices (device role `mobile`). The server sends host nodes `node_rpc_request` and `push_event` frames, and sends mobile devices typed phone/device `node_rpc_request` frames, plus `push_event` frames for their own detached turns and scheduled notifications when advertising `phone_notify` (never desktop `push_event`, `exec`, `present`, `gather_context`, or `coding` frames).\n- Problems with a frame are reported as `error` frames (with `req_id` when the problem concerns one request), and the connection stays open: invalid JSON or an unknown `op`, binary frames, a bad or duplicate `req_id`, too many requests in flight, a host-node frame from another role.\n- When the device is revoked the server closes the connection with code {WS_CLOSE_REVOKED}. When the connection closes, every in-flight request is stopped as by `cancel_request`.\n\nMessages over {body_limit_mib} MiB are refused by the WebSocket layer, which ends the connection."
                ),
                "x-websocket": {
                    "clientFrame": s.sent("WsClientFrame"),
                    "serverFrame": s.received("WsServerFrame"),
                },
                "responses": ws_responses,
            }
        },
        "/v1/coding/{id}/pty": {
            "get": {
                "operationId": "codingPty",
                "summary": "Interactive terminal of a sandbox coding session",
                "description": format!(
                    "Upgrades to a WebSocket attached to the terminal of a running sandbox coding session. Only one attachment per session at a time.\n\n- Binary frames carry raw terminal bytes: client to server is terminal input, server to client is terminal output. A binary or text frame over {pty_frame_kib} KiB gets an `error` control frame and the connection is closed with code {WS_CLOSE_MESSAGE_TOO_BIG}.\n- Text frames carry JSON control frames: `PtyClientControl` from the client, `PtyServerControl` from the server, both discriminated by `op`. A text frame that is not a valid `PtyClientControl`, or a resize that fails, gets an `error` frame and the connection stays open.\n- If attaching fails after the upgrade, the server sends an `error` frame and closes with code 1011.\n- When the terminal process exits the server sends `exit` with its exit code (-1 if it could not be read within 2 seconds) and closes with code 1000. When the coding session is stopped it closes with code 1000 and no `exit` frame. When the device is revoked it closes with code {WS_CLOSE_REVOKED}. A terminal read error gets an `error` frame and a close frame without code; a write that fails or takes over 5 seconds gets an `error` frame and the connection ends.\n- Closing the connection terminates the terminal process.\n\nMessages over {} KiB are refused by the WebSocket layer, which ends the connection.",
                    pty_frame_kib * 2
                ),
                "parameters": [
                    {
                        "name": "id",
                        "in": "path",
                        "required": true,
                        "description": "Managed coding session id.",
                        "schema": {
                            "type": "string",
                            "minLength": 1,
                            "maxLength": 64,
                            "pattern": "^[A-Za-z0-9][A-Za-z0-9_-]*$",
                        },
                    },
                    {
                        "name": "cols",
                        "in": "query",
                        "required": false,
                        "description": format!("Initial terminal width, clamped to {MIN_PTY_COLS}..={MAX_PTY_COLS}."),
                        "schema": { "type": "integer", "minimum": 0, "maximum": u16::MAX, "default": 80 },
                    },
                    {
                        "name": "rows",
                        "in": "query",
                        "required": false,
                        "description": format!("Initial terminal height, clamped to {MIN_PTY_ROWS}..={MAX_PTY_ROWS}."),
                        "schema": { "type": "integer", "minimum": 0, "maximum": u16::MAX, "default": 24 },
                    },
                ],
                "x-websocket": {
                    "clientFrame": s.sent("PtyClientControl"),
                    "serverFrame": s.received("PtyServerControl"),
                },
                "responses": pty_responses,
            }
        },
        "/v1/whoami": {
            "get": {
                "operationId": "whoami",
                "summary": "The calling device",
                "description": "Returns the device record the client certificate belongs to.",
                "responses": whoami_responses,
            }
        },
        "/v1/cert/renew": {
            "post": {
                "operationId": "renewCertificate",
                "summary": "Renew the client certificate",
                "description": "Signs a new client certificate for the calling device from a PEM CSR, keeping its device id and role. Validity is `server.cert_validity_days` (default 90).",
                "requestBody": request_body("PEM certificate signing request for the new key.", s.sent("CertRenewRequest")),
                "responses": renew_responses,
            }
        },
        "/api/v1/enroll": {
            "servers": [
                {
                    "url": "https://hc.example.com",
                    "description": "Dashboard listener; enrollment is the only device API route served here."
                }
            ],
            "post": {
                "operationId": "enroll",
                "summary": "Enroll a device",
                "description": "Exchanges a single-use enrollment token (created on the server, for example with `hey-computer server enroll-token`) and a PEM CSR for a client certificate. This route needs no client certificate: the token in the body is the credential. The token is claimed before the CSR is checked, so a request with a valid token but an invalid CSR uses the token up. The device's name, role and capabilities come from the token; `platform` is trimmed and cut to 32 characters. Validity is `server.cert_validity_days` (default 90).",
                "security": [],
                "requestBody": request_body("Enrollment token and PEM certificate signing request.", s.sent("EnrollRequest")),
                "responses": enroll_responses,
            }
        },
    })
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;
    use crate::protocol::{
        ActiveThreadSummary, AgentState, Attachment, AttachmentKind, Base64Data, CallerKind,
        FailReason, HostAskOutcome, HostSummary, InputSource, NodeAgentEvent, NodeAgentTaskState,
        NodeCapabilities, NodeCodingEvent, NodeExecAuth, NodePresence, NodePresentation, NodeRpc,
        NodeRpcResult, OriginContext, PendingQuestion, PushEvent, QuestionKind, Status, StatusNote,
        StatusNoteKind, ThreadRunState, TurnWidget, WidgetActionOutcome, WidgetActionRefusal,
        WidgetSpec,
    };
    use crate::store::{DeviceRole, FailureDeliver, Lane};

    fn schemas(doc: &Value) -> &Map<String, Value> {
        doc["components"]["schemas"]
            .as_object()
            .expect("components.schemas")
    }

    /// Follow `$ref`s to the schema they name.
    fn resolve<'a>(doc: &'a Value, mut schema: &'a Value) -> &'a Value {
        while let Some(target) = schema.get("$ref").and_then(Value::as_str) {
            let name = target
                .strip_prefix(REF_PREFIX)
                .unwrap_or_else(|| panic!("`{target}` does not point into components.schemas"));
            schema = schemas(doc)
                .get(name)
                .unwrap_or_else(|| panic!("dangling `$ref` `{target}`"));
        }
        schema
    }

    /// Properties and required names of an object schema, through `allOf`.
    fn object_shape<'a>(
        doc: &'a Value,
        schema: &'a Value,
        props: &mut Map<String, Value>,
        required: &mut BTreeSet<String>,
    ) {
        let schema = resolve(doc, schema);
        if let Some(own) = schema.get("properties").and_then(Value::as_object) {
            props.extend(own.iter().map(|(k, v)| (k.clone(), v.clone())));
        }
        if let Some(own) = schema.get("required").and_then(Value::as_array) {
            required.extend(own.iter().filter_map(Value::as_str).map(str::to_string));
        }
        for part in schema
            .get("allOf")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            object_shape(doc, part, props, required);
        }
    }

    /// Check a serialized value against its schema: discriminator tags are
    /// mapped, every property present is declared, every required property is
    /// present, and the same holds for nested objects and arrays. Only the
    /// shape is checked, not scalar types.
    fn check(doc: &Value, value: &Value, schema: &Value, at: &str) {
        let schema = resolve(doc, schema);
        match value {
            Value::Object(object) => {
                if let Some(disc) = schema.get("discriminator") {
                    let tag = disc["propertyName"].as_str().expect("propertyName");
                    let tag_value = object
                        .get(tag)
                        .and_then(Value::as_str)
                        .unwrap_or_else(|| panic!("{at}: no `{tag}` tag in {value}"));
                    let target = disc["mapping"]
                        .get(tag_value)
                        .unwrap_or_else(|| panic!("{at}: `{tag}: {tag_value}` is not mapped"));
                    let variant = json!({ "$ref": target });
                    return check(doc, value, &variant, &format!("{at}<{tag_value}>"));
                }
                if let Some(options) = schema.get("anyOf").and_then(Value::as_array) {
                    let object_option = options
                        .iter()
                        .find(|o| resolve(doc, o).get("type") != Some(&json!("null")))
                        .unwrap_or_else(|| panic!("{at}: anyOf without a non-null option"));
                    return check(doc, value, object_option, at);
                }
                let structured =
                    schema.get("properties").is_some() || schema.get("allOf").is_some();
                if !structured {
                    // Free-form (`serde_json::Value`) or a map: nothing to compare.
                    return;
                }
                let mut props = Map::new();
                let mut required = BTreeSet::new();
                object_shape(doc, schema, &mut props, &mut required);
                for (key, field) in object {
                    let prop = props
                        .get(key)
                        .unwrap_or_else(|| panic!("{at}: property `{key}` is not declared"));
                    check(doc, field, prop, &format!("{at}.{key}"));
                }
                for name in &required {
                    assert!(
                        object.contains_key(name),
                        "{at}: required property `{name}` is missing in {value}"
                    );
                }
            }
            Value::Array(items) => {
                let item_schema = schema
                    .get("items")
                    .or_else(|| {
                        schema
                            .get("anyOf")
                            .and_then(Value::as_array)
                            .and_then(|options| {
                                options.iter().find_map(|o| resolve(doc, o).get("items"))
                            })
                    })
                    .unwrap_or_else(|| panic!("{at}: array value but no `items` in {schema}"));
                for (i, item) in items.iter().enumerate() {
                    check(doc, item, item_schema, &format!("{at}[{i}]"));
                }
            }
            _ => {}
        }
    }

    fn collect_refs<'a>(value: &'a Value, out: &mut Vec<&'a str>) {
        match value {
            Value::Object(map) => {
                if let Some(target) = map.get("$ref").and_then(Value::as_str) {
                    out.push(target);
                }
                if let Some(mapping) = map
                    .get("discriminator")
                    .and_then(|d| d.get("mapping"))
                    .and_then(Value::as_object)
                {
                    out.extend(mapping.values().filter_map(Value::as_str));
                }
                map.values().for_each(|v| collect_refs(v, out));
            }
            Value::Array(items) => items.iter().for_each(|v| collect_refs(v, out)),
            _ => {}
        }
    }

    #[test]
    fn openapi_spec_is_current() {
        let generated = to_pretty_string(&openapi_document());
        let committed = include_str!("../../docs/openapi.json");
        assert!(
            generated == committed,
            "docs/openapi.json is out of date; regenerate it with `{REGENERATE_COMMAND}`"
        );
    }

    #[test]
    fn output_is_deterministic() {
        assert_eq!(
            to_pretty_string(&openapi_document()),
            to_pretty_string(&openapi_document())
        );
    }

    #[test]
    fn document_structure_is_consistent() {
        let doc = openapi_document();
        assert_eq!(doc["openapi"], "3.1.0");

        let mut refs = Vec::new();
        collect_refs(&doc, &mut refs);
        assert!(!refs.is_empty());
        for target in refs {
            resolve(&doc, &json!({ "$ref": target }));
        }

        let mut unions = 0;
        for (name, schema) in schemas(&doc) {
            let Some(disc) = schema.get("discriminator") else {
                continue;
            };
            unions += 1;
            let tag = disc["propertyName"].as_str().expect("propertyName");
            let mapping = disc["mapping"].as_object().expect("mapping");
            let members: BTreeSet<&str> = schema["oneOf"]
                .as_array()
                .unwrap_or_else(|| panic!("{name}: discriminator without oneOf"))
                .iter()
                .map(|m| m["$ref"].as_str().expect("oneOf members are $refs"))
                .collect();
            let targets: BTreeSet<&str> = mapping.values().filter_map(Value::as_str).collect();
            assert_eq!(members, targets, "{name}: oneOf and mapping disagree");
            for (tag_value, target) in mapping {
                let mut props = Map::new();
                let mut required = BTreeSet::new();
                object_shape(&doc, &json!({ "$ref": target }), &mut props, &mut required);
                assert_eq!(
                    props[tag]["const"], *tag_value,
                    "{name}: `{target}` does not fix `{tag}` to `{tag_value}`"
                );
                assert!(
                    required.contains(tag),
                    "{name}: `{target}` does not require `{tag}`"
                );
            }
        }
        assert!(unions >= 10, "only {unions} discriminated unions");

        let paths: BTreeSet<(String, String)> = doc["paths"]
            .as_object()
            .expect("paths")
            .iter()
            .flat_map(|(path, item)| {
                item.as_object()
                    .expect("path item")
                    .keys()
                    .filter(|k| matches!(k.as_str(), "get" | "post" | "put" | "patch" | "delete"))
                    .map(move |method| (method.clone(), path.clone()))
            })
            .collect();
        let expected = [
            ("post", "/api/v1/enroll"),
            ("get", "/v1/coding/{id}/pty"),
            ("post", "/v1/cert/renew"),
            ("post", "/v1/rpc"),
            ("post", "/v1/rpc/ndjson"),
            ("get", "/v1/whoami"),
            ("get", "/v1/ws"),
        ]
        .map(|(m, p)| (m.to_string(), p.to_string()))
        .into_iter()
        .collect::<BTreeSet<_>>();
        assert_eq!(paths, expected);
        assert_eq!(
            doc["paths"]["/api/v1/enroll"]["post"]["security"],
            json!([])
        );
    }

    fn sample_requests() -> Vec<Request> {
        vec![
            Request::Ask {
                text: "hello".into(),
                wait: true,
                new: true,
                profile: Some("default".into()),
                suppress_token: Some("NOTHING".into()),
                attachments: vec![Attachment {
                    kind: AttachmentKind::Image,
                    path: PathBuf::new(),
                    name: Some("a.png".into()),
                    data_base64: Some("iVBORw0K".into()),
                    text: None,
                }],
                source: InputSource::Voice,
                reply_to: Some(7),
                interrupt: true,
                thread_hop: 1,
                stream: true,
                distill: false,
                schedule_id: Some(3),
                automated: false,
                project: Some("demo".into()),
                caller: Some(CallerKind::Claude),
                caller_cwd: Some(PathBuf::from("/srv/demo")),
                depth: 1,
                orchestrated_session_id: Some("s1".into()),
                origin: Some(OriginContext {
                    device_id: Some("dev-1".into()),
                    host: Some("phone".into()),
                    platform: Some("android".into()),
                    location: None,
                    ambient_context: None,
                }),
            },
            Request::Status,
            Request::Cancel {
                id: None,
                keep_coding: false,
            },
            Request::CodingAnswer {
                id: "s1".into(),
                action: "accept".into(),
                answers: Some(json!({ "q": ["a"] })),
                text: None,
            },
            Request::HistoryFeed {
                limit: Some(5),
                lane: Some(Lane::Thread),
                no_threads: false,
                include_failed: true,
                include_suppressed: false,
                include_hidden: false,
                project_slug: None,
                since_ms: Some(1),
                query: None,
            },
            Request::TurnSeen { id: 7 },
            Request::ScheduleAdd {
                name: "n".into(),
                schedule_spec: "every day at 9".into(),
                prompt: String::new(),
                profile: String::new(),
                script: String::new(),
                no_agent: false,
                suppress_token: None,
                failure_deliver: FailureDeliver::Log,
                max_runs: Some(2),
                expires_at: None,
            },
            Request::HostReadFile {
                host: "desk".into(),
                path: "~/notes.md".into(),
                caller_turn_id: Some(7),
            },
            Request::HostPushFile {
                host: "desk".into(),
                path: "/tmp/run.sh".into(),
                data_base64: Base64Data::encode(b"#!/bin/sh"),
                overwrite: true,
                create_dirs: true,
                mode: Some(0o755),
                caller_turn_id: None,
            },
            Request::HostAsk {
                host: "desk".into(),
                prompt: "run the tests and say what fails".into(),
                cwd: Some("~/src/app".into()),
                profile: None,
                new_session: false,
                max_wait_secs: Some(60),
                caller_turn_id: Some(7),
            },
            Request::WidgetAction {
                turn_id: 7,
                widget_id: "day_plan".into(),
                rev: "9f2c4e0a11d37b58".into(),
                control: "confirm".into(),
                values: crate::widget::Values::from([
                    ("task.0".into(), crate::widget::InputValue::Bool(true)),
                    ("level".into(), crate::widget::InputValue::Int(40)),
                    ("note".into(), crate::widget::InputValue::Text("x".into())),
                ]),
                action_id: "6f1c0e1e-7f0b".into(),
            },
            Request::WidgetPicture {
                turn_id: 7,
                widget_id: "recipe".into(),
                rev: "9f2c4e0a11d37b58".into(),
                etag: Some("5d41402abc4b2a76".into()),
            },
        ]
    }

    fn sample_replies() -> Vec<Reply> {
        let note = StatusNote {
            at_ms: 1,
            kind: StatusNoteKind::Narration,
            text: "reading".into(),
            answer: None,
        };
        vec![
            Reply::Accepted { id: 1 },
            Reply::Answer {
                id: 1,
                text: "hi".into(),
                denied: vec!["sudo".into()],
                suppressed: false,
                widgets: vec![WidgetSpec {
                    id: "w".into(),
                    slot: None,
                    view: None,
                    rev: None,
                    kind: "card".into(),
                    title: "t".into(),
                    data: json!({ "x": 1 }),
                }],
                conversation_id: Some(1),
                profile: None,
                tool_icons: Vec::new(),
                project_slug: None,
                status_notes: vec![note.clone()],
            },
            Reply::StatusNote { id: 1, note },
            Reply::Failed {
                id: 2,
                reason: FailReason::AgentDown,
                message: "down".into(),
            },
            Reply::Cancelled { id: None },
            Reply::Status(Status {
                agent: AgentState::Ready,
                active_threads: vec![ActiveThreadSummary {
                    conversation_id: 1,
                    turn_id: 2,
                    status: ThreadRunState::NeedsAttention,
                    profile: None,
                    project_slug: None,
                    title: "t".into(),
                    latest_status: None,
                    pending_question: Some(PendingQuestion {
                        question: "ok?".into(),
                        kind: QuestionKind::YesNo,
                        asked_at_ms: 3,
                    }),
                    elapsed_secs: 1.5,
                    queued_followups: 0,
                }],
                queued_threads: 0,
                needs_attention_count: 1,
                handled: 4,
                speak: false,
                speaking: false,
                speaking_turn_id: None,
                running_schedules: Vec::new(),
                mcp_oauth_warnings: Vec::new(),
            }),
            Reply::Turn { turn: None },
            Reply::WidgetPicture {
                outcome: crate::protocol::WidgetPictureOutcome::Sent,
                etag: Some("5d41402abc4b2a76".into()),
                mime: Some("image/jpeg".into()),
                data_base64: Some(crate::protocol::Base64Data::encode(b"\xFF\xD8\xFF")),
            },
            Reply::WidgetActionResult {
                action_id: "6f1c0e1e-7f0b".to_string(),
                outcome: WidgetActionOutcome::Refused,
                reason: Some(WidgetActionRefusal::Changed),
                message: "This card has changed.".to_string(),
                started_turn: None,
                repeated: true,
                widgets: vec![TurnWidget {
                    turn_id: 7,
                    widget: WidgetSpec {
                        id: "day_plan".to_string(),
                        slot: None,
                        view: None,
                        rev: Some("9f2c4e0a11d37b58".to_string()),
                        kind: "day_plan".to_string(),
                        title: "Today".to_string(),
                        data: serde_json::json!({}),
                    },
                }],
            },
            Reply::CodingResult {
                payload: json!({ "ok": true }),
            },
            Reply::DeviceList {
                devices: vec![DeviceRecord {
                    id: "dev-1".into(),
                    name: "phone".into(),
                    role: DeviceRole::Mobile,
                    platform: "android".into(),
                    cert_serial: Some("01".into()),
                    cert_fingerprint: None,
                    capabilities: Vec::new(),
                    online: true,
                    locked: false,
                    location_tag: String::new(),
                    last_seen_at: None,
                    created_at: 5,
                    revoked_at: None,
                }],
            },
            Reply::HostList {
                hosts: vec![HostSummary {
                    device_id: "dev-2".into(),
                    name: "desk".into(),
                    role: DeviceRole::HostNode,
                    platform: String::new(),
                    location_tag: "home".into(),
                    online: true,
                    locked: false,
                    idle_secs: 0,
                    active_window_hint: None,
                    capabilities: NodeCapabilities::default(),
                    last_seen_at_ms: 6,
                }],
            },
            Reply::HostFileData {
                host: "desk".into(),
                device_id: "dev-2".into(),
                path: "/home/alice/notes.md".into(),
                size: 2,
                sha256: "00".into(),
                data_base64: Base64Data::encode(b"hi"),
            },
            Reply::HostFileWritten {
                host: "desk".into(),
                device_id: "dev-2".into(),
                path: "/tmp/run.sh".into(),
                size: 9,
                sha256: "00".into(),
            },
            Reply::HostAskResult {
                host: "desk".into(),
                device_id: "dev-2".into(),
                task_id: "ha-4f1c".into(),
                reused_session: true,
                outcome: HostAskOutcome::Completed {
                    text: "2 tests fail".into(),
                    artifact_path: None,
                    truncated: false,
                    duration_ms: 41_000,
                },
            },
            Reply::HostAskResult {
                host: "desk".into(),
                device_id: "dev-2".into(),
                task_id: "ha-9a20".into(),
                reused_session: false,
                outcome: HostAskOutcome::Running,
            },
            Reply::Error {
                message: "nope".into(),
            },
        ]
    }

    #[test]
    #[should_panic(expected = "property `surprise` is not declared")]
    fn check_rejects_an_undeclared_property() {
        let doc = openapi_document();
        let value = json!({ "type": "error", "message": "m", "surprise": 1 });
        check(
            &doc,
            &value,
            &Schemas::generate().received("Reply"),
            "Reply",
        );
    }

    #[test]
    #[should_panic(expected = "is not mapped")]
    fn check_rejects_an_unknown_tag() {
        let doc = openapi_document();
        let value = json!({ "type": "no_such_reply" });
        check(
            &doc,
            &value,
            &Schemas::generate().received("Reply"),
            "Reply",
        );
    }

    #[test]
    fn serialized_values_match_their_schemas() {
        let doc = openapi_document();
        let s = Schemas::generate();

        let requests = sample_requests();
        for request in &requests {
            let value = serde_json::to_value(request).expect("serialize");
            check(&doc, &value, &s.sent("Request"), "Request");
        }
        for reply in sample_replies() {
            let value = serde_json::to_value(&reply).expect("serialize");
            check(&doc, &value, &s.received("Reply"), "Reply");
        }

        let client_frames = vec![
            WsClientFrame::Request {
                req_id: "r1".into(),
                request: Box::new(requests[0].clone()),
            },
            WsClientFrame::CancelRequest {
                req_id: "r1".into(),
            },
            WsClientFrame::Ping { ts_ms: None },
            WsClientFrame::NodePresence {
                presence: NodePresence::default(),
            },
            WsClientFrame::NodeRpcResponse {
                rpc_id: "p1".into(),
                result: Box::new(NodeRpcResult::Ok),
            },
            WsClientFrame::NodeRpcResponse {
                rpc_id: "p2".into(),
                result: Box::new(NodeRpcResult::PhoneJson {
                    data: json!({ "ok": true, "battery_percent": 82 }),
                }),
            },
            WsClientFrame::NodeRpcResponse {
                rpc_id: "p3".into(),
                result: Box::new(NodeRpcResult::PhoneScreenshot {
                    mime_type: "image/jpeg".into(),
                    data_base64: Base64Data("/9j/4AAQ".into()),
                    width: 1080,
                    height: 2400,
                    screen_width: Some(1440),
                    screen_height: Some(3120),
                    package_name: Some("com.example.app".into()),
                }),
            },
            WsClientFrame::NodeRpcResponse {
                rpc_id: "p4".into(),
                result: Box::new(NodeRpcResult::FileData {
                    path: "/home/alice/notes.md".into(),
                    size: 2,
                    sha256: "00".into(),
                    data_base64: Base64Data::encode(b"hi"),
                }),
            },
            WsClientFrame::NodeRpcResponse {
                rpc_id: "p5".into(),
                result: Box::new(NodeRpcResult::FileWritten {
                    path: "/tmp/run.sh".into(),
                    size: 9,
                    sha256: "00".into(),
                }),
            },
            WsClientFrame::CodingEvent {
                session_id: "s1".into(),
                event: Box::new(NodeCodingEvent::TurnRunning),
            },
            WsClientFrame::NodeRpcResponse {
                rpc_id: "p6".into(),
                result: Box::new(NodeRpcResult::AgentStarted {
                    reused_session: true,
                }),
            },
            WsClientFrame::NodeRpcResponse {
                rpc_id: "p7".into(),
                result: Box::new(NodeRpcResult::AgentStatus {
                    state: NodeAgentTaskState::Running { progress: None },
                }),
            },
            WsClientFrame::NodeRpcResponse {
                rpc_id: "p8".into(),
                result: Box::new(NodeRpcResult::AgentStatus {
                    state: NodeAgentTaskState::Finished {
                        event: Box::new(NodeAgentEvent::Cancelled),
                    },
                }),
            },
            WsClientFrame::HostAgentEvent {
                task_id: "t1".into(),
                event: Box::new(NodeAgentEvent::Progress {
                    text: "cargo test".into(),
                }),
            },
            WsClientFrame::HostAgentEvent {
                task_id: "t1".into(),
                event: Box::new(NodeAgentEvent::Completed {
                    text: "All tests pass.".into(),
                    truncated: false,
                    duration_ms: 12,
                }),
            },
            WsClientFrame::HostAgentEvent {
                task_id: "t1".into(),
                event: Box::new(NodeAgentEvent::Failed {
                    message: "nope".into(),
                }),
            },
        ];
        for frame in &client_frames {
            let value = serde_json::to_value(frame).expect("serialize");
            check(&doc, &value, &s.sent("WsClientFrame"), "WsClientFrame");
        }

        let server_frames = vec![
            WsServerFrame::Hello {
                protocol_version: WS_PROTOCOL_VERSION,
                device_id: Some("dev-1".into()),
                role: Some(DeviceRole::Mobile),
            },
            WsServerFrame::Reply {
                req_id: "r1".into(),
                reply: Box::new(sample_replies()[1].clone()),
            },
            WsServerFrame::Done {
                req_id: "r1".into(),
            },
            WsServerFrame::Pong { ts_ms: Some(9) },
            WsServerFrame::Error {
                req_id: None,
                message: "bad".into(),
            },
            WsServerFrame::NodeRpcRequest {
                rpc_id: "p1".into(),
                rpc: Box::new(NodeRpc::Exec {
                    command: "true".into(),
                    cwd: None,
                    timeout_secs: Some(5),
                    auth: NodeExecAuth::direct_human_coding(),
                }),
            },
            WsServerFrame::NodeRpcRequest {
                rpc_id: "p2".into(),
                rpc: Box::new(NodeRpc::PhoneClock {
                    action: crate::protocol::PhoneClockAction::SetAlarm {
                        hour: 7,
                        minute: 30,
                        message: Some("Wake up".into()),
                        days: Some(vec![crate::protocol::Weekday::Mon]),
                        vibrate: Some(true),
                        skip_ui: None,
                    },
                    auth: NodeExecAuth::direct_human_coding(),
                }),
            },
            WsServerFrame::NodeRpcRequest {
                rpc_id: "p3".into(),
                rpc: Box::new(NodeRpc::ReadFile {
                    path: "~/notes.md".into(),
                    auth: NodeExecAuth::direct_human_coding(),
                }),
            },
            WsServerFrame::NodeRpcRequest {
                rpc_id: "p4".into(),
                rpc: Box::new(NodeRpc::WriteFile {
                    path: "/tmp/run.sh".into(),
                    data_base64: Base64Data::encode(b"#!/bin/sh"),
                    overwrite: false,
                    create_dirs: false,
                    mode: Some(0o755),
                    auth: NodeExecAuth::direct_human_coding(),
                }),
            },
            WsServerFrame::NodeRpcRequest {
                rpc_id: "p5".into(),
                rpc: Box::new(NodeRpc::AgentStart {
                    task_id: "t1".into(),
                    conversation_id: 7,
                    prompt: "Run the tests.".into(),
                    cwd: Some("~/project".into()),
                    profile: None,
                    new_session: false,
                    auth: NodeExecAuth::direct_human_coding(),
                }),
            },
            WsServerFrame::NodeRpcRequest {
                rpc_id: "p6".into(),
                rpc: Box::new(NodeRpc::AgentCancel {
                    task_id: "t1".into(),
                    auth: NodeExecAuth::direct_human_coding(),
                }),
            },
            WsServerFrame::NodeRpcRequest {
                rpc_id: "p7".into(),
                rpc: Box::new(NodeRpc::AgentStatus {
                    task_id: "t1".into(),
                    auth: NodeExecAuth::direct_human_coding(),
                }),
            },
            WsServerFrame::PushEvent {
                event: Box::new(PushEvent::Present {
                    event_id: "e1".into(),
                    conversation_id: None,
                    turn_id: None,
                    item: NodePresentation::default(),
                }),
            },
        ];
        for frame in &server_frames {
            let value = serde_json::to_value(frame).expect("serialize");
            check(&doc, &value, &s.received("WsServerFrame"), "WsServerFrame");
        }
    }
}
