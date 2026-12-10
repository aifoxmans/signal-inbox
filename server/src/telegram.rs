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

/// One inbound Telegram message, already extracted from the MTProto update.
/// Kept transport-agnostic so the gating below is unit-testable without a
/// live account; the grammers adapter maps `Update::NewMessage` onto this.
#[derive(Clone, Debug)]
pub struct TgInbound {
    /// "user" (private chat) | "group" | "channel"
    pub chat_kind: String,
    /// Bare MTProto chat id (grammers `Chat::id()`); supergroups/channels
    /// are also matched against the Bot-API-style "-100<id>" form, which is
    /// what the mock driver seeds.
    pub chat_id: i64,
    pub chat_name: String,
    pub author_external_id: String,
    pub author_name: String,
    pub text: String,
    pub external_msg_id: String,
    pub occurred_at: i64,
    pub outgoing: bool,
}

fn external_id_candidates(chat_id: i64) -> Vec<String> {
    let mut v = vec![chat_id.to_string()];
    if chat_id > 0 {
        v.push(format!("-100{}", chat_id));
    }
    v
}

/// Gate + ingest one inbound TG message. Same red lines as the QQ gateway:
/// private chats and our own outgoing messages are dropped (counted, never
/// stored), and only communities the tenant explicitly whitelisted
/// (`enabled`) for this session's source reach the pipeline.
/// Returns the outcome reason: private_dropped | outgoing_dropped |
/// community_not_enabled | empty_text | <pipeline reason>.
pub async fn handle_inbound(state: &AppState, session: &TgSession, msg: TgInbound) -> String {
    if msg.outgoing {
        state.pipeline.bump("tg_outgoing_dropped");
        return "outgoing_dropped".into();
    }
    if msg.chat_kind == "user" {
        state.pipeline.bump("tg_private_dropped");
        return "private_dropped".into();
    }
    if msg.text.trim().is_empty() {
        return "empty_text".into();
    }
    let candidates = external_id_candidates(msg.chat_id);
    let communities: Vec<Community> =
        list_typed(&*state.store, "communities", Some(session.tenant_id)).await;
    let community = communities.iter().find(|c| {
        c.source_id == session.source_id && candidates.contains(&c.external_id)
    });
    let community = match community {
        Some(c) if c.enabled => c.clone(),
        _ => {
            state.pipeline.bump("tg_unlisted_dropped");
            return "community_not_enabled".into();
        }
    };
    if let Some(mut src) = get_typed::<Source>(&*state.store, "sources", session.source_id).await {
        src.last_heartbeat_at = Some(now_rfc3339());
        src.last_message_at = Some(now_rfc3339());
        put_typed(&*state.store, "sources", src.id, src.tenant_id, &src).await;
    }
    let outcome = pipeline::ingest(state, InboundMessage {
        tenant_id: session.tenant_id,
        source_id: Some(session.source_id),
        platform: "telegram".into(),
        community_external_id: community.external_id.clone(),
        community_name: community.name.clone(),
        author_external_id: msg.author_external_id,
        author_name: msg.author_name,
        text: msg.text,
        occurred_at: msg.occurred_at,
        external_msg_id: msg.external_msg_id,
        preauthorized: false,
    }).await;
    if outcome.accepted {
        let st = state.clone();
        tokio::spawn(async move { pipeline::process_pending(&st).await; });
    }
    outcome.reason
}

/// Register a joined group/channel as a (disabled) community so the tenant
/// can whitelist it. Never auto-enables; refreshes the display name only.
/// Returns true when a new community row was created.
pub async fn upsert_community(state: &AppState, session: &TgSession,
                              external_id: &str, name: &str) -> bool {
    let communities: Vec<Community> =
        list_typed(&*state.store, "communities", Some(session.tenant_id)).await;
    if let Some(existing) = communities.iter()
        .find(|c| c.source_id == session.source_id && c.external_id == external_id)
    {
        if existing.name != name && !name.is_empty() {
            let mut c = existing.clone();
            c.name = name.to_string();
            put_typed(&*state.store, "communities", c.id, c.tenant_id, &c).await;
        }
        return false;
    }
    let c = Community { id: new_id(), tenant_id: session.tenant_id,
        source_id: session.source_id, platform: "telegram".into(),
        external_id: external_id.to_string(), name: name.to_string(),
        enabled: false, created_at: now_rfc3339() };
    put_typed(&*state.store, "communities", c.id, c.tenant_id, &c).await;
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;

    async fn setup(enabled: bool) -> (AppState, TgSession) {
        let state = AppState::memory(Config::default());
        let tenant_id = new_id();
        let source_id = new_id();
        pipeline::seed_keywords(&state, tenant_id).await;
        let c = Community { id: new_id(), tenant_id, source_id,
            platform: "telegram".into(), external_id: "-1001001".into(),
            name: "跨境电商卖家群".into(), enabled, created_at: now_rfc3339() };
        put_typed(&*state.store, "communities", c.id, tenant_id, &c).await;
        let session = TgSession { id: new_id(), tenant_id, source_id,
            phone_masked: "+861****000".into(), phone_hash: String::new(),
            state: "online".into(), flood_wait_until: None, flood_wait_ts: 0,
            verify_attempts: 0, last_heartbeat_at: None, last_heartbeat_ts: 0,
            driver: "grammers".into(), created_at: now_rfc3339() };
        (state, session)
    }

    fn inbound(chat_kind: &str, chat_id: i64) -> TgInbound {
        TgInbound { chat_kind: chat_kind.into(), chat_id,
            chat_name: "跨境电商卖家群".into(),
            author_external_id: "42".into(), author_name: "卖家小王".into(),
            text: "求推荐靠谱的海外仓，预算多少合适？".into(),
            external_msg_id: "7".into(), occurred_at: now_ts(), outgoing: false }
    }

    #[tokio::test]
    async fn whitelisted_group_reaches_pipeline() {
        let (state, session) = setup(true).await;
        // bare MTProto id 1001 must match the seeded "-1001001" community
        let reason = handle_inbound(&state, &session, inbound("group", 1001)).await;
        assert_eq!(reason, "queued");
    }

    #[tokio::test]
    async fn private_unlisted_and_outgoing_are_dropped() {
        let (state, session) = setup(true).await;
        assert_eq!(handle_inbound(&state, &session, inbound("user", 42)).await,
            "private_dropped");
        assert_eq!(handle_inbound(&state, &session, inbound("group", 9999)).await,
            "community_not_enabled");
        let mut own = inbound("group", 1001);
        own.outgoing = true;
        assert_eq!(handle_inbound(&state, &session, own).await, "outgoing_dropped");
        assert_eq!(state.pipeline.counter("tg_private_dropped"), 1);
        assert_eq!(state.pipeline.counter("tg_unlisted_dropped"), 1);
    }

    #[tokio::test]
    async fn disabled_community_and_dialog_upsert() {
        let (state, session) = setup(false).await;
        assert_eq!(handle_inbound(&state, &session, inbound("group", 1001)).await,
            "community_not_enabled");
        // dialog sync registers new groups disabled, never auto-whitelists
        assert!(upsert_community(&state, &session, "2002", "新群").await);
        assert!(!upsert_community(&state, &session, "2002", "新群改名").await);
        assert_eq!(handle_inbound(&state, &session, inbound("group", 2002)).await,
            "community_not_enabled");
    }
}

/// Real MTProto adapter (feature "telegram-mtproto"): client config, login,
/// dialog sync and the read-only update loop feeding `handle_inbound`.
/// There is deliberately no send/write wrapper anywhere in this module.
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

    fn chat_kind(chat: &grammers_client::types::Chat) -> &'static str {
        use grammers_client::types::Chat;
        match chat {
            Chat::User(_) => "user",
            Chat::Group(_) => "group",
            Chat::Channel(_) => "channel",
        }
    }

    /// Register every joined group/channel as a disabled community for
    /// whitelisting. Private dialogs are skipped entirely (not even names
    /// are stored). Returns how many communities were newly created.
    pub async fn sync_dialogs(client: &Client, state: &super::AppState,
                              session: &super::TgSession)
        -> Result<usize, Box<dyn std::error::Error>>
    {
        let mut created = 0;
        let mut dialogs = client.iter_dialogs();
        while let Some(dialog) = dialogs.next().await? {
            let chat = dialog.chat();
            if chat_kind(chat) == "user" { continue; }
            if super::upsert_community(state, session,
                &chat.id().to_string(), chat.name()).await
            {
                created += 1;
            }
        }
        Ok(created)
    }

    /// Read-only update loop: NewMessage -> handle_inbound (private /
    /// outgoing / unlisted dropped there). Holds the session lease for its
    /// whole lifetime and heartbeats it; stops when the session row is
    /// destroyed or the connection errors (caller applies backoff, and
    /// FLOOD_WAIT surfaces as an invocation error to back off on).
    pub async fn run_update_loop(client: Client, state: super::AppState,
                                 session: super::TgSession, owner: &str)
        -> Result<(), Box<dyn std::error::Error>>
    {
        use grammers_client::Update;
        super::acquire_lease(&state, session.id, owner)?;
        let result = async {
            loop {
                let update = match tokio::time::timeout(
                    std::time::Duration::from_secs(30), client.next_update()).await
                {
                    Ok(u) => u?,
                    Err(_) => {
                        // idle tick: heartbeat lease, stop if destroyed
                        super::heartbeat_lease(&state, session.id, owner)?;
                        if let Some(s) = super::get_typed::<super::TgSession>(
                            &*state.store, "tg_sessions", session.id).await
                        {
                            if s.state == "destroyed" { return Ok(()); }
                        }
                        continue;
                    }
                };
                if let Update::NewMessage(message) = update {
                    let chat = message.chat();
                    let sender = message.sender();
                    super::handle_inbound(&state, &session, super::TgInbound {
                        chat_kind: chat_kind(&chat).to_string(),
                        chat_id: chat.id(),
                        chat_name: chat.name().to_string(),
                        author_external_id: sender.as_ref()
                            .map(|s| s.id().to_string()).unwrap_or_default(),
                        author_name: sender.as_ref()
                            .map(|s| s.name().to_string()).unwrap_or_default(),
                        text: message.text().to_string(),
                        external_msg_id: message.id().to_string(),
                        occurred_at: message.date().timestamp(),
                        outgoing: message.outgoing(),
                    }).await;
                }
                // all other update kinds (edits, deletes, callbacks) ignored:
                // no history backfill, no read-state changes, no writes
            }
        }.await;
        super::release_lease(&state, session.id);
        result
    }
}
