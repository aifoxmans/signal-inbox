//! Integration tests via axum Router + tower oneshot (no ports), plus one
//! real-port WebSocket test for the OneBot reverse-WS gateway.

use axum::{body::Body, http::{Request, StatusCode}, Router};
use serde_json::{json, Value};
use signal_inbox::{build_app, config::Config, AppState};
use tower::ServiceExt;

fn test_app() -> (Router, AppState) {
    let mut config = Config::default();
    config.demo_mode = true;
    config.spawn_background = false;
    config.alert_webhook_allowlist = vec!["127.0.0.1".into()];
    let state = AppState::memory(config);
    (build_app(state.clone()), state)
}

async fn call(app: &Router, method: &str, uri: &str, token: Option<&str>, body: Option<Value>)
    -> (StatusCode, Value)
{
    let mut builder = Request::builder().method(method).uri(uri)
        .header("content-type", "application/json");
    if let Some(t) = token {
        builder = builder.header("authorization", format!("Bearer {}", t));
    }
    let req = builder.body(Body::from(body.map(|b| b.to_string()).unwrap_or_default())).unwrap();
    let resp = app.clone().oneshot(req).await.unwrap();
    let status = resp.status();
    let bytes = axum::body::to_bytes(resp.into_body(), 1 << 20).await.unwrap();
    let value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    (status, value)
}

async fn register(app: &Router, email: &str) -> String {
    let (status, v) = call(app, "POST", "/api/auth/register", None,
        Some(json!({"tenant_name": "测试租户", "email": email, "password": "secret123"}))).await;
    assert_eq!(status, StatusCode::OK, "register: {}", v);
    v["token"].as_str().unwrap().to_string()
}

/// Full QQ mock flow: create -> mock-login -> enable group -> group message
/// becomes a lead; private + unlisted messages dropped; send action 403.
async fn qq_setup(app: &Router, token: &str) -> String {
    let (s, v) = call(app, "POST", "/api/qq/instances", Some(token), Some(json!({}))).await;
    assert_eq!(s, StatusCode::OK, "create qq: {}", v);
    assert!(v["onebot_token"].as_str().is_some());
    assert_eq!(v["state"], "awaiting_qr");
    assert!(v["qr_payload"].as_str().unwrap().contains("mock"));
    let id = v["id"].as_str().unwrap().to_string();
    let (s, v) = call(app, "POST", &format!("/api/qq/instances/{}/mock-login", id),
        Some(token), Some(json!({}))).await;
    assert_eq!(s, StatusCode::OK, "mock-login: {}", v);
    assert_eq!(v["state"], "online");
    let (s, resp) = call(app, "GET", &format!("/api/qq/instances/{}/groups", id),
        Some(token), None).await;
    assert_eq!(s, StatusCode::OK);
    // mock instance has no live WS: fast fallback to the seeded list,
    // reported as not synced (sync_timeout) instead of hanging.
    assert_eq!(resp["synced"], false, "{}", resp);
    assert_eq!(resp["sync_timeout"], true, "{}", resp);
    let groups = resp["groups"].as_array().unwrap();
    // 3 mock groups + 1 mock guild sub-channel, all default disabled
    assert_eq!(groups.len(), 4, "{}", resp);
    assert!(groups.iter().all(|g| g["enabled"] == false));
    assert_eq!(groups.iter().filter(|g| g["kind"] == "guild_channel").count(), 1);
    assert_eq!(resp["guild_synced"], false);
    assert!(resp["guild_note"].as_str().is_some(), "{}", resp);
    let groups: Vec<Value> = groups.iter().map(|g| json!({
        "external_id": g["external_id"], "name": g["name"],
        "enabled": g["external_id"] == "10001"})).collect();
    let (s, resp) = call(app, "PUT", &format!("/api/qq/instances/{}/groups", id),
        Some(token), Some(json!({"groups": groups}))).await;
    assert_eq!(s, StatusCode::OK);
    // save returns immediately without a sync wait
    assert_eq!(resp["synced"], false);
    assert_eq!(resp["sync_timeout"], false);
    assert_eq!(resp["groups"].as_array().unwrap().iter()
        .filter(|g| g["enabled"] == true).count(), 1);
    id
}

fn group_event(group: i64, user: i64, msg_id: i64, text: &str) -> Value {
    json!({"post_type": "message", "message_type": "group", "group_id": group,
        "user_id": user, "message_id": msg_id, "raw_message": text,
        "sender": {"nickname": "卖家小王", "card": ""}, "time": 1799999999})
}

#[tokio::test]
async fn qq_flow_lead_private_drop_and_action_forbidden() {
    let (app, state) = test_app();
    let token = register(&app, "a@test.com").await;
    let id = qq_setup(&app, &token).await;

    // send-class action hard-rejected + audited
    let (s, v) = call(&app, "POST", &format!("/api/qq/instances/{}/action", id),
        Some(&token), Some(json!({"action": "send_group_msg", "params": {}}))).await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    assert_eq!(v["error"]["code"], "ACTION_FORBIDDEN");
    let (s, v) = call(&app, "POST", &format!("/api/qq/instances/{}/action", id),
        Some(&token), Some(json!({"action": "get_group_list", "params": {}}))).await;
    assert_eq!(s, StatusCode::OK, "{}", v);
    let (_, audit) = call(&app, "GET", "/api/audit-logs", Some(&token), None).await;
    assert!(audit.as_array().unwrap().iter()
        .any(|l| l["action"] == "qq.action_forbidden"));

    // private message dropped
    let (s, v) = call(&app, "POST", &format!("/api/qq/instances/{}/mock-event", id),
        Some(&token), Some(json!({"event": {"post_type": "message",
            "message_type": "private", "user_id": 42, "message_id": 1,
            "raw_message": "求推荐海外仓多少钱", "sender": {"nickname": "x"},
            "time": 1799999999}}))).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(v["reason"], "private_dropped");

    // unlisted group (10002 not enabled) dropped
    let (_, v) = call(&app, "POST", &format!("/api/qq/instances/{}/mock-event", id),
        Some(&token), Some(json!({"event": group_event(10002, 42, 2, "求推荐海外仓多少钱？")}))).await;
    assert_eq!(v["reason"], "community_not_enabled");

    // non-matching message in enabled group: no lead, nothing persisted
    let (_, v) = call(&app, "POST", &format!("/api/qq/instances/{}/mock-event", id),
        Some(&token), Some(json!({"event": group_event(10001, 42, 3, "今天天气不错")}))).await;
    assert_eq!(v["reason"], "no_match");
    signal_inbox::pipeline::process_pending(&state).await;
    let (_, leads) = call(&app, "GET", "/api/leads", Some(&token), None).await;
    assert_eq!(leads["total"], 0);
    let seen = state.store.list("messages_seen", None).await;
    assert_eq!(seen.len(), 0, "non-match must not persist messages_seen");

    // matching group message -> lead (>=70 -> alert)
    let (_, v) = call(&app, "POST", &format!("/api/qq/instances/{}/mock-event", id),
        Some(&token), Some(json!({"event": group_event(10001, 42, 4,
            "求推荐靠谱的海外仓，多少钱？急着发货")}))).await;
    assert_eq!(v["reason"], "queued", "{}", v);
    signal_inbox::pipeline::process_pending(&state).await;
    let (_, leads) = call(&app, "GET", "/api/leads", Some(&token), None).await;
    assert_eq!(leads["total"], 1, "{}", leads);
    let lead = &leads["items"][0];
    assert!(lead["score"].as_i64().unwrap() >= 70);
    assert_eq!(lead["platform"], "qq");
    assert_eq!(lead["locate_card"]["group_id"], "10001");
    assert_eq!(lead["scoring_degraded"], true); // no LLM key -> rule scoring
    let (_, alerts) = call(&app, "GET", "/api/alerts", Some(&token), None).await;
    assert!(alerts.as_array().unwrap().iter().any(|a| a["kind"] == "high_score"));

    // duplicate message (same message_id) deduped
    let (_, v) = call(&app, "POST", &format!("/api/qq/instances/{}/mock-event", id),
        Some(&token), Some(json!({"event": group_event(10001, 42, 4,
            "求推荐靠谱的海外仓，多少钱？急着发货")}))).await;
    assert_eq!(v["reason"], "duplicate");
    signal_inbox::pipeline::process_pending(&state).await;
    let (_, leads) = call(&app, "GET", "/api/leads", Some(&token), None).await;
    assert_eq!(leads["total"], 1);
}

#[tokio::test]
async fn cross_tenant_isolation() {
    let (app, state) = test_app();
    let token_a = register(&app, "a2@test.com").await;
    let token_b = register(&app, "b2@test.com").await;
    let (_, v) = call(&app, "POST", "/api/manual/submit", Some(&token_a),
        Some(json!({"text": "求推荐靠谱的海外仓，多少钱？急"}))).await;
    assert_eq!(v["is_lead"], true, "{}", v);
    let lead_id = v["lead_id"].as_str().unwrap().to_string();
    let _ = state;
    // B sees no leads and cannot fetch A's lead
    let (_, leads_b) = call(&app, "GET", "/api/leads", Some(&token_b), None).await;
    assert_eq!(leads_b["total"], 0);
    let (s, _) = call(&app, "GET", &format!("/api/leads/{}", lead_id), Some(&token_b), None).await;
    assert_eq!(s, StatusCode::NOT_FOUND);
    let (s, _) = call(&app, "POST", &format!("/api/leads/{}/status", lead_id),
        Some(&token_b), Some(json!({"status": "replied"}))).await;
    assert_eq!(s, StatusCode::NOT_FOUND);
    // unauthenticated rejected
    let (s, _) = call(&app, "GET", "/api/leads", None, None).await;
    assert_eq!(s, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn lead_lifecycle_and_feedback_and_draft() {
    let (app, _state) = test_app();
    let token = register(&app, "c@test.com").await;
    let (_, v) = call(&app, "POST", "/api/manual/submit", Some(&token),
        Some(json!({"text": "有没有好用的ERP推荐一下，想找靠谱的"}))).await;
    assert_eq!(v["is_lead"], true, "{}", v);
    let id = v["lead_id"].as_str().unwrap().to_string();
    // illegal: won -> new (first jump to won is legal forward)
    let (s, _) = call(&app, "POST", &format!("/api/leads/{}/status", id),
        Some(&token), Some(json!({"status": "won", "deal_amount_cny": 5000}))).await;
    assert_eq!(s, StatusCode::OK);
    let (s, v) = call(&app, "POST", &format!("/api/leads/{}/status", id),
        Some(&token), Some(json!({"status": "new"}))).await;
    assert_eq!(s, StatusCode::CONFLICT);
    assert_eq!(v["error"]["code"], "ILLEGAL_TRANSITION");
    let (s, v) = call(&app, "POST", &format!("/api/leads/{}/feedback", id),
        Some(&token), Some(json!({"feedback": "is_customer"}))).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(v["feedback"], "is_customer");
    let (s, v) = call(&app, "POST", &format!("/api/leads/{}/draft", id),
        Some(&token), Some(json!({}))).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(v["degraded"], true);
    assert!(!v["group_reply"].as_str().unwrap().is_empty());
    let (s, v) = call(&app, "POST", &format!("/api/leads/{}/push-erp", id),
        Some(&token), Some(json!({}))).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(v["stub"], true);
    let (_, roi) = call(&app, "GET", "/api/stats/roi?days=30", Some(&token), None).await;
    assert_eq!(roi["funnel"]["won"], 1);
    assert_eq!(roi["deal_amount_cny"], 5000.0);
}

#[tokio::test]
async fn tier2_risk_ack_and_telegram_flow() {
    let (app, _state) = test_app();
    let token = register(&app, "d@test.com").await;
    let (s, v) = call(&app, "POST", "/api/sources", Some(&token),
        Some(json!({"kind": "telegram", "name": "tg", "risk_ack": false}))).await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
    assert_eq!(v["error"]["code"], "RISK_ACK_REQUIRED");

    let (s, v) = call(&app, "POST", "/api/telegram/sessions", Some(&token),
        Some(json!({"phone": "+8613800000000", "risk_ack": true}))).await;
    assert_eq!(s, StatusCode::OK, "{}", v);
    let id = v["id"].as_str().unwrap().to_string();
    // duplicate session for same phone -> lease conflict
    let (s, v) = call(&app, "POST", "/api/telegram/sessions", Some(&token),
        Some(json!({"phone": "+8613800000000", "risk_ack": true}))).await;
    assert_eq!(s, StatusCode::CONFLICT, "{}", v);
    // wrong code, then flood trigger, then correct after flood? flood blocks.
    let (s, _) = call(&app, "POST", &format!("/api/telegram/sessions/{}/verify", id),
        Some(&token), Some(json!({"code": "00000"}))).await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
    let (s, v) = call(&app, "POST", &format!("/api/telegram/sessions/{}/verify", id),
        Some(&token), Some(json!({"code": "12345"}))).await;
    assert_eq!(s, StatusCode::OK, "{}", v);
    assert_eq!(v["state"], "online");
    let (_, chats) = call(&app, "GET", &format!("/api/telegram/sessions/{}/chats", id),
        Some(&token), None).await;
    assert_eq!(chats.as_array().unwrap().len(), 2);
    let (s, _) = call(&app, "DELETE", &format!("/api/telegram/sessions/{}", id),
        Some(&token), None).await;
    assert_eq!(s, StatusCode::OK);
}

#[tokio::test]
async fn erp_ticket_single_use_and_entitlements() {
    let (app, _state) = test_app();
    // demo mode: unsigned ERP calls allowed
    let (s, v) = call(&app, "POST", "/api/integration/erp/tenants", None,
        Some(json!({"erp_tenant_id": "erp-1", "name": "ERP租户",
            "admin_email": "boss@erp.com", "plan": "erp_addon"}))).await;
    assert_eq!(s, StatusCode::OK, "{}", v);
    assert_eq!(v["linked"], true);
    let (s, v) = call(&app, "POST", "/api/integration/erp/ticket", None,
        Some(json!({"erp_tenant_id": "erp-1", "email": "boss@erp.com"}))).await;
    assert_eq!(s, StatusCode::OK, "{}", v);
    let ticket = v["ticket"].as_str().unwrap().to_string();
    assert_eq!(v["expires_in"], 60);
    let (s, v) = call(&app, "POST", "/api/integration/erp/ticket/exchange", None,
        Some(json!({"ticket": ticket.clone()}))).await;
    assert_eq!(s, StatusCode::OK, "{}", v);
    assert!(v["token"].as_str().is_some());
    // second exchange -> 401
    let (s, _) = call(&app, "POST", "/api/integration/erp/ticket/exchange", None,
        Some(json!({"ticket": ticket}))).await;
    assert_eq!(s, StatusCode::UNAUTHORIZED);
    // entitlements webhook
    let (s, v) = call(&app, "POST", "/api/integration/erp/entitlements", None,
        Some(json!({"erp_tenant_id": "erp-1", "plan": "pro", "status": "active"}))).await;
    assert_eq!(s, StatusCode::OK, "{}", v);
    assert_eq!(v["max_qq_accounts"], 3);
}

#[tokio::test]
async fn billing_stub_upgrade_and_ssrf() {
    let (app, _state) = test_app();
    let token = register(&app, "e@test.com").await;
    let (_, plans) = call(&app, "GET", "/api/billing/plans", Some(&token), None).await;
    assert_eq!(plans.as_array().unwrap().len(), 4);
    let (s, v) = call(&app, "POST", "/api/billing/checkout", Some(&token),
        Some(json!({"plan": "pro"}))).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(v["amount_cny"], 599);
    let order_id = v["order_id"].as_str().unwrap().to_string();
    let (s, v) = call(&app, "POST",
        &format!("/api/billing/orders/{}/confirm-stub", order_id), Some(&token), Some(json!({}))).await;
    assert_eq!(s, StatusCode::OK, "{}", v);
    let (_, ent) = call(&app, "GET", "/api/entitlements", Some(&token), None).await;
    assert_eq!(ent["plan"], "pro");
    assert_eq!(ent["llm_daily_limit"], 5000);

    // SSRF: wecom url to private ip / wrong host rejected
    let (s, v) = call(&app, "PUT", "/api/alert-settings", Some(&token),
        Some(json!({"wecom_webhook_url": "https://169.254.169.254/hook",
            "web_push_enabled": true}))).await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
    assert_eq!(v["error"]["code"], "SSRF_BLOCKED");
    let (s, _) = call(&app, "PUT", "/api/alert-settings", Some(&token),
        Some(json!({"wecom_webhook_url": "https://qyapi.weixin.qq.com/cgi-bin/webhook/send?key=x",
            "web_push_enabled": true}))).await;
    assert_eq!(s, StatusCode::OK);
    // open webhook to private ip rejected
    let (s, _) = call(&app, "POST", "/api/webhooks", Some(&token),
        Some(json!({"url": "https://10.0.0.1/hook", "events": ["lead.created"]}))).await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn reddit_poll_and_digest_and_system() {
    let (app, _state) = test_app();
    let token = register(&app, "f@test.com").await;
    let (s, _) = call(&app, "POST", "/api/reddit/connect", Some(&token),
        Some(json!({"subreddit": "crossborder"}))).await;
    assert_eq!(s, StatusCode::OK);
    let (s, v) = call(&app, "POST", "/api/reddit/poll-now", Some(&token), Some(json!({}))).await;
    assert_eq!(s, StatusCode::OK, "{}", v);
    assert_eq!(v["fetched"], 3);
    assert!(v["leads_created"].as_i64().unwrap() >= 1, "{}", v);
    let (s, v) = call(&app, "POST", "/api/alerts/daily-digest", Some(&token), Some(json!({}))).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(v["kind"], "daily_digest");
    let (s, v) = call(&app, "GET", "/api/system/status", None, None).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(v["store"], "memory");
    assert_eq!(v["demo_mode"], true);
    let (s, v) = call(&app, "GET", "/healthz", None, None).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(v["ok"], true);
}

#[tokio::test]
async fn ring_buffer_context_and_burst_merge() {
    let (app, state) = test_app();
    let token = register(&app, "g@test.com").await;
    let id = qq_setup(&app, &token).await;
    // context message (no match) then burst: short intent + category follow-up
    let base = 1799999000i64;
    let mut ev = group_event(10001, 7, 10, "大家最近发货还顺利吗");
    ev["time"] = json!(base);
    call(&app, "POST", &format!("/api/qq/instances/{}/mock-event", id),
        Some(&token), Some(json!({"event": ev}))).await;
    let mut ev = group_event(10001, 8, 11, "求推荐");
    ev["time"] = json!(base + 5);
    call(&app, "POST", &format!("/api/qq/instances/{}/mock-event", id),
        Some(&token), Some(json!({"event": ev}))).await;
    // same author within 20s: merged text hits prescreen (求推荐 + 海外仓/多少钱)
    let mut ev = group_event(10001, 8, 12, "靠谱的海外仓，多少钱？");
    ev["time"] = json!(base + 10);
    let (_, v) = call(&app, "POST", &format!("/api/qq/instances/{}/mock-event", id),
        Some(&token), Some(json!({"event": ev}))).await;
    assert_eq!(v["reason"], "queued", "burst merge should queue: {}", v);
    signal_inbox::pipeline::process_pending(&state).await;
    let (_, leads) = call(&app, "GET", "/api/leads", Some(&token), None).await;
    assert_eq!(leads["total"], 1, "{}", leads);
    let lead = &leads["items"][0];
    assert!(lead["text"].as_str().unwrap().contains("求推荐"));
    assert!(!lead["context_before"].as_array().unwrap().is_empty());
}

/// Real reverse-WS path: spawn server on ephemeral port, connect with
/// tokio-tungstenite as a fake NapCat, send login + group + private events.
#[tokio::test]
async fn onebot_reverse_ws_real_socket() {
    use futures_util::{SinkExt, StreamExt};
    let mut config = Config::default();
    config.demo_mode = true;
    config.spawn_background = false;
    let state = AppState::memory(config);
    let app = build_app(state.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let base = format!("http://{}", addr);
    let http = reqwest::Client::new();
    let v: Value = http.post(format!("{}/api/auth/register", base))
        .json(&json!({"tenant_name": "t", "email": "ws@test.com", "password": "secret123"}))
        .send().await.unwrap().json().await.unwrap();
    let token = v["token"].as_str().unwrap().to_string();
    let v: Value = http.post(format!("{}/api/qq/instances", base))
        .bearer_auth(&token).json(&json!({})).send().await.unwrap().json().await.unwrap();
    let inst_id = v["id"].as_str().unwrap().to_string();
    let onebot_token = v["onebot_token"].as_str().unwrap().to_string();

    // bad token rejected
    let bad = tokio_tungstenite::connect_async(
        format!("ws://{}/onebot/v11/ws?token=wrong", addr)).await;
    assert!(bad.is_err());

    let (mut ws, _) = tokio_tungstenite::connect_async(
        format!("ws://{}/onebot/v11/ws?token={}", addr, onebot_token)).await.unwrap();
    // login event -> online + mock groups seeded
    ws.send(tokio_tungstenite::tungstenite::Message::Text(
        json!({"post_type": "meta_event", "meta_event_type": "login"}).to_string()))
        .await.unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    let v: Value = http.get(format!("{}/api/qq/instances/{}", base, inst_id))
        .bearer_auth(&token).send().await.unwrap().json().await.unwrap();
    assert_eq!(v["state"], "online", "{}", v);
    // GET groups: server dispatches get_group_list over the WS and waits
    // for the echo; reply as NapCat would, incl. a brand-new group 10009
    // that must appear in this same response with synced=true.
    let (http2, base2, inst2, token2) =
        (http.clone(), base.clone(), inst_id.clone(), token.clone());
    let get_task = tokio::spawn(async move {
        http2.get(format!("{}/api/qq/instances/{}/groups", base2, inst2))
            .bearer_auth(&token2).send().await.unwrap()
            .json::<Value>().await.unwrap()
    });
    // On WS connect the server already dispatched get_login_info +
    // get_group_list (recovery sync); answer every get_group_list
    // frame until the GET's own echo is satisfied.
    let resp = loop {
        if get_task.is_finished() { break get_task.await.unwrap(); }
        let frame = match tokio::time::timeout(
            std::time::Duration::from_millis(500), ws.next()).await {
            Ok(f) => f.unwrap().unwrap(),
            Err(_) => continue, // re-check get_task completion
        };
        let frame: Value = serde_json::from_str(&frame.to_text().unwrap()).unwrap();
        if frame["action"] == "get_group_list" {
            ws.send(tokio_tungstenite::tungstenite::Message::Text(json!({
                "status": "ok", "retcode": 0, "echo": frame["echo"],
                "data": [
                    {"group_id": 10001, "group_name": "跨境卖家交流群"},
                    {"group_id": 10002, "group_name": "TikTok Shop运营群"},
                    {"group_id": 10003, "group_name": "海外仓物流群"},
                    {"group_id": 10009, "group_name": "新加入的群"},
                ]}).to_string())).await.unwrap();
        }
    };
    assert_eq!(resp["synced"], true, "{}", resp);
    assert_eq!(resp["sync_timeout"], false, "{}", resp);
    assert!(resp["groups"].as_array().unwrap().iter()
        .any(|g| g["external_id"] == "10009" && g["enabled"] == false), "{}", resp);
    // enable group 10001 (PUT must not wait for another sync)
    let groups: Vec<Value> = resp["groups"].as_array().unwrap().iter().map(|g| json!({
        "external_id": g["external_id"], "name": g["name"],
        "enabled": g["external_id"] == "10001"})).collect();
    http.put(format!("{}/api/qq/instances/{}/groups", base, inst_id))
        .bearer_auth(&token).json(&json!({"groups": groups}))
        .send().await.unwrap();
    // group message -> lead (worker spawn inside gateway processes it)
    ws.send(tokio_tungstenite::tungstenite::Message::Text(
        group_event(10001, 99, 500, "求推荐靠谱的海外仓，多少钱？急").to_string()))
        .await.unwrap();
    // private message dropped
    ws.send(tokio_tungstenite::tungstenite::Message::Text(json!({
        "post_type": "message", "message_type": "private", "user_id": 99,
        "message_id": 501, "raw_message": "求推荐海外仓多少钱",
        "sender": {"nickname": "x"}, "time": 1799999999}).to_string())).await.unwrap();
    let mut total = 0;
    for _ in 0..20 {
        tokio::time::sleep(std::time::Duration::from_millis(150)).await;
        let v: Value = http.get(format!("{}/api/leads", base))
            .bearer_auth(&token).send().await.unwrap().json().await.unwrap();
        total = v["total"].as_i64().unwrap_or(0);
        if total >= 1 { break; }
    }
    assert_eq!(total, 1);
    let v: Value = http.get(format!("{}/api/qq/instances/{}", base, inst_id))
        .bearer_auth(&token).send().await.unwrap().json().await.unwrap();
    assert_eq!(v["private_dropped"], 1);
    ws.close(None).await.ok();
}

#[tokio::test]
async fn platform_admin_seed_idempotent_login_and_forbidden() {
    let (app, state) = test_app();
    // no env configured -> no seed
    assert!(!signal_inbox::routes::seed_platform_admin(&state).await);

    // configure + seed twice (idempotent, single account)
    let mut cfg = (*state.config).clone();
    cfg.platform_admin_email = Some("Admin@Test.com".into());
    cfg.platform_admin_password = Some("admin-pass-1".into());
    let state2 = AppState::new(cfg, state.store.clone());
    assert!(signal_inbox::routes::seed_platform_admin(&state2).await);
    assert!(signal_inbox::routes::seed_platform_admin(&state2).await);

    // admin can login (email case-insensitive) and use platform endpoints
    let (s, v) = call(&app, "POST", "/api/auth/login", None,
        Some(json!({"email": "admin@test.com", "password": "admin-pass-1"}))).await;
    assert_eq!(s, StatusCode::OK, "admin login: {}", v);
    assert_eq!(v["user"]["role"], "platform_admin");
    assert_eq!(v["user"]["is_platform_admin"], true);
    let admin_token = v["token"].as_str().unwrap().to_string();
    let (s, v) = call(&app, "GET", "/api/platform/tenants", Some(&admin_token), None).await;
    assert_eq!(s, StatusCode::OK, "platform tenants: {}", v);
    assert_eq!(v["total"], 1);
    let (s, v) = call(&app, "GET", "/api/platform/health", Some(&admin_token), None).await;
    assert_eq!(s, StatusCode::OK, "platform health: {}", v);
    assert_eq!(v["ok"], true);

    // re-seed with rotated password updates credentials, still one account
    let mut cfg = (*state2.config).clone();
    cfg.platform_admin_password = Some("admin-pass-2".into());
    let state3 = AppState::new(cfg, state.store.clone());
    assert!(signal_inbox::routes::seed_platform_admin(&state3).await);
    let (s, _) = call(&app, "POST", "/api/auth/login", None,
        Some(json!({"email": "admin@test.com", "password": "admin-pass-1"}))).await;
    assert_eq!(s, StatusCode::UNAUTHORIZED);
    let (s, v) = call(&app, "POST", "/api/auth/login", None,
        Some(json!({"email": "admin@test.com", "password": "admin-pass-2"}))).await;
    assert_eq!(s, StatusCode::OK, "rotated login: {}", v);
    let (s, v) = call(&app, "GET", "/api/platform/tenants",
        Some(v["token"].as_str().unwrap()), None).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(v["total"], 1, "seed must not duplicate tenant: {}", v);

    // normal tenant user gets 403 on platform endpoints
    let user_token = register(&app, "plain@test.com").await;
    for uri in ["/api/platform/tenants", "/api/platform/health"] {
        let (s, _) = call(&app, "GET", uri, Some(&user_token), None).await;
        assert_eq!(s, StatusCode::FORBIDDEN, "{}", uri);
    }
    // unauthenticated gets 401
    let (s, _) = call(&app, "GET", "/api/platform/tenants", None, None).await;
    assert_eq!(s, StatusCode::UNAUTHORIZED);
}

/// Production (DEMO_MODE off) without TG_API_ID/TG_API_HASH must refuse TG
/// login explicitly instead of silently mocking it; config Debug must
/// never leak the api_hash.
#[tokio::test]
async fn telegram_prod_unconfigured_refused_and_hash_redacted() {
    let mut config = Config::default();
    config.demo_mode = false;
    config.spawn_background = false;
    config.tg_api_hash = Some("test-hash-must-not-leak".into());
    assert!(!format!("{:?}", config).contains("test-hash-must-not-leak"));
    config.tg_api_hash = None;
    let state = AppState::memory(config);
    let app = build_app(state);
    let token = register(&app, "tgprod@test.com").await;
    let (s, v) = call(&app, "POST", "/api/telegram/sessions", Some(&token),
        Some(json!({"phone": "+8613800000000", "risk_ack": true}))).await;
    assert_eq!(s, StatusCode::SERVICE_UNAVAILABLE, "{}", v);
    assert_eq!(v["error"]["code"], "TG_NOT_CONFIGURED");
    let (s, v) = call(&app, "GET", "/api/system/status", None, None).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(v["tg_configured"], false);
    assert_eq!(v["tg_real_mode"], false);
}

/// Minimal SOCKS5 stub: optional user/pass auth, CONNECT always succeeds.
/// Returns the port. Used to verify POST /api/proxy/test classification.
async fn socks5_stub(expect_user: Option<&'static str>) -> u16 {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        loop {
            let (mut sock, _) = match listener.accept().await { Ok(x) => x, Err(_) => break };
            tokio::spawn(async move {
                let mut head = [0u8; 2];
                if sock.read_exact(&mut head).await.is_err() { return; }
                let mut methods = vec![0u8; head[1] as usize];
                if sock.read_exact(&mut methods).await.is_err() { return; }
                if expect_user.is_some() {
                    if sock.write_all(&[0x05, 0x02]).await.is_err() { return; }
                    let mut ah = [0u8; 2];
                    if sock.read_exact(&mut ah).await.is_err() { return; }
                    let mut user = vec![0u8; ah[1] as usize];
                    if sock.read_exact(&mut user).await.is_err() { return; }
                    let mut plen = [0u8; 1];
                    if sock.read_exact(&mut plen).await.is_err() { return; }
                    let mut pass = vec![0u8; plen[0] as usize];
                    if sock.read_exact(&mut pass).await.is_err() { return; }
                    let ok = user == expect_user.unwrap().as_bytes() && pass == b"stub-pass";
                    if sock.write_all(&[0x01, if ok { 0 } else { 1 }]).await.is_err() { return; }
                    if !ok { return; }
                } else if sock.write_all(&[0x05, 0x00]).await.is_err() { return; }
                // CONNECT request: ver cmd rsv atyp ...
                let mut req = [0u8; 4];
                if sock.read_exact(&mut req).await.is_err() { return; }
                match req[3] {
                    0x03 => {
                        let mut len = [0u8; 1];
                        if sock.read_exact(&mut len).await.is_err() { return; }
                        let mut rest = vec![0u8; len[0] as usize + 2];
                        if sock.read_exact(&mut rest).await.is_err() { return; }
                    }
                    0x01 => { let mut rest = [0u8; 6];
                        if sock.read_exact(&mut rest).await.is_err() { return; } }
                    _ => return,
                }
                let _ = sock.write_all(&[0x05, 0x00, 0x00, 0x01, 127, 0, 0, 1, 0, 80]).await;
            });
        }
    });
    port
}

#[tokio::test]
async fn proxy_config_masked_encrypted_editable_and_testable() {
    let (app, _state) = test_app();
    let token = register(&app, "proxy@test.com").await;
    let proxy = json!({"scheme": "socks5", "host": "proxy.example.com", "port": 1080,
                       "username": "alice", "password": "super-secret-pw"});

    // QQ create with proxy: masked view, password nowhere in response
    let (s, v) = call(&app, "POST", "/api/qq/instances", Some(&token),
        Some(json!({"name": "QQ代理号", "proxy": proxy}))).await;
    assert_eq!(s, StatusCode::OK, "{}", v);
    assert_eq!(v["proxy"]["host"], "proxy.example.com");
    assert_eq!(v["proxy"]["has_password"], true);
    assert!(!v.to_string().contains("super-secret-pw"));
    assert!(!v.to_string().contains("password_enc"));
    let qq_source = v["source_id"].as_str().unwrap().to_string();

    // TG: http proxy rejected explicitly; socks5 accepted + masked
    let (s, v) = call(&app, "POST", "/api/telegram/sessions", Some(&token),
        Some(json!({"phone": "+8613900000000", "risk_ack": true,
            "proxy": {"scheme": "http", "host": "1.2.3.4", "port": 8080}}))).await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "{}", v);
    assert_eq!(v["error"]["code"], "PROXY_SCHEME_UNSUPPORTED");
    let (s, v) = call(&app, "POST", "/api/telegram/sessions", Some(&token),
        Some(json!({"phone": "+8613900000000", "risk_ack": true, "proxy": proxy}))).await;
    assert_eq!(s, StatusCode::OK, "{}", v);
    assert_eq!(v["proxy"]["scheme"], "socks5");
    let (_, list) = call(&app, "GET", "/api/telegram/sessions", Some(&token), None).await;
    assert_eq!(list[0]["proxy"]["username"], "alice");
    assert!(!list.to_string().contains("super-secret-pw"));

    // Discord / Reddit / generic source with proxy; manual rejected
    let (s, v) = call(&app, "POST", "/api/discord/connect", Some(&token),
        Some(json!({"guild_id": "g1", "proxy": {"scheme": "http",
            "host": "proxy.example.com", "port": 8080}}))).await;
    assert_eq!(s, StatusCode::OK, "{}", v);
    assert_eq!(v["proxy"]["scheme"], "http");
    let (s, v) = call(&app, "POST", "/api/reddit/connect", Some(&token),
        Some(json!({"subreddit": "crossborder", "proxy": proxy}))).await;
    assert_eq!(s, StatusCode::OK, "{}", v);
    assert_eq!(v["proxy"]["has_password"], true);
    let (s, v) = call(&app, "POST", "/api/sources", Some(&token),
        Some(json!({"kind": "manual", "name": "手动", "proxy": proxy}))).await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "{}", v);
    assert_eq!(v["error"]["code"], "PROXY_NOT_APPLICABLE");
    let (s, v) = call(&app, "POST", "/api/sources", Some(&token),
        Some(json!({"kind": "qq", "name": "坏代理", "risk_ack": true,
            "proxy": {"scheme": "socks5", "host": "169.254.169.254", "port": 1080}}))).await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "{}", v);
    assert_eq!(v["error"]["code"], "PROXY_HOST_BLOCKED");

    // edit with keep_password, then clear
    let (s, v) = call(&app, "PUT", &format!("/api/sources/{}/proxy", qq_source),
        Some(&token), Some(json!({"proxy": {"scheme": "socks5",
            "host": "other.example.com", "port": 2080, "username": "alice",
            "keep_password": true}}))).await;
    assert_eq!(s, StatusCode::OK, "{}", v);
    assert_eq!(v["proxy"]["host"], "other.example.com");
    assert_eq!(v["proxy"]["has_password"], true);
    assert_eq!(v["needs_reconnect"], true);
    let (s, v) = call(&app, "PUT", &format!("/api/sources/{}/proxy", qq_source),
        Some(&token), Some(json!({"proxy": null}))).await;
    assert_eq!(s, StatusCode::OK, "{}", v);
    assert!(v["proxy"].is_null());

    // audit + export never contain the password
    let (_, audit) = call(&app, "GET", "/api/audit-logs", Some(&token), None).await;
    assert!(!audit.to_string().contains("super-secret-pw"));
    assert!(audit.as_array().unwrap().iter()
        .any(|l| l["action"] == "source.proxy_updated"));
    let (_, export) = call(&app, "GET", "/api/export", Some(&token), None).await;
    assert!(!export.to_string().contains("super-secret-pw"));
    assert!(!export.to_string().contains("password_enc"));

    // proxy test: metadata blocked, refused classified, stub socks5 ok/auth
    let (s, v) = call(&app, "POST", "/api/proxy/test", Some(&token),
        Some(json!({"proxy": {"scheme": "socks5", "host": "169.254.169.254",
            "port": 1080}}))).await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "{}", v); // blocked at validation
    let port = socks5_stub(Some("bob")).await;
    let (s, v) = call(&app, "POST", "/api/proxy/test", Some(&token),
        Some(json!({"proxy": {"scheme": "socks5", "host": "127.0.0.1", "port": port,
            "username": "bob", "password": "stub-pass"}}))).await;
    assert_eq!(s, StatusCode::OK, "{}", v);
    assert_eq!(v["ok"], true, "{}", v);
    assert_eq!(v["category"], "ok");
    let (_, v) = call(&app, "POST", "/api/proxy/test", Some(&token),
        Some(json!({"proxy": {"scheme": "socks5", "host": "127.0.0.1", "port": port,
            "username": "bob", "password": "wrong"}}))).await;
    assert_eq!(v["ok"], false);
    assert_eq!(v["category"], "auth_failed");
    assert!(!v.to_string().contains("wrong"));
    // closed port -> connection_refused
    let dead = socks5_stub(None).await; // bound port, then use port+? use a fresh bind-drop
    let _ = dead;
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let closed = listener.local_addr().unwrap().port();
    drop(listener);
    let (_, v) = call(&app, "POST", "/api/proxy/test", Some(&token),
        Some(json!({"proxy": {"scheme": "socks5", "host": "127.0.0.1",
            "port": closed}}))).await;
    assert_eq!(v["ok"], false);
    assert_eq!(v["category"], "connection_refused", "{}", v);

    // reconnect endpoint: qq source (mock driver) + tg source notes
    let (s, v) = call(&app, "POST", &format!("/api/sources/{}/reconnect", qq_source),
        Some(&token), Some(json!({}))).await;
    assert_eq!(s, StatusCode::OK, "{}", v);
    assert_eq!(v["kind"], "qq");
}

/// Archived QQ instance thorough delete: unarchived rejected, cross-tenant
/// rejected; after archive, purge removes instance/source/communities but
/// keeps leads (unlinked from the deleted source).
#[tokio::test]
async fn qq_archived_instance_purge_keeps_leads() {
    let (app, state) = test_app();
    let token = register(&app, "purge@test.com").await;
    let other = register(&app, "purge-other@test.com").await;
    let id = qq_setup(&app, &token).await;

    // produce one lead from the enabled group
    let (_, v) = call(&app, "POST", &format!("/api/qq/instances/{}/mock-event", id),
        Some(&token), Some(json!({"event": group_event(10001, 42, 99,
            "求推荐靠谱的海外仓，多少钱？急着发货")}))).await;
    assert_eq!(v["reason"], "queued", "{}", v);
    signal_inbox::pipeline::process_pending(&state).await;
    let (_, leads) = call(&app, "GET", "/api/leads", Some(&token), None).await;
    assert_eq!(leads["total"], 1, "{}", leads);
    assert!(leads["items"][0]["source_id"].as_str().is_some());

    // unarchived purge rejected; cross-tenant purge not found
    let (s, v) = call(&app, "DELETE", &format!("/api/qq/instances/{}/purge", id),
        Some(&token), None).await;
    assert_eq!(s, StatusCode::CONFLICT, "{}", v);
    assert_eq!(v["error"]["code"], "NOT_ARCHIVED");
    let (s, _) = call(&app, "DELETE", &format!("/api/qq/instances/{}/purge", id),
        Some(&other), None).await;
    assert_eq!(s, StatusCode::NOT_FOUND);

    // archive, then cross-tenant still rejected, owner purge succeeds
    let (s, _) = call(&app, "DELETE", &format!("/api/qq/instances/{}", id),
        Some(&token), None).await;
    assert_eq!(s, StatusCode::OK);
    let (s, _) = call(&app, "DELETE", &format!("/api/qq/instances/{}/purge", id),
        Some(&other), None).await;
    assert_eq!(s, StatusCode::NOT_FOUND);
    let (s, v) = call(&app, "DELETE", &format!("/api/qq/instances/{}/purge", id),
        Some(&token), None).await;
    assert_eq!(s, StatusCode::OK, "{}", v);
    assert_eq!(v["purged"], true);
    assert_eq!(v["communities_deleted"], 4); // 3 mock groups + 1 mock guild channel
    assert_eq!(v["leads_kept_unlinked"], 1);

    // instance/source/communities gone, lead kept unlinked, audit written
    let (_, list) = call(&app, "GET", "/api/qq/instances", Some(&token), None).await;
    assert_eq!(list.as_array().unwrap().len(), 0);
    let (s, _) = call(&app, "GET", &format!("/api/qq/instances/{}", id),
        Some(&token), None).await;
    assert_eq!(s, StatusCode::NOT_FOUND);
    let (_, sources) = call(&app, "GET", "/api/sources", Some(&token), None).await;
    assert!(sources.as_array().unwrap().iter().all(|x| x["kind"] != "qq"),
        "{}", sources);
    assert_eq!(state.store.list("communities", None).await.len(), 0);
    let (_, leads) = call(&app, "GET", "/api/leads", Some(&token), None).await;
    assert_eq!(leads["total"], 1, "{}", leads);
    assert!(leads["items"][0]["source_id"].is_null(), "{}", leads);
    let (_, audit) = call(&app, "GET", "/api/audit-logs", Some(&token), None).await;
    assert!(audit.as_array().unwrap().iter()
        .any(|l| l["action"] == "qq.instance_purged"));
}

/// QQ group sync race: GET /groups on an online instance must wait for
/// the get_group_list echo to be persisted, so a newly joined group is
/// in the SAME response (previously it only appeared on the next GET).
#[tokio::test]
async fn qq_groups_waits_for_echo_and_returns_new_group() {
    let (app, state) = test_app();
    let token = register(&app, "sync@test.com").await;
    let id = qq_setup(&app, &token).await;
    let inst_id: uuid::Uuid = id.parse().unwrap();

    // fake live WS sender captures the dispatched frame
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<String>();
    state.qq_ws.lock().unwrap().insert(inst_id, (1, tx));

    let (app2, token2, uri) = (app.clone(), token.clone(),
        format!("/api/qq/instances/{}/groups", id));
    let req = tokio::spawn(async move {
        call(&app2, "GET", &uri, Some(&token2), None).await
    });
    // group + guild sync dispatch concurrently; answer both frames.
    // Guild answer mimics NapCat v4.18.42's stub: data=null.
    let mut answered_group = false;
    for _ in 0..2 {
        let frame = tokio::time::timeout(std::time::Duration::from_secs(5), rx.recv())
            .await.expect("dispatch frame").expect("channel open");
        let frame: Value = serde_json::from_str(&frame).unwrap();
        let echo = frame["echo"].as_str().unwrap().to_string();
        match frame["action"].as_str().unwrap() {
            "get_group_list" => {
                answered_group = true;
                // waiter registered before dispatch (no response-first race)
                assert!(state.qq_pending.lock().unwrap().contains_key(&echo));
                // NapCat answers with a brand-new group 20001
                let out = signal_inbox::qq::handle_onebot_event(&state, inst_id, &json!({
                    "status": "ok", "retcode": 0, "echo": echo,
                    "data": [{"group_id": 20001, "group_name": "刚加入的新群"}],
                })).await;
                assert_eq!(out["reason"], "action_response");
            }
            "get_guild_list" => {
                let out = signal_inbox::qq::handle_onebot_event(&state, inst_id, &json!({
                    "status": "ok", "retcode": 0, "echo": echo, "data": null,
                })).await;
                assert_eq!(out["reason"], "action_response");
            }
            other => panic!("unexpected action {}", other),
        }
    }
    assert!(answered_group);

    let (s, resp) = tokio::time::timeout(std::time::Duration::from_secs(5), req)
        .await.expect("GET must not hang").unwrap();
    assert_eq!(s, StatusCode::OK);
    assert_eq!(resp["synced"], true, "{}", resp);
    assert_eq!(resp["sync_timeout"], false, "{}", resp);
    let new = resp["groups"].as_array().unwrap().iter()
        .find(|g| g["external_id"] == "20001")
        .expect("new group in same response");
    assert_eq!(new["name"], "刚加入的新群");
    assert_eq!(new["enabled"], false); // new groups default to not listening
    // guild stub -> note surfaced, group sync unaffected
    assert_eq!(resp["guild_synced"], false, "{}", resp);
    assert!(resp["guild_note"].as_str().unwrap().contains("频道"), "{}", resp);
    assert!(state.qq_pending.lock().unwrap().is_empty());
    assert!(state.qq_guild_sync.lock().unwrap().is_empty());
}

/// QQ guild sync chain: get_guild_list -> get_guild_channel_list per
/// guild -> sub-channels land as guild_channel whitelist candidates
/// (default disabled) in the SAME GET response.
#[tokio::test]
async fn qq_guild_sync_echo_chain_lands_channels() {
    let (app, state) = test_app();
    let token = register(&app, "guildsync@test.com").await;
    let id = qq_setup(&app, &token).await;
    let inst_id: uuid::Uuid = id.parse().unwrap();
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<String>();
    state.qq_ws.lock().unwrap().insert(inst_id, (1, tx));

    let (app2, token2, uri) = (app.clone(), token.clone(),
        format!("/api/qq/instances/{}/groups", id));
    let req = tokio::spawn(async move {
        call(&app2, "GET", &uri, Some(&token2), None).await
    });
    // answer frames until the channel list has been answered
    let mut answered_channels = false;
    for _ in 0..3 {
        let frame = tokio::time::timeout(std::time::Duration::from_secs(5), rx.recv())
            .await.expect("dispatch frame").expect("channel open");
        let frame: Value = serde_json::from_str(&frame).unwrap();
        let echo = frame["echo"].as_str().unwrap().to_string();
        match frame["action"].as_str().unwrap() {
            "get_group_list" => {
                signal_inbox::qq::handle_onebot_event(&state, inst_id, &json!({
                    "status": "ok", "retcode": 0, "echo": echo,
                    "data": [{"group_id": 10001, "group_name": "跨境卖家交流群"}],
                })).await;
            }
            "get_guild_list" => {
                signal_inbox::qq::handle_onebot_event(&state, inst_id, &json!({
                    "status": "ok", "retcode": 0, "echo": echo,
                    "data": [{"guild_id": "70001", "guild_name": "卖家频道",
                              "guild_display_id": "55"}],
                })).await;
            }
            "get_guild_channel_list" => {
                assert_eq!(frame["params"]["guild_id"], "70001", "{}", frame);
                answered_channels = true;
                signal_inbox::qq::handle_onebot_event(&state, inst_id, &json!({
                    "status": "ok", "retcode": 0, "echo": echo,
                    "data": [
                        {"owner_guild_id": "70001", "channel_id": "71001",
                         "channel_type": 1, "channel_name": "求购专区"},
                        {"owner_guild_id": "70001", "channel_id": "71002",
                         "channel_type": 1, "channel_name": "闲聊"}],
                })).await;
            }
            other => panic!("unexpected action {}", other),
        }
    }
    assert!(answered_channels);
    let (s, resp) = tokio::time::timeout(std::time::Duration::from_secs(5), req)
        .await.expect("GET must not hang").unwrap();
    assert_eq!(s, StatusCode::OK);
    assert_eq!(resp["guild_synced"], true, "{}", resp);
    assert!(resp["guild_note"].is_null(), "{}", resp);
    let ch = resp["groups"].as_array().unwrap().iter()
        .find(|g| g["external_id"] == "guild:70001:71001")
        .expect("guild channel in same response");
    assert_eq!(ch["kind"], "guild_channel");
    assert_eq!(ch["name"], "卖家频道 / 求购专区");
    assert_eq!(ch["enabled"], false);
    assert!(state.qq_guild_sync.lock().unwrap().is_empty());
}

/// Guild message gating: disabled sub-channel dropped; enabled one
/// enters the same pipeline and the lead platform is qq_guild.
#[tokio::test]
async fn qq_guild_message_gating_and_lead_platform() {
    let (app, state) = test_app();
    let token = register(&app, "guildmsg@test.com").await;
    let id = qq_setup(&app, &token).await;
    let guild_event = |channel: &str, msg_id: i64| json!({
        "post_type": "message", "message_type": "guild",
        "guild_id": "90001", "channel_id": channel,
        "user_id": 4242, "message_id": msg_id,
        "raw_message": "求推荐靠谱的海外仓，多少钱？急着发货",
        "sender": {"nickname": "频道卖家", "card": ""}, "time": 1799999999});

    // mock guild channel guild:90001:91001 exists but is disabled
    let (_, v) = call(&app, "POST", &format!("/api/qq/instances/{}/mock-event", id),
        Some(&token), Some(json!({"event": guild_event("91001", 1)}))).await;
    assert_eq!(v["reason"], "community_not_enabled", "{}", v);

    // enable it via whitelist save (kind preserved through the save)
    let (_, resp) = call(&app, "GET", &format!("/api/qq/instances/{}/groups", id),
        Some(&token), None).await;
    let groups: Vec<Value> = resp["groups"].as_array().unwrap().iter().map(|g| json!({
        "external_id": g["external_id"], "name": g["name"],
        "enabled": g["external_id"] == "guild:90001:91001"})).collect();
    let (s, resp) = call(&app, "PUT", &format!("/api/qq/instances/{}/groups", id),
        Some(&token), Some(json!({"groups": groups}))).await;
    assert_eq!(s, StatusCode::OK);
    let ch = resp["groups"].as_array().unwrap().iter()
        .find(|g| g["external_id"] == "guild:90001:91001").unwrap();
    assert_eq!(ch["kind"], "guild_channel");
    assert_eq!(ch["enabled"], true);

    let (_, v) = call(&app, "POST", &format!("/api/qq/instances/{}/mock-event", id),
        Some(&token), Some(json!({"event": guild_event("91001", 2)}))).await;
    assert_eq!(v["reason"], "queued", "{}", v);
    signal_inbox::pipeline::process_pending(&state).await;
    let (_, leads) = call(&app, "GET", "/api/leads?platform=qq_guild",
        Some(&token), None).await;
    assert_eq!(leads["total"], 1, "{}", leads);
    assert_eq!(leads["items"][0]["platform"], "qq_guild");
    assert_eq!(leads["items"][0]["community_name"], "跨境卖家频道 / 求购专区");
}

/// sync_group_list timeout / send-failure: returns false promptly and
/// leaves no waiter registered (route maps false -> sync_timeout=true,
/// covered by the mock no-WS path in qq_setup).
#[tokio::test]
async fn qq_sync_group_list_timeout_and_send_failure() {
    let (app, state) = test_app();
    let token = register(&app, "syncto@test.com").await;
    let id = qq_setup(&app, &token).await;
    let inst_id: uuid::Uuid = id.parse().unwrap();
    let inst: signal_inbox::models::QqInstance = signal_inbox::store::get_typed(
        &*state.store, "qq_instances", inst_id).await.unwrap();
    assert_eq!(inst.state, "online");

    // live sender that never replies -> short timeout, no hang
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<String>();
    state.qq_ws.lock().unwrap().insert(inst_id, (1, tx));
    let started = std::time::Instant::now();
    let ok = signal_inbox::qq::sync_group_list(&state, &inst, None,
        std::time::Duration::from_millis(100)).await;
    assert!(!ok);
    assert!(started.elapsed() < std::time::Duration::from_secs(2),
        "timeout path took {:?}", started.elapsed());
    assert!(rx.recv().await.is_some(), "frame was dispatched");
    assert!(state.qq_pending.lock().unwrap().is_empty(),
        "waiter cleaned up after timeout");

    // no live WS -> send failure returns false immediately, no waiter left
    state.qq_ws.lock().unwrap().remove(&inst_id);
    let started = std::time::Instant::now();
    let ok = signal_inbox::qq::sync_group_list(&state, &inst, None,
        std::time::Duration::from_secs(5)).await;
    assert!(!ok);
    assert!(started.elapsed() < std::time::Duration::from_secs(2),
        "send-failure path took {:?}", started.elapsed());
    assert!(state.qq_pending.lock().unwrap().is_empty());
}


/// TG destroy is a thorough delete: session/source/communities rows
/// gone, list empty, idempotent re-delete, same phone can re-register,
/// and an in-flight inbound/heartbeat path cannot resurrect it.
#[tokio::test]
async fn tg_destroy_thorough_idempotent_no_resurrect() {
    let (app, state) = test_app();
    let token = register(&app, "tgdestroy@test.com").await;
    let (s, v) = call(&app, "POST", "/api/telegram/sessions", Some(&token),
        Some(json!({"phone": "+8613900000000", "risk_ack": true}))).await;
    assert_eq!(s, StatusCode::OK, "{}", v);
    let id = v["id"].as_str().unwrap().to_string();
    let source_id = v["source_id"].as_str().unwrap().to_string();
    let (s, v) = call(&app, "POST", &format!("/api/telegram/sessions/{}/verify", id),
        Some(&token), Some(json!({"code": "12345"}))).await;
    assert_eq!(s, StatusCode::OK, "{}", v);
    assert_eq!(v["state"], "online");

    let (s, v) = call(&app, "DELETE", &format!("/api/telegram/sessions/{}", id),
        Some(&token), None).await;
    assert_eq!(s, StatusCode::OK, "{}", v);
    assert_eq!(v["destroyed"], true);
    assert_eq!(v["communities_deleted"], 2);

    // gone from list and store (session + source)
    let (_, list) = call(&app, "GET", "/api/telegram/sessions", Some(&token), None).await;
    assert_eq!(list.as_array().unwrap().len(), 0, "{}", list);
    let sid: uuid::Uuid = id.parse().unwrap();
    assert!(signal_inbox::store::get_typed::<signal_inbox::models::TgSession>(
        &*state.store, "tg_sessions", sid).await.is_none());
    let src_id: uuid::Uuid = source_id.parse().unwrap();
    assert!(signal_inbox::store::get_typed::<signal_inbox::models::Source>(
        &*state.store, "sources", src_id).await.is_none());

    // idempotent: second destroy still succeeds
    let (s, v) = call(&app, "DELETE", &format!("/api/telegram/sessions/{}", id),
        Some(&token), None).await;
    assert_eq!(s, StatusCode::OK, "{}", v);
    assert_eq!(v["already_destroyed"], true);

    // unknown id still 404
    let (s, _) = call(&app, "DELETE",
        &format!("/api/telegram/sessions/{}", uuid::Uuid::new_v4()),
        Some(&token), None).await;
    assert_eq!(s, StatusCode::NOT_FOUND);

    // same phone can create a fresh session (no lease ghost)
    let (s, v) = call(&app, "POST", "/api/telegram/sessions", Some(&token),
        Some(json!({"phone": "+8613900000000", "risk_ack": true}))).await;
    assert_eq!(s, StatusCode::OK, "{}", v);
    assert_ne!(v["id"].as_str().unwrap(), id);
}

/// QQ degraded (heartbeat stale across a server restart) recovers to
/// online as soon as the reverse WS reconnects / heartbeat resumes,
/// without human intervention.
#[tokio::test]
async fn qq_degraded_recovers_on_ws_reconnect_and_heartbeat() {
    let (app, state) = test_app();
    let token = register(&app, "qqrecover@test.com").await;
    let id = qq_setup(&app, &token).await;
    let inst_id: uuid::Uuid = id.parse().unwrap();

    // simulate post-deploy degraded with stale heartbeat
    let mut inst: signal_inbox::models::QqInstance = signal_inbox::store::get_typed(
        &*state.store, "qq_instances", inst_id).await.unwrap();
    inst.state = "degraded".into();
    inst.driver = "docker".into();
    inst.qq_uin = Some("123456".into());
    inst.last_heartbeat_ts = 1;
    signal_inbox::store::put_typed(&*state.store, "qq_instances",
        inst.id, inst.tenant_id, &inst).await;

    // WS reconnect alone recovers it
    signal_inbox::qq::mark_ws_connected(&state, inst_id).await;
    let inst: signal_inbox::models::QqInstance = signal_inbox::store::get_typed(
        &*state.store, "qq_instances", inst_id).await.unwrap();
    assert_eq!(inst.state, "online");
    assert!(inst.last_heartbeat_ts > 1);
    let src: signal_inbox::models::Source = signal_inbox::store::get_typed(
        &*state.store, "sources", inst.source_id).await.unwrap();
    assert_eq!(src.status, "online");

    // degrade again; a heartbeat meta_event also recovers it
    let mut inst = inst;
    inst.state = "degraded".into();
    signal_inbox::store::put_typed(&*state.store, "qq_instances",
        inst.id, inst.tenant_id, &inst).await;
    let out = signal_inbox::qq::handle_onebot_event(&state, inst_id, &json!({
        "post_type": "meta_event", "meta_event_type": "heartbeat",
    })).await;
    assert_eq!(out["reason"], "online", "{}", out);
    let inst: signal_inbox::models::QqInstance = signal_inbox::store::get_typed(
        &*state.store, "qq_instances", inst_id).await.unwrap();
    assert_eq!(inst.state, "online");
}

/// Kicked QQ (degraded, previously logged in): manual restart must
/// re-enter the QR flow, and an expired QR window must not archive a
/// known-uin instance the owner simply has not rescanned yet.
#[tokio::test]
async fn qq_degraded_restart_rescan_and_reaper_keeps_known_uin() {
    let (app, state) = test_app();
    let token = register(&app, "qqrescan@test.com").await;
    let id = qq_setup(&app, &token).await;
    let inst_id: uuid::Uuid = id.parse().unwrap();
    let mut inst: signal_inbox::models::QqInstance = signal_inbox::store::get_typed(
        &*state.store, "qq_instances", inst_id).await.unwrap();
    assert!(inst.qq_uin.is_some());
    inst.state = "degraded".into();
    signal_inbox::store::put_typed(&*state.store, "qq_instances",
        inst.id, inst.tenant_id, &inst).await;

    let (s, v) = call(&app, "POST", &format!("/api/qq/instances/{}/restart", id),
        Some(&token), Some(json!({}))).await;
    assert_eq!(s, StatusCode::OK, "restart degraded: {}", v);
    assert_eq!(v["state"], "awaiting_qr", "{}", v);

    // QR window expires unscanned: known-uin instance stays awaiting_qr
    let mut inst: signal_inbox::models::QqInstance = signal_inbox::store::get_typed(
        &*state.store, "qq_instances", inst_id).await.unwrap();
    inst.qr_expires_ts = 1;
    signal_inbox::store::put_typed(&*state.store, "qq_instances",
        inst.id, inst.tenant_id, &inst).await;
    signal_inbox::qq::reap_expired_qr(&state).await;
    let inst: signal_inbox::models::QqInstance = signal_inbox::store::get_typed(
        &*state.store, "qq_instances", inst_id).await.unwrap();
    assert_eq!(inst.state, "awaiting_qr");
    assert!(inst.qr_expires_ts > 1);
}

#[tokio::test]
async fn channels_llm_settings_and_audit_filter() {
    let (app, _state) = test_app();
    let token = register(&app, "chan@example.com").await;
    let qq_id = qq_setup(&app, &token).await;
    // channels: QQ instance once (no duplicate source), status from instance
    let (s, v) = call(&app, "GET", "/api/channels", Some(&token), None).await;
    assert_eq!(s, StatusCode::OK, "{}", v);
    let chans = v.as_array().unwrap();
    assert_eq!(chans.iter().filter(|c| c["kind"] == "qq").count(), 1, "{}", v);
    let qq = chans.iter().find(|c| c["kind"] == "qq").unwrap();
    assert_eq!(qq["channel_id"], qq_id);
    assert_eq!(qq["status"], "online");
    assert_eq!(qq["communities_enabled"], 1);
    // health agrees with channel status
    let (_, h) = call(&app, "GET", "/api/health/connections", Some(&token), None).await;
    assert!(h.as_array().unwrap().iter()
        .any(|c| c["kind"] == "qq" && c["status"] == "online"), "{}", h);
    // LLM settings: key encrypted + masked, blank keeps old, clear works
    let (s, v) = call(&app, "PUT", "/api/llm-settings", Some(&token), Some(json!({
        "base_url": "https://api.example.com/v1", "model": "m1",
        "api_key": "sk-secret9999", "enabled": true }))).await;
    assert_eq!(s, StatusCode::OK, "{}", v);
    assert_eq!(v["configured"], true);
    assert_eq!(v["api_key_masked"], "sk-…9999");
    assert!(!v.to_string().contains("secret9999"));
    let (_, v) = call(&app, "PUT", "/api/llm-settings", Some(&token), Some(json!({
        "base_url": "https://api.example.com/v1", "model": "m2", "enabled": true }))).await;
    assert_eq!(v["api_key_masked"], "sk-…9999", "blank key keeps old: {}", v);
    let (_, v) = call(&app, "PUT", "/api/llm-settings", Some(&token), Some(json!({
        "clear_api_key": true }))).await;
    assert_eq!(v["configured"], false);
    // SSRF base_url rejected
    let (s, _) = call(&app, "PUT", "/api/llm-settings", Some(&token), Some(json!({
        "base_url": "https://169.254.169.254/v1" }))).await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
    // audit filter by action
    let (_, v) = call(&app, "GET", "/api/audit-logs?action=llm.", Some(&token), None).await;
    assert!(v.as_array().unwrap().iter()
        .all(|l| l["action"].as_str().unwrap().contains("llm.")), "{}", v);
    assert!(!v.as_array().unwrap().is_empty());
    // alert settings threshold/cooldown roundtrip
    let (_, v) = call(&app, "PUT", "/api/alert-settings", Some(&token), Some(json!({
        "web_push_enabled": true, "high_score_threshold": 80,
        "cooldown_minutes": 15, "alert_on_health": false }))).await;
    assert_eq!(v["high_score_threshold"], 80);
    assert_eq!(v["cooldown_minutes"], 15);
    assert_eq!(v["alert_on_health"], false);
}

/// socket.io realtime: JWT handshake auth, tenant-room isolation,
/// lead.created push over a real socket (engine.io v4 websocket).
#[tokio::test]
async fn socketio_realtime_tenant_isolation() {
    use futures_util::{SinkExt, StreamExt};
    let mut config = Config::default();
    config.demo_mode = true;
    config.spawn_background = false;
    let state = AppState::memory(config);
    let app = build_app(state.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let base = format!("http://{}", addr);
    let http = reqwest::Client::new();
    let reg = |email: &'static str| {
        let (http, base) = (http.clone(), base.clone());
        async move {
            let v: Value = http.post(format!("{}/api/auth/register", base))
                .json(&json!({"tenant_name": "t", "email": email, "password": "secret123"}))
                .send().await.unwrap().json().await.unwrap();
            v["token"].as_str().unwrap().to_string()
        }
    };
    let token_a = reg("sio-a@test.com").await;
    let token_b = reg("sio-b@test.com").await;

    // engine.io websocket connect + socket.io namespace connect with auth
    async fn sio_connect(addr: std::net::SocketAddr, token: &str)
        -> tokio_tungstenite::WebSocketStream<
            tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>
    {
        let (mut ws, _) = tokio_tungstenite::connect_async(
            format!("ws://{}/socket.io/?EIO=4&transport=websocket", addr))
            .await.unwrap();
        // engine.io open packet
        let open = ws.next().await.unwrap().unwrap();
        assert!(open.to_text().unwrap().starts_with('0'), "open: {}", open);
        ws.send(tokio_tungstenite::tungstenite::Message::Text(
            format!("40{{\"token\":\"{}\"}}", token))).await.unwrap();
        ws
    }
    async fn next_packet(ws: &mut (impl futures_util::StreamExt<
        Item = Result<tokio_tungstenite::tungstenite::Message,
            tokio_tungstenite::tungstenite::Error>> + Unpin), secs: u64)
        -> Option<String>
    {
        // skip engine.io ping/pong packets ("2"/"3")
        loop {
            match tokio::time::timeout(std::time::Duration::from_secs(secs), ws.next()).await {
                Ok(Some(Ok(m))) => {
                    let t = m.to_text().ok().map(|s| s.to_string());
                    if t.as_deref() == Some("2") || t.as_deref() == Some("3") { continue; }
                    return t;
                }
                _ => return None,
            }
        }
    }

    // bad JWT -> connect_error (44...), never ready
    let mut bad = sio_connect(addr, "not-a-token").await;
    let p = next_packet(&mut bad, 3).await.expect("connect_error packet");
    assert!(p.starts_with("44"), "bad token packet: {}", p);
    drop(bad);

    // tenant A + B both connect and get ready
    let mut ws_a = sio_connect(addr, &token_a).await;
    let mut ws_b = sio_connect(addr, &token_b).await;
    for ws in [&mut ws_a, &mut ws_b] {
        let mut got_ready = false;
        for _ in 0..4 {
            match next_packet(ws, 3).await {
                Some(p) if p.contains("\"ready\"") => { got_ready = true; break; }
                Some(_) => continue,
                None => break,
            }
        }
        assert!(got_ready, "ready event expected");
    }

    // A creates a lead via manual submit -> lead.created + notify to A only
    let v: Value = http.post(format!("{}/api/manual/submit", base))
        .bearer_auth(&token_a)
        .json(&json!({"text": "求推荐靠谱的海外仓，多少钱？急"}))
        .send().await.unwrap().json().await.unwrap();
    assert_eq!(v["is_lead"], true, "{}", v);

    let mut a_events: Vec<String> = vec![];
    for _ in 0..6 {
        match next_packet(&mut ws_a, 3).await {
            Some(p) => {
                a_events.push(p);
                if a_events.iter().any(|e| e.contains("\"lead.created\""))
                    && a_events.iter().any(|e| e.contains("\"notify\"")) { break; }
            }
            None => break,
        }
    }
    assert!(a_events.iter().any(|p| p.contains("\"lead.created\"")),
        "A should get lead.created: {:?}", a_events);
    assert!(a_events.iter().any(|p| p.contains("\"notify\"")),
        "A should get notify: {:?}", a_events);

    // B receives nothing for A's lead (tenant room isolation)
    let leaked = next_packet(&mut ws_b, 1).await;
    assert!(leaked.is_none()
        || !leaked.as_deref().unwrap_or("").contains("lead"),
        "B must not see A's lead: {:?}", leaked);
}

/// TG one-submit login (mock 2FA account, code 54321 / password
/// "2fa-pass"): code+password together goes straight online; code-only
/// parks in awaiting_password; FLOOD_WAIT refuses verify locally with
/// retry_after_secs and does not consume further attempts.
#[tokio::test]
async fn tg_one_submit_2fa_and_flood_guard() {
    let (app, _state) = test_app();
    // one TG account per tenant quota: each scenario gets its own tenant
    let mut n = 0;
    let mut mk = |phone: &'static str| {
        n += 1;
        let (app, email) = (app.clone(), format!("tg2fa{}@test.com", n));
        async move {
            let token = register(&app, &email).await;
            let (s, v) = call(&app, "POST", "/api/telegram/sessions", Some(&token),
                Some(json!({"phone": phone, "risk_ack": true}))).await;
            assert_eq!(s, StatusCode::OK, "{}", v);
            (token, v["id"].as_str().unwrap().to_string())
        }
    };
    // code + password in ONE submit -> online, no second prompt
    let (token, id) = mk("+8613700000001").await;
    let (s, v) = call(&app, "POST", &format!("/api/telegram/sessions/{}/verify", id),
        Some(&token), Some(json!({"code": "54321", "password": "2fa-pass"}))).await;
    assert_eq!(s, StatusCode::OK, "{}", v);
    assert_eq!(v["state"], "online", "one-submit must finish: {}", v);
    // code only -> awaiting_password with hint, then password only -> online
    let (token, id) = mk("+8613700000002").await;
    let (s, v) = call(&app, "POST", &format!("/api/telegram/sessions/{}/verify", id),
        Some(&token), Some(json!({"code": "54321"}))).await;
    assert_eq!(s, StatusCode::OK, "{}", v);
    assert_eq!(v["state"], "awaiting_password");
    assert_eq!(v["password_hint"], "mock");
    let (s, v) = call(&app, "POST", &format!("/api/telegram/sessions/{}/verify", id),
        Some(&token), Some(json!({"code": "", "password": "2fa-pass"}))).await;
    assert_eq!(s, StatusCode::OK, "{}", v);
    assert_eq!(v["state"], "online");
    // wrong password in one submit -> INVALID_PASSWORD, stays password stage
    let (token, id) = mk("+8613700000003").await;
    let (s, v) = call(&app, "POST", &format!("/api/telegram/sessions/{}/verify", id),
        Some(&token), Some(json!({"code": "54321", "password": "nope"}))).await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "{}", v);
    assert_eq!(v["error"]["code"], "INVALID_PASSWORD");
    // flood: trigger, then verify is refused with remaining seconds
    let (token, id) = mk("+8613700000004").await;
    let (s, v) = call(&app, "POST", &format!("/api/telegram/sessions/{}/verify", id),
        Some(&token), Some(json!({"code": "99999"}))).await;
    assert_eq!(s, StatusCode::TOO_MANY_REQUESTS, "{}", v);
    assert_eq!(v["error"]["code"], "FLOOD_WAIT");
    assert!(v["error"]["retry_after_secs"].as_i64().unwrap() > 0, "{}", v);
    let (s, v) = call(&app, "POST", &format!("/api/telegram/sessions/{}/verify", id),
        Some(&token), Some(json!({"code": "12345"}))).await;
    assert_eq!(s, StatusCode::TOO_MANY_REQUESTS, "flood guard must refuse: {}", v);
    assert!(v["error"]["retry_after_secs"].as_i64().unwrap() > 0, "{}", v);
    // channel view exposes the countdown for the frontend
    let (_, chans) = call(&app, "GET", "/api/channels", Some(&token), None).await;
    let ch = chans.as_array().unwrap().iter()
        .find(|c| c["channel_id"] == id).unwrap();
    assert!(ch["flood_wait_remaining_secs"].as_i64().unwrap() > 0, "{}", ch);
}

/// Settings roundtrip: PUT then GET must return the saved values
/// (plaintext except api_key, which is masked). Regression: llm_settings
/// had no Postgres table mapping, so saved config vanished on GET in
/// production while PUT responses looked fine.
#[tokio::test]
async fn settings_put_get_roundtrip() {
    let (app, _state) = test_app();
    let token = register(&app, "settings@test.com").await;
    // LLM
    let (s, _) = call(&app, "PUT", "/api/llm-settings", Some(&token), Some(json!({
        "base_url": "https://llm.example.com/v1", "model": "gpt-x",
        "api_key": "sk-roundtrip1234", "enabled": true }))).await;
    assert_eq!(s, StatusCode::OK);
    let (s, v) = call(&app, "GET", "/api/llm-settings", Some(&token), None).await;
    assert_eq!(s, StatusCode::OK, "{}", v);
    assert_eq!(v["configured"], true, "{}", v);
    assert_eq!(v["base_url"], "https://llm.example.com/v1");
    assert_eq!(v["model"], "gpt-x");
    assert_eq!(v["enabled"], true);
    assert_eq!(v["api_key_masked"], "sk-…1234");
    assert!(!v.to_string().contains("roundtrip1234"));
    // Alert settings (wecom url + email + thresholds)
    let (s, _) = call(&app, "PUT", "/api/alert-settings", Some(&token), Some(json!({
        "wecom_webhook_url": "https://qyapi.weixin.qq.com/cgi-bin/webhook/send?key=abc",
        "email": "ops@example.com", "web_push_enabled": true,
        "high_score_threshold": 85, "cooldown_minutes": 45,
        "alert_on_health": false }))).await;
    assert_eq!(s, StatusCode::OK);
    let (s, v) = call(&app, "GET", "/api/alert-settings", Some(&token), None).await;
    assert_eq!(s, StatusCode::OK, "{}", v);
    assert_eq!(v["wecom_webhook_url"],
        "https://qyapi.weixin.qq.com/cgi-bin/webhook/send?key=abc");
    assert_eq!(v["email"], "ops@example.com");
    assert_eq!(v["high_score_threshold"], 85);
    assert_eq!(v["cooldown_minutes"], 45);
    assert_eq!(v["alert_on_health"], false);
    // Offer profile
    let (s, _) = call(&app, "PUT", "/api/offer-profile", Some(&token), Some(json!({
        "content": "我们做海外仓", "hook": "私聊我报价",
        "forbidden_words": ["最低价", "包过"] }))).await;
    assert_eq!(s, StatusCode::OK);
    let (s, v) = call(&app, "GET", "/api/offer-profile", Some(&token), None).await;
    assert_eq!(s, StatusCode::OK, "{}", v);
    assert_eq!(v["content"], "我们做海外仓");
    assert_eq!(v["hook"], "私聊我报价");
    assert_eq!(v["forbidden_words"], json!(["最低价", "包过"]));
}

async fn webchat_flow(app:Router,st:AppState){
 let token=register(&app,"support@example.test").await;
 let other=register(&app,"other@example.test").await;
 let owner=Some(token.as_str());
 let (status,site)=call(&app,"POST","/api/webchat/sites",owner,Some(json!({"name":"Shop","wechat":["wx123"]}))).await;
 assert_eq!(status,200,"{site}");
 let id=&site["id"];
 for logo in ["data:image/svg+xml;base64,PHN2Zy8+", "data:image/webp;base64,broken", "javascript:example()"]{
     assert_eq!(call(&app,"POST","/api/webchat/sites",owner,Some(json!({"id":id,"logo":logo}))).await.0,400);
 }
 let png="iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=";
 let update=json!({"id":id,"logo":format!("data:image/png;base64, \n{png}")});
 let saved=call(&app,"POST","/api/webchat/sites",owner,Some(update)).await;
 assert_eq!(saved.0,200);
 assert_eq!(saved.1["logo"],format!("data:image/png;base64,{png}"));
 let raw=call(&app,"POST","/api/webchat/sites",owner,Some(json!({"id":id,"logo":png}))).await;
 assert_eq!(raw.1["logo"],saved.1["logo"]);
 let mismatch=json!({"id":id,"logo":format!("data:image/webp;base64,{png}")});
 assert_eq!(call(&app,"POST","/api/webchat/sites",owner,Some(mismatch)).await.0,400);
 let too_large=json!({"id":id,"logo":format!("data:image/png;base64,{}{}", &png[..32],"A".repeat(350000))});
 assert_eq!(call(&app,"POST","/api/webchat/sites",owner,Some(too_large)).await.0,400);
 let read_key=format!("/api/webchat/sites/{}/signing-key",id.as_str().unwrap());
 let initial=site["signing_key"].as_str().unwrap();
 let recovered=call(&app,"POST",&read_key,owner,None).await;
 assert_eq!(recovered.0,200);
 assert!(recovered.1["signing_key"]==initial);
 assert_eq!(call(&app,"POST",&read_key,Some(&other),None).await.0,404);
 let member=signal_inbox::auth::issue_token(&st.config.jwt_secret,uuid::Uuid::new_v4(),site["tenant"].as_str().unwrap().parse().unwrap(),"member");
 assert_eq!(call(&app,"POST",&read_key,Some(&member),None).await.0,403);
 assert!(!call(&app,"GET","/api/webchat/sites",owner,None).await.1.to_string().contains(initial));
 assert!(!call(&app,"GET","/api/export",owner,None).await.1.to_string().contains(initial));
 let (_,me)=call(&app,"GET","/api/me",owner,None).await;
 let tid=me["tenant"]["id"].as_str().unwrap().parse().unwrap();
 let (_,guest)=call(&app,"POST","/api/public/chat/session",None,Some(json!({"site":id,"platform":"wechat","app_id":"wx123"}))).await;
 let auth=guest["token"].as_str();assert!(auth.is_some(),"{guest}");
 let msg="/api/public/chat/messages";
 let conv="/api/webchat/conversations";
 let body=json!({"text":"求推荐 TikTok Shop ERP 预算5000元","client_id":"unique"});
 let (s,m)=call(&app,"POST",msg,auth,Some(body.clone())).await;
 assert_eq!(s,200,"{m}");
 assert_eq!(call(&app,"POST",msg,auth,Some(body)).await.1["id"],m["id"]);
 assert_eq!(call(&app,"GET",conv,auth,None).await.0,401);
 assert_eq!(call(&app,"GET",msg,owner,None).await.0,401);
 signal_inbox::webchat::run_tasks(&st,tid).await;
 assert_eq!(call(&app,"GET",msg,auth,None).await.1["status"],"offline");
 assert_eq!(call(&app,"GET","/api/leads",owner,None).await.1["total"],0);
 let claim=json!({"action":"claim","conversation":m["conversation"]});
 let denied=call(&app,"POST","/api/public/chat/session",None,Some(json!({"site":id,"platform":"web","origin":"https://not-allowed.example"}))).await;
 assert_eq!(denied.0,403);
 assert_eq!(call(&app,"POST",conv,Some(&other),Some(claim.clone())).await.0,404);
 let (a,b)=tokio::join!(call(&app,"POST",conv,owner,Some(claim.clone())),call(&app,"POST",conv,owner,Some(claim)));
 assert!(matches!((a.0.as_u16(),b.0.as_u16()),(200,409)|(409,200)),"{a:?}{b:?}");
 assert_eq!(call(&app,"POST","/api/webchat/messages",owner,Some(json!({"conversation":m["conversation"],"client_id":"reply","text":"Hi"}))).await.0,200);
 assert_eq!(call(&app,"GET",msg,auth,None).await.1["unread"],1);
 let bind=|bound:bool|json!({"id":id,"bound":bound});
 assert_eq!(call(&app,"POST","/api/webchat/sites",owner,Some(bind(true))).await.0,200);
 let channels=call(&app,"GET","/api/channels",owner,None).await.1;
 assert_eq!(channels[0]["kind"],"webchat");
 assert_eq!(channels[0]["logo"],saved.1["logo"]);
 assert!(!channels.to_string().contains(initial));
 assert!(!call(&app,"GET","/api/channels",Some(&other),None).await.1.to_string().contains(png));
 call(&app,"POST",msg,auth,Some(json!({"text":"求推荐 TikTok Shop ERP 预算5000元","client_id":"second"}))).await;
 signal_inbox::webchat::run_tasks(&st,tid).await;
 signal_inbox::pipeline::process_pending(&st).await;
 let leads=call(&app,"GET","/api/leads",owner,None).await.1;
 assert_eq!(leads["items"][0]["platform"],"webchat","{leads}");
 let action=json!({"action":"lead","conversation":m["conversation"]});
 assert_eq!(call(&app,"POST",conv,owner,Some(action.clone())).await.1["lead_id"],leads["items"][0]["id"]);
 call(&app,"POST","/api/webchat/sites",owner,Some(bind(false))).await;
 assert_eq!(call(&app,"POST",conv,owner,Some(action)).await.0,409);
 let history=call(&app,"GET",msg,auth,None).await.1;
 let rows=history["messages"].as_array().unwrap();
 assert_eq!(rows.len(),3);
 let mid=rows[1]["id"].as_str().unwrap();
 for (direction,expected) in [("before",0usize),("after",2usize)]{
     let page=call(&app,"GET",&format!("{msg}?{direction}={mid}"),auth,None).await.1;
     assert_eq!(page["messages"],json!([rows[expected]]));
 }
 let signed=|n:i64|{
 let payload=json!({"site":id,"member":"alice","exp":signal_inbox::util::now_ts()+120,"nonce":n}).to_string();
 let sig=signal_inbox::util::hmac_sha256_hex(site["signing_key"].as_str().unwrap(),payload.as_bytes());
 json!({"site":id,"platform":"h5","identity":{"payload":payload,"signature":sig}})
 };
 let path="/api/public/chat/session";
 let proof=signed(1);
 let user=call(&app,"POST",path,None,Some(proof.clone())).await.1;
 assert_eq!(call(&app,"POST",path,None,Some(proof)).await.0,401);
 assert_eq!(call(&app,"POST",path,None,Some(signed(2))).await.1["visitor"],user["visitor"]);
 assert_eq!(call(&app,"GET",msg,user["token"].as_str(),None).await.1["messages"],json!([]));
 call(&app,"POST","/api/public/chat/logout",auth,Some(json!({}))).await;
 assert_eq!(call(&app,"GET",msg,auth,None).await.0,401);
}
#[tokio::test]
async fn webchat_memory(){let (app,state)=test_app();webchat_flow(app,state).await}
#[cfg(feature="postgres")]
#[tokio::test]
async fn webchat_database(){
 if let Ok(url)=std::env::var("TEST_DATABASE_URL"){
 let pg=signal_inbox::store::PostgresStore::connect(&url).await.unwrap();
 let state=AppState::new(Config::default(),std::sync::Arc::new(pg));
 webchat_flow(build_app(state.clone()),state).await;
 }
}

#[tokio::test]
async fn webchat_grounded_ai_and_takeover() {
    use axum::{routing::post,Json};
    use signal_inbox::webchat::run_tasks;
    let port=tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr=port.local_addr().unwrap();
    let started=std::sync::Arc::new(tokio::sync::Notify::new());
    let signal=started.clone();
    let llm=Router::new().route("/chat/completions",post(move |Json(req):Json<Value>|async move {
        let content=req["messages"][1]["content"].as_str().unwrap();
        assert!(content.contains("14 days"));
        if content.contains("delay"){
            signal.notify_one();
            tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        }
        Json(json!({"choices":[{"message":{"content":r#"{"answer":"Returns within 14 days.","quote":"14 days"}"#}}]}))
    }));
    let server=tokio::spawn(async move{axum::serve(port,llm).await.unwrap()});
    let mut cfg=Config::default();
    cfg.llm_base_url=Some(format!("http://{addr}"));
    cfg.llm_api_key=Some("fixture".into());
    let st=AppState::memory(cfg);
    let app=build_app(st.clone());
    let token=register(&app,"grounded@example.test").await;
    let auth=Some(token.as_str());
    let site=call(&app,"POST","/api/webchat/sites",auth,Some(json!({"name":"Returns"}))).await.1;
    let key=&site["id"];
    let tid=site["tenant"].as_str().unwrap().parse().unwrap();
    let kb=json!({"title":"Returns","text":"Returns allowed for 14 days","published":true,"site":key});
    assert_eq!(call(&app,"POST","/api/webchat/knowledge",auth,Some(kb)).await.0,200);
    let guest=call(&app,"POST","/api/public/chat/session",None,Some(json!({"site":key,"platform":"h5"}))).await.1;
    let g=guest["token"].as_str();
    let path="/api/public/chat/messages";
    call(&app,"POST",path,g,Some(json!({"client_id":"a","text":"Returns?"}))).await;
    run_tasks(&st,tid).await;
    let chat=call(&app,"GET",path,g,None).await.1;
    assert_eq!(chat["messages"][1]["role"],"ai","{chat}");
    call(&app,"POST",path,g,Some(json!({"client_id":"b","text":"Returns delay?"}))).await;
    let takeover=async{
        tokio::time::timeout(std::time::Duration::from_secs(3),started.notified()).await.unwrap();
        assert_eq!(call(&app,"POST","/api/webchat/conversations",auth,Some(json!({"conversation":chat["conversation"],"action":"claim"}))).await.0,200);
    };
    tokio::join!(run_tasks(&st,tid),takeover);
    let after=call(&app,"GET",path,g,None).await.1;
    assert_eq!(after["status"],"human");
    assert_eq!(after["messages"].as_array().unwrap().len(),3);
    // An intervening claim must invalidate a slow automatic reply, even after release.
    let instance=qq_setup(&app,&token).await;
    let info=call(&app,"GET","/api/dialogs",auth,None).await.1;
    let form=json!({"mode":"auto","site":key,"ack":true,"auto_ack":true,"source":info["sources"][0]["id"],"peer":"42","kind":"private"});
    let r=call(&app,"POST","/api/dialogs",auth,Some(form)).await.1;
    let path=format!("/api/dialogs/{}",r["id"].as_str().unwrap());
    let msg=json!({"post_type":"message","message_type":"private","user_id":42,"message_id":22,"raw_message":"Returns delay?"});
    signal_inbox::qq::handle_onebot_event(&st,instance.parse().unwrap(),&msg).await;
    tokio::time::timeout(std::time::Duration::from_secs(3),started.notified()).await.unwrap();
    for op in ["claim","release"]{
        assert_eq!(call(&app,"POST",&path,auth,Some(json!({"action":op}))).await.0,200);
    }
    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    assert_eq!(call(&app,"GET",&path,auth,None).await.1["messages"].as_array().unwrap().len(),1);
    server.abort();
}

#[tokio::test]
async fn channel_permission_quoted_send_and_revocation() {
 let (app,st)=test_app();
 channel_flow(app,st).await;
}
#[cfg(feature="postgres")]
#[tokio::test]
async fn channel_postgres() {
 if let Ok(url)=std::env::var("TEST_DATABASE_URL"){
    let pg=signal_inbox::store::PostgresStore::connect(&url).await.unwrap();
    let mut config=Config::default();
    config.docker_enabled="false".into();
    let st=AppState::new(config,std::sync::Arc::new(pg));
    channel_flow(build_app(st.clone()),st).await;
 }
}
async fn channel_flow(app:Router,st:AppState){
 let tok=register(&app,"operator@test.local").await;let auth=Some(tok.as_str());
 let other=register(&app,"another@test.local").await;
 let instance=qq_setup(&app,&tok).await;
 let index=call(&app,"GET","/api/dialogs",auth,None).await.1;
 let source=&index["sources"][0]["id"];
 let mut body=json!({"source":source,"peer":"10001","kind":"group","mode":"manual"});
 assert_eq!(call(&app,"POST","/api/dialogs",auth,Some(body.clone())).await.0,403);
 body["ack"]=json!(true);
 let (s,r)=call(&app,"POST","/api/dialogs",auth,Some(body.clone())).await;
 assert_eq!(s,200,"{r}");
 let path=format!("/api/dialogs/{}",r["id"].as_str().unwrap());
 assert_eq!(call(&app,"GET",&path,Some(&other),None).await.0,404);
 let event=group_event(10001,42,445,"在吗");
 let iid=instance.parse().unwrap();
 for _ in 0..2{assert_eq!(signal_inbox::qq::handle_onebot_event(&st,iid,&event).await["reason"],"dialog")}
 let data=call(&app,"GET",&path,auth,None).await.1;
 assert_eq!(data["messages"].as_array().unwrap().len(),1);
 let manual=json!({"action":"lead","message":data["messages"][0]["id"]});
 let lead=call(&app,"POST",&path,auth,Some(manual.clone())).await.1;
 assert!(lead["lead_id"].is_string(),"{lead}");
 assert_eq!(call(&app,"POST",&path,auth,Some(manual)).await.1["lead_id"],lead["lead_id"]);
 let response=json!({"action":"send","text":"[CQ:at,qq=all]","reply":data["messages"][0]["id"],"client_id":"first-reply"});
 assert_eq!(call(&app,"POST",&path,auth,Some(response.clone())).await.0,403);
 assert_eq!(call(&app,"POST",&path,auth,Some(json!({"action":"claim"}))).await.0,200);
 let (sender,mut rx)=tokio::sync::mpsc::unbounded_channel();
 st.qq_ws.lock().unwrap().insert(iid,(1,sender));
 let gateway=async{
    let frame=tokio::time::timeout(std::time::Duration::from_secs(3),rx.recv()).await.unwrap().unwrap();
    let frame:Value=serde_json::from_str(&frame).unwrap();
    assert_eq!(frame["action"],"send_group_msg");
    assert_eq!(frame["params"]["group_id"],10001);
    assert_eq!(frame["params"]["message"][0]["data"]["id"],"445");
    assert_eq!(frame["params"]["message"][1]["type"],"text");
    signal_inbox::qq::handle_onebot_event(&st,iid,&json!({"echo":frame["echo"],"status":"ok","retcode":0,"data":{"message_id":456}})).await;
 };
 let ((_,sent),_)=tokio::join!(call(&app,"POST",&path,auth,Some(response.clone())),gateway);
 assert_eq!(sent["state"],"sent","{sent}");
 assert_eq!(call(&app,"POST",&path,auth,Some(response)).await.1["id"],sent["id"]);
 assert!(rx.try_recv().is_err());
 assert_eq!(call(&app,"POST",&path,auth,Some(json!({"action":"off"}))).await.0,200);
 assert_eq!(call(&app,"POST",&path,auth,Some(json!({"action":"claim"}))).await.0,403);
 assert_eq!(call(&app,"POST","/api/dialogs",auth,Some(body)).await.0,409);
}

#[tokio::test]
async fn telegram_enrolled_private_chat() {
    use signal_inbox::telegram::{handle_inbound,TgInbound};
    use signal_inbox::store::get_typed;
    let (app,st)=test_app();
    let token=register(&app,"tg-operator@test.local").await;
    let auth=Some(token.as_str());
    let session=call(&app,"POST","/api/telegram/sessions",auth,Some(json!({"phone":"+8613800000000","risk_ack":true}))).await.1;
    let sid=session["id"].as_str().unwrap();
    let path=format!("/api/telegram/sessions/{sid}/verify");
    assert_eq!(call(&app,"POST",&path,auth,Some(json!({"code":"12345"}))).await.0,200);
    let s=get_typed::<signal_inbox::models::TgSession>(&*st.store,"tg_sessions",sid.parse().unwrap()).await.unwrap();
    let mut form=json!({"source":s.source_id,"kind":"private","peer":"42","mode":"assist","ack":true});
    assert_eq!(call(&app,"POST","/api/dialogs",auth,Some(form.clone())).await.0,403);
    form["mode"]=json!("manual");
    let r=call(&app,"POST","/api/dialogs",auth,Some(form)).await.1;
    let path=format!("/api/dialogs/{}",r["id"].as_str().unwrap());
    let msg=|chat_id|TgInbound{chat_kind:"user".into(),chat_id,chat_name:"client".into(),author_external_id:chat_id.to_string(),author_name:"Anna".into(),text:"hello".into(),external_msg_id:"100".into(),occurred_at:1,outgoing:false};
    let body=json!({"action":"send","text":"Hi","client_id":"tg-reply-1"});
    assert_eq!(call(&app,"POST",&path,auth,Some(json!({"action":"claim"}))).await.0,200);
    assert_eq!(call(&app,"POST",&path,auth,Some(body.clone())).await.0,403);
    assert_eq!(handle_inbound(&st,&s,msg(43)).await,"private_dropped");
    assert_eq!(handle_inbound(&st,&s,msg(42)).await,"dialog");
    assert_eq!(call(&app,"POST",&path,auth,Some(body)).await.1["state"],"simulated");
    assert_eq!(call(&app,"GET",&path,auth,None).await.1["messages"].as_array().unwrap().len(),2);
    assert_eq!(call(&app,"POST",&path,auth,Some(json!({"action":"off"}))).await.0,200);
    assert_eq!(handle_inbound(&st,&s,msg(42)).await,"private_dropped");
}

#[tokio::test]
async fn storage_and_audit_memory() {
    let (app, st)=test_app();
    settings_flow(app, st).await;
}
#[cfg(feature="postgres")]
#[tokio::test]
async fn storage_and_audit_postgres() {
    if let Ok(url)=std::env::var("TEST_DATABASE_URL"){
        let pg=signal_inbox::store::PostgresStore::connect(&url).await.unwrap();
        let st=AppState::new(Config::default(),std::sync::Arc::new(pg));
        settings_flow(build_app(st.clone()), st).await;
    }
}
async fn settings_flow(app:Router, st:AppState) {
    use signal_inbox::auth::{issue_token, verify_token};
    use uuid::Uuid;
    let token=register(&app,&format!("{}@example.test",Uuid::new_v4())).await;
    let t=verify_token(&st.config.jwt_secret,&token).unwrap().tid;
    let auth=Some(token.as_str());
    let member=issue_token(&st.config.jwt_secret,Uuid::new_v4(),t,"member");
    let other_id=Uuid::new_v4();
    let other=issue_token(&st.config.jwt_secret,Uuid::new_v4(),other_id,"owner");
    let path="/api/s3c-settings";
    let (_,defaults)=call(&app,"GET",path,auth,None).await;
    let mut body=json!({"base_url":defaults["base_url"],"bucket":"assets","prefix":"trial/","token":"private-storage-value"});
    assert_eq!(call(&app,"PUT",path,Some(&member),Some(body.clone())).await.0,403);
    assert_eq!(call(&app,"PUT",path,auth,Some(body.clone())).await.0,200);
    let record=st.store.get("s3c_settings",t).await.unwrap();
    assert!(record["secret"].as_str().unwrap().starts_with("v1:"));
    assert!(!record.to_string().contains("private-storage-value"));
    body["token"]=json!("");
    assert_eq!(call(&app,"PUT",path,auth,Some(body.clone())).await.0,200);
    body["base_url"]=json!("https://untrusted.invalid");
    assert_eq!(call(&app,"PUT",path,auth,Some(body)).await.0,400);
    let (_,view)=call(&app,"GET",path,auth,None).await;
    assert_eq!(view["prefix"],"trial");
    assert!(view["secret"].is_null() && view["token"].is_null());
    assert_ne!(call(&app,"GET",path,Some(&other),None).await.1["source"],"tenant");
    assert!(!call(&app,"GET","/api/audit-logs",auth,None).await.1.to_string().contains("private-storage-value"));
    assert_eq!(call(&app,"DELETE",path,auth,None).await.0,200);
    assert_eq!(call(&app,"GET",path,auth,None).await.1,defaults);
    for tid in [t,t,t,other_id] {
        let id=Uuid::new_v4();
        st.store.put("audit_logs",id,tid,json!({"id":id,"tenant_id":tid,"action":"zz.event","detail":{"long":"x".repeat(300)},"created_at":"2020-01-02T12:00:00Z"})).await;
    }
    let page="/api/audit-logs?page=1&action=zz.&from=2020-01-02&to=2020-01-02&limit=2";
    let (status,a)=call(&app,"GET",page,auth,None).await;
    assert_eq!(status,200,"{a}");
    let items=a["items"].as_array().unwrap();
    assert_eq!(items.len(),2);
    assert!(items[0]["detail"].is_null());
    assert_eq!(items[0]["preview"].as_str().unwrap().len(),100);
    let detail=format!("/api/audit-logs/{}",items[0]["id"].as_str().unwrap());
    assert_eq!(call(&app,"GET",&detail,Some(&other),None).await.0,404);
    let next=format!("{page}&cursor={}",a["next_cursor"].as_str().unwrap());
    let b=call(&app,"GET",&next,auth,None).await.1;
    assert_eq!(b["items"].as_array().unwrap().len(),1);
    assert!(!items.contains(&b["items"][0]));
    assert!(b["next_cursor"].is_null());
    signal_inbox::audit::scheduled(&st,t).await.unwrap();
    assert_eq!(call(&app,"GET",&detail,auth,None).await.1["detail"]["long"].as_str().unwrap().len(),300);
    let rule=json!({"days":7,"enabled":true});
    assert_eq!(call(&app,"PUT","/api/audit-settings",Some(&member),Some(rule.clone())).await.0,403);
    assert_eq!(call(&app,"POST","/api/audit-cleanup",auth,Some(rule.clone())).await.0,400);
    assert_eq!(call(&app,"PUT","/api/audit-settings",auth,Some(rule)).await.0,200);
    signal_inbox::audit::scheduled(&st,t).await.unwrap();
    assert_eq!(call(&app,"GET",&detail,auth,None).await.0,404);
    assert_eq!(call(&app,"GET",page,Some(&other),None).await.1["items"].as_array().unwrap().len(),1);
    assert_eq!(call(&app,"GET","/api/audit-logs?action=audit.cleaned",auth,None).await.1[0]["detail"]["deleted"],3);
    assert_eq!(call(&app,"POST","/api/audit-cleanup",Some(&other),Some(json!({"days":1,"confirm":true}))).await.1["deleted"],1);
}
