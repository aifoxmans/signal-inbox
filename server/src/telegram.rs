//! Telegram user-account sessions (Tier 2).
//! Unenrolled chats retain the read-only pipeline. Account-scoped replies
//! use the active leased client through webchat::dialog.

use crate::error::*;
use crate::models::*;
use crate::pipeline;
use crate::proxy::{self, ProxyConfig};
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

/// In-flight real login, memory only. Holds the MTProto client and the
/// opaque login/password tokens between create and verify calls. The
/// verification code and 2FA password themselves are never stored.
pub struct PendingLogin {
    #[cfg(feature = "telegram-mtproto")]
    client: grammers_client::Client,
    #[cfg(feature = "telegram-mtproto")]
    token: grammers_client::types::LoginToken,
    #[cfg(feature = "telegram-mtproto")]
    password_token: Option<grammers_client::types::PasswordToken>,
    /// True once the original sign_in token's single-use srp_id has
    /// been spent on a check_password attempt; later retries must
    /// fetch fresh SRP parameters instead of replaying it.
    #[cfg(feature = "telegram-mtproto")]
    password_token_used: bool,
    pub created_ts: i64,
}

/// Real MTProto login is used only when credentials are configured, demo
/// mode is off, and the binary was built with the telegram-mtproto
/// feature. Anything else is mock (demo) or an explicit refusal — never
/// a fake "real" login.
pub fn real_mode(state: &AppState) -> bool {
    !state.config.demo_mode && state.config.tg_configured()
        && cfg!(feature = "telegram-mtproto")
}

/// Per-tenant/account session file on the data volume:
/// <TG_SESSION_DIR>/<tenant_id>/<session_id>.session
pub fn session_file(state: &AppState, tenant_id: Uuid, session_id: Uuid)
    -> std::path::PathBuf
{
    state.config.tg_session_dir.join(tenant_id.to_string())
        .join(format!("{}.session", session_id))
}

#[cfg_attr(not(feature = "telegram-mtproto"), allow(dead_code))]
fn ensure_session_parent(path: &std::path::Path) {
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(parent,
                std::fs::Permissions::from_mode(0o700));
        }
    }
}

#[cfg_attr(not(feature = "telegram-mtproto"), allow(dead_code))]
fn restrict_file(path: &std::path::Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(path,
            std::fs::Permissions::from_mode(0o600));
    }
    #[cfg(not(unix))]
    let _ = path;
}

/// Drop any in-flight login and delete the persisted session file.
/// Called when a session is destroyed (logout); the update loop notices
/// the destroyed row and stops on its own.
pub fn destroy_session_files(state: &AppState, session: &TgSession) {
    state.tg_pending.lock().unwrap().remove(&session.id);
    let _ = std::fs::remove_file(session_file(state, session.tenant_id, session.id));
}

pub fn is_destroyed(state: &AppState, session_id: Uuid) -> bool {
    state.tg_destroyed.lock().unwrap().contains(&session_id)
}

/// Thoroughly destroy a session: tombstone first (so the update loop /
/// heartbeat / mark_online / inbound handler can never resurrect it),
/// then delete session + source + communities rows, unlink leads
/// (kept, source_id nulled — same as QQ purge), drop pending login,
/// lease, restart flag and the persisted session file. Idempotent:
/// destroying an already-deleted session is a no-op success.
/// Returns (communities_deleted, leads_unlinked).
pub async fn destroy_session(state: &AppState, session: &TgSession) -> (usize, usize) {
    state.tg_destroyed.lock().unwrap().insert(session.id);
    state.tg_restart.lock().unwrap().insert(session.id);
    destroy_session_files(state, session);
    release_lease(state, session.id);
    let communities: Vec<Community> =
        list_typed(&*state.store, "communities", Some(session.tenant_id)).await;
    let mut communities_deleted = 0usize;
    for cm in communities.iter().filter(|cm| cm.source_id == session.source_id) {
        if state.store.delete("communities", cm.id).await {
            communities_deleted += 1;
        }
    }
    let leads: Vec<Lead> = list_typed(&*state.store, "leads", Some(session.tenant_id)).await;
    let mut leads_unlinked = 0usize;
    for mut lead in leads.into_iter().filter(|l| l.source_id == Some(session.source_id)) {
        lead.source_id = None;
        put_typed(&*state.store, "leads", lead.id, session.tenant_id, &lead).await;
        leads_unlinked += 1;
    }
    state.store.delete("sources", session.source_id).await;
    state.store.delete("tg_sessions", session.id).await;
    (communities_deleted, leads_unlinked)
}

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
                            phone: &str, risk_ack: bool,
                            proxy_cfg: Option<&ProxyConfig>)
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
    let real = real_mode(state);
    if !state.config.demo_mode && !real {
        // Production without credentials/feature: refuse explicitly
        // instead of silently mocking a login.
        return Err(err(StatusCode::SERVICE_UNAVAILABLE, "TG_NOT_CONFIGURED",
            if state.config.tg_configured() {
                "TG_API_ID/TG_API_HASH set but binary built without telegram-mtproto feature"
            } else {
                "TG_API_ID/TG_API_HASH not configured on the server"
            }));
    }
    let source_id = new_id();
    let session_id = new_id();
    // Real mode: connect + request the login code BEFORE persisting rows,
    // so a Telegram-side failure leaves no half-created session behind.
    #[allow(unused_mut)]
    let mut pending: Option<PendingLogin> = None;
    #[cfg(feature = "telegram-mtproto")]
    if real {
        let path = session_file(state, tenant_id, session_id);
        ensure_session_parent(&path);
        // Pre-resolve the proxy host to IPv4: grammers' resolver asks
        // AAAA only and fails on docker service names (A-only DNS).
        let proxy_url = match proxy_cfg {
            Some(p) => Some(proxy::telegram_proxy_url_resolved(p).await
                .map_err(|e| bad_request("PROXY_RESOLVE_FAILED", &e))?),
            None => None,
        };
        let cfg = mtproto::MtprotoConfig {
            api_id: state.config.tg_api_id.unwrap(),
            api_hash: state.config.tg_api_hash.clone().unwrap(),
            session_path: path.to_string_lossy().into_owned(),
            proxy_url,
        };
        let client = mtproto::connect(&cfg).await.map_err(|e| {
            let _ = std::fs::remove_file(&path);
            err(StatusCode::BAD_GATEWAY, "TG_CONNECT_FAILED",
                &format!("cannot connect to Telegram: {}", e))
        })?;
        match mtproto::request_login_code(&client, phone).await {
            Ok(token) => {
                restrict_file(&path);
                pending = Some(PendingLogin { client, token,
                    password_token: None, password_token_used: false,
                    created_ts: now_ts() });
            }
            Err(e) => {
                let _ = std::fs::remove_file(&path);
                return Err(map_login_request_error(&e));
            }
        }
    }
    let source = Source { id: source_id, tenant_id, kind: "telegram".into(), tier: 2,
        name: format!("Telegram {}", mask_phone(phone)), status: "pending".into(),
        authorized_by: Some(actor), authorized_at: Some(now_rfc3339()),
        risk_ack_version: Some("v1".into()), last_heartbeat_at: None,
        last_message_at: None, error_code: None,
        config: proxy::config_with_proxy(serde_json::json!({}), proxy_cfg,
            &state.config.jwt_secret),
        created_at: now_rfc3339() };
    put_typed(&*state.store, "sources", source.id, tenant_id, &source).await;
    let session = TgSession { id: session_id, tenant_id, source_id: source.id,
        phone_masked: mask_phone(phone), phone_hash, state: "awaiting_code".into(),
        flood_wait_until: None, flood_wait_ts: 0, verify_attempts: 0,
        password_hint: None,
        last_heartbeat_at: None, last_heartbeat_ts: 0,
        driver: if real { "grammers".into() } else { "mock".into() },
        created_at: now_rfc3339() };
    put_typed(&*state.store, "tg_sessions", session.id, tenant_id, &session).await;
    acquire_lease(state, session.id, "main-worker")
        .map_err(|e| conflict("LEASE_HELD", &e))?;
    if let Some(p) = pending {
        state.tg_pending.lock().unwrap().insert(session.id, p);
    }
    pipeline::audit(state, tenant_id, Some(actor), "telegram.session_created",
        serde_json::json!({"session_id": session.id, "phone_masked": session.phone_masked,
            "proxy": proxy::view(&source.config)})).await;
    Ok(session)
}

/// Remaining flood-wait seconds for a session (0 = not flooding).
/// Persisted on the session row (`flood_wait_ts`), so it survives
/// restarts and every surface can show the same countdown.
pub fn flood_remaining_secs(session: &TgSession) -> i64 {
    (session.flood_wait_ts - now_ts()).max(0)
}

fn flood_error(secs: i64) -> (StatusCode, Json<serde_json::Value>) {
    err_retry(StatusCode::TOO_MANY_REQUESTS, "FLOOD_WAIT",
        &format!("Telegram flood wait {}s; do not retry until it \
            elapses (repeated attempts extend it)", secs), secs)
}

/// What to do when sign_in answers SESSION_PASSWORD_NEEDED: if the
/// same request already carries a non-empty 2FA password, finish
/// check_password in THIS request (one-submit login); only a
/// code-only submit parks the session in awaiting_password.
#[derive(Debug, PartialEq, Eq)]
enum PasswordRequiredAction { CheckPasswordNow, AwaitPassword }
fn password_required_action(password: Option<&str>) -> PasswordRequiredAction {
    match password {
        Some(pw) if !pw.is_empty() => PasswordRequiredAction::CheckPasswordNow,
        _ => PasswordRequiredAction::AwaitPassword,
    }
}

/// 2FA check strategy. The ORIGINAL token path (grammers
/// check_password on the sign_in token, a = secure_random) still
/// answered PASSWORD_HASH_INVALID for a password the official app
/// accepts, so the password check now runs through our OWN
/// auth.checkPassword RPC (path=own_rpc): fresh account.getPassword
/// parameters, client-generated secret exponent `a` (256 random
/// bytes, g_a range-checked, like Telethon — grammers instead uses
/// the server-provided secure_random verbatim as `a`, the one real
/// deviation from Telethon/TDLib), M1/g_a from the cross-validated
/// calculate_2fa, InputCheckPasswordSRP constructed by us.
/// grammers check_password on the unused original token remains
/// only as a fallback when our RPC answers SRP_ID_INVALID (stale
/// id); PASSWORD_HASH_INVALID is never auto-retried on either path
/// (burns auth attempts toward FLOOD_WAIT).
#[cfg_attr(not(feature = "telegram-mtproto"), allow(dead_code))]
fn grammers_fallback_warranted(rpc: Option<&str>, has_unused_original: bool)
    -> bool
{
    rpc == Some("SRP_ID_INVALID") && has_unused_original
}

/// Verify login code. Code / 2FA password are used transiently and NEVER
/// persisted. Mock driver: code 12345 passes; code 54321 simulates a
/// 2FA account (password "2fa-pass"; code+password in one submit goes
/// straight online, code-only parks in awaiting_password); code 99999
/// simulates FLOOD_WAIT; 3 wrong attempts also trigger flood-wait.
pub async fn verify_session(state: &AppState, session: &mut TgSession,
                            code: &str, password: Option<&str>)
    -> Result<(), (StatusCode, Json<serde_json::Value>)>
{
    // Flood guard first, for every driver: during the wait, verify is
    // refused locally with the remaining seconds — no Telegram call,
    // so repeated clicks cannot extend the flood.
    let remaining = flood_remaining_secs(session);
    if remaining > 0 {
        return Err(flood_error(remaining));
    }
    if session.state == "destroyed" {
        return Err(bad_request("SESSION_DESTROYED", "session destroyed"));
    }
    // Non-sensitive diagnostics: which stage, whether a password was
    // actually present in the request (byte length only). This is
    // what distinguishes "password never arrived" from "Telegram
    // rejected it" when a one-submit login parks in awaiting_password.
    eprintln!("tg verify session={} state={} has_code={} \
        has_password={} pw_bytes={}", session.id, session.state,
        !code.is_empty(), password.map(|p| !p.is_empty()).unwrap_or(false),
        password.map(|p| p.len()).unwrap_or(0));
    if session.driver == "grammers" {
        return verify_real(state, session, code, password).await;
    }
    if !state.config.demo_mode {
        return Err(err(StatusCode::SERVICE_UNAVAILABLE, "TG_NOT_CONFIGURED",
            "mock Telegram login is disabled outside DEMO_MODE; configure TG_API_ID/TG_API_HASH"));
    }
    // Mock 2FA stage: code already passed, only the password counts.
    if session.state == "awaiting_password" {
        return match password {
            Some("2fa-pass") => {
                session.password_hint = None;
                mark_online(state, session).await;
                seed_mock_chats(state, session).await;
                Ok(())
            }
            Some(pw) if !pw.is_empty() =>
                Err(bad_request("INVALID_PASSWORD",
                    "mock: wrong 2FA password")),
            _ => Ok(()), // still awaiting the password
        };
    }
    if code == "99999" {
        set_flood_wait(state, session, 60).await;
        return Err(flood_error(60));
    }
    if code == "54321" {
        // Mock 2FA account: SESSION_PASSWORD_NEEDED.
        session.password_hint = Some("mock".into());
        return match password_required_action(password) {
            PasswordRequiredAction::CheckPasswordNow
                if password == Some("2fa-pass") => {
                session.password_hint = None;
                mark_online(state, session).await;
                seed_mock_chats(state, session).await;
                Ok(())
            }
            PasswordRequiredAction::CheckPasswordNow => {
                session.state = "awaiting_password".into();
                put_typed(&*state.store, "tg_sessions", session.id,
                    session.tenant_id, session).await;
                Err(bad_request("INVALID_PASSWORD",
                    "mock: wrong 2FA password"))
            }
            PasswordRequiredAction::AwaitPassword => {
                session.state = "awaiting_password".into();
                put_typed(&*state.store, "tg_sessions", session.id,
                    session.tenant_id, session).await;
                Ok(())
            }
        };
    }
    if code != "12345" {
        session.verify_attempts += 1;
        if session.verify_attempts >= 3 {
            set_flood_wait(state, session, 60).await;
            return Err(flood_error(60));
        }
        put_typed(&*state.store, "tg_sessions", session.id, session.tenant_id, session).await;
        return Err(bad_request("INVALID_CODE", "invalid verification code"));
    }
    mark_online(state, session).await;
    seed_mock_chats(state, session).await;
    Ok(())
}

async fn mark_online(state: &AppState, session: &mut TgSession) {
    if is_destroyed(state, session.id) { return; }
    session.state = "online".into();
    session.verify_attempts = 0;
    session.last_heartbeat_ts = now_ts();
    session.last_heartbeat_at = Some(now_rfc3339());
    put_typed(&*state.store, "tg_sessions", session.id, session.tenant_id, session).await;
    if let Some(mut src) = get_typed::<Source>(&*state.store, "sources", session.source_id).await {
        src.status = "online".into();
        src.error_code = None;
        src.last_heartbeat_at = Some(now_rfc3339());
        put_typed(&*state.store, "sources", src.id, src.tenant_id, &src).await;
    }
}

/// Idle heartbeat from the update loop: refresh BOTH the session row and
/// its source row. health_check judges staleness from the SOURCE row, so
/// touching only the session (the old behaviour) made an idle-but-alive
/// TG session look HEARTBEAT_STALE after 15 min without messages, then
/// offline after an hour. Returns false when the session is gone /
/// destroyed / no longer expected online (caller stops the loop).
pub async fn touch_heartbeat(state: &AppState, session_id: Uuid) -> bool {
    if is_destroyed(state, session_id) { return false; }
    let mut s: TgSession = match get_typed::<TgSession>(&*state.store, "tg_sessions", session_id).await {
        Some(s) if matches!(s.state.as_str(), "online" | "degraded" | "offline") => s,
        _ => return false,
    };
    s.state = "online".into();
    s.last_heartbeat_ts = now_ts();
    s.last_heartbeat_at = Some(now_rfc3339());
    put_typed(&*state.store, "tg_sessions", s.id, s.tenant_id, &s).await;
    if let Some(mut src) = get_typed::<Source>(&*state.store, "sources", s.source_id).await {
        src.status = "online".into();
        src.error_code = None;
        src.last_heartbeat_at = Some(now_rfc3339());
        put_typed(&*state.store, "sources", src.id, src.tenant_id, &src).await;
    }
    true
}

#[cfg(feature = "telegram-mtproto")]
fn map_login_request_error(e: &grammers_mtsender::AuthorizationError)
    -> (StatusCode, Json<serde_json::Value>)
{
    use grammers_client::InvocationError;
    use grammers_mtsender::AuthorizationError;
    let detail = mtproto::describe_authorization_error(e);
    eprintln!("tg request_login_code failed err={}", detail);
    if let AuthorizationError::Invoke(inv) = e {
        if let Some(secs) = mtproto::flood_wait_secs(inv) {
            return flood_error(secs);
        }
        if let InvocationError::Rpc(rpc) = inv {
            return match rpc.name.as_str() {
                "PHONE_NUMBER_INVALID" | "PHONE_NUMBER_BANNED" =>
                    bad_request(&rpc.name, "Telegram rejected this phone number"),
                "API_ID_INVALID" | "API_ID_PUBLISHED_FLOOD" =>
                    err(StatusCode::INTERNAL_SERVER_ERROR, "TG_API_ID_INVALID",
                        "server TG_API_ID/TG_API_HASH rejected by Telegram"),
                _ => err(StatusCode::BAD_GATEWAY, "TG_LOGIN_FAILED",
                    &format!("Telegram error {}", detail)),
            };
        }
    }
    err(StatusCode::BAD_GATEWAY, "TG_LOGIN_FAILED",
        &format!("failed to request Telegram login code: {}", detail))
}

/// FNV-1a fingerprint (hex) for non-sensitive SRP diagnostics:
/// lets a failure report distinguish "M1/g_a computed differently"
/// from "request constructed differently" across attempts without
/// exposing password or SRP secrets.
#[cfg(feature = "telegram-mtproto")]
fn srp_fingerprint(data: &[u8]) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for b in data {
        hash ^= *b as u64;
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{:016x}", hash)
}

/// Build our own auth.checkPassword request from account.getPassword
/// parameters: InputCheckPasswordSRP { srp_id, a: g_a, m1 } with
/// M1/g_a from the cross-validated calculate_2fa and the
/// client-generated secret exponent `a_bytes`. Field order/types
/// match the TL schema (inputCheckPasswordSRP#d27ff082
/// srp_id:long A:bytes M1:bytes; auth.checkPassword#d18b4d16),
/// identical to what grammers constructs — the differences from
/// grammers are the exponent source and complete_login handling.
#[cfg(feature = "telegram-mtproto")]
fn build_check_password_request(
    password_info: &grammers_client::grammers_tl_types::types::account::Password,
    password: &str, a_bytes: Vec<u8>,
) -> Result<(grammers_client::grammers_tl_types::functions::auth::CheckPassword,
             String), String> {
    use grammers_client::grammers_tl_types as tl;
    let algo = match &password_info.current_algo {
        Some(tl::enums::PasswordKdfAlgo::Sha256Sha256Pbkdf2Hmacsha512iter100000Sha256ModPow(a)) => a,
        Some(_) => return Err("param_error=unknown_kdf_algo".into()),
        None => return Err("param_error=no_current_algo".into()),
    };
    let srp_b = password_info.srp_b.clone()
        .ok_or("param_error=missing_srp_b")?;
    let srp_id = password_info.srp_id
        .ok_or("param_error=missing_srp_id")?;
    let (m1, g_a) = grammers_crypto::two_factor_auth::calculate_2fa(
        &algo.salt1, &algo.salt2, &algo.p, &algo.g,
        srp_b.clone(), a_bytes.clone(), password.as_bytes().to_vec());
    let diag = format!(
        "hint={:?} algo=sha256-sha256-pbkdf2-hmacsha512-100000-sha256-modpow \
         g={} salt1_len={} salt2_len={} p_len={} srp_b_len={} \
         srp_id_present=true a_len={} g_a_len={} m1_len={} \
         m1_fp={} g_a_fp={} req=auth.checkPassword#d18b4d16 \
         ctor=inputCheckPasswordSRP#d27ff082",
        password_info.hint.as_deref().unwrap_or(""), algo.g,
        algo.salt1.len(), algo.salt2.len(), algo.p.len(), srp_b.len(),
        a_bytes.len(), g_a.len(), m1.len(),
        srp_fingerprint(&m1), srp_fingerprint(&g_a));
    let request = tl::functions::auth::CheckPassword {
        password: tl::enums::InputCheckPasswordSrp::Srp(
            tl::types::InputCheckPasswordSrp {
                srp_id,
                a: g_a.to_vec(),
                m1: m1.to_vec(),
            }),
    };
    Ok((request, diag))
}

/// Client-generated SRP secret exponent `a`: 256 bytes from
/// /dev/urandom, redrawn while g_a is too close to 0 or p
/// (Telethon range 2^1984 < g_a < p - 2^1984, approximated by the
/// top 8 bytes being neither all-zero nor all-0xff). Falls back to
/// the server secure_random only if urandom is unreadable.
#[cfg(feature = "telegram-mtproto")]
fn generate_srp_a(
    password_info: &grammers_client::grammers_tl_types::types::account::Password,
    password: &str,
) -> (Vec<u8>, &'static str) {
    use grammers_client::grammers_tl_types as tl;
    use std::io::Read;
    if let (Some(tl::enums::PasswordKdfAlgo::Sha256Sha256Pbkdf2Hmacsha512iter100000Sha256ModPow(algo)),
            Some(srp_b)) = (&password_info.current_algo, &password_info.srp_b) {
        for _ in 0..16 {
            let mut a = vec![0u8; 256];
            if std::fs::File::open("/dev/urandom")
                .and_then(|mut f| f.read_exact(&mut a)).is_err() { break; }
            let (_m1, g_a) = grammers_crypto::two_factor_auth::calculate_2fa(
                &algo.salt1, &algo.salt2, &algo.p, &algo.g,
                srp_b.clone(), a.clone(), password.as_bytes().to_vec());
            let head = &g_a[..8];
            if head.iter().any(|b| *b != 0) && head.iter().any(|b| *b != 0xff) {
                return (a, "client_random");
            }
        }
    }
    (password_info.secure_random.clone(), "secure_random_fallback")
}

/// Our own auth.checkPassword RPC, bypassing grammers
/// check_password entirely: fresh account.getPassword parameters,
/// client-generated `a`, self-built InputCheckPasswordSRP sent via
/// client.invoke. On success we do the complete_login equivalents
/// reachable through public API: session.set_user(id, dc, bot)
/// (dc = most recently connected DC in the session, the one
/// sign_in migrated to if any), best-effort updates.getState.
/// The in-memory message_box/chat_hashes that grammers'
/// complete_login also seeds self-correct on restore (signed-in +
/// empty message_box triggers getState at connect) and as updates
/// arrive. Password is used byte-for-byte, never logged.
#[cfg(feature = "telegram-mtproto")]
async fn own_check_password(
    client: &grammers_client::Client, password: &str,
) -> (Result<(), grammers_client::SignInError>, String) {
    use grammers_client::grammers_tl_types as tl;
    use grammers_client::SignInError;
    let password_info: tl::types::account::Password = match client
        .invoke(&tl::functions::account::GetPassword {}).await {
        Ok(p) => p.into(),
        Err(e) => return (Err(SignInError::Other(e)),
                          "stage=get_password".into()),
    };
    let (a_bytes, a_source) = generate_srp_a(&password_info, password);
    let (request, diag) = match build_check_password_request(
        &password_info, password, a_bytes) {
        Ok(r) => r,
        Err(param_error) => {
            let inv = grammers_client::InvocationError::Rpc(
                grammers_mtsender::RpcError {
                    code: 400, name: "SRP_PARAMS_INVALID".into(),
                    value: None, caused_by: None });
            return (Err(SignInError::Other(inv)),
                    format!("stage=build_request {}", param_error));
        }
    };
    let diag = format!("a_source={} {}", a_source, diag);
    match client.invoke(&request).await {
        Ok(tl::enums::auth::Authorization::Authorization(x)) => {
            let (user_id, is_bot) = match &x.user {
                tl::enums::User::User(u) => (u.id, u.bot),
                tl::enums::User::Empty(u) => (u.id, false),
            };
            let dc_id = client.session().get_dcs().last()
                .map(|dc| dc.id).unwrap_or(2);
            client.session().set_user(user_id, dc_id, is_bot);
            if let Err(e) = client
                .invoke(&tl::functions::updates::GetState {}).await {
                eprintln!("tg own_rpc getState after auth failed err={}",
                    mtproto::describe_invocation_error(&e));
            }
            (Ok(()), diag)
        }
        Ok(tl::enums::auth::Authorization::SignUpRequired(_)) =>
            (Err(SignInError::SignUpRequired { terms_of_service: None }),
             diag),
        Err(e) if e.is("PASSWORD_HASH_INVALID") =>
            (Err(SignInError::InvalidPassword), diag),
        Err(e) => (Err(SignInError::Other(e)), diag),
    }
}

/// Check the 2FA password via our own auth.checkPassword RPC
/// (path=own_rpc). Only an SRP_ID_INVALID answer with an unused
/// original sign_in token still in hand falls back (once) to
/// grammers check_password on that token (path=grammers_fallback),
/// which also distinguishes our request construction from
/// grammers'. PASSWORD_HASH_INVALID is never auto-retried.
#[cfg(feature = "telegram-mtproto")]
async fn check_password_own_rpc_first(
    client: &grammers_client::Client, session_id: Uuid, stage: &str,
    original: Option<grammers_client::types::PasswordToken>,
    password: &str,
) -> (Result<(), grammers_client::SignInError>, String) {
    use grammers_client::SignInError;
    let pw_diag = format!("pw_bytes={} pw_chars={} edge_whitespace={}",
        password.len(), password.chars().count(),
        password.starts_with(char::is_whitespace)
            || password.ends_with(char::is_whitespace));
    eprintln!("tg check_password session={} stage={} path=own_rpc {}",
        session_id, stage, pw_diag);
    let (result, own_diag) = own_check_password(client, password).await;
    let diag = format!("path=own_rpc {} {}", pw_diag, own_diag);
    match &result {
        Ok(()) => {
            eprintln!("tg check_password session={} stage={} \
                path=own_rpc result=ok {}", session_id, stage, diag);
            return (result, diag);
        }
        Err(SignInError::InvalidPassword) => {
            eprintln!("tg check_password session={} stage={} \
                path=own_rpc rpc=PASSWORD_HASH_INVALID \
                (not retried: burns attempts) {}",
                session_id, stage, diag);
            return (result, diag);
        }
        Err(SignInError::Other(inv))
            if grammers_fallback_warranted(
                mtproto::rpc_name(inv).as_deref(), original.is_some()) =>
        {
            eprintln!("tg check_password session={} stage={} \
                path=own_rpc rpc=SRP_ID_INVALID \
                (falling back to grammers original token once) {}",
                session_id, stage, diag);
            // fall through to grammers fallback below
        }
        Err(e) => {
            eprintln!("tg check_password session={} stage={} \
                path=own_rpc result=err err={:?} {}",
                session_id, stage, e, diag);
            return (result, diag);
        }
    }
    let ptok = original.expect("fallback checked original.is_some()");
    let hint = ptok.hint().unwrap_or("").to_string();
    let diag = format!(
        "path=grammers_fallback after_own_rpc=SRP_ID_INVALID {} hint={:?}",
        pw_diag, hint);
    match client.check_password(ptok, password.as_bytes().to_vec()).await {
        Ok(_user) => {
            eprintln!("tg check_password session={} stage={} \
                path=grammers_fallback result=ok", session_id, stage);
            (Ok(()), diag)
        }
        Err(e) => {
            eprintln!("tg check_password session={} stage={} \
                path=grammers_fallback result=err err={:?}",
                session_id, stage, e);
            (Err(e), diag)
        }
    }
}

/// Real sign-in: code (+ optional 2FA password) are used transiently and
/// never persisted or logged. On success the grammers session file is
/// saved to the data volume, dialogs are synced as disabled communities,
/// and the read-only update loop starts in the background.
#[cfg(feature = "telegram-mtproto")]
async fn verify_real(state: &AppState, session: &mut TgSession,
                     code: &str, password: Option<&str>)
    -> Result<(), (StatusCode, Json<serde_json::Value>)>
{
    use grammers_client::SignInError;
    let mut pending = state.tg_pending.lock().unwrap().remove(&session.id)
        .ok_or_else(|| bad_request("LOGIN_EXPIRED",
            "login attempt expired (server restarted?); start a new session"))?;
    // sign_in runs EXACTLY ONCE per verify request: re-running it
    // re-submits the code and burns auth attempts toward FLOOD_WAIT.
    // The only automatic retry is in the password stage, where
    // check_password (own RPC, fresh parameters each attempt) is safe
    // to repeat after a network drop (FixedReconnect re-dials).
    let mut attempt = 0;
    // Password stage = the code already passed in a previous verify
    // (or earlier in this call). Tracked explicitly, not via the
    // stored token, so network retries stay in the right stage.
    let mut password_stage = pending.password_token.is_some();
    loop {
    attempt += 1;
    // Stage 2: only check_password runs here; the code is already
    // consumed and must NOT be re-submitted (the frontend may still
    // send it — it is ignored in this stage).
    let stage = if password_stage { "awaiting_password" } else { "awaiting_code" };
    let (result, srp_diag) = if password_stage {
        match password {
            Some(pw) if !pw.is_empty() => {
                // Own auth.checkPassword RPC first; the unused
                // original token is kept only as the SRP_ID_INVALID
                // grammers fallback. Mark it spent up front so any
                // retry does not replay it. The
                // token stays in `pending` as the password-stage
                // marker — taking it out would make the next verify
                // re-run sign_in with the consumed code.
                let original = if pending.password_token_used { None }
                    else { pending.password_token.clone() };
                pending.password_token_used = true;
                check_password_own_rpc_first(&pending.client, session.id,
                    stage, original, pw).await
            }
            _ => {
                state.tg_pending.lock().unwrap().insert(session.id, pending);
                session.state = "awaiting_password".into();
                put_typed(&*state.store, "tg_sessions", session.id,
                    session.tenant_id, session).await;
                return Ok(());
            }
        }
    } else {
        match pending.client.sign_in(&pending.token, code).await {
            Err(SignInError::PasswordRequired(ptok)) => {
                password_stage = true;
                if let Some(hint) = ptok.hint() {
                    session.password_hint = Some(hint.to_string());
                }
                match password_required_action(password) {
                    PasswordRequiredAction::CheckPasswordNow => {
                        // Code+password arrived together: finish
                        // check_password in THIS request, no second
                        // prompt, via our own auth.checkPassword RPC
                        // (original token = SRP_ID_INVALID fallback
                        // only). Keep a marker clone so a failed
                        // check stays in the password stage instead of
                        // re-running sign_in with the consumed code;
                        // its srp_id is spent by this attempt.
                        pending.password_token = Some(ptok.clone());
                        pending.password_token_used = true;
                        check_password_own_rpc_first(&pending.client,
                            session.id, stage, Some(ptok),
                            password.unwrap()).await
                    }
                    PasswordRequiredAction::AwaitPassword => {
                        // Store the UNUSED original token: the later
                        // password-only submit uses it only as the
                        // SRP_ID_INVALID grammers fallback.
                        pending.password_token = Some(ptok);
                        pending.password_token_used = false;
                        state.tg_pending.lock().unwrap().insert(session.id, pending);
                        session.state = "awaiting_password".into();
                        put_typed(&*state.store, "tg_sessions", session.id,
                            session.tenant_id, session).await;
                        return Ok(());
                    }
                }
            }
            other => (other.map(|_| ()), String::new()),
        }
    };
    match result {
        Ok(_user) => {
            session.password_hint = None;
            let path = session_file(state, session.tenant_id, session.id);
            ensure_session_parent(&path);
            if let Err(e) = pending.client.session().save_to_file(&path) {
                eprintln!("tg session save failed session={} err={}", session.id, e);
            }
            restrict_file(&path);
            mark_online(state, session).await;
            match mtproto::sync_dialogs(&pending.client, state, session).await {
                Ok(n) => pipeline::audit(state, session.tenant_id, None,
                    "telegram.dialogs_synced",
                    serde_json::json!({"session_id": session.id, "new_communities": n})).await,
                Err(e) => eprintln!("tg dialog sync failed session={} err={}",
                    session.id, e),
            }
            spawn_update_loop(state.clone(), session.clone(), Some(pending.client));
            return Ok(());
        }
        Err(SignInError::InvalidCode) => {
            eprintln!("tg sign_in session={} stage={} rpc=PHONE_CODE_INVALID/EXPIRED",
                session.id, stage);
            session.verify_attempts += 1;
            if session.verify_attempts >= 3 {
                set_flood_wait(state, session, 60).await;
            } else {
                put_typed(&*state.store, "tg_sessions", session.id,
                    session.tenant_id, session).await;
            }
            state.tg_pending.lock().unwrap().insert(session.id, pending);
            return Err(bad_request("INVALID_CODE", "invalid verification code"));
        }
        Err(SignInError::InvalidPassword) => {
            // PASSWORD_HASH_INVALID on the path recorded in srp_diag
            // (own_rpc first). Stay in the
            // password stage: the code is consumed, re-running
            // sign_in with it cannot help and only muddies the state.
            // The user just retypes the 2FA password.
            session.verify_attempts += 1;
            session.state = "awaiting_password".into();
            put_typed(&*state.store, "tg_sessions", session.id,
                session.tenant_id, session).await;
            state.tg_pending.lock().unwrap().insert(session.id, pending);
            return Err(bad_request("INVALID_PASSWORD",
                &format!("Telegram rejected the 2FA password \
                    (PASSWORD_HASH_INVALID); retype the two-step \
                    verification password \
                    (check the password hint) — no new code needed. \
                    Diagnostics (no password included): {}", srp_diag)));
        }
        Err(SignInError::SignUpRequired { .. }) => {
            return Err(bad_request("SIGNUP_REQUIRED",
                "this phone number has no Telegram account"));
        }
        Err(SignInError::PasswordRequired(ptok)) => {
            if let Some(hint) = ptok.hint() {
                session.password_hint = Some(hint.to_string());
            }
            pending.password_token = Some(ptok);
            pending.password_token_used = false;
            state.tg_pending.lock().unwrap().insert(session.id, pending);
            session.state = "awaiting_password".into();
            put_typed(&*state.store, "tg_sessions", session.id,
                session.tenant_id, session).await;
            return Ok(());
        }
        Err(SignInError::Other(inv)) => {
            let detail = mtproto::describe_invocation_error(&inv);
            eprintln!("tg sign_in failed session={} stage={} attempt={} err={}",
                session.id, stage, attempt, detail);
            if let Some(secs) = mtproto::flood_wait_secs(&inv) {
                state.tg_pending.lock().unwrap().insert(session.id, pending);
                // Persisted on the session row: verify is refused
                // locally with remaining seconds until it elapses.
                set_flood_wait(state, session, secs).await;
                return Err(flood_error(secs));
            }
            // SRP parameters went stale / password changed under us:
            // the pending login cannot be redeemed; say so plainly
            // instead of blaming the password.
            match mtproto::rpc_name(&inv).as_deref() {
                r if mtproto::srp_login_expired(r) => {
                    session.state = "login_expired".into();
                    put_typed(&*state.store, "tg_sessions", session.id,
                        session.tenant_id, session).await;
                    return Err(bad_request("LOGIN_EXPIRED",
                        &format!("Telegram SRP parameters expired ({}); \
                            please destroy this session and create a new \
                            one to receive a new code", detail)));
                }
                _ => {}
            }
            if let Some(dc) = mtproto::dc_migrate_target(&inv) {
                // Code was issued on another DC and cannot be redeemed
                // here (request_login_code normally migrates first).
                // Drop the pending login; a fresh session re-requests
                // the code on the right DC instead of looping.
                session.state = "login_expired".into();
                put_typed(&*state.store, "tg_sessions", session.id,
                    session.tenant_id, session).await;
                return Err(bad_request("LOGIN_EXPIRED",
                    &format!("Telegram DC migration required (to DC {}: {}); \
                        please create a new session to receive a new code",
                        dc, detail)));
            }
            if mtproto::is_network_error(&inv) && attempt < 2 && password_stage {
                // Only the password stage retries (own RPC fetches
                // fresh SRP parameters each attempt). The
                // code stage never re-runs
                // sign_in: that would re-submit the code and burn
                // attempts toward FLOOD_WAIT. FixedReconnect inside
                // grammers already re-dialled during the first call.
                eprintln!("tg check_password network error, retrying \
                    once (fresh SRP) session={} stage={}",
                    session.id, stage);
                tokio::time::sleep(std::time::Duration::from_secs(1)).await;
                continue;
            }
            state.tg_pending.lock().unwrap().insert(session.id, pending);
            return Err(err(StatusCode::BAD_GATEWAY, "TG_LOGIN_FAILED",
                &format!("Telegram sign-in failed: {}", detail)));
        }
    }
    }
}

#[cfg(not(feature = "telegram-mtproto"))]
async fn verify_real(_state: &AppState, _session: &mut TgSession,
                     _code: &str, _password: Option<&str>)
    -> Result<(), (StatusCode, Json<serde_json::Value>)>
{
    Err(err(StatusCode::SERVICE_UNAVAILABLE, "TG_MTPROTO_NOT_BUILT",
        "binary built without telegram-mtproto feature"))
}

/// Resolve a session's current proxy_url from its source config.
/// Ok(None) = direct. Err = misconfiguration (non-socks5 / undecryptable
/// password) that must surface instead of silently going direct.
pub async fn session_proxy_url(state: &AppState, session: &TgSession)
    -> Result<Option<String>, String>
{
    let src = get_typed::<Source>(&*state.store, "sources", session.source_id).await;
    match src {
        Some(src) => match proxy::from_config(&src.config, &state.config.jwt_secret)? {
            // IPv4 pre-resolution, same AAAA reason as create_session.
            Some(p) => Ok(Some(proxy::telegram_proxy_url_resolved(&p).await?)),
            None => Ok(None),
        },
        None => Ok(None),
    }
}

/// Ask a live session to reconnect with its current proxy config (after
/// a proxy edit). The update loop notices within its 30s idle tick,
/// drops the client and reconnects; if no loop is running and the
/// session is online in real mode, one is started. Returns a
/// user-facing note. Mock sessions have no network to reconnect.
pub fn request_reconnect(state: &AppState, session: &TgSession) -> String {
    if session.driver != "grammers" {
        return "代理配置已保存（mock 会话无真实网络连接，真实登录时按此代理连接）".into();
    }
    let running = state.tg_running.lock().unwrap().contains(&session.id);
    if running {
        state.tg_restart.lock().unwrap().insert(session.id);
        "已请求重连：更新循环将在 30 秒内断开并按新代理重新连接".into()
    } else if real_mode(state) && session.state == "online" {
        #[cfg(feature = "telegram-mtproto")]
        spawn_update_loop(state.clone(), session.clone(), None);
        "已启动重连：按新代理重新连接 Telegram".into()
    } else {
        "代理配置已保存，下次连接（登录/服务重启恢复）时生效".into()
    }
}

/// Start (once) the background read-only update loop for an online real
/// session. Reconnects with backoff; stops when the session row is
/// destroyed or Telegram says the authorization is gone.
#[cfg(feature = "telegram-mtproto")]
pub fn spawn_update_loop(state: AppState, session: TgSession,
                         first_client: Option<grammers_client::Client>) {
    {
        let mut running = state.tg_running.lock().unwrap();
        if !running.insert(session.id) { return; }
    }
    tokio::spawn(async move {
        let mut client = first_client;
        let mut backoff_secs = 5u64;
        loop {
            let row: Option<TgSession> =
                get_typed(&*state.store, "tg_sessions", session.id).await;
            if is_destroyed(&state, session.id) { break; }
            match row {
                Some(r) if r.state != "destroyed" => {}
                _ => break,
            }
            let c = match client.take() {
                Some(c) => c,
                None => {
                    let path = session_file(&state, session.tenant_id, session.id);
                    ensure_session_parent(&path);
                    // proxy is re-read from the source config on every
                    // (re)connect, so edits + reconnect/restore apply it
                    let proxy_url = match session_proxy_url(&state, &session).await {
                        Ok(u) => u,
                        Err(e) => {
                            eprintln!("tg proxy config invalid session={} err={}",
                                session.id, e);
                            mark_proxy_error(&state, &session).await;
                            break;
                        }
                    };
                    let cfg = mtproto::MtprotoConfig {
                        api_id: state.config.tg_api_id.unwrap_or(0),
                        api_hash: state.config.tg_api_hash.clone().unwrap_or_default(),
                        session_path: path.to_string_lossy().into_owned(),
                        proxy_url,
                    };
                    match mtproto::connect(&cfg).await {
                        Ok(c) => match c.is_authorized().await {
                            Ok(true) => c,
                            Ok(false) => {
                                mark_auth_expired(&state, &session).await;
                                break;
                            }
                            Err(e) => {
                                eprintln!("tg auth check failed session={} err={}",
                                    session.id, e);
                                tokio::time::sleep(
                                    std::time::Duration::from_secs(backoff_secs)).await;
                                backoff_secs = (backoff_secs * 2).min(300);
                                continue;
                            }
                        },
                        Err(e) => {
                            eprintln!("tg reconnect failed session={} err={}",
                                session.id, e);
                            tokio::time::sleep(
                                std::time::Duration::from_secs(backoff_secs)).await;
                            backoff_secs = (backoff_secs * 2).min(300);
                            continue;
                        }
                    }
                }
            };
            backoff_secs = 5;
            let path = session_file(&state, session.tenant_id, session.id);
            match mtproto::run_update_loop(c, state.clone(), session.clone(),
                                           "main-worker", path).await
                .map_err(|e| e.to_string()) {
                Ok(()) => {
                    // destroyed, or reconnect requested (proxy change):
                    // loop top re-checks the row and reconnects fresh
                    let row: Option<TgSession> =
                        get_typed(&*state.store, "tg_sessions", session.id).await;
                    if row.map(|r| r.state == "destroyed").unwrap_or(true) { break; }
                }
                Err(e) => {
                    eprintln!("tg update loop ended session={} err={}", session.id, e);
                    tokio::time::sleep(
                        std::time::Duration::from_secs(backoff_secs)).await;
                    backoff_secs = (backoff_secs * 2).min(300);
                }
            }
        }
        state.tg_running.lock().unwrap().remove(&session.id);
        release_lease(&state, session.id);
        let row: Option<TgSession> =
            get_typed(&*state.store, "tg_sessions", session.id).await;
        if row.map(|r| r.state == "destroyed").unwrap_or(true) {
            destroy_session_files(&state, &session);
        }
    });
}

#[cfg(feature = "telegram-mtproto")]
async fn mark_proxy_error(state: &AppState, session: &TgSession) {
    if let Some(mut src) = get_typed::<Source>(&*state.store, "sources", session.source_id).await {
        src.status = "error".into();
        src.error_code = Some("PROXY_INVALID".into());
        put_typed(&*state.store, "sources", src.id, src.tenant_id, &src).await;
    }
}

#[cfg(feature = "telegram-mtproto")]
async fn mark_auth_expired(state: &AppState, session: &TgSession) {
    if let Some(mut s) = get_typed::<TgSession>(&*state.store, "tg_sessions", session.id).await {
        s.state = "auth_expired".into();
        put_typed(&*state.store, "tg_sessions", s.id, s.tenant_id, &s).await;
    }
    if let Some(mut src) = get_typed::<Source>(&*state.store, "sources", session.source_id).await {
        src.status = "offline".into();
        src.error_code = Some("TG_AUTH_EXPIRED".into());
        put_typed(&*state.store, "sources", src.id, src.tenant_id, &src).await;
    }
}

/// On startup: resume update loops for online real sessions persisted on
/// the data volume; half-finished logins cannot survive a restart (the
/// login token is memory-only) and are marked login_expired.
pub async fn restore_sessions(state: &AppState) {
    if !real_mode(state) {
        if !state.config.demo_mode && state.config.tg_configured() {
            eprintln!("TG_API_ID/TG_API_HASH configured but telegram-mtproto                        feature not built; real TG login unavailable");
        }
        return;
    }
    #[cfg(feature = "telegram-mtproto")]
    {
        let sessions: Vec<TgSession> =
            list_typed(&*state.store, "tg_sessions", None).await;
        for mut s in sessions {
            if s.driver != "grammers" { continue; }
            match s.state.as_str() {
                "online" | "degraded" | "offline" => spawn_update_loop(state.clone(), s, None),
                "awaiting_code" | "awaiting_password" => {
                    s.state = "login_expired".into();
                    put_typed(&*state.store, "tg_sessions", s.id, s.tenant_id, &s).await;
                }
                _ => {}
            }
        }
    }
}


#[cfg(feature="telegram-mtproto")]
pub(crate) async fn record_dialog_flood(state:&AppState,id:Uuid,secs:i64){
    if let Some(mut s)=get_typed::<TgSession>(&*state.store,"tg_sessions",id).await{
        if !is_destroyed(state,id){set_flood_wait(state,&mut s,secs).await}
    }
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
            enabled: false, kind: "group".into(), created_at: now_rfc3339() };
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
    handle_message(state,session,msg,None,false,None).await
}
async fn handle_message(state:&AppState,session:&TgSession,msg:TgInbound,photo:Option<crate::webchat::dialog::Photo>,mentioned:bool,reply:Option<String>)->String{
    if is_destroyed(state, session.id) {
        return "session_destroyed".into();
    }
    if msg.outgoing {
        state.pipeline.bump("tg_outgoing_dropped");
        return "outgoing_dropped".into();
    }
    if matches!(msg.chat_kind.as_str(),"user"|"group"){
        use crate::webchat::dialog::{accept,Incoming};
        let private=msg.chat_kind=="user";
        let mut peer=msg.chat_id.to_string();
        if !private {
            let choices=external_id_candidates(msg.chat_id);
            if let Some(group)=list_typed::<Community>(&*state.store,"communities",Some(session.tenant_id)).await.into_iter()
                .find(|c|c.enabled && c.source_id==session.source_id && choices.contains(&c.external_id)){peer=group.external_id;}
        }
        let inbound=InboundMessage{tenant_id:session.tenant_id,source_id:Some(session.source_id),platform:"telegram".into(),community_external_id:peer,
            community_name:msg.chat_name.clone(),author_external_id:msg.author_external_id.clone(),author_name:msg.author_name.clone(),
            text:msg.text.clone(),occurred_at:msg.occurred_at,external_msg_id:msg.external_msg_id.clone(),preauthorized:false};
        if accept(state,Incoming{msg:inbound,private,mentioned,reply,photo}).await{return "dialog".into()}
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
        enabled: false, kind: "group".into(), created_at: now_rfc3339() };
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
            name: "跨境电商卖家群".into(), enabled, kind: "group".into(), created_at: now_rfc3339() };
        put_typed(&*state.store, "communities", c.id, tenant_id, &c).await;
        let session = TgSession { id: new_id(), tenant_id, source_id,
            phone_masked: "+861****000".into(), phone_hash: String::new(),
            state: "online".into(), flood_wait_until: None, flood_wait_ts: 0,
            verify_attempts: 0, password_hint: None,
            last_heartbeat_at: None, last_heartbeat_ts: 0,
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

    #[test]
    fn password_check_own_rpc_first() {
        // Own auth.checkPassword RPC always goes first; grammers
        // check_password on the original token is only the
        // SRP_ID_INVALID fallback, and only while that token's
        // srp_id is still unused.
        assert!(grammers_fallback_warranted(Some("SRP_ID_INVALID"), true));
        assert!(!grammers_fallback_warranted(Some("SRP_ID_INVALID"), false));
        assert!(!grammers_fallback_warranted(
            Some("PASSWORD_HASH_INVALID"), true));
        assert!(!grammers_fallback_warranted(Some("FLOOD_WAIT"), true));
        assert!(!grammers_fallback_warranted(None, true));
    }

    #[test]
    fn password_hint_defaults_for_legacy_rows() {
        // Rows persisted before password_hint existed must still load.
        let legacy = serde_json::json!({
            "id": new_id(), "tenant_id": new_id(), "source_id": new_id(),
            "phone_masked": "+861****000", "state": "awaiting_password",
            "flood_wait_until": null, "last_heartbeat_at": null,
            "driver": "grammers", "created_at": now_rfc3339()});
        let s: TgSession = serde_json::from_value(legacy).unwrap();
        assert_eq!(s.password_hint, None);
        // Hint round-trips through session_view (frontend display).
        let mut s = s;
        s.password_hint = Some("hint-text".into());
        assert_eq!(session_view(&s)["password_hint"], "hint-text");
    }

    #[tokio::test]
    async fn idle_heartbeat_touches_session_and_source() {
        // Regression: idle tick used to refresh only the session row,
        // so health_check (reading the source) marked a live idle TG
        // session HEARTBEAT_STALE -> degraded/offline within an hour.
        let (state, mut session) = setup(true).await;
        session.state = "degraded".into();
        put_typed(&*state.store, "tg_sessions", session.id,
            session.tenant_id, &session).await;
        let src = Source { id: session.source_id, tenant_id: session.tenant_id,
            kind: "telegram".into(), tier: 2, name: "TG".into(),
            status: "degraded".into(), config: serde_json::json!({}),
            authorized_by: None, authorized_at: None, risk_ack_version: None,
            last_heartbeat_at: Some("2020-01-01T00:00:00Z".into()),
            last_message_at: None, error_code: Some("HEARTBEAT_STALE".into()),
            created_at: now_rfc3339() };
        put_typed(&*state.store, "sources", src.id, src.tenant_id, &src).await;

        assert!(touch_heartbeat(&state, session.id).await);
        let s: TgSession = get_typed(&*state.store, "tg_sessions", session.id)
            .await.unwrap();
        assert_eq!(s.state, "online");
        assert!(s.last_heartbeat_ts > 0);
        let src: Source = get_typed(&*state.store, "sources", session.source_id)
            .await.unwrap();
        assert_eq!(src.status, "online");
        assert_eq!(src.error_code, None);
        assert_ne!(src.last_heartbeat_at.as_deref(),
            Some("2020-01-01T00:00:00Z"));
        // destroyed / unknown sessions are not resurrected
        assert!(!touch_heartbeat(&state, new_id()).await);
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
/// dialog sync and live client registration for authorized conversations.
#[cfg(feature = "telegram-mtproto")]
pub mod mtproto {
    use grammers_client::{Client, Config, InitParams};
    use grammers_client::session::Session;

    pub struct MtprotoConfig {
        pub api_id: i32,
        pub api_hash: String,
        pub session_path: String,
        /// socks5 proxy URL (with credentials) or None for direct.
        /// grammers-client `proxy` feature; http/https proxies are
        /// rejected before this point (PROXY_SCHEME_UNSUPPORTED).
        pub proxy_url: Option<String>,
    }

    /// grammers defaults to NoReconnect: a pending-login client sits
    /// idle while the user reads the code, nobody steps it, no ping is
    /// sent, and the DC/proxy drops the TCP connection (~75s
    /// PingDelayDisconnect). sign_in then fails with a bare network
    /// error. FixedReconnect makes the sender re-dial (via the same
    /// proxy, same auth key/DC) on the first Io error and retransmit
    /// the queued request, which is exactly the sign_in retry needed.
    static RECONNECT: grammers_mtsender::FixedReconnect =
        grammers_mtsender::FixedReconnect {
            attempts: 10,
            delay: std::time::Duration::from_secs(2),
        };

    pub async fn connect(cfg: &MtprotoConfig) -> Result<Client, String> {
        let session = Session::load_file_or_create(&cfg.session_path)
            .map_err(|e| e.to_string())?;
        let client = Client::connect(Config {
            session,
            api_id: cfg.api_id,
            api_hash: cfg.api_hash.clone(),
            params: InitParams {
                proxy_url: cfg.proxy_url.clone(),
                reconnection_policy: &RECONNECT,
                ..InitParams::default()
            },
        }).await.map_err(|e| describe_authorization_error(&e))?;
        Ok(client)
    }

    /// Strip credentials from any URL embedded in an error string
    /// (grammers' proxy dialer can echo the proxy URL). Codes,
    /// passwords and proxy credentials must never reach logs/API.
    pub fn redact(s: &str) -> String {
        let mut out = String::with_capacity(s.len());
        let mut rest = s;
        while let Some(pos) = rest.find("://") {
            let (head, tail) = rest.split_at(pos + 3);
            out.push_str(head);
            // authority ends at first / ? # or whitespace
            let end = tail.find(|c: char| c == '/' || c == '?' || c == '#'
                || c.is_whitespace()).unwrap_or(tail.len());
            let authority = &tail[..end];
            match authority.rfind('@') {
                Some(at) => {
                    out.push_str("***@");
                    out.push_str(&authority[at + 1..]);
                }
                None => out.push_str(authority),
            }
            rest = &tail[end..];
        }
        out.push_str(rest);
        out
    }

    /// Detailed, sanitized classification of an InvocationError:
    /// variant name + underlying detail, instead of a bare "network".
    pub fn describe_invocation_error(
        e: &grammers_client::InvocationError) -> String {
        use grammers_client::InvocationError;
        use grammers_mtsender::ReadError;
        let raw = match e {
            InvocationError::Rpc(rpc) => format!(
                "Rpc(code={}, name={}{})", rpc.code, rpc.name,
                rpc.value.map(|v| format!(", value={}", v))
                    .unwrap_or_default()),
            InvocationError::Dropped =>
                "Dropped(request cancelled/dropped, connection lost)".into(),
            InvocationError::Read(ReadError::Io(io)) => format!(
                "Read(Io(kind={:?}, error={}))", io.kind(), io),
            InvocationError::Read(ReadError::Transport(t)) => format!(
                "Read(Transport({}))", t),
            InvocationError::Read(ReadError::Deserialize(d)) => format!(
                "Read(Deserialize({}))", d),
        };
        redact(&raw)
    }

    pub fn describe_authorization_error(
        e: &grammers_mtsender::AuthorizationError) -> String {
        use grammers_mtsender::AuthorizationError;
        match e {
            AuthorizationError::Invoke(inv) => format!(
                "Invoke({})", describe_invocation_error(inv)),
            AuthorizationError::Gen(g) => redact(&format!("Gen({})", g)),
        }
    }

    /// Network-class errors worth one reconnect+retry: connection
    /// dropped/reset/timed out at IO or transport level. RPC errors
    /// (invalid code, flood, migrate) and deserialize errors are not.
    pub fn is_network_error(e: &grammers_client::InvocationError) -> bool {
        use grammers_client::InvocationError;
        use grammers_mtsender::ReadError;
        matches!(e, InvocationError::Dropped
            | InvocationError::Read(ReadError::Io(_))
            | InvocationError::Read(ReadError::Transport(_)))
    }

    /// RPC error name (e.g. SRP_ID_INVALID), if this is an RPC error.
    pub fn rpc_name(e: &grammers_client::InvocationError) -> Option<String> {
        if let grammers_client::InvocationError::Rpc(rpc) = e {
            return Some(rpc.name.clone());
        }
        None
    }

    /// auth.checkPassword answer that means the single-use srp_id
    /// went stale: only the explicit SRP_ID_INVALID justifies ONE
    /// fallback to freshly fetched account.getPassword parameters.
    /// PASSWORD_HASH_INVALID is NOT retried automatically — with
    /// the original sign_in token checked first, auto-retrying it
    /// fresh only burns auth attempts toward FLOOD_WAIT.
    pub fn srp_stale_retryable(rpc: Option<&str>) -> bool {
        matches!(rpc, Some("SRP_ID_INVALID"))
    }

    /// SRP answers after which the pending login is unredeemable and
    /// a fresh session/code is required.
    pub fn srp_login_expired(rpc: Option<&str>) -> bool {
        matches!(rpc, Some("SRP_ID_INVALID") | Some("SRP_PASSWORD_CHANGED"))
    }

    /// DC migration RPC (303 PHONE_MIGRATE_x / NETWORK_MIGRATE_x).
    /// request_login_code already migrates before issuing the code, so
    /// sign_in hitting this means the code was issued on another DC
    /// and cannot be redeemed here; a fresh session/code is required.
    pub fn dc_migrate_target(e: &grammers_client::InvocationError)
        -> Option<i32> {
        if let grammers_client::InvocationError::Rpc(rpc) = e {
            if rpc.code == 303 {
                return rpc.value.map(|v| v as i32);
            }
        }
        None
    }

    /// Request a login code (returns the opaque token to pass to sign_in).
    pub async fn request_login_code(client: &Client, phone: &str)
        -> Result<grammers_client::types::LoginToken,
                  grammers_mtsender::AuthorizationError>
    {
        client.request_login_code(phone).await
    }

    /// Seconds to wait when Telegram rate-limits login, if that is
    /// the error. FLOOD_WAIT carries the exact seconds in `value`.
    /// PHONE_PASSWORD_FLOOD / PHONE_NUMBER_FLOOD (auth.sendCode)
    /// carry no duration: official docs cap login attempts per
    /// phone number per day, returning FLOOD until the next day
    /// (core.telegram.org/api/auth), so default to a conservative
    /// 24h local wait instead of surfacing a bare TG_LOGIN_FAILED
    /// that invites an immediate retry.
    pub fn flood_wait_secs(e: &grammers_client::InvocationError) -> Option<i64> {
        if let grammers_client::InvocationError::Rpc(rpc) = e {
            match rpc.name.as_str() {
                "FLOOD_WAIT" =>
                    return Some(rpc.value.map(|v| v as i64).unwrap_or(60)),
                "PHONE_PASSWORD_FLOOD" | "PHONE_NUMBER_FLOOD" =>
                    return Some(rpc.value.map(|v| v as i64).unwrap_or(86_400)),
                _ => {}
            }
        }
        None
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
        -> Result<usize, String>
    {
        let mut created = 0;
        let mut dialogs = client.iter_dialogs();
        while let Some(dialog) = dialogs.next().await.map_err(|e| e.to_string())? {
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
                                 session: super::TgSession, owner: &str,
                                 session_path: std::path::PathBuf)
        -> Result<(), String>
    {
        use grammers_client::Update;
        super::acquire_lease(&state, session.id, owner)?;
        state.chat.dialogs.telegram.lock().unwrap().insert(session.id,client.clone());
        let result = async {
            let mut idle_ticks: u64 = 0;
            let mut last_touch = std::time::Instant::now();
            loop {
                let update = match tokio::time::timeout(
                    std::time::Duration::from_secs(30), client.next_update()).await
                {
                    Ok(u) => u.map_err(|e| e.to_string())?,
                    Err(_) => {
                        // idle tick: heartbeat lease + session AND source
                        // rows (health_check reads the source), persist
                        // MTProto state, stop if destroyed / reconnect asked
                        if state.tg_restart.lock().unwrap().remove(&session.id) {
                            return Ok(()); // caller reconnects with new proxy
                        }
                        super::heartbeat_lease(&state, session.id, owner)?;
                        idle_ticks += 1;
                        // Every ~5 min prove the connection is really alive
                        // (half-open sockets otherwise heartbeat forever):
                        // a failed/timed-out getState ends the loop and the
                        // caller reconnects with backoff.
                        if idle_ticks % 10 == 0 {
                            use grammers_client::grammers_tl_types as tl;
                            match tokio::time::timeout(
                                std::time::Duration::from_secs(20),
                                client.invoke(&tl::functions::updates::GetState {}),
                            ).await {
                                Ok(Ok(_)) => {}
                                Ok(Err(e)) => return Err(format!(
                                    "tg keepalive getState failed: {}",
                                    describe_invocation_error(&e))),
                                Err(_) => return Err(
                                    "tg keepalive getState timed out".into()),
                            }
                        }
                        // destroyed / row deleted: stop, and do NOT
                        // save_to_file below (that resurrected the
                        // deleted session file)
                        if !super::touch_heartbeat(&state, session.id).await {
                            return Ok(());
                        }
                        last_touch = std::time::Instant::now();
                        if client.session().save_to_file(&session_path).is_ok() {
                            super::restrict_file(&session_path);
                        }
                        continue;
                    }
                };
                idle_ticks = 0;
                // Any update proves liveness; refresh heartbeat at most
                // once a minute so busy groups don't hammer the store.
                if last_touch.elapsed() >= std::time::Duration::from_secs(60) {
                    if !super::touch_heartbeat(&state, session.id).await {
                        return Ok(());
                    }
                    last_touch = std::time::Instant::now();
                }
                if let Update::NewMessage(message) = update {
                    let chat = message.chat();
                    let sender = message.sender();
                    use grammers_client::types::Media;
                    if message.raw.noforwards || message.raw.ttl_period.is_some(){continue;}
                    let photo=match message.media(){
                        Some(Media::Photo(p)) if p.ttl_seconds().is_none()=>Some(Media::Photo(p)),
                        Some(Media::Document(d)) if d.raw.ttl_seconds.is_none() && d.mime_type().is_some_and(|m|m.starts_with("image/"))=>Some(Media::Document(d)),
                        _=>None
                    }.map(|m|crate::webchat::dialog::Photo::Telegram(client.clone(),m));
                    super::handle_message(&state, &session, super::TgInbound {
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
                    },photo,message.mentioned(),message.reply_to_message_id().map(|id|id.to_string())).await;
                }
                // all other update kinds (edits, deletes, callbacks) ignored:
                // no history backfill, no read-state changes, no writes
            }
        }.await;
        state.chat.dialogs.telegram.lock().unwrap().remove(&session.id);
        super::release_lease(&state, session.id);
        result
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use grammers_client::InvocationError;
        use grammers_mtsender::{ReadError, RpcError};

        fn rpc(code: i32, name: &str, value: Option<u32>) -> InvocationError {
            InvocationError::Rpc(RpcError {
                code, name: name.into(), value, caused_by: None })
        }


        /// SRP calculation locked against a vector cross-validated
        /// with an independent Python implementation of the official
        /// protocol (core.telegram.org/api/srp): PH1/PH2, k=H(p|g),
        /// u=H(g_a|g_b), t=g_b-k*v, s=t^(a+u*x), M1 formula. The
        /// Python implementation reproduced these exact M1/g_a
        /// bytes, and a client/server roundtrip simulation verified
        /// M1 acceptance for the right password and rejection for a
        /// wrong one. If this test passes, PASSWORD_HASH_INVALID
        /// means Telegram really rejected the password bytes sent.
        #[test]
        fn srp_vector_cross_validated() {
            let salt1: Vec<u8> = vec![95,72,60,56,189,9,134,231,205,201,90,225,56,239,79,73,185,81,193,248,28,113,63,236,222,243,175,105,44,236,75,71,22,172,155,119,10,25,94,190];
            let salt2: Vec<u8> = vec![182,22,252,107,190,223,81,17,25,197,237,52,98,149,39,241];
            let p: Vec<u8> = vec![199,28,174,185,198,177,201,4,142,108,82,47,112,241,63,115,152,13,64,35,142,62,33,193,73,52,208,55,86,61,147,15,72,25,138,10,167,193,64,88,34,148,147,210,37,48,244,219,250,51,111,110,10,201,37,19,149,67,174,212,76,206,124,55,32,253,81,246,148,88,112,90,198,140,212,254,107,107,19,171,220,151,70,81,41,105,50,132,84,241,143,175,140,89,95,100,36,119,254,150,187,42,148,29,91,205,29,74,200,204,73,136,7,8,250,155,55,142,60,79,58,144,96,190,230,124,249,164,164,166,149,129,16,81,144,126,22,39,83,181,107,15,107,65,13,186,116,216,168,75,42,20,179,20,78,14,241,40,71,84,253,23,237,149,13,89,101,180,185,221,70,88,45,177,23,141,22,156,107,196,101,176,214,255,156,163,146,143,239,91,154,228,228,24,252,21,232,62,190,160,248,127,169,255,94,237,112,5,13,237,40,73,244,123,249,89,217,86,133,12,233,41,133,31,13,129,21,246,53,177,5,238,46,78,21,208,75,36,84,191,111,79,173,240,52,177,4,3,17,156,216,227,185,47,204,91];
            let g_b: Vec<u8> = vec![147,247,14,189,80,246,66,106,202,37,104,118,149,153,249,31,36,208,18,132,204,81,164,73,230,45,204,21,39,223,229,1,38,178,170,68,35,142,79,178,51,20,25,237,74,235,241,160,174,21,224,58,189,24,191,197,44,166,186,236,86,76,19,181,161,210,227,87,121,152,151,117,123,183,54,253,194,206,177,181,106,172,241,154,179,84,141,109,146,42,82,47,11,81,244,1,36,195,188,153,54,175,243,225,220,251,234,57,172,154,210,173,220,106,240,173,48,120,50,120,187,184,76,171,14,216,70,75,15,254,178,176,201,58,57,165,217,125,186,1,5,103,44,165,71,83,115,216,210,62,84,166,172,155,237,149,25,232,190,244,240,7,25,245,173,86,21,27,229,83,118,72,223,47,142,62,114,101,203,87,251,148,160,84,206,42,130,184,204,102,74,208,96,224,214,198,223,24,121,52,84,64,235,151,127,160,242,211,111,49,162,83,216,145,119,50,241,51,212,0,51,163,75,97,82,150,155,96,13,89,205,171,254,162,171,35,147,173,101,158,86,214,110,19,96,91,31,97,228,142,60,214,92,15,88,172];
            let a: Vec<u8> = vec![191,49,87,79,52,252,225,229,56,145,197,155,127,98,70,138,12,166,130,218,133,133,223,141,224,161,136,115,53,151,85,251,177,129,136,120,169,238,145,155,177,233,77,32,197,240,96,126,2,163,49,118,25,155,243,34,2,86,201,234,26,105,243,149,165,21,210,5,57,216,140,218,117,10,82,82,251,134,79,87,63,43,3,47,59,70,125,8,179,79,217,200,157,28,93,6,39,142,17,62,81,212,232,147,193,192,39,69,90,244,101,63,9,102,7,164,21,109,148,251,142,29,199,206,229,191,227,40,80,152,47,148,26,228,65,78,131,191,34,223,86,39,11,67,183,204,196,76,38,212,8,134,70,77,168,227,68,168,84,7,149,184,246,155,143,80,133,82,167,35,205,105,49,225,214,146,4,232,233,220,5,111,10,42,16,160,215,149,30,53,95,62,222,245,165,225,138,144,145,41,90,81,235,157,177,11,139,13,48,72,156,141,41,188,12,216,110,151,120,31,94,48,197,182,191,231,202,244,170,232,27,40,46,101,58,196,138,161,168,253,231,137,114,43,192,79,67,32,205,159,134,132,159,224,92,164];
            let password: Vec<u8> = vec![50,51,52,53,54,55];
            let expected_m1: Vec<u8> = vec![77,122,244,18,197,162,231,177,84,103,55,107,209,24,184,83,96,78,104,123,49,245,28,73,128,196,215,193,135,102,19,227];
            let expected_g_a: Vec<u8> = vec![15,161,43,198,85,177,24,122,40,41,106,105,174,86,93,104,39,130,224,206,176,90,8,156,12,65,193,220,233,131,220,127,74,83,67,78,167,142,6,93,158,28,182,14,66,123,68,104,164,120,6,9,254,186,47,85,101,78,226,239,224,174,183,46,218,253,226,101,46,38,237,91,77,75,170,217,210,163,129,128,106,246,52,22,191,98,99,223,69,164,61,133,190,84,1,188,34,62,191,172,9,66,28,173,221,126,38,11,214,184,101,66,19,60,4,141,108,213,75,56,216,226,204,223,107,85,14,135,91,19,83,164,172,254,50,146,255,181,106,15,88,178,163,144,39,201,191,221,145,253,76,83,29,35,199,125,110,143,125,88,62,174,234,49,109,237,222,214,153,53,41,108,231,234,52,233,190,110,242,251,216,41,234,196,201,189,100,109,193,86,62,71,247,123,145,67,28,160,2,207,121,252,20,157,150,130,114,131,92,21,202,28,107,44,94,3,113,42,46,27,93,82,245,228,250,161,193,108,177,119,250,253,150,166,170,91,75,63,76,100,153,21,100,75,99,133,92,251,56,86,31,241,127,237,251,138];
            let (m1, g_a) = grammers_crypto::two_factor_auth::calculate_2fa(
                &salt1, &salt2, &p, &3, g_b, a, password);
            assert_eq!(expected_m1, m1.to_vec());
            assert_eq!(expected_g_a, g_a.to_vec());
        }

        #[test]
        fn flood_wait_secs_covers_phone_floods() {
            assert_eq!(flood_wait_secs(&rpc(420, "FLOOD_WAIT", Some(1521))),
                Some(1521));
            // No duration in the RPC: conservative next-day default.
            assert_eq!(flood_wait_secs(&rpc(406, "PHONE_PASSWORD_FLOOD", None)),
                Some(86_400));
            assert_eq!(flood_wait_secs(&rpc(400, "PHONE_NUMBER_FLOOD", None)),
                Some(86_400));
            assert_eq!(flood_wait_secs(&rpc(400, "PASSWORD_HASH_INVALID", None)),
                None);
        }

        /// Our own auth.checkPassword request construction:
        /// InputCheckPasswordSRP carries srp_id verbatim, a = g_a
        /// (256 bytes), m1 (32 bytes), both exactly the
        /// calculate_2fa outputs for the given exponent — so a
        /// PASSWORD_HASH_INVALID on path=own_rpc with these
        /// fingerprints in the log isolates the rejection to the
        /// password bytes / SRP parameters, not field construction.
        #[test]
        fn build_check_password_request_fields() {
            use grammers_client::grammers_tl_types as tl;
            let salt1 = vec![1u8; 40];
            let salt2 = vec![2u8; 16];
            let p = vec![3u8; 256];
            let srp_b = vec![4u8; 256];
            let a = vec![5u8; 256];
            let info = tl::types::account::Password {
                has_recovery: false,
                has_secure_values: false,
                has_password: true,
                current_algo: Some(tl::enums::PasswordKdfAlgo::Sha256Sha256Pbkdf2Hmacsha512iter100000Sha256ModPow(
                    tl::types::PasswordKdfAlgoSha256Sha256Pbkdf2Hmacsha512iter100000Sha256ModPow {
                        salt1: salt1.clone(), salt2: salt2.clone(),
                        g: 3, p: p.clone() })),
                srp_b: Some(srp_b.clone()),
                srp_id: Some(424242),
                hint: Some("tg".into()),
                email_unconfirmed_pattern: None,
                new_algo: tl::enums::PasswordKdfAlgo::Unknown,
                new_secure_algo: tl::enums::SecurePasswordKdfAlgo::Unknown,
                secure_random: vec![9u8; 256],
                pending_reset_date: None,
                login_email_pattern: None,
            };
            let (req, diag) = super::super::build_check_password_request(
                &info, "1234567890123", a.clone()).unwrap();
            let (expected_m1, expected_g_a) =
                grammers_crypto::two_factor_auth::calculate_2fa(
                    &salt1, &salt2, &p, &3, srp_b, a,
                    b"1234567890123".to_vec());
            match req.password {
                tl::enums::InputCheckPasswordSrp::Srp(srp) => {
                    assert_eq!(srp.srp_id, 424242);
                    assert_eq!(srp.a, expected_g_a.to_vec());
                    assert_eq!(srp.m1, expected_m1.to_vec());
                    assert_eq!(srp.a.len(), 256);
                    assert_eq!(srp.m1.len(), 32);
                }
                _ => panic!("expected InputCheckPasswordSrp::Srp"),
            }
            assert!(diag.contains("m1_fp=") && diag.contains("g_a_fp="),
                "{}", diag);
            assert!(diag.contains("req=auth.checkPassword#d18b4d16"),
                "{}", diag);
            // Missing SRP parameters are a construction-stage error,
            // distinguishable from a Telegram rejection.
            let mut broken = info.clone();
            broken.srp_id = None;
            assert_eq!(super::super::build_check_password_request(
                &broken, "x", vec![5u8; 256]).unwrap_err(),
                "param_error=missing_srp_id");
        }

        #[test]
        fn describe_variants_with_detail() {
            let d = describe_invocation_error(&rpc(400, "PHONE_CODE_INVALID", None));
            assert!(d.contains("Rpc") && d.contains("PHONE_CODE_INVALID"), "{}", d);
            let d = describe_invocation_error(&InvocationError::Dropped);
            assert!(d.starts_with("Dropped"), "{}", d);
            let io = InvocationError::Read(ReadError::Io(
                std::io::Error::new(std::io::ErrorKind::ConnectionReset,
                    "read 0 bytes")));
            let d = describe_invocation_error(&io);
            assert!(d.contains("Read(Io") && d.contains("ConnectionReset")
                && d.contains("read 0 bytes"), "{}", d);
        }

        #[test]
        fn network_classification() {
            assert!(is_network_error(&InvocationError::Dropped));
            assert!(is_network_error(&InvocationError::Read(ReadError::Io(
                std::io::Error::new(std::io::ErrorKind::TimedOut, "t")))));
            assert!(!is_network_error(&rpc(400, "PHONE_CODE_INVALID", None)));
            assert!(!is_network_error(&rpc(420, "FLOOD_WAIT", Some(31))));
        }

        #[test]
        fn dc_migrate_detection() {
            assert_eq!(dc_migrate_target(&rpc(303, "PHONE_MIGRATE", Some(5))),
                Some(5));
            assert_eq!(dc_migrate_target(&rpc(303, "NETWORK_MIGRATE", Some(4))),
                Some(4));
            assert_eq!(dc_migrate_target(&rpc(400, "PHONE_CODE_INVALID", None)),
                None);
            assert_eq!(dc_migrate_target(&InvocationError::Dropped), None);
        }

        #[test]
        fn srp_error_classification() {
            // explicit stale srp_id: one fresh fallback justified;
            // PASSWORD_HASH_INVALID must not auto-retry fresh
            assert!(!srp_stale_retryable(Some("PASSWORD_HASH_INVALID")));
            assert!(srp_stale_retryable(Some("SRP_ID_INVALID")));
            assert!(!srp_stale_retryable(Some("SRP_PASSWORD_CHANGED")));
            assert!(!srp_stale_retryable(Some("FLOOD_WAIT")));
            assert!(!srp_stale_retryable(None));
            // unredeemable pending login: fresh session/code required
            assert!(srp_login_expired(Some("SRP_ID_INVALID")));
            assert!(srp_login_expired(Some("SRP_PASSWORD_CHANGED")));
            assert!(!srp_login_expired(Some("PASSWORD_HASH_INVALID")));
            assert_eq!(rpc_name(&rpc(400, "SRP_ID_INVALID", None)).as_deref(),
                Some("SRP_ID_INVALID"));
            assert_eq!(rpc_name(&InvocationError::Dropped), None);
        }

        #[test]
        fn redact_strips_url_credentials() {
            let s = redact("proxy host is missing from url: \
                socks5://user:s3cret@xray:1080/path and https://example.com/a");
            assert!(!s.contains("s3cret") && !s.contains("user:"), "{}", s);
            assert!(s.contains("***@xray:1080"), "{}", s);
            assert!(s.contains("https://example.com/a"), "{}", s);
            assert_eq!(redact("plain error, no url"), "plain error, no url");
        }
    }
}
