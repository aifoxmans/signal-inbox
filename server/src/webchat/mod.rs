//! Standalone webchat. REST is authoritative; sockets only signal invalidation.
use crate::{
    auth::{Auth, Claims},
    error::*,
    models::*,
    pipeline, proxy,
    store::*,
    util::*,
    AppState,
};
use axum::{
    extract::{
        ws::{Message, WebSocketUpgrade},
        Path, Query, State,
    },
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use serde_json::{json, Value as V};
use std::{collections::HashMap, sync::Mutex, time::Duration};
use tokio::sync::{broadcast, Mutex as AsyncMutex};
use uuid::Uuid;
pub(crate) mod dialog;
mod storage;
mod worker;
mod wecom;
pub use messages::channels;
pub use worker::{cleanup, lead, reserve, run_tasks, start};
mod messages;
use messages::*;
type Reply = ApiResult<Json<V>>;
const S: &str = "chat_sites";
const C: &str = "chat_conversations";
const M: &str = "chat_messages";
const A: &str = "chat_attachments";
const K: &str = "chat_knowledge";
const Q: &str = "chat_quick_replies";
const T: &str = "chat_tasks";
const U: &str = "chat_visitors";
const X: &str = "chat_visitor_sessions";
const R: &str = "chat_read_cursors";

pub struct Hub {
    wecom: wecom::Runtime,
    pub(crate) dialogs: dialog::Transport,
    dialog_tasks: std::sync::Arc<tokio::sync::Semaphore>,
    pub(crate) write: AsyncMutex<()>,
    uploads: [AsyncMutex<()>; 64],
    pub quota: AsyncMutex<()>,
    updates: broadcast::Sender<Uuid>,
    presence: Mutex<HashMap<(Uuid, Uuid), i64>>,
    rates: Mutex<HashMap<String, (i64, u32)>>,
}
impl Default for Hub {
    fn default() -> Self {
        Self {
            wecom: wecom::Runtime::default(),
            dialogs: dialog::Transport::default(),
            dialog_tasks: std::sync::Arc::new(tokio::sync::Semaphore::new(128)),
            write: AsyncMutex::new(()),
            uploads: std::array::from_fn(|_| AsyncMutex::new(())),
            quota: AsyncMutex::new(()),
            updates: broadcast::channel(512).0,
            presence: Mutex::new(HashMap::new()),
            rates: Mutex::new(HashMap::new()),
        }
    }
}
impl Hub {
    fn limit(&self, key: String, max: u32) -> ApiResult<()> {
        let mut map = self.rates.lock().unwrap();
        let min = now_ts() / 60;
        map.retain(|_, v| v.0 == min);
        let n = map.entry(key).or_insert((min, 0));
        n.1 += 1;
        if n.1 > max {
            return Err(err_retry(
                StatusCode::TOO_MANY_REQUESTS,
                "RATE",
                "操作过于频繁",
                60,
            ));
        }
        Ok(())
    }
    fn online(&self, t: Uuid) -> Vec<Uuid> {
        let mut p = self.presence.lock().unwrap();
        p.retain(|_, time| *time > now_ts() - 50);
        p.keys()
            .filter(|(tenant, _)| *tenant == t)
            .map(|(_, id)| *id)
            .collect()
    }
}
pub fn router() -> Router<AppState> {
    Router::new()
        .route("/chat/:site", get(chat_page))
        .merge(dialog::routes())
        .merge(wecom::routes())
        .route(
            "/api/s3c-settings",
            get(storage::settings)
                .put(storage::save_settings)
                .delete(storage::reset),
        )
        .route("/api/s3c-settings/test", post(storage::probe))
        .route("/api/webchat/sites", get(sites).post(save_site))
        .route("/api/webchat/sites/:site/apps", get(apps))
        .route("/api/webchat/sites/:site/signing-key", post(signing_key))
        .route("/api/webchat/knowledge", get(resources).post(resource))
        .route("/api/webchat/knowledge/test", post(worker::test_answer))
        .route("/api/webchat/conversations", get(inbox).post(action))
        .route("/api/webchat/messages", get(history).post(reply))
        .route("/api/webchat/presence", post(presence))
        .route("/api/webchat/stats", get(stats))
        .route("/api/public/chat/config/:site", get(config))
        .route("/api/public/chat/session", post(session))
        .route("/api/public/chat/logout", post(logout))
        .route("/api/public/chat/messages", get(visitor_history).post(send))
        .route("/api/public/chat/read", post(read))
        .route("/api/public/chat/files", post(storage::create))
        .route(
            "/api/public/chat/files/:id/complete",
            post(storage::complete),
        )
        .route("/api/public/chat/files/:id/abort", post(storage::abort))
        .route("/api/public/chat/files/:id/access", post(storage::access))
        .route("/api/public/chat/files/:id", get(download))
        .route("/ws/webchat", get(socket))
}
fn val<'a>(v: &'a V, key: &str) -> &'a str {
    v[key].as_str().unwrap_or("").trim()
}
fn number(v: &V, k: &str) -> i64 {
    v[k].as_i64().unwrap_or(0)
}
fn id(v: &V, key: &str) -> ApiResult<Uuid> {
    val(v, key)
        .parse()
        .map_err(|_| bad_request("INVALID_ID", key))
}
fn rid(v: &V) -> Uuid {
    id(v, "id").expect("persisted id")
}
fn uid() -> Uuid {
    Uuid::new_v4()
}
pub(crate) fn admin(c: &Claims) -> ApiResult<()> {
    if !matches!(c.role.as_str(), "owner" | "admin" | "platform_admin") {
        return Err(forbidden("ADMIN", "需要管理员权限"));
    }
    Ok(())
}
fn db_error(e: String) -> (StatusCode, Json<V>) {
    if e == "stale" {
        conflict("STALE", "会话已改变，请刷新")
    } else {
        err(
            StatusCode::SERVICE_UNAVAILABLE,
            "DATABASE",
            "存储服务暂不可用",
        )
    }
}
fn row(name: &'static str, v: &V) -> ChatWrite {
    (name, rid(v), Some(v.clone()))
}
async fn commit(
    st: &AppState,
    t: Uuid,
    rows: Vec<ChatWrite>,
    guard: Option<(Uuid, i64)>,
) -> ApiResult<()> {
    st.store.commit_chat(t, rows, guard).await.map_err(db_error)
}
async fn find(st: &AppState, t: Uuid, coll: &str, f: V) -> ApiResult<Vec<V>> {
    st.store.chat_find(coll, Some(t), f).await.map_err(db_error)
}
async fn load(st: &AppState, t: Uuid, coll: &str, key: Uuid) -> ApiResult<V> {
    find(st, t, coll, json!({"id":key}))
        .await?
        .pop()
        .ok_or_else(|| not_found(coll))
}
fn scrub(mut v: V) -> V {
    if let Some(o) = v.as_object_mut() {
        o.remove("secret");
    }
    v
}
fn public(v: &V) -> V {
    json!({"id":v["id"],"name":v["name"],"color":v["color"],"logo":v["logo"],"lang":v["lang"],"welcome":v["welcome"],"offline":v["offline"],"origins":v["origins"]})
}
async fn active(st: &AppState, key: Uuid) -> ApiResult<V> {
    st.store
        .chat_find(S, None, json!({"id":key,"enabled":true}))
        .await
        .map_err(db_error)?
        .pop()
        .ok_or_else(|| not_found("site"))
}
async fn chat_page(
    State(st): State<AppState>,
    Path(site): Path<Uuid>,
    uri: axum::http::Uri,
) -> ApiResult<Response> {
    let s = active(&st, site).await?;
    let sources = s["origins"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(V::as_str)
        .collect::<Vec<_>>()
        .join(" ");
    let policy = if sources.is_empty() {
        "frame-ancestors 'none'".into()
    } else {
        format!("frame-ancestors {sources}")
    };
    let mut response = crate::integration::static_fallback(State(st), uri).await;
    response.headers_mut().insert(
        "content-security-policy",
        policy
            .parse()
            .map_err(|_| bad_request("DOMAIN", "invalid frame origins"))?,
    );
    response.headers_mut().insert(
        "cache-control",
        axum::http::HeaderValue::from_static("no-store"),
    );
    Ok(response)
}
async fn config(State(st): State<AppState>, Path(key): Path<Uuid>) -> Reply {
    Ok(Json(public(&active(&st, key).await?)))
}
async fn sites(State(st): State<AppState>, Auth(c): Auth) -> Reply {
    let mut all = find(&st, c.tid, S, json!({})).await?;
    all.sort_by_key(|v| number(v, "created"));
    Ok(Json(json!(all.into_iter().map(scrub).collect::<Vec<_>>())))
}
async fn apps(State(st): State<AppState>, Auth(c): Auth, Path(key): Path<Uuid>) -> Reply {
    let site = load(&st, c.tid, S, key).await?;
    Ok(Json(
        json!({"wechat":site["wechat"],"alipay":site["alipay"],"origins":site["origins"]}),
    ))
}
async fn signing_key(
    State(st): State<AppState>,
    Auth(c): Auth,
    Path(site): Path<Uuid>,
) -> ApiResult<Response> {
    admin(&c)?;
    st.chat.limit(format!("key:{}", c.sub), 15)?;
    let s = load(&st, c.tid, S, site).await?;
    let key = proxy::decrypt_password(&st.config.jwt_secret, val(&s, "secret"))
        .map_err(|_| conflict("KEY_UNAVAILABLE", "密钥无法解密，请核查服务端密钥配置"))?;
    pipeline::audit(
        &st,
        c.tid,
        Some(c.sub),
        "webchat.key_read",
        json!({"site":site}),
    )
    .await;
    Ok((
        [("cache-control", "no-store")],
        Json(json!({"signing_key":key})),
    )
        .into_response())
}
// Avatars are inline site settings. Never truncate a data URL like ordinary text.
fn site_logo(value: &str) -> ApiResult<String> {
    use base64::{
        engine::general_purpose::{STANDARD, STANDARD_NO_PAD},
        Engine,
    };
    const MAX: usize = 256 * 1024;
    let invalid = || {
        bad_request(
            "LOGO",
            "头像需为 HTTPS 地址或有效的 WebP、PNG、JPEG、GIF Base64 图片，图片最大 256 KiB",
        )
    };
    let raw = value.trim();
    if raw.is_empty()
        || (raw.starts_with("https://")
            && raw.len() <= 4096
            && url::Url::parse(raw).is_ok_and(|u| {
                u.scheme() == "https"
                    && u.host().is_some()
                    && u.username().is_empty()
                    && u.password().is_none()
            }))
    {
        return Ok(raw.to_owned());
    }
    if raw.len() > MAX * 2 {
        return Err(invalid());
    }
    let (declared, data) = match raw.split_once(',') {
        Some((header, data)) => (Some(header), data),
        None => (None, raw),
    };
    let data: String = data.chars().filter(|c| !c.is_ascii_whitespace()).collect();
    let bytes = STANDARD
        .decode(&data)
        .or_else(|_| STANDARD_NO_PAD.decode(&data))
        .map_err(|_| invalid())?;
    if !(16..=MAX).contains(&bytes.len()) {
        return Err(invalid());
    }
    let kind = if bytes.starts_with(b"RIFF") && &bytes[8..12] == b"WEBP" {
        "webp"
    } else if bytes.starts_with(b"\x89PNG\r\n\x1a\n") && &bytes[12..16] == b"IHDR" {
        "png"
    } else if bytes.starts_with(b"\xff\xd8\xff") && bytes.ends_with(b"\xff\xd9") {
        "jpeg"
    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        "gif"
    } else {
        return Err(invalid());
    };
    if let Some(header) = declared {
        if !(header.eq_ignore_ascii_case(&format!("data:image/{kind};base64"))
            || kind == "jpeg" && header.eq_ignore_ascii_case("data:image/jpg;base64"))
        {
            return Err(invalid());
        }
    }
    Ok(format!(
        "data:image/{kind};base64,{}",
        STANDARD.encode(bytes)
    ))
}
async fn save_site(State(st): State<AppState>, Auth(c): Auth, Json(v): Json<V>) -> Reply {
    admin(&c)?;
    let _lock = st.chat.write.lock().await;
    let create = v["id"].is_null();
    let mut s = if create {
        json!({"id":uid(),"tenant":c.tid,"created":now_ts(),"enabled":true,"bound":false,"color":"#126559","lang":"auto","origins":[],"wechat":[],"alipay":[]})
    } else {
        load(&st, c.tid, S, id(&v, "id")?).await?
    };
    let old = s["bound"].clone();
    if let Some(raw) = v["logo"].as_str() {
        s["logo"] = json!(site_logo(raw)?);
    }
    for k in ["name", "welcome", "offline", "lang", "color"] {
        if let Some(text) = v[k].as_str() {
            s[k] = json!(text.trim().chars().take(500).collect::<String>())
        }
    }
    let color = val(&s, "color");
    if val(&s, "name").is_empty()
        || !color.starts_with('#')
        || color.len() != 7
        || !color[1..].bytes().all(|b| b.is_ascii_hexdigit())
    {
        return Err(bad_request("SITE", "请检查名称和主题色"));
    }
    for k in ["enabled", "bound"] {
        if v[k].is_boolean() {
            s[k] = v[k].clone()
        }
    }
    for k in ["origins", "wechat", "alipay"] {
        if let Some(list) = v[k].as_array() {
            let mut out = vec![];
            for a in list.iter().take(100) {
                let raw = a.as_str().unwrap_or("").trim();
                if k == "origins" {
                    let u = url::Url::parse(raw).map_err(|_| {
                        bad_request("DOMAIN", "请输入完整来源，例如 https://shop.example.com")
                    })?;
                    if !(u.scheme() == "https"
                        || u.scheme() == "http"
                            && matches!(u.host_str(), Some("localhost" | "127.0.0.1")))
                        || u.host_str().is_none()
                    {
                        return Err(bad_request("DOMAIN", "需要 HTTPS 来源"));
                    }
                    out.push(u.origin().ascii_serialization())
                } else if !raw.is_empty() {
                    out.push(raw.to_owned())
                }
            }
            s[k] = json!(out)
        }
    }
    if old != s["bound"] {
        s["binding"] = json!(uid())
    }
    let mut result;
    if create || v["rotate"] == true {
        let secret = random_token();
        s["secret"] = json!(proxy::encrypt_password(&st.config.jwt_secret, &secret));
        result = scrub(s.clone());
        result["signing_key"] = json!(secret);
    } else {
        result = scrub(s.clone())
    }
    commit(&st, c.tid, vec![row(S, &s)], None).await?;
    pipeline::audit(
        &st,
        c.tid,
        Some(c.sub),
        "webchat.site",
        json!({"site":s["id"],"bound":s["bound"],"rotated":v["rotate"]==true}),
    )
    .await;
    Ok(Json(result))
}
async fn resources(State(st): State<AppState>, Auth(c): Auth, Query(query): Query<V>) -> Reply {
    let site = id(&query, "site")?;
    let filter = json!({"site":site});
    let kb = if admin(&c).is_ok() {
        find(&st, c.tid, K, filter.clone()).await?
    } else {
        vec![]
    };
    Ok(Json(
        json!({"knowledge":kb,"quick":find(&st,c.tid,Q,filter).await?}),
    ))
}
async fn resource(State(st): State<AppState>, Auth(c): Auth, Json(v): Json<V>) -> Reply {
    admin(&c)?;
    let site = id(&v, "site")?;
    load(&st, c.tid, S, site).await?;
    let coll = if v["quick"] == true { Q } else { K };
    let key = if v["id"].is_null() {
        uid()
    } else {
        let key = id(&v, "id")?;
        if load(&st, c.tid, coll, key).await?["site"] != v["site"] {
            return Err(not_found("item"));
        }
        key
    };
    let text = val(&v, "text");
    let item = if v["delete"] == true {
        None
    } else {
        if text.is_empty() || text.len() > 200000 || val(&v, "title").len() > 500 {
            return Err(bad_request("TEXT", "内容为空或过长"));
        }
        Some(
            json!({"site":site,"id":key,"title":val(&v,"title"),"text":text,"published":v["published"]==true,"updated":now_ts()}),
        )
    };
    commit(&st, c.tid, vec![(coll, key, item)], None).await?;
    pipeline::audit(
        &st,
        c.tid,
        Some(c.sub),
        "webchat.resource",
        json!({"id":key,"site":site}),
    )
    .await;
    Ok(Json(json!({"ok":true})))
}

fn bearer(h: &HeaderMap) -> &str {
    h.get("authorization")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .unwrap_or("")
}
async fn visitor(st: &AppState, token: &str) -> ApiResult<V> {
    let deny = || unauthorized("invalid visitor session");
    let (tenant, secret) = token.split_once('.').ok_or_else(deny)?;
    let t = tenant.parse().map_err(|_| deny())?;
    if secret.len() != 64 {
        return Err(deny());
    }
    let s = find(st, t, X, json!({"hash":sha256_hex(secret.as_bytes())}))
        .await?
        .pop()
        .ok_or_else(deny)?;
    if number(&s, "expires") <= now_ts()
        || load(st, t, S, id(&s, "site")?).await?["enabled"] != true
    {
        return Err(deny());
    }
    Ok(s)
}
async fn session(State(st): State<AppState>, Json(v): Json<V>) -> Reply {
    let site = id(&v, "site")?;
    let s = active(&st, site).await?;
    st.chat.limit(format!("start{site}"), 240)?;
    let t = id(&s, "tenant")?;
    let platform = val(&v, "platform");
    let allowed = match platform {
        "wechat" | "alipay" => s[platform]
            .as_array()
            .is_some_and(|a| a.contains(&v["app_id"])),
        "web" => s["origins"]
            .as_array()
            .is_some_and(|a| a.contains(&v["origin"])),
        "h5" => true,
        _ => false,
    };
    if !allowed {
        return Err(forbidden("ORIGIN", "未授权的接入来源"));
    }
    let _lock = st.chat.write.lock().await;
    let mut who = json!({"id":uid(),"site":site,"name":"访客","created":now_ts()});
    let identity = &v["identity"];
    let mut writes = vec![];
    if !identity.is_null() {
        let payload = identity["payload"].as_str().unwrap_or("");
        let key = proxy::decrypt_password(&st.config.jwt_secret, val(&s, "secret"))
            .map_err(|_| unauthorized("signing key"))?;
        if payload.len() > 4096
            || !verify_hmac(&key, payload.as_bytes(), val(identity, "signature"))
        {
            return Err(unauthorized("signature"));
        }
        let claims: V = serde_json::from_str(payload).map_err(|_| unauthorized("identity"))?;
        let member = val(&claims, "member");
        if member.is_empty()
            || claims["site"] != v["site"]
            || !((now_ts() + 1)..=(now_ts() + 300)).contains(&number(&claims, "exp"))
        {
            return Err(unauthorized("expired identity"));
        }
        let nonce = sha256_hex(payload.trim().as_bytes());
        if !find(&st, t, X, json!({"nonce":nonce})).await?.is_empty() {
            return Err(unauthorized("used identity"));
        }
        if let Some(existing) = find(&st, t, U, json!({"site":site,"member":member}))
            .await?
            .pop()
        {
            who = existing
        }
        who["member"] = json!(member);
        for k in ["name", "avatar", "order", "product"] {
            if claims[k].is_string() {
                who[k] = claims[k].clone()
            }
        }
    } else if let Some(token) = v["resume"].as_str() {
        let mut previous = visitor(&st, token).await?;
        if previous["site"] != v["site"]
            || previous["platform"] != v["platform"]
            || val(&previous, "app_id") != val(&v, "app_id")
        {
            return Err(unauthorized("wrong site"));
        }
        let page = json!(val(&v, "page")
            .split(['?', '#'])
            .next()
            .unwrap_or("")
            .chars()
            .take(300)
            .collect::<String>());
        if previous["page"] != page {
            previous["page"] = page;
            commit(&st, t, vec![row(X, &previous)], None).await?;
        }
        return Ok(Json(
            json!({"token":token,"visitor":previous["visitor"],"site":public(&s)}),
        ));
    }
    let secret = random_token();
    let mut sess = json!({"id":uid(),"tenant":t,"site":site,"visitor":who["id"],"hash":sha256_hex(secret.as_bytes()),"expires":now_ts()+2592000,"platform":platform,"page":val(&v,"page").split(['?','#']).next().unwrap_or("").chars().take(300).collect::<String>(),"lang":val(&v,"lang").chars().take(16).collect::<String>(),"app_id":val(&v,"app_id").chars().take(100).collect::<String>()});
    if !identity.is_null() {
        sess["nonce"] = json!(sha256_hex(val(identity, "payload").as_bytes()))
    }
    writes.push(row(U, &who));
    writes.push(row(X, &sess));
    commit(&st, t, writes, None).await?;
    Ok(Json(
        json!({"token":format!("{t}.{secret}"),"visitor":who["id"],"site":public(&s)}),
    ))
}
async fn logout(State(st): State<AppState>, headers: HeaderMap) -> Reply {
    let v = visitor(&st, bearer(&headers)).await?;
    let _lock = st.chat.write.lock().await;
    let mut revoked = v.clone();
    revoked["expires"] = json!(now_ts() + 301);
    revoked["hash"] = V::Null;
    commit(&st, id(&v, "tenant")?, vec![row(X, &revoked)], None).await?;
    Ok(Json(json!({"ok":true})))
}
async fn socket(State(st): State<AppState>, ws: WebSocketUpgrade) -> Response {
    ws.max_message_size(1024).on_upgrade(move|mut ws|async move{
 let Ok(Some(Ok(Message::Text(token))))=tokio::time::timeout(Duration::from_secs(5),ws.recv()).await else{return};
 let Ok(v)=visitor(&st,&token).await else{return};
 let Ok(who)=id(&v,"visitor")else{return};
 let mut rx=st.chat.updates.subscribe();
 let mut tick=tokio::time::interval(Duration::from_secs(25));
 loop{
 tokio::select!{
 _=tick.tick()=>{if visitor(&st,&token).await.is_err(){break}},
 event=rx.recv()=>{if let Ok(other)=event{if other!=who{continue}}},
 msg=ws.recv()=>{if !matches!(msg,Some(Ok(Message::Pong(_)|Message::Ping(_)))){break}continue}
 }
 if ws.send(Message::Text("sync".into())).await.is_err(){break}
 }
 })
}
