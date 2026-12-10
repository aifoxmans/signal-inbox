//! QQ Mode-B: OneBot v11 reverse-WS gateway + instance manager.
//! Read-only by construction: the gateway only ever dispatches
//! get_login_info / get_group_list; any send-class action is hard-rejected
//! (403 ACTION_FORBIDDEN) and audited. Private messages are dropped.

use crate::error::*;
use crate::models::*;
use crate::pipeline;
use crate::store::*;
use crate::util::*;
use crate::AppState;
use axum::{extract::{Query, State, WebSocketUpgrade}, http::{HeaderMap, StatusCode},
           response::IntoResponse, Json};
use futures_util::{SinkExt, StreamExt};
use std::collections::HashMap;
use uuid::Uuid;

pub const MOCK_GROUPS: &[(&str, &str)] = &[
    ("10001", "跨境卖家交流群"),
    ("10002", "TikTok Shop运营群"),
    ("10003", "海外仓物流群"),
];
pub const ALLOWED_ACTIONS: &[&str] = &["get_login_info", "get_group_list"];

// ---------- 8-state machine ----------
pub fn valid_transition(from: &str, to: &str) -> bool {
    matches!((from, to),
        ("provisioning", "awaiting_qr") | ("provisioning", "archived")
        | ("awaiting_qr", "qr_scanned") | ("awaiting_qr", "needs_verify")
        | ("awaiting_qr", "online") | ("awaiting_qr", "archived")
        | ("qr_scanned", "needs_verify") | ("qr_scanned", "online")
        | ("qr_scanned", "awaiting_qr") | ("qr_scanned", "archived")
        | ("needs_verify", "online") | ("needs_verify", "awaiting_qr")
        | ("needs_verify", "archived")
        | ("online", "degraded") | ("online", "offline") | ("online", "archived")
        | ("degraded", "online") | ("degraded", "offline") | ("degraded", "archived")
        | ("offline", "provisioning") | ("offline", "awaiting_qr")
        | ("offline", "online") | ("offline", "archived"))
        || from == to
}

pub async fn set_state(state: &AppState, inst: &mut QqInstance, to: &str) -> Result<(), String> {
    if !valid_transition(&inst.state, to) {
        return Err(format!("illegal transition {} -> {}", inst.state, to));
    }
    let from = inst.state.clone();
    inst.state = to.into();
    put_typed(&*state.store, "qq_instances", inst.id, inst.tenant_id, inst).await;
    let ev = InstanceEvent { id: new_id(), tenant_id: inst.tenant_id, instance_id: inst.id,
        event: "state_change".into(),
        detail: serde_json::json!({"from": from, "to": to}), created_at: now_rfc3339() };
    put_typed(&*state.store, "instance_events", ev.id, inst.tenant_id, &ev).await;
    Ok(())
}

// ---------- drivers ----------
#[async_trait::async_trait]
pub trait InstanceDriver: Send + Sync {
    fn name(&self) -> &'static str;
    /// Provision and return qr_payload.
    async fn provision(&self, state: &AppState, inst: &QqInstance, onebot_token: &str)
        -> Result<String, String>;
    async fn destroy(&self, inst: &QqInstance) -> Result<(), String>;
    async fn restart(&self, state: &AppState, inst: &QqInstance) -> Result<String, String>;
}

pub struct MockDriver;
#[async_trait::async_trait]
impl InstanceDriver for MockDriver {
    fn name(&self) -> &'static str { "mock" }
    async fn provision(&self, _s: &AppState, inst: &QqInstance, _t: &str) -> Result<String, String> {
        // Mock QR payload (scannable text; NOT a real QQ login code).
        Ok(format!("napcat://login/{}?mock=1", inst.id))
    }
    async fn destroy(&self, _inst: &QqInstance) -> Result<(), String> { Ok(()) }
    async fn restart(&self, s: &AppState, inst: &QqInstance) -> Result<String, String> {
        self.provision(s, inst, "").await
    }
}

pub struct DockerDriver;
/// Hardened `docker run` argument construction (unit-testable; the daemon
/// is only invoked when docker is actually present).
pub fn docker_run_args(image: &str, inst: &QqInstance, onebot_token: &str, server_port: u16)
    -> Vec<String>
{
    let name = format!("signal-qq-{}", inst.id.simple());
    vec![
        "run".into(), "-d".into(), "--name".into(), name,
        "--cap-drop".into(), "ALL".into(),
        "--security-opt".into(), "no-new-privileges:true".into(),
        "--read-only".into(),
        "--tmpfs".into(), "/tmp:rw,noexec,nosuid,size=64m".into(),
        "--memory".into(), "512m".into(),
        "--cpus".into(), "0.5".into(),
        "--pids-limit".into(), "256".into(),
        // per-instance isolated volume for NapCat session/config
        "-v".into(), format!("signal-qq-{}:/app/napcat/config", inst.id.simple()),
        // reverse-WS back to this gateway (token-authenticated)
        "-e".into(), format!("SIGNAL_ONEBOT_WS_URL=ws://host.docker.internal:{}/onebot/v11/ws?token={}",
            server_port, onebot_token),
        "--add-host".into(), "host.docker.internal:host-gateway".into(),
        "--restart".into(), "unless-stopped".into(),
        image.into(),
    ]
}
#[async_trait::async_trait]
impl InstanceDriver for DockerDriver {
    fn name(&self) -> &'static str { "docker" }
    async fn provision(&self, state: &AppState, inst: &QqInstance, onebot_token: &str)
        -> Result<String, String>
    {
        let args = docker_run_args(&state.config.napcat_image, inst, onebot_token, state.config.port);
        let out = tokio::process::Command::new("docker").args(&args).output().await
            .map_err(|e| format!("docker spawn failed: {e}"))?;
        if !out.status.success() {
            return Err(format!("docker run failed: {}", String::from_utf8_lossy(&out.stderr)));
        }
        // Real QR payload arrives from NapCat via its webui/logs; the gateway
        // surfaces it once the instance reports it. Placeholder until then.
        Ok(format!("napcat://pending/{}", inst.id))
    }
    async fn destroy(&self, inst: &QqInstance) -> Result<(), String> {
        let name = format!("signal-qq-{}", inst.id.simple());
        let _ = tokio::process::Command::new("docker")
            .args(["rm", "-f", &name]).output().await;
        // volume intentionally retained for session reuse unless purged by ops
        Ok(())
    }
    async fn restart(&self, _s: &AppState, inst: &QqInstance) -> Result<String, String> {
        let name = format!("signal-qq-{}", inst.id.simple());
        let out = tokio::process::Command::new("docker")
            .args(["restart", &name]).output().await.map_err(|e| e.to_string())?;
        if !out.status.success() {
            return Err(String::from_utf8_lossy(&out.stderr).to_string());
        }
        Ok(format!("napcat://pending/{}", inst.id))
    }
}

pub fn docker_available() -> bool {
    std::env::var_os("PATH").map(|paths| {
        std::env::split_paths(&paths).any(|p| p.join("docker").exists())
    }).unwrap_or(false)
}
pub fn pick_driver(config: &crate::config::Config) -> Box<dyn InstanceDriver> {
    match config.docker_enabled.as_str() {
        "true" | "1" => Box::new(DockerDriver),
        "false" | "0" => Box::new(MockDriver),
        _ => if docker_available() { Box::new(DockerDriver) } else { Box::new(MockDriver) },
    }
}

// ---------- instance lifecycle ----------
pub async fn create_instance(state: &AppState, tenant_id: Uuid, actor: Uuid, name: Option<String>)
    -> Result<(QqInstance, String), (StatusCode, Json<serde_json::Value>)>
{
    let ent: Entitlements = get_typed(&*state.store, "entitlements", tenant_id).await
        .ok_or_else(|| not_found("entitlements"))?;
    let existing: Vec<QqInstance> = list_typed(&*state.store, "qq_instances", Some(tenant_id)).await;
    let active = existing.iter().filter(|i| i.state != "archived").count() as i64;
    if active >= ent.max_qq_accounts {
        return Err(conflict("QUOTA_EXCEEDED",
            &format!("max_qq_accounts={} reached", ent.max_qq_accounts)));
    }
    let source = Source { id: new_id(), tenant_id, kind: "qq".into(), tier: 2,
        name: name.clone().unwrap_or_else(|| "QQ账号".into()), status: "pending".into(),
        authorized_by: Some(actor), authorized_at: Some(now_rfc3339()),
        risk_ack_version: Some("v1".into()), last_heartbeat_at: None,
        last_message_at: None, error_code: None, config: serde_json::json!({}),
        created_at: now_rfc3339() };
    put_typed(&*state.store, "sources", source.id, tenant_id, &source).await;

    let token = random_token();
    let driver = pick_driver(&state.config);
    let mut inst = QqInstance { id: new_id(), tenant_id, source_id: source.id,
        name: source.name.clone(), state: "provisioning".into(),
        onebot_token_hash: sha256_hex(token.as_bytes()), qq_uin: None,
        qr_payload: None, qr_expires_at: None, qr_expires_ts: 0,
        last_heartbeat_at: None, last_heartbeat_ts: 0,
        driver: driver.name().into(),
        container_name: if driver.name() == "docker" {
            Some(format!("signal-qq-{}", "pending")) } else { None },
        private_dropped: 0, unlisted_dropped: 0, created_at: now_rfc3339() };
    if inst.driver == "docker" {
        inst.container_name = Some(format!("signal-qq-{}", inst.id.simple()));
    }
    put_typed(&*state.store, "qq_instances", inst.id, tenant_id, &inst).await;
    match driver.provision(state, &inst, &token).await {
        Ok(qr) => {
            inst.qr_payload = Some(qr);
            inst.qr_expires_ts = now_ts() + 300; // 5-minute QR window
            inst.qr_expires_at = Some(rfc3339_of(inst.qr_expires_ts));
            set_state(state, &mut inst, "awaiting_qr").await
                .map_err(|e| bad_request("STATE", &e))?;
        }
        Err(e) => {
            // docker requested but failed: fall back to mock, marked as such
            inst.driver = "mock".into();
            inst.qr_payload = Some(format!("napcat://login/{}?mock=1&docker_error=1", inst.id));
            inst.qr_expires_ts = now_ts() + 300;
            inst.qr_expires_at = Some(rfc3339_of(inst.qr_expires_ts));
            let _ = set_state(state, &mut inst, "awaiting_qr").await;
            pipeline::audit(state, tenant_id, Some(actor), "qq.docker_fallback",
                serde_json::json!({"instance_id": inst.id, "error": e})).await;
        }
    }
    pipeline::audit(state, tenant_id, Some(actor), "qq.instance_created",
        serde_json::json!({"instance_id": inst.id, "driver": inst.driver})).await;
    Ok((inst, token))
}

pub fn instance_view(inst: &QqInstance) -> serde_json::Value {
    let mut v = serde_json::to_value(inst).unwrap_or_default();
    if let Some(o) = v.as_object_mut() { o.remove("onebot_token_hash"); }
    v
}

pub async fn seed_mock_groups(state: &AppState, inst: &QqInstance) {
    upsert_groups(state, inst, MOCK_GROUPS.iter()
        .map(|(id, name)| (id.to_string(), name.to_string())).collect()).await;
}

pub async fn upsert_groups(state: &AppState, inst: &QqInstance, groups: Vec<(String, String)>) {
    let existing: Vec<Community> = list_typed(&*state.store, "communities", Some(inst.tenant_id)).await;
    for (external_id, name) in groups {
        if let Some(mut c) = existing.iter()
            .find(|c| c.source_id == inst.source_id && c.external_id == external_id).cloned() {
            if c.name != name {
                c.name = name;
                put_typed(&*state.store, "communities", c.id, inst.tenant_id, &c).await;
            }
        } else {
            let c = Community { id: new_id(), tenant_id: inst.tenant_id,
                source_id: inst.source_id, platform: "qq".into(), external_id, name,
                enabled: false, created_at: now_rfc3339() };
            put_typed(&*state.store, "communities", c.id, inst.tenant_id, &c).await;
        }
    }
}

/// Mock login completion (demo simulator / WS login event).
pub async fn mock_login(state: &AppState, inst: &mut QqInstance) -> Result<(), String> {
    if inst.state == "archived" { return Err("instance archived".into()); }
    inst.qq_uin = Some(format!("88{:06}", (inst.id.as_u128() % 1_000_000) as u64));
    inst.last_heartbeat_ts = now_ts();
    inst.last_heartbeat_at = Some(now_rfc3339());
    if inst.state != "online" {
        // walk through legal intermediate states if needed
        if inst.state == "provisioning" { set_state(state, inst, "awaiting_qr").await?; }
        set_state(state, inst, "online").await?;
    } else {
        put_typed(&*state.store, "qq_instances", inst.id, inst.tenant_id, inst).await;
    }
    seed_mock_groups(state, inst).await;
    touch_source(state, inst, Some("online")).await;
    Ok(())
}

async fn touch_source(state: &AppState, inst: &QqInstance, status: Option<&str>) {
    if let Some(mut src) = get_typed::<Source>(&*state.store, "sources", inst.source_id).await {
        src.last_heartbeat_at = Some(now_rfc3339());
        if let Some(s) = status { src.status = s.into(); src.error_code = None; }
        put_typed(&*state.store, "sources", src.id, src.tenant_id, &src).await;
    }
}

/// Reap instances whose QR window (5 min) expired without login.
pub async fn reap_expired_qr(state: &AppState) -> usize {
    let instances: Vec<QqInstance> = list_typed(&*state.store, "qq_instances", None).await;
    let mut n = 0;
    for mut inst in instances {
        if matches!(inst.state.as_str(), "awaiting_qr" | "qr_scanned" | "needs_verify")
            && inst.qr_expires_ts > 0 && now_ts() > inst.qr_expires_ts {
            let driver = pick_driver(&state.config);
            let _ = driver.destroy(&inst).await;
            if set_state(state, &mut inst, "archived").await.is_ok() {
                touch_source(state, &inst, Some("offline")).await;
                n += 1;
            }
        }
    }
    n
}

// ---------- OneBot gateway ----------
fn extract_text(event: &serde_json::Value) -> String {
    if let Some(s) = event["raw_message"].as_str() { return s.to_string(); }
    match &event["message"] {
        serde_json::Value::String(s) => s.clone(),
        serde_json::Value::Array(segs) => segs.iter()
            .filter(|s| s["type"].as_str() == Some("text"))
            .filter_map(|s| s["data"]["text"].as_str())
            .collect::<Vec<_>>().join(""),
        _ => String::new(),
    }
}

/// Single gateway entry point shared by the real reverse-WS handler and the
/// DEMO_MODE mock-event endpoint (simulator).
pub async fn handle_onebot_event(state: &AppState, instance_id: Uuid, event: &serde_json::Value)
    -> serde_json::Value
{
    let mut inst: QqInstance = match get_typed(&*state.store, "qq_instances", instance_id).await {
        Some(i) => i,
        None => return serde_json::json!({"ok": false, "reason": "instance_not_found"}),
    };
    // action response (echo)
    if event.get("echo").is_some() && (event.get("status").is_some() || event.get("retcode").is_some()) {
        let echo = event["echo"].as_str().unwrap_or("");
        if echo.starts_with("get_group_list") {
            if let Some(groups) = event["data"].as_array() {
                let parsed: Vec<(String, String)> = groups.iter().filter_map(|g| {
                    let id = g["group_id"].as_i64().map(|n| n.to_string())
                        .or_else(|| g["group_id"].as_str().map(|s| s.to_string()))?;
                    let name = g["group_name"].as_str().unwrap_or("").to_string();
                    Some((id, name))
                }).collect();
                upsert_groups(state, &inst, parsed).await;
            }
        } else if echo.starts_with("get_login_info") {
            if let Some(uid) = event["data"]["user_id"].as_i64() {
                inst.qq_uin = Some(uid.to_string());
                put_typed(&*state.store, "qq_instances", inst.id, inst.tenant_id, &inst).await;
            }
        }
        return serde_json::json!({"ok": true, "reason": "action_response"});
    }

    let post_type = event["post_type"].as_str().unwrap_or("");
    // simulated login event (mock driver)
    let is_login = event["meta_event_type"].as_str() == Some("login")
        || event["notice_type"].as_str() == Some("login")
        || event["login"].as_bool() == Some(true);
    if is_login && inst.driver == "mock" {
        return match mock_login(state, &mut inst).await {
            Ok(()) => serde_json::json!({"ok": true, "reason": "mock_login", "state": "online"}),
            Err(e) => serde_json::json!({"ok": false, "reason": e}),
        };
    }
    if post_type == "meta_event" {
        inst.last_heartbeat_ts = now_ts();
        inst.last_heartbeat_at = Some(now_rfc3339());
        put_typed(&*state.store, "qq_instances", inst.id, inst.tenant_id, &inst).await;
        touch_source(state, &inst, None).await;
        return serde_json::json!({"ok": true, "reason": "heartbeat"});
    }
    if post_type != "message" {
        return serde_json::json!({"ok": true, "reason": "ignored"});
    }
    if event["message_type"].as_str() != Some("group") {
        // private chat: dropped, counted, never stored
        inst.private_dropped += 1;
        put_typed(&*state.store, "qq_instances", inst.id, inst.tenant_id, &inst).await;
        state.pipeline.bump("qq_private_dropped");
        return serde_json::json!({"ok": true, "reason": "private_dropped"});
    }
    let group_id = event["group_id"].as_i64().map(|n| n.to_string())
        .or_else(|| event["group_id"].as_str().map(|s| s.to_string()))
        .unwrap_or_default();
    // whitelist gate: only explicitly enabled communities enter the pipeline
    let communities: Vec<Community> =
        list_typed(&*state.store, "communities", Some(inst.tenant_id)).await;
    let community = communities.iter()
        .find(|c| c.source_id == inst.source_id && c.external_id == group_id);
    let community = match community {
        Some(c) if c.enabled => c.clone(),
        _ => {
            inst.unlisted_dropped += 1;
            put_typed(&*state.store, "qq_instances", inst.id, inst.tenant_id, &inst).await;
            state.pipeline.bump("qq_unlisted_dropped");
            return serde_json::json!({"ok": true, "reason": "community_not_enabled"});
        }
    };
    let author_id = event["user_id"].as_i64().map(|n| n.to_string())
        .or_else(|| event["user_id"].as_str().map(|s| s.to_string())).unwrap_or_default();
    let author_name = event["sender"]["card"].as_str().filter(|s| !s.is_empty())
        .or_else(|| event["sender"]["nickname"].as_str()).unwrap_or("").to_string();
    let msg = InboundMessage {
        tenant_id: inst.tenant_id, source_id: Some(inst.source_id), platform: "qq".into(),
        community_external_id: group_id, community_name: community.name.clone(),
        author_external_id: author_id, author_name,
        text: extract_text(event),
        occurred_at: event["time"].as_i64().unwrap_or_else(now_ts),
        external_msg_id: event["message_id"].as_i64().map(|n| n.to_string())
            .or_else(|| event["message_id"].as_str().map(|s| s.to_string())).unwrap_or_default(),
        preauthorized: false,
    };
    // heartbeat / last message on source
    if let Some(mut src) = get_typed::<Source>(&*state.store, "sources", inst.source_id).await {
        src.last_heartbeat_at = Some(now_rfc3339());
        src.last_message_at = Some(now_rfc3339());
        put_typed(&*state.store, "sources", src.id, src.tenant_id, &src).await;
    }
    let outcome = pipeline::ingest(state, msg).await;
    if outcome.accepted {
        let st = state.clone();
        tokio::spawn(async move { pipeline::process_pending(&st).await; });
    }
    serde_json::json!({"ok": true, "reason": outcome.reason, "job_id": outcome.job_id})
}

/// Dispatch an action to a connected instance. Only read-only actions exist
/// here; anything else is rejected + audited (no send path in this codebase
/// for QQ either).
pub async fn dispatch_action(state: &AppState, inst: &QqInstance, action: &str,
                             actor: Option<Uuid>)
    -> Result<serde_json::Value, (StatusCode, Json<serde_json::Value>)>
{
    if !ALLOWED_ACTIONS.contains(&action) {
        pipeline::audit(state, inst.tenant_id, actor, "qq.action_forbidden",
            serde_json::json!({"instance_id": inst.id, "action": action})).await;
        return Err(forbidden("ACTION_FORBIDDEN",
            "only get_login_info/get_group_list are allowed; send actions are hard-rejected"));
    }
    let echo = format!("{}:{}", action, Uuid::new_v4().simple());
    let frame = serde_json::json!({"action": action, "params": {}, "echo": echo}).to_string();
    let sent = {
        let reg = state.qq_ws.lock().unwrap();
        reg.get(&inst.id).map(|tx| tx.send(frame).is_ok()).unwrap_or(false)
    };
    if sent {
        return Ok(serde_json::json!({"ok": true, "dispatched": true, "action": action, "echo": echo}));
    }
    // no live WS: mock result
    match action {
        "get_login_info" => Ok(serde_json::json!({"ok": true, "dispatched": false, "mock": true,
            "data": {"user_id": inst.qq_uin, "nickname": inst.name}})),
        _ => {
            let communities: Vec<Community> =
                list_typed(&*state.store, "communities", Some(inst.tenant_id)).await;
            let groups: Vec<_> = communities.iter().filter(|c| c.source_id == inst.source_id)
                .map(|c| serde_json::json!({"group_id": c.external_id, "group_name": c.name,
                    "enabled": c.enabled})).collect();
            Ok(serde_json::json!({"ok": true, "dispatched": false, "mock": true, "data": groups}))
        }
    }
}

// ---------- reverse WS endpoint ----------
pub async fn ws_handler(
    State(state): State<AppState>,
    Query(params): Query<HashMap<String, String>>,
    headers: HeaderMap,
    ws: WebSocketUpgrade,
) -> impl IntoResponse {
    let token = params.get("token").cloned()
        .or_else(|| headers.get(axum::http::header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.strip_prefix("Bearer ").map(|s| s.to_string())))
        .unwrap_or_default();
    let hash = sha256_hex(token.as_bytes());
    let instances: Vec<QqInstance> = list_typed(&*state.store, "qq_instances", None).await;
    let inst = instances.into_iter()
        .find(|i| i.onebot_token_hash == hash && i.state != "archived");
    let inst = match inst {
        Some(i) => i,
        None => return (StatusCode::UNAUTHORIZED,
            Json(serde_json::json!({"error":{"code":"UNAUTHORIZED","message":"invalid onebot token"}})))
            .into_response(),
    };
    let instance_id = inst.id;
    ws.on_upgrade(move |socket| async move {
        let (mut sink, mut stream) = socket.split();
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<String>();
        state.qq_ws.lock().unwrap().insert(instance_id, tx);
        let send_task = tokio::spawn(async move {
            while let Some(frame) = rx.recv().await {
                if sink.send(axum::extract::ws::Message::Text(frame)).await.is_err() { break; }
            }
        });
        while let Some(Ok(msg)) = stream.next().await {
            match msg {
                axum::extract::ws::Message::Text(text) => {
                    if let Ok(event) = serde_json::from_str::<serde_json::Value>(&text) {
                        handle_onebot_event(&state, instance_id, &event).await;
                    }
                }
                axum::extract::ws::Message::Close(_) => break,
                _ => {}
            }
        }
        state.qq_ws.lock().unwrap().remove(&instance_id);
        send_task.abort();
    }).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn state_machine_rejects_illegal() {
        assert!(valid_transition("provisioning", "awaiting_qr"));
        assert!(valid_transition("awaiting_qr", "online"));
        assert!(valid_transition("online", "degraded"));
        assert!(!valid_transition("archived", "online"));
        assert!(!valid_transition("provisioning", "online"));
        assert!(!valid_transition("online", "awaiting_qr"));
    }
    #[test]
    fn docker_args_hardened() {
        let inst = QqInstance { id: Uuid::new_v4(), tenant_id: Uuid::new_v4(),
            source_id: Uuid::new_v4(), name: "x".into(), state: "provisioning".into(),
            onebot_token_hash: "".into(), qq_uin: None, qr_payload: None,
            qr_expires_at: None, qr_expires_ts: 0, last_heartbeat_at: None,
            last_heartbeat_ts: 0, driver: "docker".into(), container_name: None,
            private_dropped: 0, unlisted_dropped: 0, created_at: "".into() };
        let args = docker_run_args("img:latest", &inst, "tok", 8080).join(" ");
        for needle in ["--cap-drop ALL", "no-new-privileges", "--read-only",
                       "--memory 512m", "onebot/v11/ws?token=tok"] {
            assert!(args.contains(needle), "missing {needle} in {args}");
        }
    }
}
