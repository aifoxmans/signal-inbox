//! Per-account channel conversations. A room is an explicit, revocable grant.
//! The general-purpose gateway remains read-only.
use super::*;
use std::collections::HashSet;
mod incoming;
mod media;
mod send;
pub(crate) use incoming::{accept, Incoming};
pub(crate) use media::Photo;
pub(crate) use send::Transport;
const ROOMS: &str = "channel_rooms";
const EVENTS: &str = "channel_events";
fn millis() -> i64 {
    chrono::Utc::now().timestamp_millis()
}
fn trim(s: &str, max: usize) -> String {
    s.trim().chars().take(max).collect()
}
pub(super) fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/dialogs", get(index).post(configure))
        .route("/api/dialogs/:key", get(thread).post(action))
}
fn notify(st: &AppState, t: Uuid, r: &V) {
    st.realtime.emit(
        t,
        "dialog.updated",
        json!({"room":r["id"],"waiting":r["waiting"]}),
    );
}
async fn save(st: &AppState, t: Uuid, r: &V, mut writes: Vec<ChatWrite>) -> ApiResult<()> {
    writes.push(row(ROOMS, r));
    commit(st, t, writes, None).await?;
    notify(st, t, r);
    Ok(())
}
fn quote_text(m: &V) -> String {
    if m["photo"] == true && val(m, "text").is_empty() {
        "[图片]".into()
    } else {
        trim(val(m, "text"), 90)
    }
}
fn target(r: &V) -> String {
    if r["kind"] == "private" {
        format!("private:{}", val(r, "peer"))
    } else {
        val(r, "peer").into()
    }
}
fn allowed_source(s: &Source) -> bool {
    matches!(s.kind.as_str(), "qq" | "telegram") && s.authorized_at.is_some()
}
async fn active_room(st: &AppState, t: Uuid, r: &V) -> ApiResult<()> {
    let sid = id(r, "source")?;
    let src = get_typed::<Source>(&*st.store, "sources", sid)
        .await
        .filter(|s| s.tenant_id == t && allowed_source(s) && r["platform"] == s.kind)
        .ok_or_else(|| not_found("source"))?;
    if r["platform"] == "qq" {
        let instance =
            get_typed::<QqInstance>(&*st.store, "qq_instances", id(r, "instance")?).await;
        if !instance.is_some_and(|i| {
            i.tenant_id == t
                && i.source_id == sid
                && i.state == "online"
                && json!(i.qq_uin) == r["account"]
        }) {
            return Err(forbidden("ACCOUNT", "QQ 账号已变化或离线，请重新核对授权"));
        }
    }
    if r["mode"] == "off" {
        return Err(forbidden("DISABLED", "会话已停用"));
    }
    if r["kind"] == "group" {
        let cm = get_typed::<Community>(&*st.store, "communities", id(r, "community")?).await;
        if !cm.is_some_and(|c| {
            c.tenant_id == t
                && c.source_id == src.id
                && c.enabled
                && c.kind == "group"
                && c.external_id == val(r, "peer")
        }) {
            return Err(forbidden("DISABLED", "群聊未启用"));
        }
    }
    Ok(())
}
async fn index(State(st): State<AppState>, Auth(c): Auth) -> Reply {
    let t = c.tid;
    let sources = list_typed::<Source>(&*st.store, "sources", Some(t))
        .await
        .into_iter()
        .filter(allowed_source)
        .map(|s| json!({"id":s.id,"name":s.name,"platform":s.kind,"status":s.status}))
        .collect::<Vec<_>>();
    let groups = list_typed::<Community>(&*st.store, "communities", Some(t))
        .await
        .into_iter()
        .filter(|g| {
            g.enabled && g.kind == "group" && sources.iter().any(|s| s["id"] == json!(g.source_id))
        })
        .collect::<Vec<_>>();
    let agents = list_typed::<User>(&*st.store, "users", Some(t))
        .await
        .into_iter()
        .map(|u| json!({"id":u.id,"name":u.email}))
        .collect::<Vec<_>>();
    let sites = find(&st, t, S, json!({"enabled":true}))
        .await?
        .into_iter()
        .map(|s| json!({"id":s["id"],"name":s["name"]}))
        .collect::<Vec<_>>();
    let mut rooms = find(&st, t, ROOMS, json!({})).await?;
    rooms.sort_by_key(|r| std::cmp::Reverse((r["waiting"] == true, number(r, "updated"))));
    Ok(Json(
        json!({"rooms":rooms,"me":c.sub,"admin":admin(&c).is_ok(),"sources":sources,"groups":groups,"agents":agents,"sites":sites}),
    ))
}
async fn configure(State(st): State<AppState>, Auth(c): Auth, Json(v): Json<V>) -> Reply {
    admin(&c)?;
    let t = c.tid;
    let _guard = st.chat.write.lock().await;
    let source = id(&v, "source")?;
    let s = get_typed::<Source>(&*st.store, "sources", source)
        .await
        .filter(|s| s.tenant_id == t && allowed_source(s))
        .ok_or_else(|| not_found("source"))?;
    let kind = val(&v, "kind");
    let peer = val(&v, "peer");
    let mode = val(&v, "mode");
    if !matches!(kind, "private" | "group")
        || !matches!(mode, "monitor" | "manual" | "assist" | "auto")
        || peer.parse::<i64>().ok().is_none_or(|n| {
            n == 0 || (n < 0 && (kind == "private" || s.kind == "qq")) || n.to_string() != peer
        })
    {
        return Err(bad_request("TARGET", "请检查会话类型和数字 ID"));
    }
    if v["ack"] != true {
        return Err(forbidden("CONSENT", "需确认该账号和会话的授权"));
    }
    let mut r = find(
        &st,
        t,
        ROOMS,
        json!({"source":source,"kind":kind,"peer":peer}),
    )
    .await?
    .pop()
    .unwrap_or_else(|| {
        json!({
          "id":uid(),"source":source,"kind":kind,"peer":peer,"platform":s.kind,
          "updated":millis(),"seq":0
        })
    });
    if s.kind == "qq" {
        let i = list_typed::<QqInstance>(&*st.store, "qq_instances", Some(t))
            .await
            .into_iter()
            .find(|i| i.source_id == source && i.state == "online" && i.qq_uin.is_some())
            .ok_or_else(|| conflict("ACCOUNT", "请先登录 QQ 并同步账号信息"))?;
        if r["account"].is_string() && r["account"] != json!(i.qq_uin) {
            return Err(conflict(
                "ACCOUNT",
                "QQ 账号已更换，请创建新渠道以隔离历史记录",
            ));
        }
        r["account"] = json!(i.qq_uin);
        r["instance"] = json!(i.id);
    }
    if r["version"] != v["version"] {
        return Err(conflict("STALE", "会话设置已变化，请刷新"));
    }
    if kind == "group" {
        let cm = list_typed::<Community>(&*st.store, "communities", Some(t))
            .await
            .into_iter()
            .find(|g| {
                g.source_id == source && g.kind == "group" && g.enabled && g.external_id == peer
            })
            .ok_or_else(|| forbidden("GROUP", "请先启用该账号的群聊"))?;
        r["community"] = json!(cm.id);
        r["name"] = json!(cm.name)
    } else {
        let name = trim(val(&v, "name"), 80);
        r["name"] = json!(if name.is_empty() { peer } else { &name });
    }
    let vision = v["vision"] == true;
    let ai = vision || matches!(mode, "assist" | "auto");
    if ai && s.kind == "telegram" && v["tg_consent"] != true {
        return Err(forbidden(
            "TG_CONSENT",
            "需确认本会话有平台 AI 例外许可、所有相关用户已明确且持续同意",
        ));
    }
    if mode == "auto" && v["auto_ack"] != true {
        return Err(forbidden("AUTO", "请明确授权自动发送"));
    }
    if mode == "auto" || !v["site"].is_null() {
        let site = load(&st, t, S, id(&v, "site")?).await?;
        if site["enabled"] != true {
            return Err(bad_request("SITE", "请选择已启用的知识库站点"));
        }
    }
    r["mode"] = json!(mode);
    r["site"] = v["site"].clone();
    r["vision"] = json!(vision);
    r["consent"] = json!(ai);
    r["version"] = json!(uid());
    r["approved_by"] = json!(c.sub);
    r["approved_at"] = json!(now_ts());
    r["cooldown"] = json!(v["cooldown"].as_i64().unwrap_or(30).clamp(5, 3600));
    r["assignee"] = V::Null;
    r["waiting"] = json!(false);
    save(&st, t, &r, vec![]).await?;
    pipeline::audit(&st,t,Some(c.sub),"dialog.configure",json!({"room":r["id"],"mode":mode,"vision":vision,"platform":s.kind,"ai_consent":ai,"version":r["version"]})).await;
    Ok(Json(r))
}
async fn page(
    st: &AppState,
    t: Uuid,
    key: Uuid,
    before: Option<Uuid>,
    limit: usize,
) -> ApiResult<Vec<V>> {
    st.store
        .chat_page(t, json!({"room":key}), before, false, limit)
        .await
        .map_err(db_error)
}
async fn thread(
    State(st): State<AppState>,
    Auth(c): Auth,
    Path(key): Path<Uuid>,
    Query(q): Query<V>,
) -> Reply {
    let r = load(&st, c.tid, ROOMS, key).await?;
    let mut rows = page(&st, c.tid, key, val(&q, "before").parse().ok(), 80).await?;
    for m in &mut rows {
        if m["photo"] == true
            && m["file"].is_null()
            && m["error"].is_null()
            && (m["version"] != r["version"] || millis() - number(m, "ts_ms") > 180000)
        {
            m["error"] = json!("图片处理已中断或超时");
        }
        if m["state"] == "sending" && millis() - number(m, "ts_ms") > 45000 {
            m["state"] = json!("unknown");
        }
    }
    Ok(Json(json!({"room":r,"messages":rows})))
}
async fn action(
    State(st): State<AppState>,
    Auth(c): Auth,
    Path(key): Path<Uuid>,
    Json(v): Json<V>,
) -> Reply {
    let t = c.tid;
    let op = val(&v, "action");
    if op == "send" {
        return send::deliver(&st, t, key, Some(c.sub), v).await;
    }
    if matches!(op, "suggest" | "topic") {
        return incoming::suggest(&st, &c, key, op == "topic").await;
    }
    let _g = st.chat.write.lock().await;
    let mut r = load(&st, t, ROOMS, key).await?;
    let mine = r["assignee"] == json!(c.sub);
    match op {
        "off" => {
            admin(&c)?;
            r["mode"] = json!("off");
            r["version"] = json!(uid());
            r["consent"] = json!(false);
            r["assignee"] = V::Null;
            r["waiting"] = json!(false);
            r["remind"] = V::Null;
            r["due"] = json!(false);
        }
        "claim" => {
            active_room(&st, t, &r).await?;
            if r["mode"] == "monitor" || (!mine && !r["assignee"].is_null() && admin(&c).is_err()) {
                return Err(conflict("CLAIM", "仅监听或已被认领"));
            }
            r["assignee"] = json!(c.sub);
            r["waiting"] = json!(false);
            r["read"] = r["seq"].clone();
        }
        "transfer" if mine => {
            let agent = id(&v, "agent")?;
            if !get_typed::<User>(&*st.store, "users", agent)
                .await
                .is_some_and(|u| u.tenant_id == t)
            {
                return Err(not_found("agent"));
            }
            r["assignee"] = json!(agent);
        }
        "release" if mine => {
            r["assignee"] = V::Null;
        }
        "read" => {
            r["read"] = r["seq"].clone();
        }
        "remind" if r["mode"] != "off" => {
            let mins = number(&v, "minutes").clamp(0, 43200);
            r["remind"] = if mins > 0 {
                json!(now_ts() + mins * 60)
            } else {
                V::Null
            };
            r["due"] = json!(false);
        }
        "lead" => return lead(&st, &c, &r, id(&v, "message")?).await,
        _ => return Err(forbidden("ACTION", "无权执行此操作")),
    }
    if matches!(op, "claim" | "release" | "transfer") {
        r["handoff"] = json!(uid())
    }
    save(&st, t, &r, vec![]).await?;
    if op != "read" {
        pipeline::audit(
            &st,
            t,
            Some(c.sub),
            &format!("dialog.{op}"),
            json!({"room":key,"assignee":r["assignee"]}),
        )
        .await;
    }
    Ok(Json(r))
}
pub(super) async fn reminders(st: &AppState, t: Uuid) -> ApiResult<()> {
    let _g = st.chat.write.lock().await;
    for mut r in find(st, t, ROOMS, json!({"due":false})).await? {
        if number(&r, "remind") > 0 && number(&r, "remind") <= now_ts() && r["mode"] != "off" {
            r["due"] = json!(true);
            r["remind"] = V::Null;
            save(st, t, &r, vec![]).await?;
            st.realtime
                .notify(t, format!("跟进提醒 · {}", val(&r, "name")), "info");
        }
    }
    Ok(())
}
pub(super) async fn cleanup(
    st: &AppState,
    t: Uuid,
    all: bool,
    cutoff: i64,
    writes: &mut Vec<ChatWrite>,
    files: &mut HashSet<Uuid>,
) -> ApiResult<()> {
    for event in find(st, t, EVENTS, json!({})).await? {
        if all || number(&event, "ts_ms") < cutoff * 1000 {
            if let Ok(f) = id(&event, "file") {
                files.insert(f);
            }
            writes.push((EVENTS, rid(&event), None));
        }
    }
    for mut r in find(st, t, ROOMS, json!({})).await? {
        if all {
            writes.push((ROOMS, rid(&r), None));
        } else if number(&r, "updated") < cutoff * 1000 && !r["preview"].is_null() {
            r["preview"] = V::Null;
            r["read"] = r["seq"].clone();
            writes.push(row(ROOMS, &r));
        }
    }
    Ok(())
}

async fn blocked(st: &AppState, t: Uuid, r: &V, author: &str) -> bool {
    list_typed::<Suppression>(&*st.store, "suppressions", Some(t))
        .await
        .into_iter()
        .any(|s| {
            r["platform"] == s.platform
                && (s.kind == "community"
                    && (s.external_id == target(r) || s.external_id == val(r, "peer"))
                    || s.kind == "author"
                        && (s.external_id == author
                            || r["kind"] == "private" && s.external_id == val(r, "peer")))
        })
}
fn inbound(t: Uuid, r: &V, m: &V) -> InboundMessage {
    InboundMessage {
        tenant_id: t,
        source_id: id(r, "source").ok(),
        platform: val(r, "platform").into(),
        community_external_id: target(r),
        community_name: val(r, "name").into(),
        author_external_id: val(m, "author").into(),
        author_name: val(m, "name").into(),
        text: format!("{} {}", val(m, "text"), val(m, "analysis"))
            .trim()
            .into(),
        occurred_at: number(m, "occurred"),
        external_msg_id: val(m, "external").into(),
        preauthorized: false,
    }
}
async fn lead(st: &AppState, c: &Claims, r: &V, key: Uuid) -> Reply {
    let t = c.tid;
    let mut event = load(st, t, EVENTS, key).await?;
    if event["room"] != r["id"] || event["role"] != "in" {
        return Err(not_found("message"));
    }
    let m = inbound(t, r, &event);
    if blocked(st, t, r, &m.author_external_id).await {
        return Err(forbidden("BLOCKED", "已屏蔽"));
    }
    let hash = pipeline::message_hash(&m);
    if let Some(existing) = list_typed::<Lead>(&*st.store, "leads", Some(t))
        .await
        .into_iter()
        .find(|l| l.message_hash == hash)
    {
        if event["lead"] != json!(existing.id) {
            event["lead"] = json!(existing.id);
            save(st, t, r, vec![row(EVENTS, &event)]).await?;
        }
        return Ok(Json(json!({"lead_id":existing.id})));
    }
    let time = now_ts();
    let lead = Lead {
        id: uid(),
        tenant_id: t,
        source_id: m.source_id,
        platform: m.platform,
        community_external_id: m.community_external_id,
        community_name: m.community_name,
        author_external_id: m.author_external_id,
        author_name: m.author_name,
        text: if m.text.is_empty() {
            "[图片]".into()
        } else {
            m.text
        },
        context_before: vec![],
        score: 50,
        intent_type: "other".into(),
        category: "渠道补录".into(),
        urgency: "medium".into(),
        budget_signal: String::new(),
        reason: "人工确认".into(),
        reply_angle: String::new(),
        status: "new".into(),
        assignee_id: Some(c.sub),
        feedback: None,
        created_at: now_rfc3339(),
        created_ts: time,
        first_replied_at: None,
        deal_amount_cny: None,
        erp_pushed: false,
        erp_ref: None,
        scoring_degraded: false,
        message_hash: hash,
        occurred_at: m.occurred_at,
    };
    let history = LeadEvent {
        id: uid(),
        tenant_id: t,
        lead_id: lead.id,
        event_type: "created".into(),
        from_status: None,
        to_status: Some("new".into()),
        actor_id: Some(c.sub),
        note: Some("渠道会话补录".into()),
        created_at: now_rfc3339(),
    };
    event["lead"] = json!(lead.id);
    save(
        st,
        t,
        r,
        vec![
            row("leads", &json!(lead)),
            row("lead_events", &json!(history)),
            row(EVENTS, &event),
        ],
    )
    .await?;
    crate::realtime::emit_lead(st, "lead.created", &lead);
    Ok(Json(json!({"lead_id":lead.id})))
}
