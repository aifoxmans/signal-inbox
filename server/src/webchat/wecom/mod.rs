//! Tenant-owned WeCom app for webchat agents. Separate from lead alert webhooks.
use super::*;
use std::collections::HashSet;
mod callback;
mod delivery;
mod media;
mod routing;
pub(super) use delivery::{start, Runtime};
pub(super) use routing::release;
const CONFIG: &str = "wecom_settings";
const EVENTS: &str = "wecom_events";
const FIELDS: [&str; 4] = ["app_id", "app_secret", "token", "aes_key"];

pub(super) fn routes() -> Router<AppState> {
    Router::new()
        .route(
            "/api/webchat/reception",
            get(settings).put(save).delete(reset),
        )
        .route("/api/webchat/reception/test", post(test))
        .route(
            "/api/public/wecom/:tenant",
            get(callback::verify)
                .post(callback::receive)
                .layer(axum::extract::DefaultBodyLimit::max(64 * 1024)),
        )
}

async fn saved(st: &AppState, t: Uuid) -> ApiResult<V> {
    Ok(find(st, t, CONFIG, json!({"id":t}))
        .await?
        .pop()
        .unwrap_or(V::Null))
}
pub(super) async fn active_config(st: &AppState, t: Uuid) -> ApiResult<V> {
    let v = saved(st, t).await?;
    Ok(if v["enabled"] == true { v } else { V::Null })
}
fn unlock(st: &AppState, v: &V, k: &str) -> ApiResult<String> {
    proxy::decrypt_password(&st.config.jwt_secret, val(v, k))
        .map_err(|_| bad_request("WECOM_KEY", "凭据无法解密，请重新填写"))
}
fn bindings(v: &V) -> impl Iterator<Item = &V> {
    v["bindings"].as_array().into_iter().flatten()
}
pub(super) fn mapped(v: &V, agent: Uuid) -> bool {
    bindings(v).any(|b| b["agent"] == json!(agent))
}
async fn agents(st: &AppState, t: Uuid) -> Vec<V> {
    list_typed::<User>(&*st.store, "users", Some(t))
        .await
        .into_iter()
        .filter(|u| u.tenant_id == t)
        .map(|u| json!({"id":u.id,"email":u.email}))
        .collect()
}
fn mask(s: &str) -> String {
    let n = match s.len() {
        0..=3 => 0,
        4..=5 => 1,
        6..=15 => 2,
        _ => 4,
    };
    format!("{}••••••{}", &s[..n], &s[s.len() - n..])
}
async fn view(st: &AppState, t: Uuid, v: &V) -> ApiResult<Response> {
    let mut masked = json!({});
    if !v.is_null() {
        for k in FIELDS {
            masked[k] = json!(unlock(st, v, k)
                .map(|s| mask(&s))
                .unwrap_or_else(|_| "请重新输入".into()));
        }
    }
    let users = agents(st, t).await;
    let status = st.chat.wecom.status.lock().unwrap().get(&t).cloned();
    Ok((
        [("cache-control", "private, no-store")],
        Json(json!({
        "can_manage":true,"configured":!v.is_null(),"enabled":v["enabled"]==true,
        "provider":"wecom","corp_id":v["corp_id"],"masked":masked,"agents":users,
        "bindings":v["bindings"],"callback":format!("/api/public/wecom/{t}"),"status":status
        })),
    )
        .into_response())
}
async fn settings(State(st): State<AppState>, Auth(a): Auth) -> ApiResult<Response> {
    if admin(&a).is_err() {
        return Ok(Json(json!({"can_manage":false})).into_response());
    }
    view(&st, a.tid, &saved(&st, a.tid).await?).await
}
fn valid_id(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 64
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-@".contains(&b))
        && !s.eq_ignore_ascii_case("@all")
}
async fn candidate(st: &AppState, t: Uuid, v: &V) -> ApiResult<V> {
    let old = saved(st, t).await?;
    let corp = val(v, "corp_id");
    if v["provider"] != "wecom" || !v["enabled"].is_boolean() || !valid_id(corp) {
        return Err(bad_request("WECOM_CONFIG", "请检查接待方式与企业 ID"));
    }
    let mut out = json!({"id":t,"enabled":v["enabled"],"corp_id":corp,"revision":uid()});
    for k in FIELDS {
        let raw = val(v, k);
        let value = if raw.is_empty() && !old.is_null() {
            unlock(st, &old, k)?
        } else {
            raw.to_owned()
        };
        if !old.is_null()
            && (old["corp_id"] != corp || k != "app_id" && out["app_id"] != old["app_id"])
            && raw.is_empty()
        {
            return Err(bad_request(
                "WECOM_CHANGE",
                "更换企业或应用时需重新填写对应凭据",
            ));
        }
        let good = match k {
            "app_id" => value
                .parse::<u32>()
                .is_ok_and(|id| id > 0 && id.to_string() == value),
            "app_secret" => {
                (8..=256).contains(&value.len())
                    && value
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b))
            }
            "token" => {
                (1..=32).contains(&value.len()) && value.bytes().all(|b| b.is_ascii_alphanumeric())
            }
            _ => callback::key(&value).is_some(),
        };
        if !good {
            return Err(bad_request("WECOM_FIELD", &format!("请检查 {k} 的格式")));
        }
        out[k] = if !old.is_null() && unlock(st, &old, k).ok().as_deref() == Some(&value) {
            old[k].clone()
        } else {
            json!(proxy::encrypt_password(&st.config.jwt_secret, &value))
        };
    }
    let users = agents(st, t).await;
    let mut ids = HashSet::new();
    let mut accounts = HashSet::new();
    let mut rows = vec![];
    for b in bindings(v) {
        let user = val(b, "userid");
        let actor = id(b, "agent")?;
        if !valid_id(user)
            || user.starts_with('@')
            || !users.iter().any(|u| u["id"] == b["agent"])
            || !ids.insert(user.to_ascii_lowercase())
            || !accounts.insert(actor)
        {
            return Err(bad_request(
                "WECOM_BIND",
                "请检查客服账号与成员 UserID，每个账号只能绑定一次",
            ));
        }
        rows.push(json!({"agent":actor,"userid":user}));
    }
    if rows.is_empty() || rows.len() > 100 {
        return Err(bad_request("WECOM_BIND", "请绑定 1 至 100 名客服"));
    }
    out["bindings"] = json!(rows);
    Ok(out)
}
async fn save(State(st): State<AppState>, Auth(a): Auth, Json(v): Json<V>) -> ApiResult<Response> {
    admin(&a)?;
    let guard = st.chat.write.lock().await;
    let cfg = candidate(&st, a.tid, &v).await?;
    commit(&st, a.tid, vec![row(CONFIG, &cfg)], None).await?;
    st.chat.wecom.clear(a.tid);
    drop(guard);
    pipeline::audit(
        &st,
        a.tid,
        Some(a.sub),
        "wecom.settings",
        json!({"enabled":cfg["enabled"],"count":bindings(&cfg).count()}),
    )
    .await;
    view(&st, a.tid, &cfg).await
}
async fn reset(State(st): State<AppState>, Auth(a): Auth) -> ApiResult<Response> {
    admin(&a)?;
    let guard = st.chat.write.lock().await;
    commit(&st, a.tid, vec![(CONFIG, a.tid, None)], None).await?;
    st.chat.wecom.clear(a.tid);
    drop(guard);
    pipeline::audit(&st, a.tid, Some(a.sub), "wecom.reset", json!({})).await;
    view(&st, a.tid, &V::Null).await
}
async fn test(State(st): State<AppState>, Auth(a): Auth, Json(v): Json<V>) -> Reply {
    admin(&a)?;
    st.chat.limit(format!("wecom-test-{}", a.tid), 5)?;
    let cfg = saved(&st, a.tid).await?;
    let user = bindings(&cfg)
        .find(|b| b["agent"] == v["agent"])
        .ok_or_else(|| bad_request("WECOM_BIND", "请先保存绑定"))?;
    let result = delivery::send(
        &st,
        a.tid,
        &cfg,
        val(user, "userid"),
        "Signal Inbox 接待测试\n已收到测试消息。启用接待并配置回调后，请发送「帮助」验证双向通信。",
    )
    .await;
    pipeline::audit(
        &st,
        a.tid,
        Some(a.sub),
        "wecom.test",
        json!({"ok":result.is_ok()}),
    )
    .await;
    result.map_err(|e| err(StatusCode::BAD_GATEWAY, "WECOM_SEND", &e))?;
    Ok(Json(json!({"ok":true})))
}

pub(super) fn code(c: &V) -> String {
    rid(c).simple().to_string()[..8].to_owned()
}
pub(super) fn queue(cfg: &V, c: &V, msg: Option<Uuid>, writes: &mut Vec<ChatWrite>) {
    if cfg["enabled"] == true && matches!(val(c, "status"), "waiting" | "offline" | "human") {
        let event = json!({
            "id":uid(), "kind":"push", "tenant":cfg["id"], "revision":cfg["revision"],
            "conversation":c["id"], "agent":c["assignee"], "message":msg,
            "created":now_ts(), "seq":c["seq"]
        });
        writes.push(row(EVENTS, &event));
    }
}
pub(super) async fn enqueue(
    st: &AppState,
    t: Uuid,
    c: &V,
    msg: Option<Uuid>,
    writes: &mut Vec<ChatWrite>,
) -> ApiResult<()> {
    queue(&active_config(st, t).await?, c, msg, writes);
    Ok(())
}
pub(super) async fn cleanup(
    st: &AppState,
    t: Uuid,
    all: bool,
    remove: &mut Vec<ChatWrite>,
) -> ApiResult<()> {
    for e in find(st, t, EVENTS, json!({})).await? {
        if all || e["kind"] != "focus" && number(&e, "created") < now_ts() - 3600 {
            remove.push((EVENTS, rid(&e), None))
        }
    }
    if all {
        remove.push((CONFIG, t, None));
        st.chat.wecom.clear(t)
    }
    Ok(())
}
