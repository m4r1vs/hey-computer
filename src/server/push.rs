//! Pure-Rust VAPID (RFC 8292) & Web Push (`aes128gcm`, RFC 8291 / RFC 8188)
//! offline notification delivery with strict SSRF endpoint validation.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use aes_gcm::aead::Aead;
use aes_gcm::{Aes128Gcm, Key, KeyInit, Nonce};
use anyhow::{Context, Result, bail};
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use futures_util::stream::{self, StreamExt};
use hkdf::Hkdf;
use p256::ecdh::diffie_hellman;
use p256::ecdsa::signature::Signer;
use p256::ecdsa::{Signature, SigningKey};
use p256::elliptic_curve::sec1::ToSec1Point;
use p256::pkcs8::{DecodePrivateKey, EncodePrivateKey, LineEnding};
use p256::{PublicKey, SecretKey};
use rand::RngCore;
use reqwest::dns::{Addrs, Name, Resolve, Resolving};
use reqwest::redirect::Policy as RedirectPolicy;
use serde::{Deserialize, Serialize};
use sha2::Sha256;
use url::{Host, Url};

use crate::store::{self, Store, WebPushSubscription};

const VAPID_KEY_FILENAME: &str = "vapid.key";
const VAPID_PUB_FILENAME: &str = "vapid.pub";
const MAX_ENDPOINT_LEN: usize = 2048;
const MAX_P256DH_ENCODED_LEN: usize = 128;
const MAX_AUTH_ENCODED_LEN: usize = 64;
const MAX_PAYLOAD_PLAINTEXT_BYTES: usize = 3072;
const PUSH_RECORD_SIZE: u32 = 4096;
const PUSH_HTTP_TIMEOUT: Duration = Duration::from_secs(10);
const PUSH_DELIVER_ALL_TIMEOUT: Duration = Duration::from_secs(15);
const MAX_CONCURRENT_PUSH_DELIVERIES: usize = 4;
const DEFAULT_VAPID_TTL_SECS: u64 = 12 * 3600;

/// Type-erased boxed async future for [`OfflinePushSink`].
pub type BoxFuture<'a, T> = std::pin::Pin<Box<dyn std::future::Future<Output = T> + Send + 'a>>;

/// Server-owned ECDSA P-256 VAPID keypair (`vapid.key` 0600 PKCS#8 PEM,
/// `vapid.pub` 0644 uncompressed base64url).
pub struct VapidKeys {
    signing_key: SigningKey,
    public_key_b64url: String,
}

impl std::fmt::Debug for VapidKeys {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("VapidKeys")
            .field("public_key_b64url", &self.public_key_b64url)
            .finish_non_exhaustive()
    }
}

impl VapidKeys {
    /// Load existing VAPID keys from `vapid_dir` or generate and persist a fresh
    /// P-256 keypair with strict permissions (`0700` dir, `0600` key, `0644` pub).
    pub fn load_or_init(vapid_dir: &Path) -> Result<Self> {
        ensure_private_dir(vapid_dir)?;
        let key_path = vapid_dir.join(VAPID_KEY_FILENAME);
        let pub_path = vapid_dir.join(VAPID_PUB_FILENAME);

        match (key_path.exists(), pub_path.exists()) {
            (true, true) => Self::load_existing(&key_path, &pub_path),
            (false, false) => Self::generate_and_save(&key_path, &pub_path),
            (true, false) => bail!(
                "VAPID private key exists at {} but public key {} is missing",
                key_path.display(),
                pub_path.display()
            ),
            (false, true) => bail!(
                "VAPID public key exists at {} but private key {} is missing",
                pub_path.display(),
                key_path.display()
            ),
        }
    }

    fn load_existing(key_path: &Path, pub_path: &Path) -> Result<Self> {
        let key_pem = fs::read_to_string(key_path)
            .with_context(|| format!("reading VAPID key {}", key_path.display()))?;
        let pub_raw = fs::read_to_string(pub_path)
            .with_context(|| format!("reading VAPID public key {}", pub_path.display()))?;
        let secret =
            SecretKey::from_pkcs8_pem(&key_pem).context("decoding VAPID PKCS#8 private key PEM")?;
        let signing_key = SigningKey::from(&secret);
        let derived_pub = encode_uncompressed_public_key(&secret.public_key());
        let file_pub = pub_raw.trim();
        if file_pub != derived_pub {
            bail!(
                "VAPID public key at {} does not match private key at {}",
                pub_path.display(),
                key_path.display()
            );
        }
        Ok(Self {
            signing_key,
            public_key_b64url: derived_pub,
        })
    }

    fn generate_and_save(key_path: &Path, pub_path: &Path) -> Result<Self> {
        let secret = generate_random_p256_secret()?;
        let signing_key = SigningKey::from(&secret);
        let public_key_b64url = encode_uncompressed_public_key(&secret.public_key());
        let pem = secret
            .to_pkcs8_pem(LineEnding::LF)
            .context("encoding VAPID private key to PKCS#8 PEM")?;

        atomic_write_file(key_path, pem.as_bytes(), 0o600)?;
        atomic_write_file(pub_path, format!("{public_key_b64url}\n").as_bytes(), 0o644)?;
        Ok(Self {
            signing_key,
            public_key_b64url,
        })
    }

    /// Uncompressed 65-byte SEC1 P-256 public key encoded as URL-safe unpadded base64.
    pub fn public_key_b64url(&self) -> String {
        self.public_key_b64url.clone()
    }

    /// Sign an RFC 8292 ES256 VAPID JWT (`R || S` 64-byte raw signature per RFC 7518).
    pub fn sign_vapid_jwt(&self, audience: &str, subject: &str, ttl_secs: u64) -> Result<String> {
        let aud = audience.trim();
        let sub = subject.trim();
        if aud.is_empty() || sub.is_empty() {
            bail!("VAPID audience and subject must be non-empty");
        }
        let now_secs = store::unix_timestamp_secs();
        let exp = now_secs.saturating_add(ttl_secs.clamp(60, 86_400));

        let header = serde_json::json!({
            "typ": "JWT",
            "alg": "ES256",
        });
        let claims = serde_json::json!({
            "aud": aud,
            "exp": exp,
            "sub": sub,
        });
        let header_b64 = URL_SAFE_NO_PAD.encode(serde_json::to_vec(&header)?);
        let claims_b64 = URL_SAFE_NO_PAD.encode(serde_json::to_vec(&claims)?);
        let signing_input = format!("{header_b64}.{claims_b64}");

        let signature: Signature = self.signing_key.sign(signing_input.as_bytes());
        let sig_bytes = signature.to_bytes();
        let sig_b64 = URL_SAFE_NO_PAD.encode(sig_bytes.as_slice());
        Ok(format!("{signing_input}.{sig_b64}"))
    }
}

/// Strictly secret-free, length-clamped notification payload delivered over Web Push.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PushPayload {
    pub event_id: String,
    pub kind: String,
    pub title: String,
    pub body: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conversation_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn_id: Option<i64>,
    pub url: String,
    pub tag: String,
}

impl PushPayload {
    /// Construct a bounded, strictly relative-URL push payload safe for RFC 8291 delivery.
    #[allow(clippy::too_many_arguments)]
    pub fn clamped(
        event_id: impl Into<String>,
        kind: impl Into<String>,
        title: impl Into<String>,
        body: impl Into<String>,
        conversation_id: Option<String>,
        turn_id: Option<i64>,
        url: impl Into<String>,
        tag: impl Into<String>,
    ) -> Self {
        let raw_url = url.into();
        let safe_url = if raw_url.starts_with('/')
            && !raw_url.starts_with("//")
            && !raw_url.contains('\\')
            && !raw_url.chars().any(char::is_control)
        {
            clamp_chars(&raw_url, 256)
        } else {
            "/".to_string()
        };
        Self {
            event_id: clamp_chars(&event_id.into(), 64),
            kind: clamp_chars(&kind.into(), 32),
            title: clamp_chars(&title.into(), 120),
            body: clamp_chars(&body.into(), 240),
            conversation_id: conversation_id.map(|c| clamp_chars(&c, 64)),
            turn_id,
            url: safe_url,
            tag: clamp_chars(&tag.into(), 64),
        }
    }
}

/// Async sink invoked by `MultiHostPresenter` whenever a notification enters `offline_queue`.
pub trait OfflinePushSink: Send + Sync {
    fn send_push<'a>(&'a self, payload: &'a PushPayload) -> BoxFuture<'a, Result<usize>>;
}

/// Custom `reqwest` DNS resolver that resolves hostnames once via
/// `tokio::net::lookup_host`, rejects resolution if ANY returned IP satisfies
/// [`is_forbidden_ip`], and hands those exact validated [`SocketAddr`]s directly
/// to `reqwest` — eliminating DNS rebinding SSRF TOCTOU windows.
#[derive(Debug, Default, Clone, Copy)]
pub struct PublicIpDnsResolver;

impl Resolve for PublicIpDnsResolver {
    fn resolve(&self, name: Name) -> Resolving {
        let host = name.as_str().to_string();
        Box::pin(async move {
            let resolved = resolve_and_validate_public_addrs(&host, 0)
                .await
                .map_err(|e| {
                    Box::new(std::io::Error::new(
                        std::io::ErrorKind::PermissionDenied,
                        e.to_string(),
                    )) as Box<dyn std::error::Error + Send + Sync>
                })?;
            let addrs: Addrs = Box::new(resolved.into_iter());
            Ok(addrs)
        })
    }
}

fn build_push_client(allow_loopback_http: bool) -> Result<reqwest::Client> {
    let mut builder = reqwest::Client::builder()
        .timeout(PUSH_HTTP_TIMEOUT)
        .redirect(RedirectPolicy::none());
    if !allow_loopback_http {
        builder = builder.dns_resolver(Arc::new(PublicIpDnsResolver));
    }
    builder.build().context("building Web Push HTTP client")
}

/// Pure-Rust RFC 8291/8292 Web Push delivery sink backed by SQLite `web_push_subscriptions`.
pub struct WebPushSink {
    state_dir: PathBuf,
    store: Store,
    vapid: Arc<VapidKeys>,
    subject: String,
    client: reqwest::Client,
    allow_loopback_http: bool,
}

impl WebPushSink {
    pub fn new(
        state_dir: PathBuf,
        store: Store,
        vapid: Arc<VapidKeys>,
        subject: String,
    ) -> Result<Self> {
        let client = build_push_client(false)?;
        Ok(Self {
            state_dir,
            store,
            vapid,
            subject,
            client,
            allow_loopback_http: false,
        })
    }

    /// Enable loopback HTTP endpoints strictly for offline unit/integration tests.
    pub fn with_allow_loopback_http(mut self, allow: bool) -> Self {
        self.allow_loopback_http = allow;
        if let Ok(client) = build_push_client(allow) {
            self.client = client;
        }
        self
    }

    async fn deliver_all(&self, payload: &PushPayload) -> Result<usize> {
        let sd = self.state_dir.clone();
        let subs = tokio::task::spawn_blocking(move || store::list_web_push_subscriptions(&sd))
            .await
            .context("web push subscription lookup task panicked")??;
        if subs.is_empty() {
            return Ok(0);
        }
        let plaintext = serde_json::to_vec(payload).context("serializing Web Push payload")?;
        let delivered = AtomicUsize::new(0);
        let delivery = async {
            let mut stream = stream::iter(subs.into_iter().map(|sub| {
                let pt = &plaintext;
                async move {
                    match self.deliver_one(&sub, pt).await {
                        Ok(true) => true,
                        Ok(false) => false,
                        Err(e) => {
                            // Never log endpoint URL or key material (SEC-10).
                            tracing::debug!("web push subscription delivery failed: {e:#}");
                            false
                        }
                    }
                }
            }))
            .buffer_unordered(MAX_CONCURRENT_PUSH_DELIVERIES);
            while let Some(ok) = stream.next().await {
                if ok {
                    delivered.fetch_add(1, Ordering::Relaxed);
                }
            }
        };
        if tokio::time::timeout(PUSH_DELIVER_ALL_TIMEOUT, delivery)
            .await
            .is_err()
        {
            tracing::debug!("web push batch delivery hit 15s wall-clock cap");
        }
        Ok(delivered.load(Ordering::Relaxed))
    }

    async fn deliver_one(&self, sub: &WebPushSubscription, plaintext: &[u8]) -> Result<bool> {
        let parsed = validate_push_endpoint(&sub.endpoint, self.allow_loopback_http)
            .context("push subscription endpoint rejected by SSRF guard")?;
        let audience = origin_audience(&parsed)?;
        let jwt = self
            .vapid
            .sign_vapid_jwt(&audience, &self.subject, DEFAULT_VAPID_TTL_SECS)?;
        let auth_header = format!("vapid t={jwt}, k={}", self.vapid.public_key_b64url());
        let encrypted = encrypt_web_push_payload(&sub.p256dh, &sub.auth, plaintext)?;

        let resp = self
            .client
            .post(parsed)
            .header("Content-Encoding", "aes128gcm")
            .header("Content-Type", "application/octet-stream")
            .header("TTL", "3600")
            .header("Urgency", "normal")
            .header("Authorization", auth_header)
            .body(encrypted)
            .send()
            .await;

        let now_ms = store::unix_timestamp_ms();
        match resp {
            Ok(r) => {
                let status = r.status();
                if status.is_success() {
                    let _ = self
                        .store
                        .record_web_push_outcome(sub.endpoint.clone(), true, now_ms)
                        .await;
                    Ok(true)
                } else if status == reqwest::StatusCode::GONE
                    || status == reqwest::StatusCode::NOT_FOUND
                {
                    let _ = self
                        .store
                        .delete_web_push_subscription(sub.endpoint.clone())
                        .await;
                    tracing::info!(
                        status = status.as_u16(),
                        "removed stale web push subscription"
                    );
                    Ok(false)
                } else {
                    let _ = self
                        .store
                        .record_web_push_outcome(sub.endpoint.clone(), false, now_ms)
                        .await;
                    tracing::debug!(
                        status = status.as_u16(),
                        "web push service returned non-success status"
                    );
                    Ok(false)
                }
            }
            Err(_) => {
                let _ = self
                    .store
                    .record_web_push_outcome(sub.endpoint.clone(), false, now_ms)
                    .await;
                bail!("web push transport error");
            }
        }
    }
}

impl OfflinePushSink for WebPushSink {
    fn send_push<'a>(&'a self, payload: &'a PushPayload) -> BoxFuture<'a, Result<usize>> {
        Box::pin(async move { self.deliver_all(payload).await })
    }
}

/// Validate a browser-supplied Web Push endpoint URL against SSRF rules.
///
/// Requires `https://` (unless `allow_loopback_http` is `true` for loopback tests)
/// and rejects private, loopback, link-local, unspecified, multicast, and cloud
/// metadata hosts/IPs.
pub fn validate_push_endpoint(endpoint: &str, allow_loopback_http: bool) -> Result<Url> {
    let trimmed = endpoint.trim();
    if trimmed.is_empty() || trimmed.len() > MAX_ENDPOINT_LEN {
        bail!("push endpoint must be 1..={MAX_ENDPOINT_LEN} bytes");
    }
    if trimmed.chars().any(char::is_control) {
        bail!("push endpoint must not contain control characters");
    }
    let parsed = Url::parse(trimmed).context("invalid push endpoint URL")?;
    if !parsed.username().is_empty() || parsed.password().is_some() {
        bail!("push endpoint must not contain embedded credentials");
    }

    let host = parsed.host().context("push endpoint missing host")?;
    let is_loopback_ip = match host {
        Host::Ipv4(v4) => v4.is_loopback(),
        Host::Ipv6(v6) => v6.is_loopback(),
        Host::Domain(_) => false,
    };

    match parsed.scheme() {
        "https" => {}
        "http" if allow_loopback_http && is_loopback_ip => {}
        other => bail!("push endpoint must use https (got `{other}`)"),
    }

    match host {
        Host::Ipv4(v4) => {
            if allow_loopback_http && v4.is_loopback() {
                return Ok(parsed);
            }
            if is_forbidden_ipv4(v4) {
                bail!("push endpoint IP address is not publicly routable");
            }
        }
        Host::Ipv6(v6) => {
            if allow_loopback_http && v6.is_loopback() {
                return Ok(parsed);
            }
            if is_forbidden_ipv6(v6) {
                bail!("push endpoint IPv6 address is not publicly routable");
            }
        }
        Host::Domain(domain) => {
            let lower = domain.trim_end_matches('.').to_ascii_lowercase();
            if lower.is_empty()
                || lower == "localhost"
                || lower.ends_with(".localhost")
                || lower.ends_with(".local")
                || lower.ends_with(".internal")
                || lower == "metadata"
                || lower == "instance-data"
                || lower == "metadata.google.internal"
                || !lower.contains('.')
            {
                bail!("push endpoint domain is not allowed");
            }
        }
    }

    Ok(parsed)
}

/// Validate client-supplied `p256dh` (65-byte uncompressed P-256 point) and
/// `auth` (16-byte secret) base64url fields before storing a subscription.
pub fn validate_subscription_keys(p256dh_b64url: &str, auth_b64url: &str) -> Result<()> {
    if p256dh_b64url.len() > MAX_P256DH_ENCODED_LEN {
        bail!("p256dh key exceeds maximum length ({MAX_P256DH_ENCODED_LEN} bytes)");
    }
    if auth_b64url.len() > MAX_AUTH_ENCODED_LEN {
        bail!("auth secret exceeds maximum length ({MAX_AUTH_ENCODED_LEN} bytes)");
    }
    let ua_pub = decode_b64url_flexible(p256dh_b64url).context("decoding p256dh key")?;
    if ua_pub.len() != 65 || ua_pub[0] != 0x04 {
        bail!("p256dh must be a 65-byte uncompressed P-256 public key");
    }
    PublicKey::from_sec1_bytes(&ua_pub).context("invalid P-256 public key in p256dh")?;
    let auth = decode_b64url_flexible(auth_b64url).context("decoding auth secret")?;
    if auth.len() != 16 {
        bail!("auth secret must be 16 bytes");
    }
    Ok(())
}

/// Encrypt `plaintext` according to RFC 8291 (`Content-Encoding: aes128gcm`)
/// and RFC 8188 single-record framing using pure-Rust P-256 ECDH, HKDF-SHA-256,
/// and AES-128-GCM.
pub fn encrypt_web_push_payload(
    ua_public_b64url: &str,
    auth_secret_b64url: &str,
    plaintext: &[u8],
) -> Result<Vec<u8>> {
    if plaintext.len() > MAX_PAYLOAD_PLAINTEXT_BYTES {
        bail!(
            "web push plaintext exceeds {} bytes",
            MAX_PAYLOAD_PLAINTEXT_BYTES
        );
    }
    let ua_pub_bytes = decode_b64url_flexible(ua_public_b64url).context("decoding UA p256dh")?;
    if ua_pub_bytes.len() != 65 || ua_pub_bytes[0] != 0x04 {
        bail!("UA p256dh must be a 65-byte uncompressed P-256 point");
    }
    let ua_pub =
        PublicKey::from_sec1_bytes(&ua_pub_bytes).context("parsing UA P-256 public key")?;

    let auth_secret = decode_b64url_flexible(auth_secret_b64url).context("decoding auth secret")?;
    if auth_secret.len() != 16 {
        bail!("auth secret must be 16 bytes");
    }

    let as_secret = generate_random_p256_secret()?;
    let as_pub = as_secret.public_key();
    let as_pub_point = as_pub.to_sec1_point(false);
    let as_pub_bytes = as_pub_point.as_bytes();
    if as_pub_bytes.len() != 65 {
        bail!("unexpected uncompressed P-256 key length");
    }

    let shared = diffie_hellman(as_secret.to_nonzero_scalar(), ua_pub.as_affine());
    let mut salt = [0u8; 16];
    rand::rngs::OsRng.fill_bytes(&mut salt);

    let (cek, nonce_bytes) = derive_rfc8291_cek_and_nonce(
        shared.raw_secret_bytes().as_slice(),
        &auth_secret,
        &ua_pub_bytes,
        as_pub_bytes,
        &salt,
    )?;

    let mut padded = Vec::with_capacity(plaintext.len() + 1);
    padded.extend_from_slice(plaintext);
    padded.push(0x02); // RFC 8188 final record delimiter.

    let key = Key::<Aes128Gcm>::from(cek);
    let cipher = Aes128Gcm::new(&key);
    let nonce = Nonce::from(nonce_bytes);
    let ciphertext = cipher
        .encrypt(&nonce, padded.as_slice())
        .map_err(|_| anyhow::anyhow!("AES-128-GCM encryption failed"))?;

    let rs = PUSH_RECORD_SIZE.max(ciphertext.len() as u32);
    let mut out = Vec::with_capacity(16 + 4 + 1 + 65 + ciphertext.len());
    out.extend_from_slice(&salt);
    out.extend_from_slice(&rs.to_be_bytes());
    out.push(65u8);
    out.extend_from_slice(as_pub_bytes);
    out.extend_from_slice(&ciphertext);
    Ok(out)
}

/// Decrypt an RFC 8291 (`aes128gcm`) payload using the User Agent's private key
/// and `auth` secret. Exposed for verification tests.
pub fn decrypt_web_push_payload(
    ua_secret: &SecretKey,
    auth_secret_b64url: &str,
    body: &[u8],
) -> Result<Vec<u8>> {
    if body.len() < 16 + 4 + 1 + 65 + 17 {
        bail!("aes128gcm payload too short");
    }
    let salt = &body[0..16];
    let _rs = u32::from_be_bytes(body[16..20].try_into().unwrap());
    let idlen = body[20] as usize;
    if idlen != 65 {
        bail!("unexpected aes128gcm keyid length {idlen}");
    }
    let as_pub_bytes = &body[21..86];
    let ciphertext = &body[86..];

    let as_pub = PublicKey::from_sec1_bytes(as_pub_bytes)
        .context("parsing application server public key from header")?;
    let ua_pub_point = ua_secret.public_key().to_sec1_point(false);
    let ua_pub_bytes = ua_pub_point.as_bytes();
    let auth_secret = decode_b64url_flexible(auth_secret_b64url).context("decoding auth secret")?;
    if auth_secret.len() != 16 {
        bail!("auth secret must be 16 bytes");
    }

    let shared = diffie_hellman(ua_secret.to_nonzero_scalar(), as_pub.as_affine());
    let (cek, nonce_bytes) = derive_rfc8291_cek_and_nonce(
        shared.raw_secret_bytes().as_slice(),
        &auth_secret,
        ua_pub_bytes,
        as_pub_bytes,
        salt,
    )?;

    let key = Key::<Aes128Gcm>::from(cek);
    let cipher = Aes128Gcm::new(&key);
    let nonce = Nonce::from(nonce_bytes);
    let padded = cipher
        .decrypt(&nonce, ciphertext)
        .map_err(|_| anyhow::anyhow!("AES-128-GCM decryption failed"))?;

    // Strip trailing 0x00 padding and expect final-record delimiter 0x02.
    let mut end = padded.len();
    while end > 0 && padded[end - 1] == 0x00 {
        end -= 1;
    }
    if end == 0 || padded[end - 1] != 0x02 {
        bail!("missing RFC 8188 0x02 final record delimiter");
    }
    Ok(padded[..end - 1].to_vec())
}

fn derive_rfc8291_cek_and_nonce(
    ecdh_secret: &[u8],
    auth_secret: &[u8],
    ua_pub_bytes: &[u8],
    as_pub_bytes: &[u8],
    salt: &[u8],
) -> Result<([u8; 16], [u8; 12])> {
    // RFC 8291 Section 3.3:
    // PRK_key = HKDF-Extract(salt=auth_secret, IKM=ecdh_secret)
    // key_info = "WebPush: info\0" || ua_public || as_public
    // IKM = HKDF-Expand(PRK_key, key_info, 32)
    let hk_key = Hkdf::<Sha256>::new(Some(auth_secret), ecdh_secret);
    let mut key_info = Vec::with_capacity(14 + ua_pub_bytes.len() + as_pub_bytes.len());
    key_info.extend_from_slice(b"WebPush: info\0");
    key_info.extend_from_slice(ua_pub_bytes);
    key_info.extend_from_slice(as_pub_bytes);
    let mut ikm = [0u8; 32];
    hk_key
        .expand(&key_info, &mut ikm)
        .map_err(|_| anyhow::anyhow!("HKDF expand failed for WebPush IKM"))?;

    // RFC 8291 Section 3.4:
    // PRK = HKDF-Extract(salt=salt, IKM=IKM)
    // CEK = HKDF-Expand(PRK, "Content-Encoding: aes128gcm\0", 16)
    // NONCE = HKDF-Expand(PRK, "Content-Encoding: nonce\0", 12)
    let hk_msg = Hkdf::<Sha256>::new(Some(salt), &ikm);
    let mut cek = [0u8; 16];
    hk_msg
        .expand(b"Content-Encoding: aes128gcm\0", &mut cek)
        .map_err(|_| anyhow::anyhow!("HKDF expand failed for CEK"))?;
    let mut nonce = [0u8; 12];
    hk_msg
        .expand(b"Content-Encoding: nonce\0", &mut nonce)
        .map_err(|_| anyhow::anyhow!("HKDF expand failed for NONCE"))?;
    Ok((cek, nonce))
}

fn generate_random_p256_secret() -> Result<SecretKey> {
    let mut raw = [0u8; 32];
    for _ in 0..64 {
        rand::rngs::OsRng.fill_bytes(&mut raw);
        if let Ok(sk) = SecretKey::from_bytes(&raw.into()) {
            raw.fill(0);
            return Ok(sk);
        }
    }
    raw.fill(0);
    bail!("failed to generate P-256 secret key from OS RNG")
}

fn encode_uncompressed_public_key(pub_key: &PublicKey) -> String {
    let point = pub_key.to_sec1_point(false);
    URL_SAFE_NO_PAD.encode(point.as_bytes())
}

fn decode_b64url_flexible(raw: &str) -> Result<Vec<u8>> {
    let trimmed = raw.trim().trim_end_matches('=');
    URL_SAFE_NO_PAD
        .decode(trimmed)
        .context("invalid base64url encoding")
}

fn origin_audience(url: &Url) -> Result<String> {
    let scheme = url.scheme();
    let host = url.host_str().context("push URL missing host")?;
    match url.port() {
        Some(port) => Ok(format!("{scheme}://{host}:{port}")),
        None => Ok(format!("{scheme}://{host}")),
    }
}

/// Resolve and verify that every IP returned for a push endpoint URL is publicly routable.
pub async fn validate_push_endpoint_dns(url: &Url) -> Result<Vec<SocketAddr>> {
    let port = url.port_or_known_default().unwrap_or(443);
    match url.host().context("push URL missing host")? {
        Host::Ipv4(v4) => {
            if is_forbidden_ipv4(v4) {
                bail!("push endpoint IP address is not publicly routable");
            }
            Ok(vec![SocketAddr::new(IpAddr::V4(v4), port)])
        }
        Host::Ipv6(v6) => {
            if is_forbidden_ipv6(v6) {
                bail!("push endpoint IPv6 address is not publicly routable");
            }
            Ok(vec![SocketAddr::new(IpAddr::V6(v6), port)])
        }
        Host::Domain(domain) => resolve_and_validate_public_addrs(domain, port).await,
    }
}

/// Resolve `host:port` via `tokio::net::lookup_host` and fail closed if ANY returned
/// IP satisfies [`is_forbidden_ip`].
pub async fn resolve_and_validate_public_addrs(host: &str, port: u16) -> Result<Vec<SocketAddr>> {
    let addrs = tokio::net::lookup_host((host, port))
        .await
        .context("DNS lookup failed for push endpoint")?;
    validate_resolved_socket_addrs(addrs)
}

/// Validate a sequence of resolved [`SocketAddr`]s, rejecting the entire set if
/// empty or if ANY address is non-public.
pub fn validate_resolved_socket_addrs(
    addrs: impl IntoIterator<Item = SocketAddr>,
) -> Result<Vec<SocketAddr>> {
    let mut validated = Vec::new();
    for addr in addrs {
        if is_forbidden_ip(addr.ip()) {
            bail!("push endpoint resolved to a non-public IP address");
        }
        validated.push(addr);
    }
    if validated.is_empty() {
        bail!("push endpoint DNS lookup returned no addresses");
    }
    Ok(validated)
}

pub fn is_forbidden_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => is_forbidden_ipv4(v4),
        IpAddr::V6(v6) => is_forbidden_ipv6(v6),
    }
}

pub fn is_forbidden_ipv4(ip: Ipv4Addr) -> bool {
    let [a, b, c, _] = ip.octets();
    ip.is_private()
        || ip.is_loopback()
        || ip.is_link_local()
        || ip.is_broadcast()
        || ip.is_multicast()
        || ip.is_unspecified()
        || (a == 100 && (64..=127).contains(&b)) // RFC 6598 CGNAT 100.64.0.0/10
        || (a == 192 && b == 0 && c == 0) // IETF protocol assignments
        || (a == 198 && (b == 18 || b == 19)) // Benchmarking 198.18.0.0/15
        || a >= 240 // Reserved
        || a == 0
}

pub fn is_forbidden_ipv6(ip: Ipv6Addr) -> bool {
    let segs = ip.segments();
    let seg0 = segs[0];
    let is_unique_local = (seg0 & 0xfe00) == 0xfc00; // fc00::/7
    let is_link_local = (seg0 & 0xffc0) == 0xfe80; // fe80::/10
    let is_site_local = (seg0 & 0xffc0) == 0xfec0; // fec0::/10 (deprecated)
    let is_ipv4_compat = segs[0..6] == [0, 0, 0, 0, 0, 0]; // ::/96 (deprecated)
    let is_ipv4_mapped = segs[0..5] == [0, 0, 0, 0, 0] && segs[5] == 0xffff; // ::ffff:0:0/96
    let is_ipv4_translated = segs[0..4] == [0, 0, 0, 0] && segs[4] == 0xffff && segs[5] == 0; // ::ffff:0:0:0/96
    let is_nat64_well_known = segs[0..6] == [0x0064, 0xff9b, 0, 0, 0, 0]; // 64:ff9b::/96
    let is_nat64_local = segs[0..3] == [0x0064, 0xff9b, 0x0001]; // 64:ff9b:1::/48
    let is_discard = segs[0..4] == [0x0100, 0, 0, 0]; // 100::/64
    let is_teredo = seg0 == 0x2001 && segs[1] == 0x0000; // 2001::/32
    let is_benchmarking = seg0 == 0x2001 && segs[1] == 0x0002 && segs[2] == 0x0000; // 2001:2::/48
    let is_documentation = seg0 == 0x2001 && segs[1] == 0x0db8; // 2001:db8::/32
    let is_6to4 = seg0 == 0x2002; // 2002::/16
    let is_non_global_unicast = (seg0 & 0xe000) != 0x2000; // Only 2000::/3 is IANA global unicast

    ip.is_loopback()
        || ip.is_unspecified()
        || ip.is_multicast()
        || is_unique_local
        || is_link_local
        || is_site_local
        || is_ipv4_compat
        || is_ipv4_mapped
        || is_ipv4_translated
        || is_nat64_well_known
        || is_nat64_local
        || is_discard
        || is_teredo
        || is_benchmarking
        || is_documentation
        || is_6to4
        || is_non_global_unicast
}

fn clamp_chars(raw: &str, max_chars: usize) -> String {
    let mut out = String::new();
    for ch in raw.chars() {
        if ch.is_control() && ch != '\n' {
            continue;
        }
        if out.chars().count() >= max_chars {
            break;
        }
        out.push(ch);
    }
    out
}

fn ensure_private_dir(dir: &Path) -> Result<()> {
    match fs::symlink_metadata(dir) {
        Ok(meta) => {
            if meta.file_type().is_symlink() || !meta.file_type().is_dir() {
                bail!(
                    "refusing to use non-directory or symlink VAPID directory {}",
                    dir.display()
                );
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
        }
        Err(e) => return Err(e).with_context(|| format!("checking {}", dir.display())),
    }
    fs::set_permissions(dir, fs::Permissions::from_mode(0o700))
        .with_context(|| format!("setting mode 0700 on {}", dir.display()))?;
    Ok(())
}

struct TempFileGuard {
    path: PathBuf,
    zero_on_drop: bool,
    armed: bool,
}

impl TempFileGuard {
    fn new(path: PathBuf, zero_on_drop: bool) -> Self {
        Self {
            path,
            zero_on_drop,
            armed: true,
        }
    }

    fn disarm(&mut self) {
        self.armed = false;
    }
}

impl Drop for TempFileGuard {
    fn drop(&mut self) {
        if !self.armed {
            return;
        }
        if self.zero_on_drop
            && let Ok(meta) = fs::symlink_metadata(&self.path)
            && meta.file_type().is_file()
            && let Ok(mut f) = OpenOptions::new().write(true).open(&self.path)
        {
            let mut rem = meta.len() as usize;
            if rem > 0 {
                let zeros = vec![0u8; rem.min(64 * 1024)];
                while rem > 0 {
                    let chunk = rem.min(zeros.len());
                    if f.write_all(&zeros[..chunk]).is_err() {
                        break;
                    }
                    rem -= chunk;
                }
                let _ = f.sync_all();
            }
        }
        let _ = fs::remove_file(&self.path);
    }
}

fn atomic_write_file(path: &Path, data: &[u8], mode: u32) -> Result<()> {
    let parent = path
        .parent()
        .context("VAPID key file path has no parent directory")?;
    let parent_meta = fs::symlink_metadata(parent)
        .with_context(|| format!("checking parent directory {}", parent.display()))?;
    if parent_meta.file_type().is_symlink() || !parent_meta.file_type().is_dir() {
        bail!(
            "refusing atomic write into symlink or non-directory parent {}",
            parent.display()
        );
    }
    match fs::symlink_metadata(path) {
        Ok(meta) => {
            if meta.file_type().is_symlink() || !meta.file_type().is_file() {
                bail!(
                    "refusing atomic write over symlink or non-regular target {}",
                    path.display()
                );
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(e).with_context(|| format!("checking target {}", path.display())),
    }

    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("vapid-file");
    let tmp_path = parent.join(format!(
        ".{file_name}.tmp-{}-{}",
        std::process::id(),
        rand::random::<u32>()
    ));
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(mode)
        .open(&tmp_path)
        .with_context(|| format!("creating temporary file {}", tmp_path.display()))?;
    let mut guard = TempFileGuard::new(tmp_path.clone(), (mode & 0o077) == 0);
    file.write_all(data)
        .with_context(|| format!("writing {}", tmp_path.display()))?;
    file.sync_all()
        .with_context(|| format!("fsyncing {}", tmp_path.display()))?;
    drop(file);
    fs::set_permissions(&tmp_path, fs::Permissions::from_mode(mode))
        .with_context(|| format!("setting mode {mode:o} on {}", tmp_path.display()))?;
    fs::rename(&tmp_path, path)
        .with_context(|| format!("renaming {} to {}", tmp_path.display(), path.display()))?;
    guard.disarm();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use p256::ecdsa::VerifyingKey;
    use p256::ecdsa::signature::Verifier;

    fn temp_vapid_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "hc-vapid-{name}-{}-{}",
            std::process::id(),
            rand::random::<u32>()
        ));
        let _ = fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn vapid_keys_persist_with_strict_permissions_and_sign_verifiable_es256_jwt() {
        let dir = temp_vapid_dir("persist");
        let keys1 = VapidKeys::load_or_init(&dir).unwrap();
        let keys2 = VapidKeys::load_or_init(&dir).unwrap();
        assert_eq!(keys1.public_key_b64url(), keys2.public_key_b64url());

        let key_mode = fs::metadata(dir.join(VAPID_KEY_FILENAME))
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(key_mode, 0o600);
        let pub_mode = fs::metadata(dir.join(VAPID_PUB_FILENAME))
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(pub_mode, 0o644);
        let dir_mode = fs::metadata(&dir).unwrap().permissions().mode() & 0o777;
        assert_eq!(dir_mode, 0o700);

        let jwt = keys1
            .sign_vapid_jwt("https://push.example.com", "mailto:ops@example.com", 3600)
            .unwrap();
        let parts: Vec<&str> = jwt.split('.').collect();
        assert_eq!(parts.len(), 3);
        let sig_bytes = URL_SAFE_NO_PAD.decode(parts[2]).unwrap();
        assert_eq!(sig_bytes.len(), 64);

        let pub_bytes = URL_SAFE_NO_PAD.decode(keys1.public_key_b64url()).unwrap();
        assert_eq!(pub_bytes.len(), 65);
        assert_eq!(pub_bytes[0], 0x04);
        let vk = VerifyingKey::from_sec1_bytes(&pub_bytes).unwrap();
        let sig = Signature::from_slice(&sig_bytes).unwrap();
        let signing_input = format!("{}.{}", parts[0], parts[1]);
        vk.verify(signing_input.as_bytes(), &sig).unwrap();

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn rfc8291_encrypt_decrypt_round_trip() {
        let ua_secret = generate_random_p256_secret().unwrap();
        let ua_pub_b64 = encode_uncompressed_public_key(&ua_secret.public_key());
        let mut auth_bytes = [0u8; 16];
        rand::rngs::OsRng.fill_bytes(&mut auth_bytes);
        let auth_b64 = URL_SAFE_NO_PAD.encode(auth_bytes);

        let payload = PushPayload::clamped(
            "evt-1",
            "completion",
            "Answer ready",
            "Build finished cleanly.",
            Some("42".to_string()),
            Some(99),
            "/#/threads/42",
            "thread-42",
        );
        let plaintext = serde_json::to_vec(&payload).unwrap();
        let ciphertext = encrypt_web_push_payload(&ua_pub_b64, &auth_b64, &plaintext).unwrap();
        assert!(ciphertext.len() > 86 + plaintext.len());
        assert_eq!(ciphertext[20], 65);

        let decrypted = decrypt_web_push_payload(&ua_secret, &auth_b64, &ciphertext).unwrap();
        assert_eq!(decrypted, plaintext);
    }

    #[test]
    fn validate_push_endpoint_blocks_ssrf_targets_and_allows_public_https() {
        assert!(validate_push_endpoint("https://push.example.com/sub/abc", false).is_ok());
        assert!(validate_push_endpoint("http://push.example.com/sub/abc", false).is_err());
        assert!(validate_push_endpoint("https://127.0.0.1/sub", false).is_err());
        assert!(validate_push_endpoint("http://127.0.0.1:9000/sub", false).is_err());
        assert!(validate_push_endpoint("http://127.0.0.1:9000/sub", true).is_ok());
        assert!(validate_push_endpoint("http://[::1]:9000/sub", true).is_ok());
        assert!(validate_push_endpoint("https://10.0.0.1/sub", false).is_err());
        assert!(validate_push_endpoint("https://172.16.0.5/sub", false).is_err());
        assert!(validate_push_endpoint("https://192.168.1.10/sub", false).is_err());
        assert!(validate_push_endpoint("https://169.254.169.254/latest/meta-data", false).is_err());
        assert!(validate_push_endpoint("https://[::1]/sub", false).is_err());
        assert!(validate_push_endpoint("https://[fc00::1]/sub", false).is_err());
        assert!(validate_push_endpoint("https://[fe80::1]/sub", false).is_err());
        assert!(validate_push_endpoint("https://[::ffff:127.0.0.1]/sub", false).is_err());
        assert!(
            validate_push_endpoint("https://metadata.google.internal/computeMetadata", false)
                .is_err()
        );
        assert!(validate_push_endpoint("https://localhost/sub", false).is_err());
        assert!(validate_push_endpoint("https://user:pass@push.example.com/sub", false).is_err());
    }

    #[test]
    fn is_forbidden_ipv6_rejects_nat64_tunnel_compat_translated_discard_and_doc() {
        let forbidden = [
            "::1",
            "::",
            "fc00::1",
            "fd12:3456::1",
            "fe80::1",
            "fec0::1",
            "ff02::1",
            "64:ff9b::169.254.169.254",
            "64:ff9b:1::1",
            "::127.0.0.1",
            "::ffff:127.0.0.1",
            "::ffff:0:127.0.0.1",
            "::ffff:0:0:127.0.0.1",
            "2002::1",
            "2002:7f00:0001::1",
            "2001::1",
            "2001:0:4136:e378:8000:63bf:3fff:fdd2",
            "100::1",
            "2001:db8::1",
            "2001:2::1",
        ];
        for raw in forbidden {
            let ip: Ipv6Addr = raw.parse().unwrap_or_else(|e| panic!("parse {raw}: {e}"));
            assert!(is_forbidden_ipv6(ip), "expected IPv6 {raw} to be forbidden");
            assert!(
                validate_push_endpoint(&format!("https://[{raw}]/sub"), false).is_err(),
                "expected endpoint https://[{raw}]/sub to be rejected"
            );
        }

        // Real global unicast IPv6 addresses are allowed.
        for allowed in [
            "2606:4700::1111",
            "2001:4860:4860::8888",
            "2a00:1450:4001::1",
        ] {
            let ip: Ipv6Addr = allowed.parse().unwrap();
            assert!(
                !is_forbidden_ipv6(ip),
                "expected global unicast {allowed} to be allowed"
            );
        }
    }

    #[tokio::test]
    async fn public_ip_dns_resolver_blocks_private_and_mixed_addrs() {
        // Direct reqwest Resolve invocation on "localhost" must reject loopback IPs.
        let name: Name = "localhost".parse().unwrap();
        let res = PublicIpDnsResolver.resolve(name).await;
        assert!(res.is_err(), "PublicIpDnsResolver must reject localhost");

        // Mixed public + private resolved set must be rejected atomically.
        let mixed = vec![
            SocketAddr::new(IpAddr::V4(Ipv4Addr::new(203, 0, 113, 10)), 443),
            SocketAddr::new(IpAddr::V4(Ipv4Addr::new(10, 0, 0, 1)), 443),
        ];
        assert!(validate_resolved_socket_addrs(mixed).is_err());

        // NAT64 resolved address must be rejected.
        let nat64 = vec![SocketAddr::new(
            IpAddr::V6("64:ff9b::169.254.169.254".parse().unwrap()),
            443,
        )];
        assert!(validate_resolved_socket_addrs(nat64).is_err());

        // Pure public resolved addresses succeed and return exact SocketAddrs.
        let public = vec![
            SocketAddr::new(IpAddr::V4(Ipv4Addr::new(203, 0, 113, 10)), 443),
            SocketAddr::new(IpAddr::V6("2606:4700::1111".parse().unwrap()), 443),
        ];
        let ok = validate_resolved_socket_addrs(public.clone()).unwrap();
        assert_eq!(ok, public);
    }

    #[test]
    fn validate_subscription_keys_rejects_oversized_before_decode_and_clamped_rejects_backslash() {
        let huge_p256 = "A".repeat(129);
        let huge_auth = "A".repeat(65);
        let err_p = validate_subscription_keys(&huge_p256, "AAAAAAAAAAAAAAAAAAAAAA").unwrap_err();
        assert!(err_p.to_string().contains("maximum length"));
        let err_a = validate_subscription_keys("AAAA", &huge_auth).unwrap_err();
        assert!(err_a.to_string().contains("maximum length"));

        let bad_urls = [
            "/\\evil.com",
            "\\/evil.com",
            "//evil.com/path",
            "https://evil.com/path",
            "javascript:alert(1)",
            "/#/threads\nEvil",
        ];
        for raw in bad_urls {
            let p = PushPayload::clamped("e1", "test", "T", "B", None, None, raw, "tag");
            assert_eq!(p.url, "/", "expected `{raw}` to be clamped to `/`");
        }
        let good = PushPayload::clamped("e2", "test", "T", "B", None, None, "/#/threads/123", "t");
        assert_eq!(good.url, "/#/threads/123");
    }

    #[test]
    fn push_atomic_write_refuses_symlinks_and_leaves_no_tmp_files() {
        use std::os::unix::fs::symlink;

        let dir = temp_vapid_dir("symlink");
        let real_dir = dir.join("real");
        let outside = dir.join("outside.key");
        fs::create_dir_all(&real_dir).unwrap();
        fs::write(&outside, "ORIG").unwrap();

        // 1. Symlink target refused.
        let sym_target = real_dir.join("vapid.key");
        symlink(&outside, &sym_target).unwrap();
        assert!(atomic_write_file(&sym_target, b"NEW", 0o600).is_err());
        assert_eq!(fs::read_to_string(&outside).unwrap(), "ORIG");

        // 2. Symlink parent refused.
        let sym_parent = dir.join("sym-parent");
        symlink(&real_dir, &sym_parent).unwrap();
        assert!(atomic_write_file(&sym_parent.join("new.key"), b"NEW", 0o600).is_err());

        // 3. Directory target refused (and if rename failed, zero .tmp-* files remain).
        let dir_target = real_dir.join("as-dir");
        fs::create_dir_all(&dir_target).unwrap();
        assert!(atomic_write_file(&dir_target, b"NEW", 0o600).is_err());

        // Verify zero `.tmp-` leftovers anywhere in `real_dir`.
        for entry in fs::read_dir(&real_dir).unwrap() {
            let name = entry.unwrap().file_name().to_string_lossy().to_string();
            assert!(!name.contains(".tmp-"), "leftover temp file: {name}");
        }
        let _ = fs::remove_dir_all(&dir);
    }
}
