//! Discord / Reddit / manual submit / ERP integration / system / static SPA.

use crate::auth::{issue_token, Auth};
use crate::error::*;
use crate::models::*;
use crate::pipeline;
use crate::proxy::{self, ProxyInput};
use crate::routes::{create_tenant_with_owner, ent_view, source_view, tenant_view, user_view};
use crate::store::*;
use crate::util::*;
use crate::AppState;
use axum::{body::Bytes, extract::{Path, State}, http::{HeaderMap, StatusCode, Uri},
           response::{IntoResponse, Response}, Json};
use serde::Deserialize;
use serde_json::{json, Value};
use uuid::Uuid;

// ---------------- Discord ----------------
#[derive(Deserialize, Default)]
pub struct DiscordConnectReq {
    pub bot_token: Option<String>, pub guild_id: Option<String>,
    #[serde(default)] pub proxy: Option<ProxyInput>,
}
pub async fn discord_connect(State(state): State<AppState>, Auth(c): Auth,
    Json(req): Json<DiscordConnectReq>) -> ApiResult<Json<Value>> {
    let proxy_cfg = proxy::validate(req.proxy.as_ref(), "discord")?;
    // bot_token is NOT persisted in plaintext here (production: encrypted
    // vault); we only record that one was provided. Mock verification.
    let source = Source { id: new_id(), tenant_id: c.tid, kind: "discord".into(), tier: 1,
        name: format!("Discord {}", req.guild_id.clone().unwrap_or_else(|| "guild".into())),
        status: "online".into(), authorized_by: Some(c.sub),
        authorized_at: Some(now_rfc3339()), risk_ack_version: None,
        last_heartbeat_at: Some(now_rfc3339()), last_message_at: None, error_code: None,
        config: proxy::config_with_proxy(
            json!({"guild_id": req.guild_id, "has_bot_token": req.bot_token.is_some(),
                   "mock_verified": true}),
            proxy_cfg.as_ref(), &state.config.jwt_secret),
        created_at: now_rfc3339() };
    put_typed(&*state.store, "sources", source.id, c.tid, &source).await;
    pipeline::audit(&state, c.tid, Some(c.sub), "source.authorized",
        json!({"source_id": source.id, "kind": "discord", "tier": 1,
               "proxy": proxy::view(&source.config)})).await;
    Ok(Json(source_view(&source)))
}

/// Discord interactions webhook skeleton. Production must verify the
/// Ed25519 signature (X-Signature-Ed25519 / timestamp) with the app public
/// key before trusting payloads; placeholder here.
pub async fn discord_webhook(Json(body): Json<Value>) -> Json<Value> {
    if body["type"].as_i64() == Some(1) {
        return Json(json!({"type": 1})); // PING -> PONG
    }
    Json(json!({"ok": true}))
}

// ---------------- Reddit ----------------
#[derive(Deserialize)]
pub struct RedditConnectReq {
    pub subreddit: String,
    #[serde(default)] pub proxy: Option<ProxyInput>,
}
pub async fn reddit_connect(State(state): State<AppState>, Auth(c): Auth,
    Json(req): Json<RedditConnectReq>) -> ApiResult<Json<Value>> {
    let proxy_cfg = proxy::validate(req.proxy.as_ref(), "reddit")?;
    let sub = req.subreddit.trim_start_matches("r/").to_string();
    let source = Source { id: new_id(), tenant_id: c.tid, kind: "reddit".into(), tier: 1,
        name: format!("r/{}", sub), status: "online".into(), authorized_by: Some(c.sub),
        authorized_at: Some(now_rfc3339()), risk_ack_version: None,
        last_heartbeat_at: Some(now_rfc3339()), last_message_at: None, error_code: None,
        config: proxy::config_with_proxy(json!({"subreddit": sub}),
            proxy_cfg.as_ref(), &state.config.jwt_secret),
        created_at: now_rfc3339() };
    put_typed(&*state.store, "sources", source.id, c.tid, &source).await;
    // explicitly authorized subreddit -> community enabled
    let cm = Community { id: new_id(), tenant_id: c.tid, source_id: source.id,
        platform: "reddit".into(), external_id: sub.clone(), name: format!("r/{}", sub),
        enabled: true, kind: "group".into(), created_at: now_rfc3339() };
    put_typed(&*state.store, "communities", cm.id, c.tid, &cm).await;
    pipeline::audit(&state, c.tid, Some(c.sub), "source.authorized",
        json!({"source_id": source.id, "kind": "reddit", "tier": 1,
               "proxy": proxy::view(&source.config)})).await;
    Ok(Json(source_view(&source)))
}

/// HTTP client for a Discord/Reddit source honouring its stored proxy.
/// Discord/Reddit are skeleton/mock today (no real API calls yet); when
/// the real clients land they MUST build their client through here so
/// the per-account proxy actually applies. NOTE: not yet exercised
/// against the real Discord/Reddit APIs.
pub fn http_client_for_source(state: &AppState, source: &Source)
    -> Result<reqwest::Client, String>
{
    let proxy_cfg = proxy::from_config(&source.config, &state.config.jwt_secret)?;
    proxy::reqwest_client(proxy_cfg.as_ref(), std::time::Duration::from_secs(15))
}

pub async fn reddit_poll_now(State(state): State<AppState>, Auth(c): Auth) -> Json<Value> {
    let sources: Vec<Source> = list_typed(&*state.store, "sources", Some(c.tid)).await;
    let source = sources.iter().find(|s| s.kind == "reddit").cloned();
    let (source_id, subreddit) = match &source {
        Some(s) => (Some(s.id), s.config["subreddit"].as_str().unwrap_or("crossborder").to_string()),
        None => (None, "crossborder".to_string()),
    };
    // No Reddit credentials configured -> mock posts (labelled mock).
    // Production: OAuth app-only listing fetch for authorized subreddits,
    // via http_client_for_source (per-account proxy). Build it here so a
    // broken stored proxy surfaces in logs instead of at first real poll.
    if let Some(src) = &source {
        if let Err(e) = http_client_for_source(&state, src) {
            eprintln!("reddit proxy client build failed source={} err={}", src.id, e);
        }
    }
    let bucket = now_ts() / 60;
    let posts = [
        ("seller_amy", "Looking for a reliable warehouse for TikTok Shop, how much per order?"),
        ("vendor_bob", "We offer warehouse services, contact us for best price, dm me"),
        ("lurker", "今天天气不错，分享一下我的店铺日常"),
    ];
    let before: Vec<Lead> = list_typed(&*state.store, "leads", Some(c.tid)).await;
    for (i, (author, text)) in posts.iter().enumerate() {
        let msg = InboundMessage { tenant_id: c.tid, source_id, platform: "reddit".into(),
            community_external_id: subreddit.clone(),
            community_name: format!("r/{} (mock)", subreddit),
            author_external_id: author.to_string(), author_name: author.to_string(),
            text: text.to_string(), occurred_at: now_ts(),
            external_msg_id: format!("mock-{}-{}", bucket, i), preauthorized: true };
        pipeline::ingest(&state, msg).await;
    }
    pipeline::process_pending(&state).await;
    let after: Vec<Lead> = list_typed(&*state.store, "leads", Some(c.tid)).await;
    Json(json!({"fetched": posts.len(), "leads_created": after.len() - before.len(),
        "mock": true}))
}

// ---------------- manual submit ----------------
#[derive(Deserialize)]
pub struct ManualSubmitReq {
    pub text: String, pub source_label: Option<String>, pub author_label: Option<String>,
}
pub async fn manual_submit(State(state): State<AppState>, Auth(c): Auth,
    Json(req): Json<ManualSubmitReq>) -> ApiResult<Json<Value>> {
    if req.text.trim().is_empty() {
        return Err(bad_request("EMPTY_TEXT", "text required"));
    }
    let sources: Vec<Source> = list_typed(&*state.store, "sources", Some(c.tid)).await;
    let source_id = match sources.iter().find(|s| s.kind == "manual") {
        Some(s) => s.id,
        None => {
            let s = Source { id: new_id(), tenant_id: c.tid, kind: "manual".into(), tier: 1,
                name: "手动提交".into(), status: "online".into(), authorized_by: Some(c.sub),
                authorized_at: Some(now_rfc3339()), risk_ack_version: None,
                last_heartbeat_at: Some(now_rfc3339()), last_message_at: None,
                error_code: None, config: json!({}), created_at: now_rfc3339() };
            put_typed(&*state.store, "sources", s.id, c.tid, &s).await;
            s.id
        }
    };
    // Manual submissions bypass prescreen gating semantics? No: they go
    // through the same pipeline, but if prescreen misses we still score the
    // text directly so the user gets a verdict (explicit submission =
    // authorized, single message; it is not bulk collection).
    let msg = InboundMessage { tenant_id: c.tid, source_id: Some(source_id),
        platform: "manual".into(),
        community_external_id: req.source_label.clone().unwrap_or_else(|| "manual".into()),
        community_name: req.source_label.clone().unwrap_or_else(|| "手动提交".into()),
        author_external_id: req.author_label.clone().unwrap_or_else(|| "manual".into()),
        author_name: req.author_label.unwrap_or_else(|| "手动提交".into()),
        text: req.text.clone(), occurred_at: now_ts(),
        external_msg_id: format!("manual-{}", Uuid::new_v4().simple()),
        preauthorized: true };
    let outcome = pipeline::ingest(&state, msg).await;
    if let Some(job_id) = outcome.job_id {
        pipeline::process_pending(&state).await;
        if let Some(job) = get_typed::<Job>(&*state.store, "jobs", job_id).await {
            if let Some(result) = job.result {
                return Ok(Json(json!({"lead_id": result["lead_id"],
                    "score": result["score"], "is_lead": result["is_lead"],
                    "reason": result["reason"], "degraded": result["degraded"]})));
            }
        }
    }
    // prescreen miss / duplicate: direct rule score for feedback, no lead
    let hit = pipeline::prescreen(&state, c.tid, &req.text).await;
    let scored = pipeline::rule_score(&req.text, &hit);
    Ok(Json(json!({"lead_id": null, "score": scored.score,
        "is_lead": false, "reason": format!("{} ({})", scored.reason, outcome.reason),
        "degraded": true})))
}

// ---------------- ERP integration ----------------
fn verify_erp(state: &AppState, headers: &HeaderMap, body: &[u8]) -> ApiResult<()> {
    match &state.config.erp_shared_secret {
        Some(secret) => {
            let sig = headers.get("x-erp-signature").and_then(|v| v.to_str().ok()).unwrap_or("");
            if verify_hmac(secret, body, sig) { Ok(()) }
            else { Err(unauthorized("invalid ERP signature")) }
        }
        None if state.config.demo_mode => Ok(()), // demo: unsigned allowed, documented
        None => Err(err(StatusCode::SERVICE_UNAVAILABLE, "ERP_NOT_CONFIGURED",
            "ERP_SHARED_SECRET not configured")),
    }
}
fn parse_body(body: &Bytes) -> ApiResult<Value> {
    serde_json::from_slice(body).map_err(|_| bad_request("INVALID_JSON", "invalid json body"))
}

pub async fn erp_create_tenant(State(state): State<AppState>, headers: HeaderMap,
    body: Bytes) -> ApiResult<Json<Value>> {
    verify_erp(&state, &headers, &body)?;
    let req = parse_body(&body)?;
    let erp_tenant_id = req["erp_tenant_id"].as_str().unwrap_or("").to_string();
    if erp_tenant_id.is_empty() {
        return Err(bad_request("MISSING_FIELD", "erp_tenant_id required"));
    }
    let links: Vec<TenantLink> = list_typed(&*state.store, "tenant_links", None).await;
    if let Some(link) = links.iter().find(|l| l.erp_tenant_id == erp_tenant_id) {
        return Ok(Json(json!({"tenant_id": link.tenant_id, "linked": true})));
    }
    let name = req["name"].as_str().unwrap_or("ERP租户");
    let email = req["admin_email"].as_str().unwrap_or("admin@erp.local");
    let plan = req["plan"].as_str().unwrap_or("erp_addon");
    // random unusable password; ERP users enter via one-time ticket
    let (tenant, user) = create_tenant_with_owner(&state, name, email,
        &hash_password(&random_token()), plan).await;
    let link = TenantLink { id: new_id(), tenant_id: tenant.id,
        erp_tenant_id: erp_tenant_id.clone(), created_at: now_rfc3339() };
    put_typed(&*state.store, "tenant_links", link.id, tenant.id, &link).await;
    pipeline::audit(&state, tenant.id, Some(user.id), "erp.tenant_linked",
        json!({"erp_tenant_id": erp_tenant_id, "plan": plan})).await;
    Ok(Json(json!({"tenant_id": tenant.id, "linked": true})))
}

async fn find_link(state: &AppState, erp_tenant_id: &str) -> Option<TenantLink> {
    let links: Vec<TenantLink> = list_typed(&*state.store, "tenant_links", None).await;
    links.into_iter().find(|l| l.erp_tenant_id == erp_tenant_id)
}

pub async fn erp_ticket(State(state): State<AppState>, headers: HeaderMap,
    body: Bytes) -> ApiResult<Json<Value>> {
    verify_erp(&state, &headers, &body)?;
    let req = parse_body(&body)?;
    let link = find_link(&state, req["erp_tenant_id"].as_str().unwrap_or("")).await
        .ok_or_else(|| not_found("erp tenant link"))?;
    let email = req["email"].as_str().unwrap_or("").to_lowercase();
    let users: Vec<User> = list_typed(&*state.store, "users", Some(link.tenant_id)).await;
    let user = match users.iter().find(|u| u.email == email) {
        Some(u) => u.clone(),
        None => {
            // provision member on first ticket (seat limits enforced by ERP side)
            let u = User { id: new_id(), tenant_id: link.tenant_id,
                email: if email.is_empty() { "member@erp.local".into() } else { email },
                password_hash: hash_password(&random_token()), role: "member".into(),
                created_at: now_rfc3339() };
            put_typed(&*state.store, "users", u.id, link.tenant_id, &u).await;
            u
        }
    };
    let ticket = random_token();
    let rec = ErpTicket { id: new_id(), tenant_id: link.tenant_id, user_id: user.id,
        ticket_hash: sha256_hex(ticket.as_bytes()), expires_ts: now_ts() + 60,
        used: false, created_at: now_rfc3339() };
    put_typed(&*state.store, "erp_tickets", rec.id, link.tenant_id, &rec).await;
    pipeline::audit(&state, link.tenant_id, Some(user.id), "erp.ticket_issued",
        json!({"expires_in": 60})).await;
    Ok(Json(json!({"ticket": ticket, "expires_in": 60})))
}

#[derive(Deserialize)]
pub struct TicketExchangeReq { pub ticket: String }
pub async fn erp_ticket_exchange(State(state): State<AppState>,
    Json(req): Json<TicketExchangeReq>) -> ApiResult<Json<Value>> {
    let hash = sha256_hex(req.ticket.as_bytes());
    let tickets: Vec<ErpTicket> = list_typed(&*state.store, "erp_tickets", None).await;
    let mut rec = tickets.into_iter().find(|t| t.ticket_hash == hash)
        .ok_or_else(|| unauthorized("invalid ticket"))?;
    if rec.used || rec.expires_ts < now_ts() {
        return Err(unauthorized("ticket expired or already used"));
    }
    rec.used = true; // single use
    put_typed(&*state.store, "erp_tickets", rec.id, rec.tenant_id, &rec).await;
    let user: User = get_typed(&*state.store, "users", rec.user_id).await
        .ok_or_else(|| not_found("user"))?;
    let tenant: Tenant = get_typed(&*state.store, "tenants", rec.tenant_id).await
        .ok_or_else(|| not_found("tenant"))?;
    pipeline::audit(&state, rec.tenant_id, Some(user.id), "erp.ticket_exchanged",
        json!({})).await;
    Ok(Json(json!({"token": issue_token(&state.config.jwt_secret, user.id, tenant.id, &user.role),
        "user": user_view(&user), "tenant": tenant_view(&tenant)})))
}

pub async fn erp_entitlements(State(state): State<AppState>, headers: HeaderMap,
    body: Bytes) -> ApiResult<Json<Value>> {
    verify_erp(&state, &headers, &body)?;
    let req = parse_body(&body)?;
    let link = find_link(&state, req["erp_tenant_id"].as_str().unwrap_or("")).await
        .ok_or_else(|| not_found("erp tenant link"))?;
    let mut ent: Entitlements = get_typed(&*state.store, "entitlements", link.tenant_id).await
        .ok_or_else(|| not_found("entitlements"))?;
    if let Some(plan) = req["plan"].as_str() { ent.apply_plan(plan); }
    if let Some(status) = req["status"].as_str() { ent.status = status.into(); }
    put_typed(&*state.store, "entitlements", ent.id, link.tenant_id, &ent).await;
    pipeline::audit(&state, link.tenant_id, None, "erp.entitlements_updated",
        json!({"plan": ent.plan, "status": ent.status})).await;
    Ok(Json(ent_view(&ent)))
}

// ---------------- system / healthz / static ----------------
pub async fn healthz() -> Json<Value> { Json(json!({"ok": true})) }

pub async fn system_status(State(state): State<AppState>) -> Json<Value> {
    let tenants: Vec<Tenant> = list_typed(&*state.store, "tenants", None).await;
    let leads: Vec<Lead> = list_typed(&*state.store, "leads", None).await;
    let jobs: Vec<Job> = list_typed(&*state.store, "jobs", None).await;
    Json(json!({
        "version": env!("CARGO_PKG_VERSION"),
        "store": state.store.kind(),
        "demo_mode": state.config.demo_mode,
        "llm_configured": state.config.llm_configured(),
        "tg_configured": state.config.tg_configured(),
        "tg_real_mode": crate::telegram::real_mode(&state),
        "llm_degraded": !state.config.llm_configured(),
        "uptime_seconds": now_ts() - state.started_ts,
        "counts": {"tenants": tenants.len(), "leads": leads.len(),
            "jobs_pending": jobs.iter().filter(|j| j.status == "pending").count(),
            "jobs_dead": jobs.iter().filter(|j| j.status == "dead").count()},
        "pipeline_counters": {
            "private_dropped": state.pipeline.counter("qq_private_dropped"),
            "unlisted_dropped": state.pipeline.counter("qq_unlisted_dropped"),
            "no_match": state.pipeline.counter("no_match"),
            "duplicate": state.pipeline.counter("duplicate"),
            "suppressed": state.pipeline.counter("suppressed"),
        },
    }))
}

fn content_type(path: &str) -> &'static str {
    if path.ends_with(".html") { "text/html; charset=utf-8" }
    else if path.ends_with(".md") { "text/markdown; charset=utf-8" }
    else if path.ends_with(".txt") { "text/plain; charset=utf-8" }
    else if path.ends_with(".zip") { "application/zip" }
    else if path.ends_with(".js") { "text/javascript" }
    else if path.ends_with(".css") { "text/css" }
    else if path.ends_with(".json") { "application/json" }
    else if path.ends_with(".svg") { "image/svg+xml" }
    else if path.ends_with(".png") { "image/png" }
    else if path.ends_with(".ico") { "image/x-icon" }
    else if path.ends_with(".woff2") { "font/woff2" }
    else { "application/octet-stream" }
}

/// SPA static hosting with fallback; /api misses stay JSON 404.
pub async fn static_fallback(State(state): State<AppState>, uri: Uri) -> Response {
    let path = uri.path();
    if path.starts_with("/api/") || path.starts_with("/onebot/") || path.starts_with("/webhooks/") {
        return (StatusCode::NOT_FOUND,
            Json(json!({"error": {"code": "NOT_FOUND", "message": "route not found"}})))
            .into_response();
    }
    if let Some(dist) = &state.config.web_dist {
        let rel = match path {
            "/docs" | "/docs/" | "/docs/webchat" | "/docs/webchat/" => "docs/webchat/index.html",
            _ => path.trim_start_matches('/'),
        };
        // traversal guard
        if !rel.contains("..") && !rel.is_empty() {
            let file = dist.join(rel);
            if file.is_file() {
                if let Ok(bytes) = tokio::fs::read(&file).await {
                    return ([(axum::http::header::CONTENT_TYPE, content_type(rel))], bytes)
                        .into_response();
                }
            }
        }
        if rel.starts_with("docs/") || rel == "llms.txt" {
            return StatusCode::NOT_FOUND.into_response();
        }
        let index = dist.join("index.html");
        if let Ok(bytes) = tokio::fs::read(&index).await {
            return ([(axum::http::header::CONTENT_TYPE, "text/html; charset=utf-8")], bytes)
                .into_response();
        }
    }
    (StatusCode::OK, Json(json!({"ok": true, "service": "signal-inbox",
        "note": "web/dist not found; API available under /api"}))).into_response()
}

// keep Path import used by router-generated signatures in this module tree
#[allow(dead_code)]
fn _unused(_: Path<Uuid>) {}
