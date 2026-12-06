// URL validation and SSRF protection helpers for outbound requests and external tools.
use std::net::IpAddr;

use reqwest::Url;

fn is_forbidden_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            let [a, b, _, _] = v4.octets();
            v4.is_loopback()
                || v4.is_private()
                || v4.is_link_local()
                || v4.is_broadcast()
                || v4.is_documentation()
                || v4.is_multicast()
                || v4.is_unspecified()
                // Carrier-grade NAT (100.64.0.0/10)
                || (a == 100 && (64..=127).contains(&b))
                // Benchmarking (198.18.0.0/15)
                || (a == 198 && (b == 18 || b == 19))
        }
        IpAddr::V6(v6) => {
            if let Some(v4) = v6.to_ipv4_mapped() {
                return is_forbidden_ip(IpAddr::V4(v4));
            }
            let seg0 = v6.segments()[0];
            v6.is_loopback()
                || v6.is_unspecified()
                || v6.is_multicast()
                // Unique local (fc00::/7)
                || (seg0 & 0xfe00) == 0xfc00
                // Link-local (fe80::/10)
                || (seg0 & 0xffc0) == 0xfe80
        }
    }
}

/// Parses an external HTTP(S) URL, rejecting leading dashes (argument injection),
/// non-HTTP(S) schemes, and missing hosts.
pub fn parse_http_url(raw: &str) -> Result<Url, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.starts_with('-') {
        return Err("invalid url".into());
    }
    let url = Url::parse(trimmed).map_err(|_| "invalid url".to_string())?;
    match url.scheme() {
        "http" | "https" => {}
        _ => return Err("unsupported url scheme".into()),
    }
    if url.host_str().is_none() {
        return Err("missing url host".into());
    }
    Ok(url)
}

/// Validates that `raw` is an HTTP(S) URL whose host matches one of `allowed_domains`
/// (exact match or subdomain).
pub fn validate_host_url(raw: &str, allowed_domains: &[&str]) -> Result<Url, String> {
    let url = parse_http_url(raw)?;
    let host = url.host_str().unwrap_or("").to_lowercase();
    let ok = allowed_domains
        .iter()
        .any(|d| host == *d || host.ends_with(&format!(".{d}")));
    if !ok {
        return Err("url host is not allowed".into());
    }
    Ok(url)
}

/// Validates that `raw` is an HTTP(S) URL pointing only to public, globally routable IPs
/// (blocks localhost, private LANs, link-local / cloud metadata endpoints).
pub async fn validate_public_http_url(raw: &str) -> Result<Url, String> {
    let url = parse_http_url(raw)?;
    let host = url.host_str().unwrap_or("").to_lowercase();
    if host == "localhost" || host.ends_with(".localhost") || host.ends_with(".local") || host.ends_with(".internal") {
        return Err("local url is not allowed".into());
    }
    if let Ok(ip) = host.trim_matches(['[', ']']).parse::<IpAddr>() {
        if is_forbidden_ip(ip) {
            return Err("private or local ip is not allowed".into());
        }
        return Ok(url);
    }
    let port = url.port_or_known_default().unwrap_or(443);
    let addrs = tokio::net::lookup_host((host.as_str(), port))
        .await
        .map_err(|_| "failed to resolve host".to_string())?;
    let mut saw_any = false;
    for addr in addrs {
        saw_any = true;
        if is_forbidden_ip(addr.ip()) {
            return Err("private or local ip is not allowed".into());
        }
    }
    if !saw_any {
        return Err("failed to resolve host".into());
    }
    Ok(url)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_flags_and_bad_schemes() {
        assert!(parse_http_url("--exec=calc.exe").is_err());
        assert!(parse_http_url("-o /tmp/x").is_err());
        assert!(parse_http_url("file:///C:/Windows/win.ini").is_err());
        assert!(parse_http_url("javascript:alert(1)").is_err());
    }

    #[test]
    fn host_allowlist_blocks_substrings() {
        assert!(validate_host_url("https://music.apple.com/us/playlist/x/pl.123", &["music.apple.com"]).is_ok());
        assert!(validate_host_url("http://127.0.0.1/?a=music.apple.com/pl.1", &["music.apple.com"]).is_err());
        assert!(validate_host_url("https://evil-music.apple.com.attacker.com/pl.1", &["music.apple.com"]).is_err());
    }

    #[test]
    fn forbidden_ips_detected() {
        assert!(is_forbidden_ip("127.0.0.1".parse().unwrap()));
        assert!(is_forbidden_ip("169.254.169.254".parse().unwrap()));
        assert!(is_forbidden_ip("10.0.0.1".parse().unwrap()));
        assert!(is_forbidden_ip("192.168.1.1".parse().unwrap()));
        assert!(is_forbidden_ip("172.16.0.1".parse().unwrap()));
        assert!(is_forbidden_ip("::1".parse().unwrap()));
        assert!(!is_forbidden_ip("8.8.8.8".parse().unwrap()));
    }
}
