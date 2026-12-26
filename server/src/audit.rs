//! Tenant-scoped audit browsing and opt-in retention.
use crate::{
    auth::Auth,
    error::*,
    models::Tenant,
    pipeline,
    store::{audit::AuditPage, list_typed},
    util::*,
    webchat::admin,
    AppState,
};
use axum::{
    extract::{Path, Query, State},
    http::StatusCode,
    Json,
};
use serde_json::{json, Value};
use std::{collections::HashMap, time::Duration};
use uuid::Uuid;
type Reply = ApiResult<Json<Value>>;
const POLICY: &str = "audit_settings";
const BATCH: usize = 1000;
fn db(_: String) -> (StatusCode, Json<Value>) {
    err(StatusCode::SERVICE_UNAVAILABLE, "AUDIT", "审计存储暂不可用")
}
pub async fn list(
    State(st): State<AppState>,
    Auth(c): Auth,
    Query(q): Query<HashMap<String, String>>,
) -> Reply {
    let param = |k: &str| q.get(k).map(String::as_str).unwrap_or("").trim();
    let invalid = || bad_request("AUDIT_QUERY", "请检查日期范围和分页参数");
    let day = |s: &str| {
        chrono::NaiveDate::parse_from_str(s.get(..10).ok_or_else(invalid)?, "%Y-%m-%d")
            .map_err(|_| invalid())
    };
    let from = if param("from").is_empty() {
        String::new()
    } else {
        format!("{}T00:00:00Z", day(param("from"))?)
    };
    let until = if param("to").is_empty() {
        "9999-12-31T23:59:59Z".to_owned()
    } else {
        format!(
            "{}T00:00:00Z",
            day(param("to"))?.succ_opt().ok_or_else(invalid)?
        )
    };
    if from >= until || param("action").len() > 200 {
        return Err(invalid());
    }
    let before = if param("cursor").is_empty() {
        (until.clone(), Uuid::nil())
    } else {
        let (ts, id) = param("cursor").split_once('_').ok_or_else(invalid)?;
        (
            rfc3339_of(parse_rfc3339(ts).ok_or_else(invalid)?),
            id.parse().map_err(|_| invalid())?,
        )
    };
    let compact = param("page") == "1";
    let limit = param("limit")
        .parse::<usize>()
        .unwrap_or(if compact { 25 } else { 100 })
        .clamp(1, if compact { 100 } else { 500 });
    let req = AuditPage {
        from,
        until,
        action: param("action").to_owned(),
        before,
        size: limit + usize::from(compact),
        compact,
    };
    let mut rows = st.store.audit_page(c.tid, &req).await.map_err(db)?;
    if !compact {
        return Ok(Json(json!(rows)));
    }
    let next = if rows.len() > limit {
        rows.pop();
        let last = &rows[limit - 1];
        Some(format!(
            "{}_{}",
            last["created_at"].as_str().unwrap_or_default(),
            last["id"].as_str().unwrap_or_default()
        ))
    } else {
        None
    };
    Ok(Json(json!({"items":rows,"next_cursor":next})))
}
pub async fn detail(State(st): State<AppState>, Auth(c): Auth, Path(id): Path<Uuid>) -> Reply {
    let row = st
        .store
        .chat_find("audit_logs", Some(c.tid), json!({"id":id}))
        .await
        .map_err(db)?
        .pop()
        .ok_or_else(|| not_found("audit"))?;
    Ok(Json(row))
}
async fn policy(st: &AppState, t: Uuid) -> ApiResult<Value> {
    Ok(st
        .store
        .chat_find(POLICY, Some(t), json!({"id":t}))
        .await
        .map_err(db)?
        .pop()
        .unwrap_or_else(|| json!({"enabled":false,"days":90})))
}
pub async fn settings(State(st): State<AppState>, Auth(c): Auth) -> Reply {
    let mut p = policy(&st, c.tid).await?;
    p["can_manage"] = json!(admin(&c).is_ok());
    Ok(Json(p))
}
fn days(v: &Value) -> ApiResult<i64> {
    v["days"]
        .as_i64()
        .filter(|d| (1..=3650).contains(d))
        .ok_or_else(|| bad_request("DAYS", "保留天数需为 1 到 3650 的整数"))
}
pub async fn save(State(st): State<AppState>, Auth(c): Auth, Json(v): Json<Value>) -> Reply {
    admin(&c)?;
    let n = days(&v)?;
    let enabled = v["enabled"]
        .as_bool()
        .ok_or_else(|| bad_request("ENABLED", "请选择是否开启定期清理"))?;
    let p = json!({"id":c.tid,"enabled":enabled,"days":n});
    st.store
        .commit_chat(c.tid, vec![(POLICY, c.tid, Some(p))], None)
        .await
        .map_err(db)?;
    pipeline::audit(
        &st,
        c.tid,
        Some(c.sub),
        "audit.retention_updated",
        json!({"enabled":enabled,"days":n}),
    )
    .await;
    Ok(Json(json!({"ok":true})))
}
async fn purge(st: &AppState, t: Uuid, actor: Option<Uuid>, n: i64) -> Reply {
    let cutoff = rfc3339_of(now_ts() - n * 86400);
    let mut count = 0;
    let mut more = false;
    for _ in 0..10 {
        let deleted = st.store.prune_audit(t, &cutoff, BATCH).await.map_err(db)?;
        count += deleted;
        more = deleted == BATCH;
        if !more {
            break;
        }
        tokio::task::yield_now().await;
    }
    let result = json!({"deleted":count,"before":cutoff,"days":n,"limit_reached":more,"automatic":actor.is_none()});
    if count > 0 || actor.is_some() {
        pipeline::audit(st, t, actor, "audit.cleaned", result.clone()).await
    }
    Ok(Json(result))
}
pub async fn manual(State(st): State<AppState>, Auth(c): Auth, Json(v): Json<Value>) -> Reply {
    admin(&c)?;
    if v["confirm"] != true {
        return Err(bad_request("CONFIRM", "需确认清理过期日志"));
    }
    purge(&st, c.tid, Some(c.sub), days(&v)?).await
}
pub async fn scheduled(st: &AppState, t: Uuid) -> ApiResult<()> {
    let p = policy(st, t).await?;
    if p["enabled"] == true {
        let _ = purge(st, t, None, days(&p)?).await?;
    }
    Ok(())
}
pub fn start(st: AppState) {
    tokio::spawn(async move {
        loop {
            for tenant in list_typed::<Tenant>(&*st.store, "tenants", None).await {
                if scheduled(&st, tenant.id).await.is_err() {
                    eprintln!("[audit] retention failed for {}", tenant.id);
                }
            }
            tokio::time::sleep(Duration::from_secs(3600)).await;
        }
    });
}
