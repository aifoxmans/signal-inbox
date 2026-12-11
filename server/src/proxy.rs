//! Per-account outbound proxy configuration (all account kinds).
//!
//! Storage: `Source.config.proxy` =
//!   {scheme, host, port, username, password_enc}
//! The password is AES-256-GCM encrypted at rest with a key derived from
//! JWT_SECRET (domain-separated SHA-256; there was no pre-existing
//! encryption mechanism in this codebase). Rotating JWT_SECRET makes
//! stored proxy passwords undecryptable — users must then re-enter them.
//! The password (plaintext or ciphertext) is NEVER returned by the API,
//! logged, or audited; views expose only scheme/host/port/username/
//! has_password.
//!
//! Application per kind:
//! - telegram: grammers InitParams.proxy_url (socks5 only; http/https
//!   proxies are rejected at create/update time for telegram sources).
//! - qq: proxy env vars injected into the NapCat container (see qq.rs).
//!   Whether NTQQ/NapCat actually routes QQ traffic through them is NOT
//!   verified — UI/docs say so explicitly.
//! - discord/reddit: skeleton/mock today; config is stored and
//!   `reqwest_client` below is the wiring point for the real HTTP client.
//! - manual: no network connection; proxy is not applicable (rejected).

use crate::error::*;
use axum::{http::StatusCode, Json};
use serde::Deserialize;
use serde_json::{json, Value};

pub const SCHEMES: &[&str] = &["socks5", "http", "https"];

/// Plaintext proxy config, memory only. Manual Debug redacts the password.
#[derive(Clone)]
pub struct ProxyConfig {
    pub scheme: String,
    pub host: String,
    pub port: u16,
    pub username: Option<String>,
    pub password: Option<String>,
}
impl std::fmt::Debug for ProxyConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ProxyConfig")
            .field("scheme", &self.scheme)
            .field("host", &self.host)
            .field("port", &self.port)
            .field("username", &self.username)
            .field("password", &self.password.as_ref().map(|_| "<redacted>"))
            .finish()
    }
}

/// Client-supplied proxy config. All-empty (or absent) means direct.
/// `keep_password` (update only): reuse the stored password when the
/// password field is left empty, so editing host/port does not force
/// re-typing a password the API never echoes back.
#[derive(Clone, Debug, Default, Deserialize)]
pub struct ProxyInput {
    #[serde(default)] pub scheme: Option<String>,
    #[serde(default)] pub host: Option<String>,
    #[serde(default)] pub port: Option<i64>,
    #[serde(default)] pub username: Option<String>,
    #[serde(default)] pub password: Option<String>,
    #[serde(default)] pub keep_password: bool,
}

fn invalid(msg: &str) -> (StatusCode, Json<Value>) {
    bad_request("INVALID_PROXY", msg)
}

fn clean(v: &Option<String>) -> Option<String> {
    v.as_ref().map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

/// Cloud metadata endpoints are never a legitimate proxy host; block them
/// in config and in the connectivity test (SSRF guard for the test
/// endpoint, whose whole point is dialing a user-supplied host).
pub fn is_metadata_host(host: &str) -> bool {
    let h = host.trim().trim_matches(|c| c == '[' || c == ']').to_lowercase();
    if matches!(h.as_str(), "metadata.google.internal" | "metadata.google.com"
        | "metadata" | "instance-data") {
        return true;
    }
    if let Ok(ip) = h.parse::<std::net::IpAddr>() {
        return is_metadata_ip(&ip);
    }
    false
}
pub fn is_metadata_ip(ip: &std::net::IpAddr) -> bool {
    match ip {
        // link-local 169.254.0.0/16 covers 169.254.169.254 (cloud metadata)
        std::net::IpAddr::V4(v4) => v4.is_link_local(),
        std::net::IpAddr::V6(v6) => {
            (v6.segments()[0] & 0xffc0) == 0xfe80 // link-local fe80::/10
                || v6.to_string().eq_ignore_ascii_case("fd00:ec2::254")
        }
    }
}

/// Validate a client proxy input for a source kind. Returns None for
/// "no proxy" (all fields empty). `kind` may be "" for the standalone
/// connectivity test (no kind-specific scheme restriction).
pub fn validate(input: Option<&ProxyInput>, kind: &str)
    -> Result<Option<ProxyConfig>, (StatusCode, Json<Value>)>
{
    let input = match input { Some(i) => i, None => return Ok(None) };
    let scheme = clean(&input.scheme).map(|s| s.to_lowercase());
    let host = clean(&input.host);
    let username = clean(&input.username);
    // password is not trimmed of inner spaces, only emptiness-checked
    let password = input.password.clone().filter(|s| !s.is_empty());
    if scheme.is_none() && host.is_none() && input.port.is_none()
        && username.is_none() && password.is_none() {
        return Ok(None);
    }
    if kind == "manual" {
        return Err(bad_request("PROXY_NOT_APPLICABLE",
            "手动提交无网络连接，不支持代理配置"));
    }
    let scheme = scheme.unwrap_or_else(|| "socks5".into());
    if !SCHEMES.contains(&scheme.as_str()) {
        return Err(invalid("代理协议必须是 socks5 / http / https"));
    }
    if kind == "telegram" && scheme != "socks5" {
        return Err(bad_request("PROXY_SCHEME_UNSUPPORTED",
            "Telegram (MTProto) 仅支持 socks5 代理，不支持 http/https 代理"));
    }
    let host = host.ok_or_else(|| invalid("填写代理时 host 必填"))?;
    let host = host.trim_matches(|c| c == '[' || c == ']').to_string();
    if host.len() > 253 || host.contains(char::is_whitespace)
        || host.contains('/') || host.contains('@') || host.contains("://") {
        return Err(invalid("代理 host 不合法（不要带协议头、路径或凭据）"));
    }
    // bare "host:port" in the host field is a common mistake; IPv6 literals
    // (which contain colons and parse as an IP) are fine.
    if host.contains(':') && host.parse::<std::net::IpAddr>().is_err() {
        return Err(invalid("代理 host 不要带端口，端口填在 port 字段"));
    }
    if !host.chars().all(|c| c.is_ascii_alphanumeric() || ".-_:".contains(c)) {
        return Err(invalid("代理 host 含非法字符"));
    }
    if is_metadata_host(&host) {
        return Err(bad_request("PROXY_HOST_BLOCKED",
            "该 host 为云元数据/链路本地地址，已禁止"));
    }
    let port = input.port.ok_or_else(|| invalid("填写代理时 port 必填"))?;
    if !(1..=65535).contains(&port) {
        return Err(invalid("代理 port 必须在 1-65535"));
    }
    if let Some(u) = &username {
        if u.len() > 128 { return Err(invalid("代理用户名过长")); }
    }
    if let Some(p) = &password {
        if p.len() > 256 { return Err(invalid("代理密码过长")); }
        if username.is_none() {
            return Err(invalid("填写代理密码时必须同时填写用户名"));
        }
    }
    Ok(Some(ProxyConfig { scheme, host, port: port as u16, username, password }))
}

// ---------- at-rest encryption (AES-256-GCM, key from JWT_SECRET) ----------
fn derive_key(jwt_secret: &str) -> [u8; 32] {
    use sha2::{Digest, Sha256};
    let mut h = Sha256::new();
    h.update(b"signal-inbox:proxy-password:v1:");
    h.update(jwt_secret.as_bytes());
    h.finalize().into()
}
pub fn encrypt_password(jwt_secret: &str, password: &str) -> String {
    use aes_gcm::{aead::{Aead, KeyInit}, Aes256Gcm, Nonce};
    let cipher = Aes256Gcm::new_from_slice(&derive_key(jwt_secret)).expect("key len");
    let nonce_bytes = uuid::Uuid::new_v4().as_bytes()[..12].to_vec();
    let ct = cipher.encrypt(Nonce::from_slice(&nonce_bytes), password.as_bytes())
        .expect("aes-gcm encrypt");
    format!("v1:{}:{}", crate::util::hex(&nonce_bytes), crate::util::hex(&ct))
}
pub fn decrypt_password(jwt_secret: &str, stored: &str) -> Result<String, String> {
    use aes_gcm::{aead::{Aead, KeyInit}, Aes256Gcm, Nonce};
    let parts: Vec<&str> = stored.split(':').collect();
    if parts.len() != 3 || parts[0] != "v1" {
        return Err("unknown proxy password format".into());
    }
    let nonce = crate::util::unhex(parts[1]).filter(|n| n.len() == 12)
        .ok_or("bad proxy password nonce")?;
    let ct = crate::util::unhex(parts[2]).ok_or("bad proxy password ciphertext")?;
    let cipher = Aes256Gcm::new_from_slice(&derive_key(jwt_secret)).expect("key len");
    let pt = cipher.decrypt(Nonce::from_slice(&nonce), ct.as_ref())
        .map_err(|_| "proxy password decrypt failed (JWT_SECRET rotated?)".to_string())?;
    String::from_utf8(pt).map_err(|_| "proxy password not utf8".into())
}

// ---------- storage in Source.config ----------
/// Merge a proxy (or its removal) into a source config JSON object,
/// preserving unrelated keys (guild_id, subreddit, ...).
pub fn config_with_proxy(mut config: Value, proxy: Option<&ProxyConfig>,
                         jwt_secret: &str) -> Value {
    if !config.is_object() { config = json!({}); }
    let obj = config.as_object_mut().expect("object");
    match proxy {
        Some(p) => {
            obj.insert("proxy".into(), json!({
                "scheme": p.scheme, "host": p.host, "port": p.port,
                "username": p.username,
                "password_enc": p.password.as_ref()
                    .map(|pw| encrypt_password(jwt_secret, pw)),
            }));
        }
        None => { obj.remove("proxy"); }
    }
    config
}

/// Like config_with_proxy but keeps an existing stored password_enc when
/// `keep_password` is set and no new password was supplied.
pub fn config_with_proxy_keep(config: Value, proxy: Option<&ProxyConfig>,
                              keep_password: bool, jwt_secret: &str) -> Value {
    let old_enc = config["proxy"]["password_enc"].as_str().map(|s| s.to_string());
    let mut out = config_with_proxy(config, proxy, jwt_secret);
    if keep_password {
        if let (Some(p), Some(enc)) = (proxy, old_enc) {
            if p.password.is_none() {
                out["proxy"]["password_enc"] = json!(enc);
            }
        }
    }
    out
}

/// Resolve the stored proxy (decrypting the password) for actual use.
pub fn from_config(config: &Value, jwt_secret: &str) -> Result<Option<ProxyConfig>, String> {
    let p = &config["proxy"];
    if p.is_null() { return Ok(None); }
    let scheme = p["scheme"].as_str().unwrap_or("socks5").to_string();
    let host = p["host"].as_str().ok_or("stored proxy missing host")?.to_string();
    let port = p["port"].as_u64().filter(|n| (1..=65535).contains(n))
        .ok_or("stored proxy missing/invalid port")? as u16;
    let username = p["username"].as_str().map(|s| s.to_string());
    let password = match p["password_enc"].as_str() {
        Some(enc) => Some(decrypt_password(jwt_secret, enc)?),
        None => None,
    };
    Ok(Some(ProxyConfig { scheme, host, port, username, password }))
}

/// Masked API view: never includes password or ciphertext.
pub fn view(config: &Value) -> Value {
    let p = &config["proxy"];
    if p.is_null() || p["host"].as_str().is_none() { return Value::Null; }
    json!({
        "scheme": p["scheme"].as_str().unwrap_or("socks5"),
        "host": p["host"],
        "port": p["port"],
        "username": p["username"],
        "has_password": p["password_enc"].as_str().is_some(),
    })
}

/// Masked one-liner for logs/audit (no password).
pub fn describe(p: &ProxyConfig) -> String {
    format!("{}://{}:{}{}", p.scheme, p.host, p.port,
        if p.username.is_some() { " (auth)" } else { "" })
}

// ---------- URL construction ----------
fn percent_encode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9'
            | b'-' | b'.' | b'_' | b'~' => out.push(b as char),
            _ => out.push_str(&format!("%{:02X}", b)),
        }
    }
    out
}
/// scheme://[user[:pass]@]host:port with percent-encoded credentials
/// (IPv6 hosts bracketed). Contains the plaintext password: use only as
/// a client/env value, never log it.
pub fn url(p: &ProxyConfig) -> String {
    let host = if p.host.contains(':') { format!("[{}]", p.host) } else { p.host.clone() };
    let auth = match (&p.username, &p.password) {
        (Some(u), Some(pw)) => format!("{}:{}@", percent_encode(u), percent_encode(pw)),
        (Some(u), None) => format!("{}@", percent_encode(u)),
        _ => String::new(),
    };
    format!("{}://{}{}:{}", p.scheme, auth, host, p.port)
}

/// TG proxy_url: socks5 only (validated earlier; this is the last gate).
pub fn telegram_proxy_url(p: &ProxyConfig) -> Result<String, String> {
    if p.scheme != "socks5" {
        return Err(format!(
            "Telegram 仅支持 socks5 代理，当前配置为 {}，请修改代理协议", p.scheme));
    }
    Ok(url(p))
}

/// First IPv4 address from a resolution result, if any.
fn pick_ipv4(addrs: &[std::net::SocketAddr]) -> Option<std::net::Ipv4Addr> {
    addrs.iter().find_map(|a| match a.ip() {
        std::net::IpAddr::V4(v4) => Some(v4),
        std::net::IpAddr::V6(_) => None,
    })
}

/// TG proxy_url with the proxy host pre-resolved to an IPv4 literal.
///
/// grammers' proxy dialer resolves the proxy host via hickory/trust-dns,
/// which asks for AAAA and fails outright when there is no AAAA record —
/// exactly the case for a docker service name (docker's embedded DNS
/// answers A only for container names on a user network), producing
/// `no record found for Query { name: Name("xray."), query_type: AAAA }`.
/// Resolving here with the system resolver (tokio lookup_host, which
/// uses getaddrinfo and sees docker DNS) and handing grammers an IPv4
/// literal sidesteps its resolver entirely. IP-literal hosts pass
/// through unchanged (v4 and v6). Credentials/port are untouched; the
/// returned URL contains the plaintext password — never log it.
pub async fn telegram_proxy_url_resolved(p: &ProxyConfig) -> Result<String, String> {
    if p.scheme != "socks5" {
        return Err(format!(
            "Telegram 仅支持 socks5 代理，当前配置为 {}，请修改代理协议", p.scheme));
    }
    if p.host.parse::<std::net::IpAddr>().is_ok() {
        return Ok(url(p));
    }
    let addrs: Vec<std::net::SocketAddr> =
        tokio::net::lookup_host((p.host.as_str(), p.port)).await
            .map_err(|e| format!(
                "代理 host「{}」域名解析失败：{}（请确认代理容器与 server 在同一 docker 网络）",
                p.host, e.kind()))?
            .collect();
    if addrs.iter().any(|a| is_metadata_ip(&a.ip())) {
        return Err("代理 host 解析到云元数据/链路本地地址，已禁止".into());
    }
    let v4 = pick_ipv4(&addrs).ok_or_else(|| format!(
        "代理 host「{}」无 IPv4（A）记录，Telegram 代理连接需要 IPv4 地址", p.host))?;
    let resolved = ProxyConfig { host: v4.to_string(), ..p.clone() };
    Ok(url(&resolved))
}

/// reqwest client honouring the proxy — wiring point for the real
/// Discord/Reddit HTTP clients (skeleton today) and the proxy test.
pub fn reqwest_client(proxy: Option<&ProxyConfig>, timeout: std::time::Duration)
    -> Result<reqwest::Client, String>
{
    let mut builder = reqwest::Client::builder().timeout(timeout);
    if let Some(p) = proxy {
        builder = builder.proxy(
            reqwest::Proxy::all(url(p)).map_err(|e| format!("proxy url invalid: {e}"))?);
    }
    builder.build().map_err(|e| format!("http client build failed: {e}"))
}

// ---------- connectivity test (POST /api/proxy/test) ----------
/// Lightweight egress check through the proxy, 8s cap. The proxy host is
/// a user-supplied outbound target by design (that is the feature), but
/// cloud-metadata / link-local addresses are blocked, including when a
/// hostname resolves to one. (DNS-rebinding between this check and the
/// dial is a residual risk; the dial target after the proxy is a fixed
/// public host, and no internal response body is ever returned.)
pub async fn test_proxy(p: &ProxyConfig) -> Value {
    let started = std::time::Instant::now();
    let result = tokio::time::timeout(
        std::time::Duration::from_secs(8), test_proxy_inner(p)).await;
    let (ok, category, message) = match result {
        Ok(r) => r,
        Err(_) => (false, "timeout", "连接超时（8 秒内未完成）".to_string()),
    };
    json!({"ok": ok, "category": category, "message": message,
           "latency_ms": started.elapsed().as_millis() as u64,
           "proxy": {"scheme": p.scheme, "host": p.host, "port": p.port,
                     "username": p.username, "has_password": p.password.is_some()}})
}

async fn test_proxy_inner(p: &ProxyConfig) -> (bool, &'static str, String) {
    if is_metadata_host(&p.host) {
        return (false, "blocked", "该 host 为云元数据/链路本地地址，已禁止探测".into());
    }
    // Resolve first so a hostname pointing at metadata is blocked too.
    let addrs: Vec<std::net::SocketAddr> =
        match tokio::net::lookup_host((p.host.as_str(), p.port)).await {
            Ok(it) => it.collect(),
            Err(_) => return (false, "dns_error", "代理 host 域名解析失败".into()),
        };
    if addrs.is_empty() {
        return (false, "dns_error", "代理 host 域名解析无结果".into());
    }
    if addrs.iter().any(|a| is_metadata_ip(&a.ip())) {
        return (false, "blocked", "代理 host 解析到云元数据/链路本地地址，已禁止探测".into());
    }
    match p.scheme.as_str() {
        // Prefer IPv4 (docker service names resolve A-only; a leading
        // AAAA result could be unroutable in the container network).
        "socks5" => {
            let addr = addrs.iter().find(|a| a.is_ipv4()).copied().unwrap_or(addrs[0]);
            test_socks5(p, addr).await
        }
        _ => test_http_proxy(p).await,
    }
}

fn classify_io(e: &std::io::Error) -> (&'static str, String) {
    use std::io::ErrorKind::*;
    match e.kind() {
        ConnectionRefused => ("connection_refused", "连接被拒绝（代理端口未开放或地址错误）".into()),
        TimedOut => ("timeout", "连接超时".into()),
        _ => ("unreachable", "无法连接代理服务器（网络不可达）".into()),
    }
}

/// SOCKS5 handshake + auth + CONNECT to a fixed public target
/// (example.com:80), so success means real egress, not just an open port.
async fn test_socks5(p: &ProxyConfig, addr: std::net::SocketAddr)
    -> (bool, &'static str, String)
{
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let mut stream = match tokio::net::TcpStream::connect(addr).await {
        Ok(s) => s,
        Err(e) => { let (c, m) = classify_io(&e); return (false, c, m); }
    };
    let proto_err = |m: &str| (false, "protocol_error", m.to_string());
    // greeting: offer no-auth, plus user/pass when credentials are set
    let methods: &[u8] = if p.username.is_some() { &[0x00, 0x02] } else { &[0x00] };
    let mut greet = vec![0x05u8, methods.len() as u8];
    greet.extend_from_slice(methods);
    if stream.write_all(&greet).await.is_err() {
        return proto_err("SOCKS5 握手发送失败");
    }
    let mut buf = [0u8; 2];
    if stream.read_exact(&mut buf).await.is_err() || buf[0] != 0x05 {
        return proto_err("对方不是 SOCKS5 代理（握手响应不合法）");
    }
    match buf[1] {
        0x00 => {}
        0x02 => {
            let (user, pass) = (p.username.clone().unwrap_or_default(),
                                p.password.clone().unwrap_or_default());
            if user.len() > 255 || pass.len() > 255 {
                return proto_err("代理用户名/密码过长");
            }
            let mut auth = vec![0x01u8, user.len() as u8];
            auth.extend_from_slice(user.as_bytes());
            auth.push(pass.len() as u8);
            auth.extend_from_slice(pass.as_bytes());
            if stream.write_all(&auth).await.is_err() {
                return proto_err("SOCKS5 认证发送失败");
            }
            let mut ab = [0u8; 2];
            if stream.read_exact(&mut ab).await.is_err() {
                return proto_err("SOCKS5 认证无响应");
            }
            if ab[1] != 0x00 {
                return (false, "auth_failed", "代理认证失败（用户名/密码错误）".into());
            }
        }
        0xFF => return (false, "auth_failed",
            "代理要求认证但未提供可用凭据（请填写用户名/密码）".into()),
        _ => return proto_err("SOCKS5 握手返回未知认证方式"),
    }
    // CONNECT example.com:80 (domain form; proxy resolves it)
    let target = b"example.com";
    let mut req = vec![0x05u8, 0x01, 0x00, 0x03, target.len() as u8];
    req.extend_from_slice(target);
    req.extend_from_slice(&80u16.to_be_bytes());
    if stream.write_all(&req).await.is_err() {
        return proto_err("SOCKS5 CONNECT 发送失败");
    }
    let mut head = [0u8; 4];
    if stream.read_exact(&mut head).await.is_err() || head[0] != 0x05 {
        return proto_err("SOCKS5 CONNECT 无合法响应");
    }
    if head[1] != 0x00 {
        return (false, "protocol_error",
            format!("代理拒绝转发到目标（SOCKS5 reply={}，可能目标被代理规则拦截）", head[1]));
    }
    // drain bound address
    let drain = match head[3] {
        0x01 => 4 + 2,
        0x03 => {
            let mut len = [0u8; 1];
            if stream.read_exact(&mut len).await.is_err() {
                return proto_err("SOCKS5 CONNECT 响应截断");
            }
            len[0] as usize + 2
        }
        0x04 => 16 + 2,
        _ => return proto_err("SOCKS5 CONNECT 响应地址类型未知"),
    };
    let mut rest = vec![0u8; drain];
    if stream.read_exact(&mut rest).await.is_err() {
        return proto_err("SOCKS5 CONNECT 响应截断");
    }
    (true, "ok", "代理连通：已通过代理连到 example.com:80".into())
}

/// HTTP(S) proxy: real request through reqwest to a fixed public URL.
async fn test_http_proxy(p: &ProxyConfig) -> (bool, &'static str, String) {
    let client = match reqwest_client(Some(p), std::time::Duration::from_secs(8)) {
        Ok(c) => c,
        Err(_) => return (false, "protocol_error", "代理 URL 不合法".into()),
    };
    match client.get("http://example.com/").send().await {
        Ok(resp) => {
            if resp.status().as_u16() == 407 {
                (false, "auth_failed", "代理认证失败（HTTP 407，用户名/密码错误）".into())
            } else if resp.status().is_success() || resp.status().is_redirection() {
                (true, "ok", "代理连通：已通过代理请求 example.com".into())
            } else {
                (false, "protocol_error",
                 format!("经代理请求返回 HTTP {}", resp.status().as_u16()))
            }
        }
        Err(e) => {
            // NOTE: never echo e.to_string() — it may embed the proxy URL.
            if e.is_timeout() {
                (false, "timeout", "经代理请求超时".into())
            } else if e.is_connect() {
                (false, "connection_refused",
                 "无法连接代理（被拒绝/不可达，或代理协议不匹配）".into())
            } else {
                (false, "protocol_error", "经代理请求失败（协议错误）".into())
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input(scheme: &str, host: &str, port: i64) -> ProxyInput {
        ProxyInput { scheme: Some(scheme.into()), host: Some(host.into()),
            port: Some(port), username: None, password: None, keep_password: false }
    }

    #[test]
    fn validate_empty_is_direct() {
        assert!(validate(None, "qq").unwrap().is_none());
        assert!(validate(Some(&ProxyInput::default()), "qq").unwrap().is_none());
    }

    #[test]
    fn validate_rejects_bad_scheme_host_port() {
        for (inp, kind) in [
            (input("socks4", "1.2.3.4", 1080), "qq"),
            (input("socks5", "", 1080), "qq"),
            (input("socks5", "socks5://1.2.3.4", 1080), "qq"),
            (input("socks5", "1.2.3.4:1080", 1080), "qq"),
            (input("socks5", "1.2.3.4", 0), "qq"),
            (input("socks5", "1.2.3.4", 70000), "qq"),
            (input("http", "1.2.3.4", 8080), "telegram"), // TG socks5 only
            (input("socks5", "1.2.3.4", 1080), "manual"),
            (input("socks5", "169.254.169.254", 1080), "qq"),
            (input("socks5", "metadata.google.internal", 1080), "qq"),
        ] {
            assert!(validate(Some(&inp), kind).is_err(), "{inp:?} {kind}");
        }
        let mut pw_only = input("socks5", "1.2.3.4", 1080);
        pw_only.password = Some("secret".into());
        assert!(validate(Some(&pw_only), "qq").is_err());
        // ok cases
        assert!(validate(Some(&input("socks5", "proxy.example.com", 1080)), "telegram")
            .unwrap().is_some());
        assert!(validate(Some(&input("http", "proxy.example.com", 8080)), "qq")
            .unwrap().is_some());
        assert!(validate(Some(&input("https", "[2001:db8::1]", 8443)), "reddit")
            .unwrap().is_some());
    }

    #[test]
    fn tg_scheme_error_code_is_explicit() {
        let err = validate(Some(&input("http", "1.2.3.4", 8080)), "telegram").unwrap_err();
        assert_eq!(err.1.0["error"]["code"], "PROXY_SCHEME_UNSUPPORTED");
    }

    #[test]
    fn encrypt_roundtrip_and_masked_view() {
        let p = ProxyConfig { scheme: "socks5".into(), host: "proxy.example.com".into(),
            port: 1080, username: Some("user".into()), password: Some("p@ss:w/rd".into()) };
        let cfg = config_with_proxy(json!({"guild_id": "g1"}), Some(&p), "jwt-secret");
        assert_eq!(cfg["guild_id"], "g1"); // unrelated keys preserved
        let stored = cfg.to_string();
        assert!(!stored.contains("p@ss:w/rd"), "plaintext password stored: {stored}");
        let back = from_config(&cfg, "jwt-secret").unwrap().unwrap();
        assert_eq!(back.password.as_deref(), Some("p@ss:w/rd"));
        assert!(from_config(&cfg, "wrong-secret").is_err());
        let v = view(&cfg);
        assert_eq!(v["has_password"], true);
        assert_eq!(v["host"], "proxy.example.com");
        assert!(!v.to_string().contains("password_enc"));
        assert!(!format!("{:?}", p).contains("p@ss"));
        // removal
        let cleared = config_with_proxy(cfg, None, "jwt-secret");
        assert!(view(&cleared).is_null());
        assert!(from_config(&cleared, "jwt-secret").unwrap().is_none());
    }

    #[test]
    fn keep_password_on_edit() {
        let p = ProxyConfig { scheme: "socks5".into(), host: "a.example.com".into(),
            port: 1080, username: Some("u".into()), password: Some("secret".into()) };
        let cfg = config_with_proxy(json!({}), Some(&p), "s");
        let edited = ProxyConfig { host: "b.example.com".into(), password: None, ..p.clone() };
        let cfg2 = config_with_proxy_keep(cfg.clone(), Some(&edited), true, "s");
        assert_eq!(from_config(&cfg2, "s").unwrap().unwrap().password.as_deref(),
            Some("secret"));
        let cfg3 = config_with_proxy_keep(cfg, Some(&edited), false, "s");
        assert!(from_config(&cfg3, "s").unwrap().unwrap().password.is_none());
    }

    #[test]
    fn pick_ipv4_skips_v6() {
        use std::net::SocketAddr;
        let addrs: Vec<SocketAddr> = vec![
            "[2001:db8::1]:1080".parse().unwrap(),
            "172.18.0.5:1080".parse().unwrap(),
            "10.0.0.1:1080".parse().unwrap(),
        ];
        assert_eq!(pick_ipv4(&addrs).unwrap().to_string(), "172.18.0.5");
        assert!(pick_ipv4(&addrs[..1]).is_none());
        assert!(pick_ipv4(&[]).is_none());
    }

    #[tokio::test]
    async fn tg_resolved_url_ip_passthrough() {
        let v4 = ProxyConfig { scheme: "socks5".into(), host: "172.18.0.5".into(),
            port: 1080, username: Some("u".into()), password: Some("p".into()) };
        assert_eq!(telegram_proxy_url_resolved(&v4).await.unwrap(),
            "socks5://u:p@172.18.0.5:1080");
        let v6 = ProxyConfig { host: "2001:db8::1".into(), ..v4.clone() };
        assert_eq!(telegram_proxy_url_resolved(&v6).await.unwrap(),
            "socks5://u:p@[2001:db8::1]:1080");
        let http = ProxyConfig { scheme: "http".into(), ..v4 };
        assert!(telegram_proxy_url_resolved(&http).await.is_err());
    }

    #[tokio::test]
    async fn tg_resolved_url_service_name_becomes_ipv4() {
        // "localhost" stands in for a docker service name: whatever the
        // resolver returns (often ::1 first), the URL must carry IPv4.
        let p = ProxyConfig { scheme: "socks5".into(), host: "localhost".into(),
            port: 1080, username: Some("u@corp".into()),
            password: Some("p:ss".into()) };
        let u = telegram_proxy_url_resolved(&p).await.unwrap();
        assert_eq!(u, "socks5://u%40corp:p%3Ass@127.0.0.1:1080");
    }

    #[tokio::test]
    async fn tg_resolved_url_dns_failure_is_explicit() {
        // Over-long DNS label: resolution fails in any environment
        // (a plain nonexistent name may be wildcard-resolved by
        // fake-IP DNS setups, as in this sandbox).
        let host = format!("{}.invalid", "a".repeat(64));
        let p = ProxyConfig { scheme: "socks5".into(), host: host.clone(),
            port: 1080, username: None, password: None };
        let err = telegram_proxy_url_resolved(&p).await.unwrap_err();
        assert!(err.contains("解析失败"), "{err}");
        assert!(err.contains(&host), "{err}");
    }

    #[test]
    fn url_encodes_credentials() {
        let p = ProxyConfig { scheme: "socks5".into(), host: "proxy.example.com".into(),
            port: 1080, username: Some("u@corp".into()), password: Some("p:ss/w".into()) };
        assert_eq!(url(&p), "socks5://u%40corp:p%3Ass%2Fw@proxy.example.com:1080");
        assert_eq!(telegram_proxy_url(&p).unwrap(), url(&p));
        let http = ProxyConfig { scheme: "http".into(), ..p };
        assert!(telegram_proxy_url(&http).is_err());
    }
}
