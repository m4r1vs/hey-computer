//! Private ECDSA P-256 Certificate Authority for mandatory mTLS authentication
//! and device certificate issuance/renewal.

use std::fs::{self, OpenOptions};
use std::io::{BufReader, Write};
use std::net::IpAddr;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::Path;
use std::sync::Arc;

use anyhow::{Context, Result, bail};
use rand::RngCore;
use rcgen::{
    BasicConstraints, CertificateParams, CertificateSigningRequestParams, DistinguishedName,
    DnType, ExtendedKeyUsagePurpose, IsCa, Issuer, KeyPair, KeyUsagePurpose, SerialNumber,
};
use rustls::RootCertStore;
use rustls::pki_types::{CertificateDer, PrivateKeyDer};
use rustls::server::WebPkiClientVerifier;
use sha2::{Digest, Sha256};
use time::{Duration, OffsetDateTime};
use x509_parser::prelude::{FromDer, X509Certificate};

use crate::store::DeviceRole;

const CA_CERT_FILENAME: &str = "ca.crt";
const CA_KEY_FILENAME: &str = "ca.key";
const CA_VALIDITY_DAYS: i64 = 3650;

/// Metadata returned after signing a device CSR.
#[derive(Debug, Clone)]
pub struct SignedClientCert {
    pub cert_pem: String,
    pub serial_hex: String,
    pub fingerprint_sha256: String,
    pub expires_at_ms: i64,
}

/// Verified metadata extracted from a peer client certificate DER blob.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerifiedPeerCert {
    pub serial_hex: String,
    pub fingerprint_sha256: String,
    pub common_name: Option<String>,
    pub expires_at_ms: i64,
}

/// Internal Root CA owned by the server daemon for signing and verifying client
/// certificates over mandatory mTLS.
pub struct PrivateCa {
    ca_cert_pem: String,
    ca_cert_der: Vec<u8>,
    ca_fingerprint: String,
    ca_key_pem: String,
}

impl std::fmt::Debug for PrivateCa {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PrivateCa")
            .field("ca_fingerprint", &self.ca_fingerprint)
            .finish_non_exhaustive()
    }
}

impl PrivateCa {
    /// Load an existing CA from `pki_dir` (`ca.crt` + `ca.key`), or generate and
    /// persist a new ECDSA P-256 Root CA with strict file permissions (`0700` dir,
    /// `0600` key, `0644` cert).
    pub fn load_or_init(pki_dir: &Path) -> Result<Self> {
        ensure_rustls_crypto_provider();
        ensure_private_dir(pki_dir)?;

        let cert_path = pki_dir.join(CA_CERT_FILENAME);
        let key_path = pki_dir.join(CA_KEY_FILENAME);

        match (cert_path.exists(), key_path.exists()) {
            (true, true) => Self::load_existing(&cert_path, &key_path),
            (false, false) => Self::generate_and_save(&cert_path, &key_path),
            (true, false) => bail!(
                "private CA cert exists at {} but key {} is missing",
                cert_path.display(),
                key_path.display()
            ),
            (false, true) => bail!(
                "private CA key exists at {} but cert {} is missing",
                key_path.display(),
                cert_path.display()
            ),
        }
    }

    fn load_existing(cert_path: &Path, key_path: &Path) -> Result<Self> {
        let ca_cert_pem = fs::read_to_string(cert_path)
            .with_context(|| format!("reading CA certificate {}", cert_path.display()))?;
        let ca_key_pem = fs::read_to_string(key_path)
            .with_context(|| format!("reading CA key {}", key_path.display()))?;

        let ca_cert_der = first_cert_der_from_pem(&ca_cert_pem)
            .with_context(|| format!("parsing CA certificate {}", cert_path.display()))?;
        let (_, x509) =
            X509Certificate::from_der(&ca_cert_der).context("decoding CA certificate DER")?;
        if !x509.is_ca() {
            bail!("loaded certificate at {} is not a CA", cert_path.display());
        }
        // Validate that the private key parses cleanly and matches the cert via Issuer::from_ca_cert_pem.
        let key_pair = KeyPair::from_pem(&ca_key_pem)
            .with_context(|| format!("parsing CA private key {}", key_path.display()))?;
        let _issuer = Issuer::from_ca_cert_pem(&ca_cert_pem, &key_pair)
            .context("validating CA certificate against private key")?;

        let ca_fingerprint = sha256_hex(&ca_cert_der);
        Ok(Self {
            ca_cert_pem,
            ca_cert_der,
            ca_fingerprint,
            ca_key_pem,
        })
    }

    fn generate_and_save(cert_path: &Path, key_path: &Path) -> Result<Self> {
        let key_pair = KeyPair::generate_for(&rcgen::PKCS_ECDSA_P256_SHA256)
            .context("generating ECDSA P-256 CA key pair")?;
        let now = OffsetDateTime::now_utc();
        let mut params = CertificateParams::default();
        let mut dn = DistinguishedName::new();
        dn.push(DnType::CommonName, "Hey Computer Internal CA");
        params.distinguished_name = dn;
        params.is_ca = IsCa::Ca(BasicConstraints::Constrained(0));
        params.key_usages = vec![KeyUsagePurpose::KeyCertSign, KeyUsagePurpose::CrlSign];
        params.serial_number = Some(random_serial_number());
        params.not_before = now - Duration::minutes(5);
        params.not_after = now + Duration::days(CA_VALIDITY_DAYS);

        let cert = params
            .self_signed(&key_pair)
            .context("self-signing private CA certificate")?;
        let ca_cert_pem = cert.pem();
        let ca_cert_der = cert.der().to_vec();
        let ca_key_pem = key_pair.serialize_pem();
        let ca_fingerprint = sha256_hex(&ca_cert_der);

        atomic_write_file(key_path, ca_key_pem.as_bytes(), 0o600)?;
        atomic_write_file(cert_path, ca_cert_pem.as_bytes(), 0o644)?;

        Ok(Self {
            ca_cert_pem,
            ca_cert_der,
            ca_fingerprint,
            ca_key_pem,
        })
    }

    /// PEM-encoded Root CA certificate (safe to share with clients).
    pub fn ca_cert_pem(&self) -> &str {
        &self.ca_cert_pem
    }

    /// DER-encoded Root CA certificate bytes.
    pub fn ca_cert_der(&self) -> &[u8] {
        &self.ca_cert_der
    }

    /// Lowercase hex SHA-256 fingerprint of the CA certificate DER.
    pub fn ca_fingerprint(&self) -> &str {
        &self.ca_fingerprint
    }

    /// Verify a CSR's proof of possession and sign a strictly scoped leaf client
    /// certificate. All security-sensitive fields (`is_ca`, `CN`, `OU`, SANs, key
    /// usages, EKU, serial, validity) are forcibly overwritten by the CA.
    pub fn sign_client_csr(
        &self,
        csr_pem: &str,
        device_id: &str,
        role: DeviceRole,
        validity_days: u32,
    ) -> Result<SignedClientCert> {
        if device_id.trim().is_empty() {
            bail!("device_id must not be empty");
        }
        if !(1..=365).contains(&validity_days) {
            bail!("validity_days must be in 1..=365, got {validity_days}");
        }

        let mut csr = CertificateSigningRequestParams::from_pem(csr_pem)
            .context("parsing or verifying client CSR signature")?;

        let now = OffsetDateTime::now_utc();
        let expires_at = now + Duration::days(i64::from(validity_days));

        let mut dn = DistinguishedName::new();
        dn.push(DnType::CommonName, device_id);
        dn.push(DnType::OrganizationalUnitName, role.as_str());

        csr.params.distinguished_name = dn;
        csr.params.subject_alt_names = Vec::new();
        csr.params.is_ca = IsCa::NoCa;
        csr.params.key_usages = vec![KeyUsagePurpose::DigitalSignature];
        csr.params.extended_key_usages = vec![ExtendedKeyUsagePurpose::ClientAuth];
        csr.params.serial_number = Some(random_serial_number());
        csr.params.not_before = now - Duration::minutes(5);
        csr.params.not_after = expires_at;

        let ca_key =
            KeyPair::from_pem(&self.ca_key_pem).context("reloading CA private key for signing")?;
        let issuer = Issuer::from_ca_cert_pem(&self.ca_cert_pem, &ca_key)
            .context("building CA issuer for signing")?;

        let cert = csr
            .signed_by(&issuer)
            .context("signing client certificate from CSR")?;
        let cert_der = cert.der().to_vec();
        let cert_pem = cert.pem();
        let (_, x509) =
            X509Certificate::from_der(&cert_der).context("parsing newly signed certificate")?;
        let serial_hex = normalize_serial_hex(x509.raw_serial());
        let fingerprint_sha256 = sha256_hex(&cert_der);
        let expires_at_ms = expires_at.unix_timestamp().saturating_mul(1000);

        Ok(SignedClientCert {
            cert_pem,
            serial_hex,
            fingerprint_sha256,
            expires_at_ms,
        })
    }

    /// Cryptographically verify a DER-encoded client leaf certificate against
    /// this CA, rejecting CA certs, invalid signatures, and expired certs.
    pub fn verify_client_cert_der(&self, der: &[u8]) -> Result<VerifiedPeerCert> {
        let (_, ca_x509) =
            X509Certificate::from_der(&self.ca_cert_der).context("parsing CA certificate")?;
        let (_, cert) =
            X509Certificate::from_der(der).context("parsing peer client certificate DER")?;

        if cert.is_ca() {
            bail!("peer certificate is a CA certificate and cannot authenticate as a client");
        }
        if !cert.validity().is_valid() {
            bail!("peer client certificate is expired or not yet valid");
        }
        cert.verify_signature(Some(ca_x509.public_key()))
            .context("peer client certificate signature did not verify against internal CA")?;

        let serial_hex = normalize_serial_hex(cert.raw_serial());
        let fingerprint_sha256 = sha256_hex(der);
        let common_name = cert
            .subject()
            .iter_common_name()
            .next()
            .and_then(|attr| attr.as_str().ok())
            .map(ToOwned::to_owned);
        let expires_at_ms = cert.validity().not_after.timestamp().saturating_mul(1000);

        Ok(VerifiedPeerCert {
            serial_hex,
            fingerprint_sha256,
            common_name,
            expires_at_ms,
        })
    }

    /// Build a TLS 1.3-only `rustls::ServerConfig` that requires a valid client
    /// certificate signed by this internal CA.
    pub fn build_mtls_server_config(
        &self,
        cert_path: &Path,
        key_path: &Path,
    ) -> Result<Arc<rustls::ServerConfig>> {
        ensure_rustls_crypto_provider();
        let certs = load_cert_chain(cert_path)?;
        let key = load_private_key(key_path)?;

        let mut roots = RootCertStore::empty();
        roots
            .add(CertificateDer::from(self.ca_cert_der.clone()))
            .context("adding internal CA cert to mTLS verifier root store")?;
        #[allow(deprecated)]
        let verifier = WebPkiClientVerifier::builder(Arc::new(roots))
            .build()
            .context("building mandatory mTLS client verifier")?;

        #[allow(deprecated)]
        let mut cfg =
            rustls::ServerConfig::builder_with_protocol_versions(&[&rustls::version::TLS13])
                .with_client_cert_verifier(verifier)
                .with_single_cert(certs, key)
                .context("building mTLS rustls ServerConfig")?;
        cfg.alpn_protocols = vec![b"http/1.1".to_vec()];
        Ok(Arc::new(cfg))
    }

    /// Build a TLS 1.3-only server-auth `rustls::ServerConfig` for the dashboard.
    pub fn build_tls_server_config(
        cert_path: &Path,
        key_path: &Path,
    ) -> Result<Arc<rustls::ServerConfig>> {
        ensure_rustls_crypto_provider();
        let certs = load_cert_chain(cert_path)?;
        let key = load_private_key(key_path)?;

        #[allow(deprecated)]
        let mut cfg =
            rustls::ServerConfig::builder_with_protocol_versions(&[&rustls::version::TLS13])
                .with_no_client_auth()
                .with_single_cert(certs, key)
                .context("building dashboard TLS rustls ServerConfig")?;
        cfg.alpn_protocols = vec![b"http/1.1".to_vec()];
        Ok(Arc::new(cfg))
    }
}

/// Generate a fresh ECDSA P-256 client private key and PEM-encoded CSR.
pub fn generate_client_csr(common_name: &str) -> Result<(String, String)> {
    let key_pair = KeyPair::generate_for(&rcgen::PKCS_ECDSA_P256_SHA256)
        .context("generating client ECDSA P-256 key pair")?;
    let mut params = CertificateParams::default();
    let mut dn = DistinguishedName::new();
    dn.push(DnType::CommonName, common_name);
    params.distinguished_name = dn;
    let csr = params
        .serialize_request(&key_pair)
        .context("serializing client CSR")?;
    Ok((key_pair.serialize_pem(), csr.pem()?))
}

/// Generate a self-signed server certificate and private key (for tests and local dev).
pub fn generate_self_signed_server_cert(
    dns_names: &[&str],
    ips: &[IpAddr],
) -> Result<(String, String)> {
    let key_pair = KeyPair::generate_for(&rcgen::PKCS_ECDSA_P256_SHA256)
        .context("generating self-signed server key pair")?;
    let mut subject_alt_names: Vec<String> = dns_names.iter().map(|s| (*s).to_string()).collect();
    for ip in ips {
        subject_alt_names.push(ip.to_string());
    }
    let mut params =
        CertificateParams::new(subject_alt_names).context("building server cert params")?;
    let now = OffsetDateTime::now_utc();
    params.not_before = now - Duration::minutes(5);
    params.not_after = now + Duration::days(30);
    params.is_ca = IsCa::NoCa;
    params.key_usages = vec![KeyUsagePurpose::DigitalSignature];
    params.extended_key_usages = vec![ExtendedKeyUsagePurpose::ServerAuth];
    let cert = params
        .self_signed(&key_pair)
        .context("self-signing server certificate")?;
    Ok((cert.pem(), key_pair.serialize_pem()))
}

/// Decode the first CERTIFICATE block from a PEM string into DER bytes.
pub fn first_cert_der_from_pem(pem: &str) -> Result<Vec<u8>> {
    let mut reader = BufReader::new(pem.as_bytes());
    let cert = rustls_pemfile::certs(&mut reader)
        .next()
        .context("PEM contains no certificate")?
        .context("decoding PEM certificate block")?;
    Ok(cert.to_vec())
}

fn load_cert_chain(path: &Path) -> Result<Vec<CertificateDer<'static>>> {
    let file =
        fs::File::open(path).with_context(|| format!("opening TLS cert {}", path.display()))?;
    let mut reader = BufReader::new(file);
    let certs: Vec<CertificateDer<'static>> = rustls_pemfile::certs(&mut reader)
        .collect::<std::result::Result<Vec<_>, _>>()
        .with_context(|| format!("reading TLS certs from {}", path.display()))?;
    if certs.is_empty() {
        bail!("no certificates found in {}", path.display());
    }
    Ok(certs)
}

fn load_private_key(path: &Path) -> Result<PrivateKeyDer<'static>> {
    let file =
        fs::File::open(path).with_context(|| format!("opening TLS key {}", path.display()))?;
    let mut reader = BufReader::new(file);
    rustls_pemfile::private_key(&mut reader)
        .with_context(|| format!("reading TLS key from {}", path.display()))?
        .with_context(|| format!("no private key found in {}", path.display()))
}

pub(crate) fn ensure_rustls_crypto_provider() {
    // Pure-Rust `ring` backend avoids any C/OpenSSL/aws-lc build requirement.
    #[allow(deprecated)]
    let _ = rustls::crypto::ring::default_provider().install_default();
}

fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    hex::encode(digest)
}

fn normalize_serial_hex(raw: &[u8]) -> String {
    let trimmed = match raw.iter().position(|&b| b != 0) {
        Some(idx) => &raw[idx..],
        None => &[0u8],
    };
    hex::encode(trimmed)
}

fn random_serial_number() -> SerialNumber {
    let mut bytes = [0u8; 16];
    rand::rngs::OsRng.fill_bytes(&mut bytes);
    // Keep serial strictly positive in ASN.1 INTEGER encoding.
    bytes[0] &= 0x7f;
    if bytes.iter().all(|&b| b == 0) {
        bytes[15] = 1;
    }
    SerialNumber::from_slice(&bytes)
}

fn ensure_private_dir(dir: &Path) -> Result<()> {
    fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    fs::set_permissions(dir, fs::Permissions::from_mode(0o700))
        .with_context(|| format!("setting mode 0700 on {}", dir.display()))?;
    Ok(())
}

fn atomic_write_file(path: &Path, data: &[u8], mode: u32) -> Result<()> {
    let parent = path
        .parent()
        .context("PKI file path has no parent directory")?;
    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("pki-file");
    let tmp_path = parent.join(format!(".{file_name}.tmp-{}", std::process::id()));
    let mut file = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(mode)
        .open(&tmp_path)
        .with_context(|| format!("creating temporary file {}", tmp_path.display()))?;
    file.write_all(data)
        .with_context(|| format!("writing {}", tmp_path.display()))?;
    file.sync_all()
        .with_context(|| format!("fsyncing {}", tmp_path.display()))?;
    drop(file);
    fs::set_permissions(&tmp_path, fs::Permissions::from_mode(mode))
        .with_context(|| format!("setting mode {mode:o} on {}", tmp_path.display()))?;
    fs::rename(&tmp_path, path)
        .with_context(|| format!("renaming {} to {}", tmp_path.display(), path.display()))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_pki(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "hc-pki-{name}-{}-{}",
            std::process::id(),
            rand::random::<u32>()
        ));
        let _ = fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn ca_persists_and_reloads_with_strict_permissions() {
        let dir = temp_pki("persist");
        let ca1 = PrivateCa::load_or_init(&dir).unwrap();
        let ca2 = PrivateCa::load_or_init(&dir).unwrap();
        assert_eq!(ca1.ca_fingerprint(), ca2.ca_fingerprint());
        assert_eq!(ca1.ca_cert_pem(), ca2.ca_cert_pem());

        let key_mode = fs::metadata(dir.join(CA_KEY_FILENAME))
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(key_mode, 0o600);
        let dir_mode = fs::metadata(&dir).unwrap().permissions().mode() & 0o777;
        assert_eq!(dir_mode, 0o700);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn sign_client_csr_overwrites_hostile_fields_and_verifies() {
        let dir = temp_pki("hostile-csr");
        let ca = PrivateCa::load_or_init(&dir).unwrap();

        // Craft a CSR that tries to claim CA status, admin CN, and SANs.
        let key = KeyPair::generate_for(&rcgen::PKCS_ECDSA_P256_SHA256).unwrap();
        let mut params = CertificateParams::new(vec!["evil.example".to_string()]).unwrap();
        let mut dn = DistinguishedName::new();
        dn.push(DnType::CommonName, "admin");
        params.distinguished_name = dn;
        params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
        params.key_usages = vec![KeyUsagePurpose::KeyCertSign];
        let csr_pem = params.serialize_request(&key).unwrap().pem().unwrap();

        let signed = ca
            .sign_client_csr(&csr_pem, "dev-host-1", DeviceRole::HostNode, 30)
            .unwrap();
        let der = first_cert_der_from_pem(&signed.cert_pem).unwrap();
        let verified = ca.verify_client_cert_der(&der).unwrap();
        assert_eq!(verified.common_name.as_deref(), Some("dev-host-1"));
        assert_eq!(verified.serial_hex, signed.serial_hex);
        assert_eq!(verified.fingerprint_sha256, signed.fingerprint_sha256);

        let (_, x509) = X509Certificate::from_der(&der).unwrap();
        assert!(!x509.is_ca(), "CA must overwrite hostile is_ca=true");
        assert!(
            x509.subject_alternative_name().unwrap().is_none(),
            "CA must strip CSR SANs"
        );
        let eku = x509.extended_key_usage().unwrap().unwrap().value;
        assert!(eku.client_auth);
        assert!(!eku.server_auth);

        // Untrusted CA must reject the cert.
        let other_dir = temp_pki("other-ca");
        let other_ca = PrivateCa::load_or_init(&other_dir).unwrap();
        assert!(other_ca.verify_client_cert_der(&der).is_err());

        // CA cert itself must be rejected as a client cert.
        assert!(ca.verify_client_cert_der(ca.ca_cert_der()).is_err());

        let _ = fs::remove_dir_all(&dir);
        let _ = fs::remove_dir_all(&other_dir);
    }
}
