//! Authentication helpers for mTLS API requests, WebAuthn/Passkey dashboard
//! ceremonies, session cookies, Origin/CSRF verification, and IP rate limiting.

use std::collections::{HashMap, VecDeque};
use std::net::IpAddr;
use std::path::Path;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use axum::http::header::{COOKIE, ORIGIN, SET_COOKIE};
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use rand::RngCore;
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;
use url::Url;
use webauthn_rs::prelude::{
    Passkey, PasskeyAuthentication, PasskeyRegistration, Webauthn, WebauthnBuilder,
};

use crate::config::ServerConfig;
use crate::server::ca::{PrivateCa, first_cert_der_from_pem};
use crate::store::{
    self, AuditOutcome, DeviceRecord, DeviceRole, NewAuditEvent, Store, WebSessionRecord,
};

pub const CSRF_HEADER: &str = "x-hc-csrf";
pub const HEADER_SSL_CLIENT_VERIFY: &str = "x-ssl-client-verify";
pub const HEADER_SSL_CLIENT_CERT: &str = "x-ssl-client-cert";

const MAX_PENDING_CHALLENGES: usize = 256;
const CHALLENGE_TTL_MS: i64 = 5 * 60 * 1000;
const MAX_RATE_LIMIT_IPS: usize = 4096;

/// DER-encoded peer client certificate inserted by the direct `rustls` TLS
/// accept loop when mandatory mTLS succeeds.
#[derive(Debug, Clone)]
pub struct PeerClientCertDer(pub Vec<u8>);

/// Authenticated device identity derived from a validated mTLS client cert.
#[derive(Debug, Clone)]
pub struct AuthenticatedDevice {
    pub id: String,
    pub name: String,
    pub role: DeviceRole,
    pub platform: String,
    pub capabilities: Vec<String>,
    pub cert_serial: String,
    pub cert_fingerprint: String,
}

/// Generate 32 bytes of CSPRNG entropy encoded as URL-safe unpadded base64.
pub fn generate_secret_token() -> String {
    let mut bytes = [0u8; 32];
    rand::rngs::OsRng.fill_bytes(&mut bytes);
    URL_SAFE_NO_PAD.encode(bytes)
}

/// Lowercase hex SHA-256 digest of `bytes`.
pub fn sha256_hex(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

/// Derive a deterministic domain-separated CSRF token bound to a session token.
pub fn csrf_token_for_session(raw_session_token: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(b"hey-computer:csrf:v1:");
    hasher.update(raw_session_token.as_bytes());
    hex::encode(hasher.finalize())
}

/// Constant-time string comparison.
pub fn constant_time_eq(a: &str, b: &str) -> bool {
    a.as_bytes().ct_eq(b.as_bytes()).into()
}

/// Session cookie name (`__Host-hc_session` when `Secure` is enabled).
pub fn session_cookie_name(cookie_secure: bool) -> &'static str {
    if cookie_secure {
        "__Host-hc_session"
    } else {
        "hc_session"
    }
}

/// Build the `Set-Cookie` header value for a newly issued dashboard session.
pub fn build_session_cookie(raw_token: &str, ttl_secs: u64, cookie_secure: bool) -> HeaderValue {
    let name = session_cookie_name(cookie_secure);
    let secure_attr = if cookie_secure { "; Secure" } else { "" };
    let val = format!(
        "{name}={raw_token}; HttpOnly; SameSite=Strict; Path=/; Max-Age={ttl_secs}{secure_attr}"
    );
    HeaderValue::from_str(&val).expect("base64url session token is valid header value")
}

/// Build a clearing `Set-Cookie` header value for logout.
pub fn build_clear_session_cookie(cookie_secure: bool) -> HeaderValue {
    let name = session_cookie_name(cookie_secure);
    let secure_attr = if cookie_secure { "; Secure" } else { "" };
    let val = format!("{name}=; HttpOnly; SameSite=Strict; Path=/; Max-Age=0{secure_attr}");
    HeaderValue::from_str(&val).expect("static clear cookie header is valid")
}

/// Extract the raw session token from the HTTP `Cookie` header.
pub fn extract_session_token(headers: &HeaderMap, cookie_secure: bool) -> Option<String> {
    let name = session_cookie_name(cookie_secure);
    for value in headers.get_all(COOKIE) {
        let Ok(raw) = value.to_str() else {
            continue;
        };
        for part in raw.split(';') {
            let trimmed = part.trim();
            if let Some((k, v)) = trimmed.split_once('=')
                && k.trim() == name
            {
                let token = v.trim();
                if !token.is_empty() {
                    return Some(token.to_string());
                }
            }
        }
    }
    None
}

/// Verify that the HTTP `Origin` header matches the configured `rp_origin`.
pub fn verify_origin_header(headers: &HeaderMap, expected_origin: &str) -> bool {
    let Some(origin_val) = headers.get(ORIGIN).and_then(|v| v.to_str().ok()) else {
        return false;
    };
    let expected_norm = expected_origin.trim().trim_end_matches('/');
    let got_norm = origin_val.trim().trim_end_matches('/');
    !expected_norm.is_empty() && constant_time_eq(got_norm, expected_norm)
}

/// Verify the `X-HC-CSRF` header against the session's derived CSRF token.
pub fn verify_csrf_header(headers: &HeaderMap, raw_session_token: &str) -> bool {
    let Some(provided) = headers.get(CSRF_HEADER).and_then(|v| v.to_str().ok()) else {
        return false;
    };
    let expected = csrf_token_for_session(raw_session_token);
    constant_time_eq(provided.trim(), &expected)
}

/// Attach `Set-Cookie` safely to a header map.
pub fn insert_set_cookie(headers: &mut HeaderMap, cookie: HeaderValue) {
    headers.insert(SET_COOKIE, cookie);
}

/// What the store knows about a client certificate that this server's CA signed.
enum CertDevice {
    Enrolled(DeviceRecord),
    /// The device the certificate was issued to has no record any more, so it
    /// was revoked and then deleted. It is answered like a revoked one, because
    /// a client stops reconnecting on `403` and keeps trying on `401`.
    Deleted(String),
    /// The device exists with another certificate: a renewal replaced this one.
    UnknownSerial,
}

/// Authenticate an mTLS API request using either the direct `rustls` peer cert
/// extension or (when explicitly enabled on loopback) proxy-forwarded headers.
pub async fn authenticate_mtls_request(
    ca: &PrivateCa,
    server_cfg: &ServerConfig,
    state_dir: &Path,
    store: &Store,
    headers: &HeaderMap,
    peer_cert_ext: Option<&PeerClientCertDer>,
) -> std::result::Result<AuthenticatedDevice, StatusCode> {
    let cert_der = if let Some(ext) = peer_cert_ext {
        ext.0.clone()
    } else if server_cfg.trust_proxy_mtls_headers {
        extract_proxy_mtls_cert_der(headers)?
    } else {
        record_denied(store, "mtls", None, "mtls_missing_cert", "no client cert").await;
        return Err(StatusCode::UNAUTHORIZED);
    };

    let verified = match ca.verify_client_cert_der(&cert_der) {
        Ok(v) => v,
        Err(e) => {
            tracing::warn!("rejected invalid mTLS client certificate: {e:#}");
            record_denied(
                store,
                "mtls",
                None,
                "mtls_invalid_cert",
                "invalid client cert",
            )
            .await;
            return Err(StatusCode::UNAUTHORIZED);
        }
    };

    let sd = state_dir.to_path_buf();
    let serial = verified.serial_hex.clone();
    let cert_device_id = verified.common_name.clone();
    let lookup = tokio::task::spawn_blocking(move || -> Result<CertDevice> {
        if let Some(dev) = store::get_device_by_cert_serial(&sd, &serial)? {
            return Ok(CertDevice::Enrolled(dev));
        }
        match cert_device_id {
            Some(id) if store::get_device(&sd, &id)?.is_none() => Ok(CertDevice::Deleted(id)),
            _ => Ok(CertDevice::UnknownSerial),
        }
    })
    .await;
    let device = match lookup {
        Ok(Ok(CertDevice::Enrolled(dev))) => dev,
        Ok(Ok(CertDevice::Deleted(id))) => {
            record_denied(
                store,
                "mtls",
                Some(id),
                "mtls_deleted_device",
                "device deleted",
            )
            .await;
            return Err(StatusCode::FORBIDDEN);
        }
        Ok(Ok(CertDevice::UnknownSerial)) => {
            record_denied(
                store,
                "mtls",
                None,
                "mtls_unknown_device",
                "cert serial not enrolled",
            )
            .await;
            return Err(StatusCode::UNAUTHORIZED);
        }
        Ok(Err(e)) => {
            tracing::error!("device lookup failed during mTLS auth: {e:#}");
            return Err(StatusCode::INTERNAL_SERVER_ERROR);
        }
        Err(e) => {
            tracing::error!("device lookup task panicked during mTLS auth: {e}");
            return Err(StatusCode::INTERNAL_SERVER_ERROR);
        }
    };

    if device.revoked_at.is_some() {
        record_denied(
            store,
            "mtls",
            Some(device.id.clone()),
            "mtls_revoked_device",
            "device revoked",
        )
        .await;
        return Err(StatusCode::FORBIDDEN);
    }

    let fp_matches = device
        .cert_fingerprint
        .as_deref()
        .is_some_and(|expected| constant_time_eq(expected, &verified.fingerprint_sha256));
    if !fp_matches {
        record_denied(
            store,
            "mtls",
            Some(device.id.clone()),
            "mtls_fingerprint_mismatch",
            "client cert fingerprint mismatch",
        )
        .await;
        return Err(StatusCode::UNAUTHORIZED);
    }

    Ok(AuthenticatedDevice {
        id: device.id,
        name: device.name,
        role: device.role,
        platform: device.platform,
        capabilities: device.capabilities,
        cert_serial: verified.serial_hex,
        cert_fingerprint: verified.fingerprint_sha256,
    })
}

fn extract_proxy_mtls_cert_der(headers: &HeaderMap) -> std::result::Result<Vec<u8>, StatusCode> {
    let verify = headers
        .get(HEADER_SSL_CLIENT_VERIFY)
        .and_then(|v| v.to_str().ok())
        .map(str::trim);
    if verify != Some("SUCCESS") {
        return Err(StatusCode::UNAUTHORIZED);
    }
    let raw_cert = headers
        .get(HEADER_SSL_CLIENT_CERT)
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .ok_or(StatusCode::UNAUTHORIZED)?;
    let decoded = percent_decode(raw_cert).ok_or(StatusCode::UNAUTHORIZED)?;
    first_cert_der_from_pem(&decoded).map_err(|_| StatusCode::UNAUTHORIZED)
}

fn percent_decode(input: &str) -> Option<String> {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            if i + 2 >= bytes.len() {
                return None;
            }
            let hi = (bytes[i + 1] as char).to_digit(16)?;
            let lo = (bytes[i + 2] as char).to_digit(16)?;
            out.push(((hi << 4) | lo) as u8);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// Authenticate a dashboard session cookie against `web_sessions`.
pub async fn authenticate_web_session(
    state_dir: &Path,
    headers: &HeaderMap,
    cookie_secure: bool,
) -> Option<(String, WebSessionRecord)> {
    let raw_token = extract_session_token(headers, cookie_secure)?;
    let session_hash = sha256_hex(raw_token.as_bytes());
    let now_ms = store::unix_timestamp_ms();
    let sd = state_dir.to_path_buf();
    let session = tokio::task::spawn_blocking(move || {
        store::get_valid_web_session(&sd, &session_hash, now_ms)
    })
    .await
    .ok()?
    .ok()??;
    Some((raw_token, session))
}

async fn record_denied(
    store: &Store,
    actor: &str,
    device_id: Option<String>,
    event_type: &str,
    summary: &str,
) {
    let _ = store
        .append_audit_event(NewAuditEvent {
            created_at: store::unix_timestamp_ms(),
            actor: actor.to_string(),
            device_id,
            turn_id: None,
            event_type: event_type.to_string(),
            summary: summary.to_string(),
            outcome: AuditOutcome::Denied,
            meta: serde_json::json!({}),
        })
        .await;
}

/// Pending WebAuthn ceremony state stored strictly in server memory.
pub enum PendingChallenge {
    Register {
        state: PasskeyRegistration,
        label: String,
        bootstrap_token_hash: Option<String>,
        session_hash: Option<String>,
        expires_at_ms: i64,
    },
    Login {
        state: PasskeyAuthentication,
        expires_at_ms: i64,
    },
    StepUp {
        state: PasskeyAuthentication,
        session_hash: String,
        expires_at_ms: i64,
    },
}

impl PendingChallenge {
    fn expires_at_ms(&self) -> i64 {
        match self {
            Self::Register { expires_at_ms, .. }
            | Self::Login { expires_at_ms, .. }
            | Self::StepUp { expires_at_ms, .. } => *expires_at_ms,
        }
    }
}

/// Server-side WebAuthn Relying Party state + bounded challenge store.
pub struct WebAuthnState {
    pub webauthn: Webauthn,
    pub rp_id: String,
    pub rp_origin: String,
    challenges: Mutex<HashMap<String, PendingChallenge>>,
}

impl WebAuthnState {
    pub fn new(rp_id: &str, rp_origin: &str, rp_name: &str) -> Result<Self> {
        let origin = Url::parse(rp_origin.trim())
            .with_context(|| format!("parsing WebAuthn rp_origin `{rp_origin}`"))?;
        let webauthn = WebauthnBuilder::new(rp_id.trim(), &origin)
            .context("initializing WebAuthn builder")?
            .rp_name(rp_name)
            .build()
            .context("building WebAuthn relying party")?;
        Ok(Self {
            webauthn,
            rp_id: rp_id.trim().to_string(),
            rp_origin: rp_origin.trim().trim_end_matches('/').to_string(),
            challenges: Mutex::new(HashMap::new()),
        })
    }

    pub fn insert_challenge(&self, challenge: PendingChallenge) -> String {
        let now_ms = store::unix_timestamp_ms();
        let id = generate_secret_token();
        if let Ok(mut map) = self.challenges.lock() {
            map.retain(|_, c| c.expires_at_ms() > now_ms);
            if map.len() >= MAX_PENDING_CHALLENGES
                && let Some(oldest_key) = map
                    .iter()
                    .min_by_key(|(_, c)| c.expires_at_ms())
                    .map(|(k, _)| k.clone())
            {
                map.remove(&oldest_key);
            }
            map.insert(id.clone(), challenge);
        }
        id
    }

    pub fn take_challenge(&self, challenge_id: &str) -> Option<PendingChallenge> {
        let now_ms = store::unix_timestamp_ms();
        let mut map = self.challenges.lock().ok()?;
        map.retain(|_, c| c.expires_at_ms() > now_ms);
        map.remove(challenge_id)
    }

    pub fn challenge_expiry_ms() -> i64 {
        store::unix_timestamp_ms().saturating_add(CHALLENGE_TTL_MS)
    }

    pub fn load_passkeys(state_dir: &Path) -> Result<Vec<(String, Passkey)>> {
        let records = store::list_webauthn_credentials(state_dir)?;
        let mut out = Vec::with_capacity(records.len());
        for rec in records {
            if let Ok(pk) = serde_json::from_str::<Passkey>(&rec.credential_json) {
                out.push((rec.credential_id, pk));
            }
        }
        Ok(out)
    }
}

/// Simple bounded per-IP sliding-window rate limiter (60-second window).
pub struct RateLimiter {
    limit_per_min: u32,
    window: Duration,
    buckets: Mutex<HashMap<IpAddr, VecDeque<Instant>>>,
}

impl RateLimiter {
    pub fn new(limit_per_min: u32) -> Self {
        Self {
            limit_per_min: limit_per_min.max(1),
            window: Duration::from_secs(60),
            buckets: Mutex::new(HashMap::new()),
        }
    }

    /// Returns `true` when the request is allowed, `false` when rate-limited.
    pub fn check_and_record(&self, ip: IpAddr) -> bool {
        let now = Instant::now();
        let Ok(mut map) = self.buckets.lock() else {
            return true;
        };
        if map.len() >= MAX_RATE_LIMIT_IPS {
            map.retain(|_, q| {
                q.back()
                    .is_some_and(|t| now.duration_since(*t) < self.window)
            });
            if map.len() >= MAX_RATE_LIMIT_IPS && !map.contains_key(&ip) {
                return false;
            }
        }
        let q = map.entry(ip).or_default();
        while q
            .front()
            .is_some_and(|t| now.duration_since(*t) >= self.window)
        {
            q.pop_front();
        }
        if q.len() >= self.limit_per_min as usize {
            return false;
        }
        q.push_back(now);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn csrf_cookie_origin_and_rate_limiter_checks() {
        let token = generate_secret_token();
        let csrf = csrf_token_for_session(&token);
        assert_eq!(csrf.len(), 64);

        let mut headers = HeaderMap::new();
        headers.insert(ORIGIN, HeaderValue::from_static("https://hc.example.com/"));
        assert!(verify_origin_header(&headers, "https://hc.example.com"));
        assert!(!verify_origin_header(&headers, "https://evil.example.com"));

        headers.insert(CSRF_HEADER, HeaderValue::from_str(&csrf).unwrap());
        assert!(verify_csrf_header(&headers, &token));
        assert!(!verify_csrf_header(&headers, "other-token"));

        let cookie = build_session_cookie(&token, 3600, true);
        let cookie_str = cookie.to_str().unwrap();
        assert!(cookie_str.starts_with("__Host-hc_session="));
        assert!(cookie_str.contains("HttpOnly"));
        assert!(cookie_str.contains("SameSite=Strict"));
        assert!(cookie_str.contains("Secure"));

        headers.insert(COOKIE, HeaderValue::from_str(cookie_str).unwrap());
        assert_eq!(extract_session_token(&headers, true), Some(token));

        let ip: IpAddr = "127.0.0.1".parse().unwrap();
        let rl = RateLimiter::new(2);
        assert!(rl.check_and_record(ip));
        assert!(rl.check_and_record(ip));
        assert!(!rl.check_and_record(ip));
    }

    #[test]
    fn percent_decode_handles_pem_escaping() {
        let raw = "-----BEGIN%20CERTIFICATE-----%0Aabc%0A-----END%20CERTIFICATE-----";
        assert_eq!(
            percent_decode(raw).as_deref(),
            Some("-----BEGIN CERTIFICATE-----\nabc\n-----END CERTIFICATE-----")
        );
        assert!(percent_decode("bad%ZZ").is_none());
        assert!(percent_decode("bad%2").is_none());
    }
}
