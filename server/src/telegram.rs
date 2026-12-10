//! Telegram user-account sessions (Tier 2).
//! READ-ONLY BY CONSTRUCTION: this module contains no send/write function
//! at all — only session lifecycle, lease locking, flood-wait backoff and
//! whitelist management. Message ingestion (real MTProto) feeds the same
//! pipeline as QQ; the mock driver seeds chats for demo/testing.

use crate::error::*;
use crate::models::*;
use crate::pipeline;
use crate::store::*;
use crate::util::*;
use crate::AppState;
use axum::{http::StatusCode, Json};
use uuid::Uuid;

pub const MOCK_CHATS: &[(&str, &str)] = &[
    ("-1001001", "跨境电商卖家群"),
    ("-1001002", "TikTok Shop Sellers"),
];
pub const LEASE_TTL_SECS: i64 = 90;

pub fn mask_phone(phone: &str) -> String {
    let digits: String = phone.chars().filter(|c| c.is_ascii_digit() || *c == '+').collect();
    if digits.len() > 7 {
        format!("{}****{}", &digits[..4], &digits[digits.len() - 3..])
    } else { "****".into() }
}

/// Acquire/refresh the single-writer lease for a session. A second worker
/// trying to pull the same session while a lease is live is rejected —
/// duplicate MTProto clients on one session trigger AUTH_KEY_DUPLICATED.
pub fn acquire_lease(state: &AppState, session_id: Uuid, owner: &str) -> Result<(), String> {
    let mut leases = state.tg_leases.lock().unwrap();
    let now = now_ts();
    if let Some((cur_owner, expires)) = leases.get(&session_id) {
        if *expires > now && cur_owner != owner {
            return Err("LEASE_HELD: session is held by another worker".into());
        }
    }
    leases.insert(session_id, (owner.to_string(), now + LEASE_TTL_SECS));
    Ok(())
}
pub fn heartbeat_lease(state: &AppState, session_id: Uuid, owner: &str) -> Result<(), String> {
    acquire_lease(state, session_id, owner)
}
pub fn release_lease(state: &AppState, session_id: Uuid) {
    state.tg_leases.lock().unwrap().remove(&session_id);
}

pub async fn create_session(state: &AppState, tenant_id: Uuid, actor: Uuid,
                            phone: &str, risk_ack: bool)
    -> Result<TgSession, (StatusCode, Json<serde_json::Value>)>
{
    if !risk_ack {
        return Err(bad_request("RISK_ACK_REQUIRED",
            "Tier2 user-account access requires risk_ack=true"));
    }
    let ent: Entitlements = get_typed(&*state.store, "entitlements", tenant_id).await
        .ok_or_else(|| not_found("entitlements"))?;
    let existing: Vec<TgSession> = list_typed(&*state.store, "tg_sessions", Some(tenant_id)).await;
    let phone_hash = sha256_hex(phone.as_bytes());
    // duplicate pull of the same account while a session is alive -> reject
    if existing.iter().any(|s| s.phone_hash == phone_hash && s.state != "destroyed") {
        return Err(conflict("LEASE_HELD",
            "a live session for this phone already exists; destroy it first"));
    }
    let active = existing.iter().filter(|s| s.state != "destroyed").count() as i64;
    if active >= ent.max_tg_accounts {
        return Err(conflict("QUOTA_EXCEEDED",
            &format!("max_tg_accounts={} reached", ent.max_tg_accounts)));
    }
    let source = Source { id: new_id(), tenant_id, kind: "telegram".into(), tier: 2,
        name: format!("Telegram {}", mask_phone(phone)), status: "pending".into(),
        authorized_by: Some(actor), authorized_at: Some(now_rfc3339()),
        risk_ack_version: Some("v1".into()), last_heartbeat_at: None,
        last_message_at: None, error_code: None, config: serde_json::json!({}),
        created_at: now_rfc3339() };
    put_typed(&*state.store, "sources", source.id, tenant_id, &source).await;
    let session = TgSession { id: new_id(), tenant_id, source_id: source.id,
        phone_masked: mask_phone(phone), phone_hash, state: "awaiting_code".into(),
        flood_wait_until: None, flood_wait_ts: 0, verify_attempts: 0,
        last_heartbeat_at: None, last_heartbeat_ts: 0,
        driver: if cfg!(feature = "telegram-mtproto") { "grammers".into() } else { "mock".into() },
        created_at: now_rfc3339() };
    put_typed(&*state.store, "tg_sessions", session.id, tenant_id, &session).await;
    acquire_lease(state, session.id, "main-worker")
        .map_err(|e| conflict("LEASE_HELD", &e))?;
    pipeline::audit(state, tenant_id, Some(actor), "telegram.session_created",
        serde_json::json!({"session_id": session.id, "phone_masked": session.phone_masked})).await;
    Ok(session)
}

/// Verify login code. Code / 2FA password are used transiently and NEVER
/// persisted. Mock driver: code 12345 passes; code 99999 simulates
/// FLOOD_WAIT; 3 wrong attempts also trigger flood-wait backoff.
pub async fn verify_session(state: &AppState, session: &mut TgSession,
                            code: &str, _password: Option<&str>)
    -> Result<(), (StatusCode, Json<serde_json::Value>)>
{
    if session.flood_wait_ts > now_ts() {
        return Err(err(StatusCode::TOO_MANY_REQUESTS, "FLOOD_WAIT",
            &format!("flood wait until {}", session.flood_wait_until.clone().unwrap_or_default())));
    }
    if session.state == "destroyed" {
        return Err(bad_request("SESSION_DESTROYED", "session destroyed"));
    }
    if code == "99999" {
        set_flood_wait(state, session, 60).await;
        return Err(err(StatusCode::TOO_MANY_REQUESTS, "FLOOD_WAIT",
            "simulated FLOOD_WAIT 60s"));
    }
    if code != "12345" {
        session.verify_attempts += 1;
        if session.verify_attempts >= 3 {
            set_flood_wait(state, session, 60).await;
            return Err(err(StatusCode::TOO_MANY_REQUESTS, "FLOOD_WAIT",
                "too many attempts; flood wait 60s"));
        }
        put_typed(&*state.store, "tg_sessions", session.id, session.tenant_id, session).await;
        return Err(bad_request("INVALID_CODE", "invalid verification code"));
    }
    session.state = "online".into();
    session.verify_attempts = 0;
    session.last_heartbeat_ts = now_ts();
    session.last_heartbeat_at = Some(now_rfc3339());
    put_typed(&*state.store, "tg_sessions", session.id, session.tenant_id, session).await;
    seed_mock_chats(state, session).await;
    if let Some(mut src) = get_typed::<Source>(&*state.store, "sources", session.source_id).await {
        src.status = "online".into();
        src.last_heartbeat_at = Some(now_rfc3339());
        put_typed(&*state.store, "sources", src.id, src.tenant_id, &src).await;
    }
    Ok(())
}

async fn set_flood_wait(state: &AppState, session: &mut TgSession, secs: i64) {
    session.flood_wait_ts = now_ts() + secs;
    session.flood_wait_until = Some(rfc3339_of(session.flood_wait_ts));
    put_typed(&*state.store, "tg_sessions", session.id, session.tenant_id, session).await;
}

pub async fn seed_mock_chats(state: &AppState, session: &TgSession) {
    let existing: Vec<Community> =
        list_typed(&*state.store, "communities", Some(session.tenant_id)).await;
    for (external_id, name) in MOCK_CHATS {
        if existing.iter().any(|c| c.source_id == session.source_id && c.external_id == *external_id) {
            continue;
        }
        let c = Community { id: new_id(), tenant_id: session.tenant_id,
            source_id: session.source_id, platform: "telegram".into(),
            external_id: external_id.to_string(), name: name.to_string(),
            enabled: false, created_at: now_rfc3339() };
        put_typed(&*state.store, "communities", c.id, session.tenant_id, &c).await;
    }
}

pub fn session_view(s: &TgSession) -> serde_json::Value {
    let mut v = serde_json::to_value(s).unwrap_or_default();
    if let Some(o) = v.as_object_mut() { o.remove("phone_hash"); }
    v
}

/// Real MTProto adapter (feature "telegram-mtproto"). Minimal wrapper:
/// construct client config + login-code request / sign-in signatures.
/// The update loop that feeds pipeline::ingest is intentionally left to the
/// deployment wiring (needs api_id/api_hash + encrypted session storage);
/// there is deliberately no send wrapper.
#[cfg(feature = "telegram-mtproto")]
pub mod mtproto {
    use grammers_client::{Client, Config, InitParams};
    use grammers_client::session::Session;

    pub struct MtprotoConfig {
        pub api_id: i32,
        pub api_hash: String,
        pub session_path: String,
    }

    pub async fn connect(cfg: &MtprotoConfig) -> Result<Client, Box<dyn std::error::Error>> {
        let session = Session::load_file_or_create(&cfg.session_path)?;
        let client = Client::connect(Config {
            session,
            api_id: cfg.api_id,
            api_hash: cfg.api_hash.clone(),
            params: InitParams::default(),
        }).await?;
        Ok(client)
    }

    /// Request a login code (returns the opaque token to pass to sign_in).
    pub async fn request_login_code(client: &Client, phone: &str)
        -> Result<grammers_client::types::LoginToken, Box<dyn std::error::Error>>
    {
        Ok(client.request_login_code(phone).await?)
    }

    /// Complete sign-in. Code is transient; 2FA handled by caller via
    /// client.check_password when sign_in returns PasswordRequired.
    pub async fn sign_in(client: &Client,
                         token: &grammers_client::types::LoginToken, code: &str)
        -> Result<grammers_client::types::User, Box<dyn std::error::Error>>
    {
        Ok(client.sign_in(token, code).await?)
    }
}
