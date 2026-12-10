use crate::util::*;
use axum::{extract::FromRequestParts, http::{request::Parts, StatusCode}, Json};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Claims {
    pub sub: Uuid,
    pub tid: Uuid,
    pub role: String,
    pub exp: i64,
    pub iat: i64,
}

fn b64url(data: &[u8]) -> String {
    const T: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::new();
    for chunk in data.chunks(3) {
        let b = [chunk[0], *chunk.get(1).unwrap_or(&0), *chunk.get(2).unwrap_or(&0)];
        let n = ((b[0] as u32) << 16) | ((b[1] as u32) << 8) | b[2] as u32;
        out.push(T[(n >> 18) as usize & 63] as char);
        out.push(T[(n >> 12) as usize & 63] as char);
        if chunk.len() > 1 { out.push(T[(n >> 6) as usize & 63] as char); }
        if chunk.len() > 2 { out.push(T[n as usize & 63] as char); }
    }
    out
}
fn b64url_decode(s: &str) -> Option<Vec<u8>> {
    fn val(c: u8) -> Option<u32> {
        match c {
            b'A'..=b'Z' => Some((c - b'A') as u32),
            b'a'..=b'z' => Some((c - b'a' + 26) as u32),
            b'0'..=b'9' => Some((c - b'0' + 52) as u32),
            b'-' => Some(62), b'_' => Some(63), b'=' => Some(0),
            _ => None,
        }
    }
    let bytes: Vec<u8> = s.bytes().filter(|c| *c != b'=').collect();
    let mut out = Vec::new();
    for chunk in bytes.chunks(4) {
        let mut n: u32 = 0;
        for i in 0..4 { n = (n << 6) | match chunk.get(i) { Some(c) => val(*c)?, None => 0 }; }
        out.push((n >> 16) as u8);
        if chunk.len() > 2 { out.push((n >> 8) as u8); }
        if chunk.len() > 3 { out.push(n as u8); }
    }
    Some(out)
}

pub fn issue_token(secret: &str, user_id: Uuid, tenant_id: Uuid, role: &str) -> String {
    let now = now_ts();
    let claims = Claims { sub: user_id, tid: tenant_id, role: role.into(),
        iat: now, exp: now + 7 * 24 * 3600 };
    let header = b64url(br#"{"alg":"HS256","typ":"JWT"}"#);
    let payload = b64url(serde_json::to_string(&claims).unwrap().as_bytes());
    let signing = format!("{}.{}", header, payload);
    let sig = {
        use hmac::Mac;
        let mut mac = HmacSha256::new_from_slice(secret.as_bytes()).expect("hmac");
        mac.update(signing.as_bytes());
        b64url(&mac.finalize().into_bytes())
    };
    format!("{}.{}", signing, sig)
}

pub fn verify_token(secret: &str, token: &str) -> Option<Claims> {
    let parts: Vec<&str> = token.split('.').collect();
    if parts.len() != 3 { return None; }
    let signing = format!("{}.{}", parts[0], parts[1]);
    let expected = {
        use hmac::Mac;
        let mut mac = HmacSha256::new_from_slice(secret.as_bytes()).ok()?;
        mac.update(signing.as_bytes());
        b64url(&mac.finalize().into_bytes())
    };
    if expected.len() != parts[2].len() { return None; }
    let mut diff = 0u8;
    for (a, b) in expected.bytes().zip(parts[2].bytes()) { diff |= a ^ b; }
    if diff != 0 { return None; }
    let payload = b64url_decode(parts[1])?;
    let claims: Claims = serde_json::from_slice(&payload).ok()?;
    if claims.exp < now_ts() { return None; }
    Some(claims)
}

/// Authenticated principal extractor. Tenant scope ALWAYS comes from JWT.
#[derive(Clone, Debug)]
pub struct Auth(pub Claims);

#[axum::async_trait]
impl FromRequestParts<crate::AppState> for Auth {
    type Rejection = (StatusCode, Json<serde_json::Value>);
    async fn from_request_parts(parts: &mut Parts, state: &crate::AppState)
        -> Result<Self, Self::Rejection>
    {
        let header = parts.headers.get(axum::http::header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok()).unwrap_or("");
        let token = header.strip_prefix("Bearer ").unwrap_or("");
        verify_token(&state.config.jwt_secret, token).map(Auth)
            .ok_or_else(|| crate::error::err(StatusCode::UNAUTHORIZED, "UNAUTHORIZED", "invalid or missing token"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn jwt_roundtrip_and_tamper() {
        let (u, t) = (Uuid::new_v4(), Uuid::new_v4());
        let tok = issue_token("secret", u, t, "owner");
        let c = verify_token("secret", &tok).unwrap();
        assert_eq!(c.sub, u); assert_eq!(c.tid, t);
        assert!(verify_token("other", &tok).is_none());
        let mut bad = tok.clone(); bad.push('x');
        assert!(verify_token("secret", &bad).is_none());
    }
}
