//! SSRF guards for outbound HTTPS to user-configured endpoints (MCP OAuth
//! discovery, registration and token calls): URL shape checks, a DNS resolver
//! that refuses non-public addresses, and the IPv4/IPv6 deny ranges behind both.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};

use anyhow::{Context, Result, bail};
use reqwest::dns::{Addrs, Name, Resolve, Resolving};
use url::{Host, Url};

const MAX_ENDPOINT_LEN: usize = 2048;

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

/// Validate a user-supplied outbound endpoint URL against SSRF rules.
///
/// Requires `https://` (unless `allow_loopback_http` is `true` for loopback tests)
/// and rejects private, loopback, link-local, unspecified, multicast, and cloud
/// metadata hosts/IPs.
pub fn validate_public_https_endpoint(endpoint: &str, allow_loopback_http: bool) -> Result<Url> {
    let trimmed = endpoint.trim();
    if trimmed.is_empty() || trimmed.len() > MAX_ENDPOINT_LEN {
        bail!("endpoint must be 1..={MAX_ENDPOINT_LEN} bytes");
    }
    if trimmed.chars().any(char::is_control) {
        bail!("endpoint must not contain control characters");
    }
    let parsed = Url::parse(trimmed).context("invalid endpoint URL")?;
    if !parsed.username().is_empty() || parsed.password().is_some() {
        bail!("endpoint must not contain embedded credentials");
    }

    let host = parsed.host().context("endpoint missing host")?;
    let is_loopback_ip = match host {
        Host::Ipv4(v4) => v4.is_loopback(),
        Host::Ipv6(v6) => v6.is_loopback(),
        Host::Domain(_) => false,
    };

    match parsed.scheme() {
        "https" => {}
        "http" if allow_loopback_http && is_loopback_ip => {}
        other => bail!("endpoint must use https (got `{other}`)"),
    }

    match host {
        Host::Ipv4(v4) => {
            if allow_loopback_http && v4.is_loopback() {
                return Ok(parsed);
            }
            if is_forbidden_ipv4(v4) {
                bail!("endpoint IP address is not publicly routable");
            }
        }
        Host::Ipv6(v6) => {
            if allow_loopback_http && v6.is_loopback() {
                return Ok(parsed);
            }
            if is_forbidden_ipv6(v6) {
                bail!("endpoint IPv6 address is not publicly routable");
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
                bail!("endpoint domain is not allowed");
            }
        }
    }

    Ok(parsed)
}

/// Resolve and verify that every IP returned for an endpoint URL is publicly routable.
pub async fn validate_public_https_endpoint_dns(url: &Url) -> Result<Vec<SocketAddr>> {
    let port = url.port_or_known_default().unwrap_or(443);
    match url.host().context("endpoint URL missing host")? {
        Host::Ipv4(v4) => {
            if is_forbidden_ipv4(v4) {
                bail!("endpoint IP address is not publicly routable");
            }
            Ok(vec![SocketAddr::new(IpAddr::V4(v4), port)])
        }
        Host::Ipv6(v6) => {
            if is_forbidden_ipv6(v6) {
                bail!("endpoint IPv6 address is not publicly routable");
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
        .context("DNS lookup failed for endpoint")?;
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
            bail!("endpoint resolved to a non-public IP address");
        }
        validated.push(addr);
    }
    if validated.is_empty() {
        bail!("endpoint DNS lookup returned no addresses");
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validate_public_https_endpoint_blocks_ssrf_targets_and_allows_public_https() {
        assert!(validate_public_https_endpoint("https://api.example.com/sub/abc", false).is_ok());
        assert!(validate_public_https_endpoint("http://api.example.com/sub/abc", false).is_err());
        assert!(validate_public_https_endpoint("https://127.0.0.1/sub", false).is_err());
        assert!(validate_public_https_endpoint("http://127.0.0.1:9000/sub", false).is_err());
        assert!(validate_public_https_endpoint("http://127.0.0.1:9000/sub", true).is_ok());
        assert!(validate_public_https_endpoint("http://[::1]:9000/sub", true).is_ok());
        assert!(validate_public_https_endpoint("https://10.0.0.1/sub", false).is_err());
        assert!(validate_public_https_endpoint("https://172.16.0.5/sub", false).is_err());
        assert!(validate_public_https_endpoint("https://192.168.1.10/sub", false).is_err());
        assert!(
            validate_public_https_endpoint("https://169.254.169.254/latest/meta-data", false)
                .is_err()
        );
        assert!(validate_public_https_endpoint("https://[::1]/sub", false).is_err());
        assert!(validate_public_https_endpoint("https://[fc00::1]/sub", false).is_err());
        assert!(validate_public_https_endpoint("https://[fe80::1]/sub", false).is_err());
        assert!(validate_public_https_endpoint("https://[::ffff:127.0.0.1]/sub", false).is_err());
        assert!(
            validate_public_https_endpoint(
                "https://metadata.google.internal/computeMetadata",
                false
            )
            .is_err()
        );
        assert!(validate_public_https_endpoint("https://localhost/sub", false).is_err());
        assert!(
            validate_public_https_endpoint("https://user:pass@api.example.com/sub", false).is_err()
        );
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
                validate_public_https_endpoint(&format!("https://[{raw}]/sub"), false).is_err(),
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
}
