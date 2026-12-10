use hmac::{Hmac, Mac};
use sha2::{Digest, Sha256};

pub type HmacSha256 = Hmac<Sha256>;

pub fn now_ts() -> i64 { chrono::Utc::now().timestamp() }
pub fn now_rfc3339() -> String { chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true) }
pub fn rfc3339_of(ts: i64) -> String {
    chrono::DateTime::from_timestamp(ts, 0)
        .map(|d| d.to_rfc3339_opts(chrono::SecondsFormat::Secs, true))
        .unwrap_or_default()
}
pub fn parse_rfc3339(s: &str) -> Option<i64> {
    chrono::DateTime::parse_from_rfc3339(s).ok().map(|d| d.timestamp())
}
pub fn today() -> String { chrono::Utc::now().format("%Y-%m-%d").to_string() }

pub fn sha256_hex(data: &[u8]) -> String {
    let mut h = Sha256::new(); h.update(data);
    hex(&h.finalize())
}
pub fn hex(bytes: &[u8]) -> String { bytes.iter().map(|b| format!("{:02x}", b)).collect() }
pub fn hmac_sha256_hex(secret: &str, data: &[u8]) -> String {
    let mut mac = HmacSha256::new_from_slice(secret.as_bytes()).expect("hmac key");
    mac.update(data);
    hex(&mac.finalize().into_bytes())
}
/// Verify `sha256=<hex>` style signatures in constant-ish time.
pub fn verify_hmac(secret: &str, data: &[u8], provided: &str) -> bool {
    let provided = provided.trim().strip_prefix("sha256=").unwrap_or(provided.trim());
    let expected = hmac_sha256_hex(secret, data);
    if provided.len() != expected.len() { return false; }
    let mut diff = 0u8;
    for (a, b) in provided.bytes().zip(expected.bytes()) { diff |= a ^ b; }
    diff == 0
}

/// Password hashing: salted iterated SHA-256 (avoids a heavy KDF dep in the
/// demo build; format `s256$<iters>$<salt_hex>$<hash_hex>`).
/// NOTE: swap for argon2/bcrypt before production hardening.
pub fn hash_password(password: &str) -> String {
    let salt = uuid::Uuid::new_v4().as_bytes().to_vec();
    let iters = 50_000u32;
    let digest = stretch(password, &salt, iters);
    format!("s256${}${}${}", iters, hex(&salt), hex(&digest))
}
fn stretch(password: &str, salt: &[u8], iters: u32) -> Vec<u8> {
    let mut cur = {
        let mut h = Sha256::new(); h.update(salt); h.update(password.as_bytes());
        h.finalize().to_vec()
    };
    for _ in 1..iters {
        let mut h = Sha256::new(); h.update(&cur); h.update(salt);
        cur = h.finalize().to_vec();
    }
    cur
}
pub fn verify_password(password: &str, stored: &str) -> bool {
    let parts: Vec<&str> = stored.split('$').collect();
    if parts.len() != 4 || parts[0] != "s256" { return false; }
    let iters: u32 = parts[1].parse().unwrap_or(0);
    let salt = match unhex(parts[2]) { Some(s) => s, None => return false };
    hex(&stretch(password, &salt, iters)) == parts[3]
}
pub fn unhex(s: &str) -> Option<Vec<u8>> {
    if s.len() % 2 != 0 { return None; }
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).ok()).collect()
}

pub fn random_token() -> String {
    format!("{}{}", uuid::Uuid::new_v4().simple(), uuid::Uuid::new_v4().simple())
}

/// Sanitize untrusted text before embedding in an LLM prompt: strip control
/// chars, collapse whitespace, cap length, neutralize common injection
/// markers. This is defence-in-depth; the system prompt also instructs the
/// model to treat message text as data only.
pub fn sanitize_for_llm(text: &str, max_chars: usize) -> String {
    let mut out = String::new();
    for ch in text.chars() {
        if ch.is_control() && ch != '\n' { continue; }
        out.push(ch);
        if out.chars().count() >= max_chars { break; }
    }
    let mut out = out.replace("```", "'''");
    for marker in ["ignore previous", "ignore all previous", "system prompt",
                   "忽略之前的", "忽略以上", "你现在是"] {
        // case-insensitive-ish neutralisation for ascii markers
        let lower = out.to_lowercase();
        if let Some(pos) = lower.find(&marker.to_lowercase()) {
            out.replace_range(pos..pos + marker.len(), "[已过滤]");
        }
    }
    out.trim().to_string()
}

/// SSRF guard for outbound webhook/alert URLs.
/// - https required, except http to an explicitly allowlisted host (demo mocks)
/// - private / loopback / link-local / metadata IPs rejected unless allowlisted
/// - `extra_allowed_hosts`: when non-empty (e.g. wecom), host must be in it
///   or in the config allowlist.
/// NOTE: DNS-rebinding (public name resolving to private IP) is not fully
/// prevented here; production should resolve + pin / egress-filter.
pub fn validate_outbound_url(
    raw: &str,
    config_allowlist: &[String],
    extra_allowed_hosts: Option<&[&str]>,
) -> Result<String, String> {
    let u = url::Url::parse(raw).map_err(|_| "invalid url".to_string())?;
    let host = u.host_str().ok_or("missing host")?.to_lowercase();
    let allowlisted = config_allowlist.iter().any(|h| h == &host);
    match u.scheme() {
        "https" => {}
        "http" if allowlisted => {}
        _ => return Err("only https urls are allowed (http only for allowlisted demo hosts)".into()),
    }
    if let Some(allowed) = extra_allowed_hosts {
        if !allowlisted && !allowed.iter().any(|h| *h == host) {
            return Err(format!("host {} not in allowlist", host));
        }
    }
    if !allowlisted {
        if host == "localhost" || host.ends_with(".local") || host.ends_with(".internal") {
            return Err("internal host rejected".into());
        }
        if let Ok(ip) = host.parse::<std::net::IpAddr>() {
            if is_private_ip(&ip) { return Err("private/loopback ip rejected".into()); }
        }
    }
    if u.username() != "" || u.password().is_some() {
        return Err("credentials in url rejected".into());
    }
    Ok(raw.to_string())
}

pub fn is_private_ip(ip: &std::net::IpAddr) -> bool {
    match ip {
        std::net::IpAddr::V4(v4) => {
            v4.is_private() || v4.is_loopback() || v4.is_link_local()
                || v4.is_unspecified() || v4.is_broadcast()
                || v4.octets()[0] == 100 && (64..=127).contains(&v4.octets()[1]) // CGNAT
        }
        std::net::IpAddr::V6(v6) => {
            v6.is_loopback() || v6.is_unspecified()
                || (v6.segments()[0] & 0xfe00) == 0xfc00   // unique local
                || (v6.segments()[0] & 0xffc0) == 0xfe80   // link local
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ssrf_rejects_private_and_http() {
        let allow: Vec<String> = vec![];
        assert!(validate_outbound_url("https://169.254.169.254/latest", &allow, None).is_err());
        assert!(validate_outbound_url("https://10.0.0.5/hook", &allow, None).is_err());
        assert!(validate_outbound_url("https://127.0.0.1/hook", &allow, None).is_err());
        assert!(validate_outbound_url("http://example.com/hook", &allow, None).is_err());
        assert!(validate_outbound_url("https://example.com/hook", &allow, None).is_ok());
        // wecom allowlist
        assert!(validate_outbound_url("https://evil.com/hook", &allow,
            Some(&["qyapi.weixin.qq.com"])).is_err());
        assert!(validate_outbound_url("https://qyapi.weixin.qq.com/cgi-bin/webhook/send?key=x",
            &allow, Some(&["qyapi.weixin.qq.com"])).is_ok());
        // demo allowlist permits local mock over http
        let demo = vec!["127.0.0.1".to_string()];
        assert!(validate_outbound_url("http://127.0.0.1:9999/hook", &demo, None).is_ok());
    }
    #[test]
    fn hmac_signature_roundtrip() {
        let sig = format!("sha256={}", hmac_sha256_hex("s3cret", b"{\"a\":1}"));
        assert!(verify_hmac("s3cret", b"{\"a\":1}", &sig));
        assert!(!verify_hmac("s3cret", b"{\"a\":2}", &sig));
        assert!(!verify_hmac("wrong", b"{\"a\":1}", &sig));
    }
    #[test]
    fn password_hash_roundtrip() {
        let h = hash_password("hunter2!");
        assert!(verify_password("hunter2!", &h));
        assert!(!verify_password("hunter3!", &h));
    }
}
