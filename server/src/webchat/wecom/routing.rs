//! Per-agent routing. Only successful visitor notifications open a quick reply window.
use super::*;

fn route_id(t: Uuid, actor: Uuid, slot: &str) -> Uuid {
    let hash = sha256_hex(format!("wecom-route/{t}/{actor}/{slot}").as_bytes());
    Uuid::parse_str(&hash[..32]).unwrap()
}
pub(super) fn mine(c: &V, actor: Uuid) -> bool {
    c["assignee"] == json!(actor) && c["status"] == "human"
}
pub(super) fn pending(c: &V) -> bool {
    matches!(val(c, "status"), "waiting" | "offline") && c["assignee"].is_null()
}
pub(super) fn focus(t: Uuid, actor: Uuid, cfg: &V, c: &V) -> ChatWrite {
    row(
        EVENTS,
        &json!({"id":route_id(t,actor,"focus"),"kind":"focus","actor":actor,
       "revision":cfg["revision"],"conversation":c["id"],"assigned_at":c["assigned_at"],
       "created":now_ts(),"cutoff":chrono::Utc::now().timestamp_millis()}),
    )
}
async fn selected(st: &AppState, t: Uuid, actor: Uuid) -> ApiResult<V> {
    Ok(find(st, t, EVENTS, json!({"id":route_id(t,actor,"focus")}))
        .await?
        .pop()
        .unwrap_or(V::Null))
}
pub(in crate::webchat) async fn release(
    st: &AppState,
    t: Uuid,
    actor: Uuid,
    key: Uuid,
    writes: &mut Vec<ChatWrite>,
) -> ApiResult<()> {
    let current = selected(st, t, actor).await?;
    if current["conversation"] == json!(key) {
        writes.push(focus(t, actor, &current, &V::Null));
    }
    Ok(())
}
pub(super) fn recent(t: Uuid, cfg: &V, c: &V, actors: &[Uuid], ts: i64) -> Vec<ChatWrite> {
    actors
        .iter()
        .map(|actor| {
            row(
                EVENTS,
                &json!({
                    "id":route_id(t,*actor,val(c,"id")),"kind":"recent","actor":actor,
                    "conversation":c["id"],"revision":cfg["revision"],"created":now_ts(),"ts_ms":ts
                }),
            )
        })
        .collect()
}
fn within_window(ts: i64, now: i64, cutoff: i64) -> bool {
    ts > cutoff && (0..=300_000).contains(&(now - ts))
}
pub(super) enum Target {
    Fixed(V),
    Quick(V),
    None(String),
}
impl Target {
    pub(super) fn describe(&self) -> String {
        match self {
            Self::Fixed(c) => format!(
                "当前固定会话 #{}，直接发送文字或图片。发送「退出」解除固定。",
                code(c)
            ),
            Self::Quick(c) => format!("当前未固定，5 分钟内可直接回复 #{}。", code(c)),
            Self::None(s) => s.clone(),
        }
    }
}
pub(super) async fn resolve(st: &AppState, t: Uuid, cfg: &V, actor: Uuid) -> ApiResult<Target> {
    let current = selected(st, t, actor).await?;
    let mut cutoff = 0;
    if current["revision"] == cfg["revision"] {
        cutoff = number(&current, "cutoff");
        if let Ok(key) = id(&current, "conversation") {
            if let Some(c) = find(st, t, C, json!({"id":key})).await?.pop() {
                if mine(&c, actor) && c["assigned_at"] == current["assigned_at"] {
                    return Ok(Target::Fixed(c));
                }
            }
            return Ok(Target::None(
                "固定会话已失效，请发送「退出」或「进入 编号」。".into(),
            ));
        }
    }
    let now = chrono::Utc::now().timestamp_millis();
    let mut rows = find(
        st,
        t,
        EVENTS,
        json!({"kind":"recent","actor":actor,"revision":cfg["revision"]}),
    )
    .await?;
    rows.retain(|r| within_window(number(r, "ts_ms"), now, cutoff));
    if rows.len() > 1 {
        return Ok(Target::None(
            "5 分钟内有多位访客发来消息，请发送「列表」并用「进入 编号」指定访客。".into(),
        ));
    }
    if let Some(r) = rows.pop() {
        if let Some(c) = find(st, t, C, json!({"id":r["conversation"]})).await?.pop() {
            if mine(&c, actor) || pending(&c) {
                return Ok(Target::Quick(c));
            }
        }
        return Ok(Target::None(
            "该会话已结束或由其他客服接待，请用「列表」确认。".into(),
        ));
    }
    Ok(Target::None(
        "没有可快捷回复的会话。请用「进入 编号」指定访客，或向已认领会话发送「回复 编号 内容」。"
            .into(),
    ))
}
#[test]
fn quick_reply_uses_inclusive_five_minutes_and_exit_cutoff() {
    assert!(within_window(42, 300042, 0));
    assert!(!within_window(42, 300043, 0));
    assert!(!within_window(42, 43, 42));
    assert!(!within_window(44, 43, 0));
}
