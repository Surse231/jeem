// URL validation, SSRF-safe redirect following, and HTTP/HTTPS/SOCKS5 proxy management.
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};

use base64::{Engine, engine::general_purpose::STANDARD};
use reqwest::Url;
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

use crate::{Ctx, identity, shell, ytm};

pub struct HttpClient {
    inner: RwLock<reqwest::Client>,
    no_redirect: RwLock<reqwest::Client>,
    proxy_url: RwLock<Option<String>>,
    effective_proxy: RwLock<Option<String>>,
    bridge_stop: Mutex<Option<Arc<AtomicBool>>>,
}

#[derive(Clone)]
struct Socks5Config {
    host: String,
    port: u16,
    auth: Option<(String, String)>,
}

fn parse_socks5_config(raw: &str) -> Result<Socks5Config, String> {
    let url = Url::parse(raw.trim()).map_err(|_| "Invalid proxy URL".to_string())?;
    match url.scheme() {
        "socks5" | "socks5h" => {}
        _ => return Err("Not a SOCKS5 URL".into()),
    }
    let host = url.host_str().ok_or_else(|| "Missing proxy host".to_string())?.trim_matches(['[', ']']).to_string();
    let port = url.port().unwrap_or(1080);
    let auth = if !url.username().is_empty() || url.password().is_some() {
        let u = percent_decode(url.username());
        let p = percent_decode(url.password().unwrap_or(""));
        if u.len() > 255 || p.len() > 255 {
            return Err("SOCKS5 credentials exceed 255 bytes".into());
        }
        Some((u, p))
    } else {
        None
    };
    Ok(Socks5Config { host, port, auth })
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(h), Some(l)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2]))
        {
            out.push((h << 4) | l);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

async fn socks5_connect(cfg: &Socks5Config, target_host: &str, target_port: u16) -> Result<TcpStream, String> {
    let mut stream = tokio::time::timeout(
        Duration::from_secs(10),
        TcpStream::connect((cfg.host.as_str(), cfg.port)),
    )
    .await
    .map_err(|_| "Proxy connection timed out".to_string())?
    .map_err(|e| format!("Proxy connection failed: {e}"))?;

    if cfg.auth.is_some() {
        stream.write_all(&[0x05, 0x02, 0x00, 0x02]).await.map_err(|e| e.to_string())?;
    } else {
        stream.write_all(&[0x05, 0x01, 0x00]).await.map_err(|e| e.to_string())?;
    }

    let mut method_rep = [0u8; 2];
    stream.read_exact(&mut method_rep).await.map_err(|e| format!("SOCKS5 greeting failed: {e}"))?;
    if method_rep[0] != 0x05 {
        return Err("Invalid SOCKS5 version".into());
    }
    if method_rep[1] == 0x02 {
        let Some((user, pass)) = &cfg.auth else {
            return Err("SOCKS5 proxy requires authentication".into());
        };
        let mut auth_pkt = Vec::with_capacity(3 + user.len() + pass.len());
        auth_pkt.push(0x01);
        auth_pkt.push(user.len() as u8);
        auth_pkt.extend_from_slice(user.as_bytes());
        auth_pkt.push(pass.len() as u8);
        auth_pkt.extend_from_slice(pass.as_bytes());
        stream.write_all(&auth_pkt).await.map_err(|e| e.to_string())?;
        let mut auth_rep = [0u8; 2];
        stream.read_exact(&mut auth_rep).await.map_err(|e| e.to_string())?;
        if auth_rep[1] != 0x00 {
            return Err("SOCKS5 authentication failed".into());
        }
    } else if method_rep[1] != 0x00 {
        return Err("SOCKS5 authentication method rejected".into());
    }

    let clean_host = target_host.trim_matches(['[', ']']);
    let mut req = Vec::with_capacity(7 + clean_host.len());
    req.extend_from_slice(&[0x05, 0x01, 0x00]);
    if let Ok(ip) = clean_host.parse::<IpAddr>() {
        match ip {
            IpAddr::V4(v4) => {
                req.push(0x01);
                req.extend_from_slice(&v4.octets());
            }
            IpAddr::V6(v6) => {
                req.push(0x04);
                req.extend_from_slice(&v6.octets());
            }
        }
    } else {
        if clean_host.len() > 255 {
            return Err("Target host too long".into());
        }
        req.push(0x03);
        req.push(clean_host.len() as u8);
        req.extend_from_slice(clean_host.as_bytes());
    }
    req.extend_from_slice(&target_port.to_be_bytes());
    stream.write_all(&req).await.map_err(|e| e.to_string())?;

    let mut head = [0u8; 4];
    stream.read_exact(&mut head).await.map_err(|e| format!("SOCKS5 connect reply failed: {e}"))?;
    if head[0] != 0x05 || head[1] != 0x00 {
        return Err(format!("SOCKS5 connect error (code {})", head[1]));
    }
    let skip_len = match head[3] {
        0x01 => 4 + 2,
        0x04 => 16 + 2,
        0x03 => {
            let mut l = [0u8; 1];
            stream.read_exact(&mut l).await.map_err(|e| e.to_string())?;
            (l[0] as usize) + 2
        }
        _ => return Err("Unsupported SOCKS5 address type".into()),
    };
    let mut discard = vec![0u8; skip_len];
    stream.read_exact(&mut discard).await.map_err(|e| e.to_string())?;
    Ok(stream)
}

async fn handle_bridge_conn(mut client: TcpStream, cfg: Socks5Config, expected_auth: String) {
    let mut buf = Vec::with_capacity(2048);
    let mut tmp = [0u8; 1024];
    let header_end = loop {
        if buf.len() > 32 * 1024 {
            return;
        }
        let Ok(Ok(n)) = tokio::time::timeout(Duration::from_secs(10), client.read(&mut tmp)).await else {
            return;
        };
        if n == 0 {
            return;
        }
        buf.extend_from_slice(&tmp[..n]);
        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break pos + 4;
        }
    };

    let Ok(head_str) = std::str::from_utf8(&buf[..header_end]) else { return };
    let mut lines = head_str.split("\r\n");
    let Some(first_line) = lines.next() else { return };
    let mut parts = first_line.split_whitespace();
    let (Some(method), Some(target), Some(version)) = (parts.next(), parts.next(), parts.next()) else {
        return;
    };

    let mut authed = false;
    let mut content_len: u64 = 0;
    let mut kept_headers: Vec<&str> = Vec::new();
    for line in lines {
        if line.is_empty() {
            continue;
        }
        if let Some((name, val)) = line.split_once(':') {
            let n = name.trim();
            if n.eq_ignore_ascii_case("proxy-authorization") {
                if crate::server::token_eq(val.trim(), &expected_auth) {
                    authed = true;
                }
                continue;
            }
            if n.eq_ignore_ascii_case("proxy-connection") || n.eq_ignore_ascii_case("connection") {
                continue;
            }
            if n.eq_ignore_ascii_case("content-length")
                && let Ok(cl) = val.trim().parse::<u64>()
            {
                content_len = cl;
            }
        }
        kept_headers.push(line);
    }

    if !authed {
        let _ = client
            .write_all(
                b"HTTP/1.1 407 Proxy Authentication Required\r\nProxy-Authenticate: Basic realm=\"jeem\"\r\nConnection: close\r\n\r\n",
            )
            .await;
        return;
    }

    if method.eq_ignore_ascii_case("CONNECT") {
        let (host, port) = split_host_port(target, 443);
        let Ok(mut remote) = socks5_connect(&cfg, &host, port).await else {
            let _ = client.write_all(b"HTTP/1.1 502 Bad Gateway\r\nConnection: close\r\n\r\n").await;
            return;
        };
        if client.write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n").await.is_err() {
            return;
        }
        if header_end < buf.len() {
            let _ = remote.write_all(&buf[header_end..]).await;
        }
        let _ = tokio::io::copy_bidirectional(&mut client, &mut remote).await;
    } else if let Ok(parsed) = Url::parse(target) {
        let Some(host) = parsed.host_str() else { return };
        let port = parsed.port_or_known_default().unwrap_or(80);
        let Ok(mut remote) = socks5_connect(&cfg, host, port).await else {
            let _ = client.write_all(b"HTTP/1.1 502 Bad Gateway\r\nConnection: close\r\n\r\n").await;
            return;
        };
        let mut path_q = parsed.path().to_string();
        if path_q.is_empty() {
            path_q.push('/');
        }
        if let Some(q) = parsed.query() {
            path_q.push('?');
            path_q.push_str(q);
        }
        let mut rewritten = format!("{method} {path_q} {version}\r\n");
        for h in kept_headers {
            rewritten.push_str(h);
            rewritten.push_str("\r\n");
        }
        rewritten.push_str("Connection: close\r\n\r\n");
        if remote.write_all(rewritten.as_bytes()).await.is_err() {
            return;
        }
        let buffered = &buf[header_end..];
        let to_send_from_buf = (buffered.len() as u64).min(content_len) as usize;
        if to_send_from_buf > 0 && remote.write_all(&buffered[..to_send_from_buf]).await.is_err() {
            return;
        }
        let rem_body = content_len.saturating_sub(to_send_from_buf as u64);
        if rem_body > 0 {
            let mut limited = (&mut client).take(rem_body);
            if tokio::io::copy(&mut limited, &mut remote).await.is_err() {
                return;
            }
        }
        // Single request/response exchange only: prevent HTTP/1.1 keep-alive cross-host misrouting.
        let _ = tokio::io::copy(&mut remote, &mut client).await;
        let _ = client.shutdown().await;
    }
}

fn split_host_port(s: &str, default_port: u16) -> (String, u16) {
    if let Some(rest) = s.strip_prefix('[')
        && let Some((h, after)) = rest.split_once(']')
    {
        let p = after.strip_prefix(':').and_then(|x| x.parse::<u16>().ok()).unwrap_or(default_port);
        return (h.to_string(), p);
    }
    if let Some((h, p)) = s.rsplit_once(':')
        && let Ok(port) = p.parse::<u16>()
    {
        return (h.to_string(), port);
    }
    (s.to_string(), default_port)
}

fn spawn_socks5_http_bridge(cfg: Socks5Config) -> Result<(String, Arc<AtomicBool>), String> {
    let std_listener = std::net::TcpListener::bind("127.0.0.1:0").map_err(|e| e.to_string())?;
    std_listener.set_nonblocking(true).map_err(|e| e.to_string())?;
    let port = std_listener.local_addr().map_err(|e| e.to_string())?.port();
    let bridge_secret = crate::random_token();
    let expected_auth = format!("Basic {}", STANDARD.encode(format!("jeem:{bridge_secret}")));
    let proxy_url = format!("http://jeem:{bridge_secret}@127.0.0.1:{port}");
    let stop = Arc::new(AtomicBool::new(false));
    let stop_clone = stop.clone();
    tauri::async_runtime::spawn(async move {
        let Ok(listener) = TcpListener::from_std(std_listener) else { return };
        while !stop_clone.load(Ordering::Acquire) {
            match tokio::time::timeout(Duration::from_millis(500), listener.accept()).await {
                Ok(Ok((stream, _))) => {
                    if stop_clone.load(Ordering::Acquire) {
                        break;
                    }
                    let c = cfg.clone();
                    let auth = expected_auth.clone();
                    tauri::async_runtime::spawn(handle_bridge_conn(stream, c, auth));
                }
                Ok(Err(_)) => break,
                Err(_) => continue,
            }
        }
    });
    Ok((proxy_url, stop))
}

fn build_client_pair(effective_http_proxy: Option<&str>) -> Result<(reqwest::Client, reqwest::Client), String> {
    let make = |follow_redirects: bool| -> Result<reqwest::Client, String> {
        let mut b = reqwest::Client::builder()
            .user_agent(ytm::UA)
            .connect_timeout(Duration::from_secs(10))
            .read_timeout(Duration::from_secs(45));
        if !follow_redirects {
            b = b.redirect(reqwest::redirect::Policy::none());
        }
        if let Some(p) = effective_http_proxy {
            let proxy = reqwest::Proxy::all(p).map_err(|e| format!("Invalid proxy: {e}"))?;
            b = b.proxy(proxy);
        } else {
            b = b.no_proxy();
        }
        b.build().map_err(|e| e.to_string())
    };
    Ok((make(true)?, make(false)?))
}

fn validate_proxy_url(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.starts_with('-') {
        return Err("Empty or invalid proxy URL".into());
    }
    let parsed = Url::parse(trimmed).map_err(|_| "Invalid proxy URL".to_string())?;
    match parsed.scheme() {
        "http" | "https" | "socks5" | "socks5h" => {}
        other => return Err(format!("Unsupported proxy scheme: {other}")),
    }
    if parsed.host_str().is_none() {
        return Err("Proxy URL missing host".into());
    }
    Ok(trimmed.to_string())
}

impl HttpClient {
    pub fn new() -> Result<Self, String> {
        let (c, nr) = build_client_pair(None)?;
        Ok(Self {
            inner: RwLock::new(c),
            no_redirect: RwLock::new(nr),
            proxy_url: RwLock::new(None),
            effective_proxy: RwLock::new(None),
            bridge_stop: Mutex::new(None),
        })
    }

    pub fn get<U: reqwest::IntoUrl>(&self, url: U) -> reqwest::RequestBuilder {
        self.inner.read().unwrap().get(url)
    }

    pub fn post<U: reqwest::IntoUrl>(&self, url: U) -> reqwest::RequestBuilder {
        self.inner.read().unwrap().post(url)
    }

    pub fn patch<U: reqwest::IntoUrl>(&self, url: U) -> reqwest::RequestBuilder {
        self.inner.read().unwrap().patch(url)
    }

    pub fn no_redirect_get<U: reqwest::IntoUrl>(&self, url: U) -> reqwest::RequestBuilder {
        self.no_redirect.read().unwrap().get(url)
    }

    pub fn clone(&self) -> reqwest::Client {
        self.inner.read().unwrap().clone()
    }

    pub fn active_proxy(&self) -> Option<String> {
        self.proxy_url.read().unwrap().clone()
    }

    pub fn effective_http_proxy(&self) -> Option<String> {
        self.effective_proxy.read().unwrap().clone()
    }

    pub fn apply_proxy(&self, raw_proxy: Option<&str>) -> Result<(), String> {
        let cleaned = match raw_proxy.map(str::trim).filter(|s| !s.is_empty()) {
            Some(u) => Some(validate_proxy_url(u)?),
            None => None,
        };

        let mut new_stop: Option<Arc<AtomicBool>> = None;
        let effective = match &cleaned {
            Some(u) if u.starts_with("socks5://") || u.starts_with("socks5h://") => {
                let cfg = parse_socks5_config(u)?;
                let (bridge_url, stop) = spawn_socks5_http_bridge(cfg)?;
                new_stop = Some(stop);
                Some(bridge_url)
            }
            Some(u) => Some(u.clone()),
            None => None,
        };

        let (client, no_redir) = match build_client_pair(effective.as_deref()) {
            Ok(pair) => pair,
            Err(e) => {
                if let Some(st) = new_stop {
                    st.store(true, Ordering::Release);
                }
                return Err(e);
            }
        };

        *self.inner.write().unwrap() = client;
        *self.no_redirect.write().unwrap() = no_redir;
        *self.proxy_url.write().unwrap() = cleaned;
        *self.effective_proxy.write().unwrap() = effective;

        let mut prev = self.bridge_stop.lock().unwrap();
        if let Some(old) = prev.replace(new_stop.unwrap_or_else(|| Arc::new(AtomicBool::new(true)))) {
            old.store(true, Ordering::Release);
        }
        Ok(())
    }
}

pub fn active_proxy_url(ctx: &Ctx) -> Option<String> {
    ctx.client.active_proxy()
}

pub fn configure_proxy(ctx: &Ctx, enabled: bool, raw_url: &str) -> Value {
    let target = if enabled && !raw_url.trim().is_empty() {
        Some(raw_url.trim())
    } else {
        None
    };
    let previous = ctx.client.active_proxy();
    if previous.as_deref() == target && shell::get(ctx, "proxyEnabled").as_bool().unwrap_or(false) == target.is_some() {
        return json!({ "success": true, "enabled": target.is_some() });
    }
    match ctx.client.apply_proxy(target) {
        Ok(()) => {
            if !shell::set_many(ctx, [
                ("proxyEnabled", json!(target.is_some())),
                ("proxyUrl", json!(target.unwrap_or_default())),
            ]) {
                let _ = ctx.client.apply_proxy(previous.as_deref());
                return json!({ "success": false, "error": "Could not save proxy settings" });
            }
            ctx.stream_cache.lock().unwrap().clear();
            json!({ "success": true, "enabled": target.is_some() })
        }
        Err(e) => json!({ "success": false, "error": e }),
    }
}

pub fn restore_saved_proxy(ctx: &Ctx) {
    let enabled = shell::get(ctx, "proxyEnabled").as_bool().unwrap_or(false);
    let raw_saved = shell::get(ctx, "proxyUrl").as_str().unwrap_or("").trim().to_string();
    let url = identity::open_str(&raw_saved).unwrap_or_default();
    if enabled && !url.is_empty() {
        let _ = ctx.client.apply_proxy(Some(&url));
    }
}

pub async fn test_proxy(raw_url: &str) -> Value {
    let validated = match validate_proxy_url(raw_url) {
        Ok(u) => u,
        Err(e) => return json!({ "success": false, "error": e }),
    };

    let mut bridge_stop: Option<Arc<AtomicBool>> = None;
    let effective = if validated.starts_with("socks5://") || validated.starts_with("socks5h://") {
        let cfg = match parse_socks5_config(&validated) {
            Ok(c) => c,
            Err(e) => return json!({ "success": false, "error": e }),
        };
        match spawn_socks5_http_bridge(cfg) {
            Ok((bridge_url, stop)) => {
                bridge_stop = Some(stop);
                bridge_url
            }
            Err(e) => return json!({ "success": false, "error": e }),
        }
    } else {
        validated
    };

    struct StopGuard(Option<Arc<AtomicBool>>);
    impl Drop for StopGuard {
        fn drop(&mut self) {
            if let Some(s) = &self.0 {
                s.store(true, Ordering::Release);
            }
        }
    }
    let _guard = StopGuard(bridge_stop);

    let Ok((client, _)) = build_client_pair(Some(&effective)) else {
        return json!({ "success": false, "error": "Could not build proxy client" });
    };

    let probes = [
        "https://www.google.com/generate_204",
        "https://cloudflare.com/cdn-cgi/trace",
    ];
    for probe in probes {
        let started = Instant::now();
        if let Ok(resp) = client.get(probe).timeout(Duration::from_secs(6)).send().await
            && (resp.status().is_success() || resp.status().is_redirection())
        {
            let ms = started.elapsed().as_millis().max(1) as u64;
            return json!({ "success": true, "pingMs": ms });
        }
    }
    json!({ "success": false, "error": "Proxy probe failed" })
}

/// Reads an HTTP response body into memory chunk-by-chunk, aborting immediately if total bytes exceed `max_bytes`.
pub async fn read_bytes_limited(mut resp: reqwest::Response, max_bytes: usize) -> Result<Vec<u8>, String> {
    if let Some(len) = resp.content_length()
        && len > max_bytes as u64
    {
        return Err("response too large".into());
    }
    let initial = resp
        .content_length()
        .map(|l| (l as usize).min(max_bytes).min(256 * 1024))
        .unwrap_or(16 * 1024);
    let mut out = Vec::with_capacity(initial);
    while let Some(chunk) = resp.chunk().await.map_err(|e| e.to_string())? {
        if out.len().saturating_add(chunk.len()) > max_bytes {
            return Err("response exceeded size limit".into());
        }
        out.extend_from_slice(&chunk);
    }
    Ok(out)
}

pub async fn check_online(ctx: &Ctx) -> bool {
    let c1 = ctx.client.clone();
    let c2 = ctx.client.clone();
    let f1 = async move {
        c1.get("https://www.google.com/generate_204")
            .timeout(Duration::from_millis(3200))
            .send()
            .await
            .is_ok_and(|r| r.status().as_u16() < 500)
    };
    let f2 = async move {
        c2.get("https://cloudflare.com/cdn-cgi/trace")
            .timeout(Duration::from_millis(3200))
            .send()
            .await
            .is_ok_and(|r| r.status().as_u16() < 500)
    };
    let (r1, r2) = tokio::join!(f1, f2);
    r1 || r2
}

fn is_forbidden_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            let [a, b, c, _] = v4.octets();
            v4.is_loopback()
                || v4.is_private()
                || v4.is_link_local()
                || v4.is_broadcast()
                || v4.is_documentation()
                || v4.is_multicast()
                || v4.is_unspecified()
                // "This network" (0.0.0.0/8) & Reserved/Future (240.0.0.0/4)
                || a == 0
                || a >= 240
                // IETF protocol assignments (192.0.0.0/24) & 6to4 relay anycast (192.88.99.0/24)
                || (a == 192 && b == 0 && c == 0)
                || (a == 192 && b == 88 && c == 99)
                // Carrier-grade NAT (100.64.0.0/10)
                || (a == 100 && (64..=127).contains(&b))
                // Benchmarking (198.18.0.0/15)
                || (a == 198 && (b == 18 || b == 19))
        }
        IpAddr::V6(v6) => {
            if let Some(v4) = v6.to_ipv4_mapped().or_else(|| v6.to_ipv4()) {
                return is_forbidden_ip(IpAddr::V4(v4));
            }
            let segs = v6.segments();
            let (seg0, seg1, seg2, seg3) = (segs[0], segs[1], segs[2], segs[3]);
            // 6to4 (2002::/16) embeds an IPv4 address in segments 1..=2
            if seg0 == 0x2002 {
                let v4 = Ipv4Addr::new((seg1 >> 8) as u8, seg1 as u8, (seg2 >> 8) as u8, seg2 as u8);
                if is_forbidden_ip(IpAddr::V4(v4)) {
                    return true;
                }
            }
            v6.is_loopback()
                || v6.is_unspecified()
                || v6.is_multicast()
                // NAT64 (64:ff9b::/96 and 64:ff9b:1::/48)
                || (seg0 == 0x0064 && seg1 == 0xff9b)
                // Teredo (2001:0000::/32) & Documentation (2001:db8::/32)
                || (seg0 == 0x2001 && (seg1 == 0x0000 || seg1 == 0x0db8))
                // Discard-only (100::/64)
                || (seg0 == 0x0100 && seg1 == 0 && seg2 == 0 && seg3 == 0)
                // Unique local (fc00::/7)
                || (seg0 & 0xfe00) == 0xfc00
                // Link-local (fe80::/10) & Site-local (fec0::/10)
                || (seg0 & 0xffc0) == 0xfe80
                || (seg0 & 0xffc0) == 0xfec0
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

/// Validates `raw` against SSRF rules and returns `(Url, resolved_public_addrs)`.
/// When `has_proxy == false` and the host is a domain name, resolves DNS once and verifies all
/// returned IPs are public so the caller can pin the connection to those exact addresses (preventing DNS rebinding).
pub async fn resolve_public_http_url_with_proxy(
    raw: &str,
    has_proxy: bool,
) -> Result<(Url, Vec<SocketAddr>), String> {
    let url = parse_http_url(raw)?;
    let host = url.host_str().unwrap_or("").to_lowercase();
    let clean_host = host.trim_end_matches('.');
    if clean_host == "localhost"
        || clean_host.ends_with(".localhost")
        || clean_host.ends_with(".local")
        || clean_host.ends_with(".internal")
    {
        return Err("local url is not allowed".into());
    }
    if let Ok(ip) = clean_host.trim_matches(['[', ']']).parse::<IpAddr>() {
        if is_forbidden_ip(ip) {
            return Err("private or local ip is not allowed".into());
        }
        return Ok((url, Vec::new()));
    }
    if !clean_host.contains('.') {
        return Err("single-label internal host is not allowed".into());
    }
    let port = url.port_or_known_default().unwrap_or(443);
    match tokio::net::lookup_host((clean_host, port)).await {
        Ok(addrs) => {
            let mut verified = Vec::new();
            for addr in addrs {
                if is_forbidden_ip(addr.ip()) {
                    return Err("private or local ip is not allowed".into());
                }
                verified.push(addr);
            }
            if verified.is_empty() && !has_proxy {
                return Err("failed to resolve host".into());
            }
            Ok((url, if has_proxy { Vec::new() } else { verified }))
        }
        Err(_) if has_proxy => Ok((url, Vec::new())),
        Err(_) => Err("failed to resolve host".into()),
    }
}

pub async fn validate_public_http_url_with_proxy(raw: &str, has_proxy: bool) -> Result<Url, String> {
    resolve_public_http_url_with_proxy(raw, has_proxy)
        .await
        .map(|(u, _)| u)
}

fn build_pinned_no_redirect_client(url: &Url, addrs: &[SocketAddr]) -> Result<Option<reqwest::Client>, String> {
    if addrs.is_empty() {
        return Ok(None);
    }
    let Some(host) = url.host_str() else {
        return Ok(None);
    };
    if host.trim_matches(['[', ']']).parse::<IpAddr>().is_ok() {
        return Ok(None);
    }
    let client = reqwest::Client::builder()
        .user_agent(ytm::UA)
        .connect_timeout(Duration::from_secs(10))
        .read_timeout(Duration::from_secs(45))
        .redirect(reqwest::redirect::Policy::none())
        .no_proxy()
        .resolve_to_addrs(host, addrs)
        .build()
        .map_err(|e| e.to_string())?;
    Ok(Some(client))
}

/// Performs an outbound GET request while validating the initial URL AND every 30x redirect
/// hop against SSRF rules, pinning direct connections to verified DNS addresses to block DNS rebinding.
pub async fn send_public_get(
    ctx: &Ctx,
    raw_url: &str,
    range: Option<&str>,
    timeout: Duration,
) -> Result<reqwest::Response, String> {
    let mut headers = reqwest::header::HeaderMap::new();
    if let Some(r) = range
        && let Ok(val) = reqwest::header::HeaderValue::from_str(r)
    {
        headers.insert(reqwest::header::RANGE, val);
    }
    send_public_get_with_headers(ctx, raw_url, headers, timeout).await
}

pub async fn send_public_get_with_headers(
    ctx: &Ctx,
    raw_url: &str,
    headers: reqwest::header::HeaderMap,
    timeout: Duration,
) -> Result<reqwest::Response, String> {
    let has_proxy = ctx.client.active_proxy().is_some();
    let (mut current, mut addrs) = resolve_public_http_url_with_proxy(raw_url, has_proxy).await?;
    for _ in 0..=6 {
        let pinned = if has_proxy {
            None
        } else {
            build_pinned_no_redirect_client(&current, &addrs)?
        };
        let mut req = match &pinned {
            Some(c) => c.get(current.clone()),
            None => ctx.client.no_redirect_get(current.clone()),
        }
        .header("User-Agent", ytm::UA)
        .timeout(timeout);
        for (k, v) in &headers {
            req = req.header(k, v);
        }
        let resp = req.send().await.map_err(|e| e.to_string())?;
        if resp.status().is_redirection() {
            let Some(loc) = resp.headers().get(reqwest::header::LOCATION).and_then(|v| v.to_str().ok()) else {
                return Err("redirect missing location".into());
            };
            let next = current.join(loc).map_err(|_| "invalid redirect url".to_string())?;
            (current, addrs) = resolve_public_http_url_with_proxy(next.as_str(), has_proxy).await?;
            continue;
        }
        return Ok(resp);
    }
    Err("too many redirects".into())
}

/// Expands a short link (e.g. `spotify.link`, `on.soundcloud.com`) while validating and pinning every redirect hop.
pub async fn expand_short_url(ctx: &Ctx, start: Url) -> Option<String> {
    let has_proxy = ctx.client.active_proxy().is_some();
    let (mut current, mut addrs) = resolve_public_http_url_with_proxy(start.as_str(), has_proxy).await.ok()?;
    for _ in 0..6 {
        let pinned = if has_proxy {
            None
        } else {
            build_pinned_no_redirect_client(&current, &addrs).ok().flatten()
        };
        let req = match &pinned {
            Some(c) => c.get(current.clone()),
            None => ctx.client.no_redirect_get(current.clone()),
        };
        let resp = req
            .header("User-Agent", ytm::UA)
            .timeout(Duration::from_secs(12))
            .send()
            .await
            .ok()?;
        if resp.status().is_redirection() {
            let loc = resp.headers().get(reqwest::header::LOCATION).and_then(|v| v.to_str().ok())?;
            let next = current.join(loc).ok()?;
            (current, addrs) = resolve_public_http_url_with_proxy(next.as_str(), has_proxy).await.ok()?;
            continue;
        }
        return Some(current.to_string());
    }
    Some(current.to_string())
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
        assert!(is_forbidden_ip("0.0.0.1".parse().unwrap()));
        assert!(is_forbidden_ip("64:ff9b::7f00:1".parse().unwrap()));
        assert!(is_forbidden_ip("2002:7f00:0001::".parse().unwrap()));
        assert!(!is_forbidden_ip("8.8.8.8".parse().unwrap()));
    }

    #[test]
    fn proxy_urls_validated_and_socks5_parsed() {
        assert!(validate_proxy_url("http://127.0.0.1:8080").is_ok());
        assert!(validate_proxy_url("socks5://user:pass@127.0.0.1:1080").is_ok());
        assert!(validate_proxy_url("file:///etc/passwd").is_err());
        let cfg = parse_socks5_config("socks5://alice:s3cr3t@127.0.0.1:10808").unwrap();
        assert_eq!(cfg.host, "127.0.0.1");
        assert_eq!(cfg.port, 10808);
        assert_eq!(cfg.auth, Some(("alice".into(), "s3cr3t".into())));
    }
}
