use super::*;

pub(super) fn notify(st: &AppState, t: Uuid, c: &V) {
    if let Ok(who) = id(c, "visitor") {
        let _ = st.chat.updates.send(who);
    }
    st.realtime.emit(
        t,
        "chat.updated",
        json!({"id":c["id"],"status":c["status"],"seq":c["seq"]}),
    );
}
pub(super) async fn presence(State(st): State<AppState>, Auth(c): Auth, Json(v): Json<V>) -> Reply {
    let mut p = st.chat.presence.lock().unwrap();
    if v["online"] == true {
        p.insert((c.tid, c.sub), now_ts());
    } else {
        p.remove(&(c.tid, c.sub));
    }
    Ok(Json(json!({"ok":true})))
}
pub(super) async fn inbox(State(st): State<AppState>, Auth(c): Auth) -> Reply {
    let mut list = find(&st, c.tid, C, json!({})).await?;
    let visitors: HashMap<_, _> = find(&st, c.tid, U, json!({}))
        .await?
        .into_iter()
        .map(|v| (rid(&v), v))
        .collect();
    let reads = find(&st, c.tid, R, json!({"reader":c.sub})).await?;
    for conv in &mut list {
        let who = id(conv, "visitor")?;
        conv["profile"] = visitors.get(&who).cloned().unwrap_or_default();
        conv["unread"] = json!(
            number(conv, "incoming")
                - reads
                    .iter()
                    .find(|r| r["conversation"] == conv["id"])
                    .map_or(0, |r| number(r, "incoming"))
        );
    }
    list.sort_by_key(|v| std::cmp::Reverse(number(v, "updated")));
    let online = st.chat.online(c.tid);
    let agents: Vec<_> = list_typed::<User>(&*st.store, "users", Some(c.tid))
        .await
        .into_iter()
        .map(|u| json!({"id":u.id,"email":u.email,"online":online.contains(&u.id)}))
        .collect();
    Ok(Json(json!({"items":list,"agents":agents,"me":c.sub})))
}
async fn thread(st: &AppState, t: Uuid, filter: V, q: &V) -> ApiResult<Vec<V>> {
    let after = !val(q, "after").is_empty();
    let cursor = val(q, if after { "after" } else { "before" }).parse().ok();
    st.store
        .chat_page(t, filter, cursor, after, 80)
        .await
        .map_err(db_error)
}
pub(super) async fn history(
    State(st): State<AppState>,
    Auth(c): Auth,
    Query(q): Query<V>,
) -> Reply {
    let key = id(&q, "conversation")?;
    let conv = load(&st, c.tid, C, key).await?;
    let rows = thread(&st, c.tid, json!({"conversation":key}), &q).await?;
    Ok(Json(json!({"conversation":conv,"messages":rows})))
}
pub(super) async fn visitor_history(
    State(st): State<AppState>,
    h: HeaderMap,
    Query(q): Query<V>,
) -> Reply {
    let s = visitor(&st, bearer(&h)).await?;
    let t = id(&s, "tenant")?;
    let f = json!({"visitor":s["visitor"]});
    let conv = find(&st, t, C, f.clone())
        .await?
        .into_iter()
        .max_by_key(|v| number(v, "updated"))
        .unwrap_or_default();
    let mut rows = thread(&st, t, f, &q).await?;
    for m in &mut rows {
        if let Some(o) = m.as_object_mut() {
            for k in ["visitor", "sender", "site", "client_id"] {
                o.remove(k);
            }
        }
    }
    Ok(Json(
        json!({"messages":rows,"conversation":conv["id"],"status":conv["status"],"online":!st.chat.online(t).is_empty(),
 "unread":number(&conv,"outgoing")-number(&conv,"seen"),"read":conv["agent_read"],"seq":conv["seq"]}),
    ))
}
pub(super) async fn read(State(st): State<AppState>, h: HeaderMap, Json(v): Json<V>) -> Reply {
    let s = visitor(&st, bearer(&h)).await?;
    let t = id(&s, "tenant")?;
    let _lock = st.chat.write.lock().await;
    let mut c = load(&st, t, C, id(&v, "conversation")?).await?;
    if c["visitor"] != s["visitor"] {
        return Err(not_found("conversation"));
    }
    if v["seq"] == c["seq"] && c["seen"] != c["outgoing"] {
        c["seen"] = c["outgoing"].clone();
        c["visitor_read"] = c["seq"].clone();
        update(&st, t, c, vec![]).await?;
    }
    Ok(Json(json!({"ok":true})))
}
pub(super) async fn update(
    st: &AppState,
    t: Uuid,
    mut c: V,
    mut extra: Vec<ChatWrite>,
) -> ApiResult<()> {
    let rev = number(&c, "rev");
    c["rev"] = json!(rev + 1);
    extra.push(row(C, &c));
    commit(st, t, extra, (rev > 0).then_some((rid(&c), rev))).await?;
    notify(st, t, &c);
    Ok(())
}

pub(super) async fn append(
    st: &AppState,
    t: Uuid,
    mut c: V,
    sender: &str,
    role: &str,
    v: &V,
    mut writes: Vec<ChatWrite>,
) -> Reply {
    let text = val(v, "text");
    let client = val(v, "client_id");
    if text.len() > 8000
        || client.is_empty()
        || client.len() > 120
        || (text.is_empty() && v["file"].is_null())
    {
        return Err(bad_request("MESSAGE", "请检查消息和发送编号"));
    }
    let mut file = V::Null;
    if !v["file"].is_null() {
        let mut a = load(st, t, A, id(v, "file")?).await?;
        if a["owner"] != sender
            || !a["visitor"].is_null() && a["visitor"] != c["visitor"]
            || a["used"] == true
        {
            return Err(not_found("attachment"));
        }
        a["visitor"] = c["visitor"].clone();
        a["used"] = json!(true);
        file = a["id"].clone();
        writes.push(row(A, &a));
    }
    let seq = number(&c, "seq") + 1;
    let now = chrono::Utc::now()
        .timestamp_millis()
        .max(number(&c, "updated") + 1);
    c["seq"] = json!(seq);
    c["updated"] = json!(now);
    c["preview"] = json!(if text.is_empty() {
        "[图片]".to_string()
    } else {
        text.chars().take(120).collect()
    });
    let msg = json!({"id":uid(),"visitor":c["visitor"],"conversation":c["id"],"site":c["site"],"sender":sender,"role":role,"seq":seq,"client_id":client,"file":file,"text":text,"ts_ms":now});
    if role == "visitor" {
        c["incoming"] = json!(number(&c, "incoming") + 1);
        c["last_text"] = c["preview"].clone();
        if c["status"] == "human" {
            if let Ok(assignee) = id(&c, "assignee") {
                if !st.chat.online(t).contains(&assignee)
                    && now - number(&c, "assigned_at") > 60_000
                {
                    c["assignee"] = V::Null;
                    c["status"] = json!("waiting");
                }
            }
        }
        let site = load(st, t, S, id(&c, "site")?).await?;
        let task = json!({"id":uid(),"conversation":c["id"],"site":c["site"],"message":msg["id"],"seq":seq,"binding":if site["bound"]==true{site["binding"].clone()}else{V::Null}});
        writes.push(row(T, &task));
        if c["status"] == "ai"
            && (!file.is_null()
                || v["human"] == true
                || ["人工", "human agent", "live agent", "真人"]
                    .iter()
                    .any(|w| text.to_lowercase().contains(w)))
        {
            c["status"] = json!("waiting");
            c["handoff"] = json!(true)
        }
        if c["status"] == "waiting" && st.chat.online(t).is_empty() {
            c["status"] = json!("offline")
        }
    } else {
        c["outgoing"] = json!(number(&c, "outgoing") + 1);
        if c["first_reply"].is_null() {
            c["first_reply"] = json!(now)
        }
    }
    writes.push(row(M, &msg));
    update(st, t, c, writes).await?;
    Ok(Json(msg))
}
async fn duplicate(
    st: &AppState,
    t: Uuid,
    visitor: &V,
    sender: &str,
    v: &V,
) -> ApiResult<Option<V>> {
    Ok(find(
        st,
        t,
        M,
        json!({"visitor":visitor,"sender":sender,"client_id":val(v,"client_id")}),
    )
    .await?
    .pop())
}
pub(super) async fn send(State(st): State<AppState>, h: HeaderMap, Json(v): Json<V>) -> Reply {
    let session = visitor(&st, bearer(&h)).await?;
    let t = id(&session, "tenant")?;
    let who = id(&session, "visitor")?;
    st.chat.limit(format!("send{who}"), 40)?;
    let _lock = st.chat.write.lock().await;
    let sender = who.to_string();
    if let Some(m) = duplicate(&st, t, &session["visitor"], &sender, &v).await? {
        return Ok(Json(m));
    }
    let mut c=find(&st,t,C,json!({"visitor":who})).await?.into_iter().find(|x|x["status"]!="closed").unwrap_or_else(||json!({"id":uid(),"visitor":who,"site":session["site"],"created":chrono::Utc::now().timestamp_millis(),"status":"ai","seq":0,"incoming":0,"outgoing":0,"seen":0}));
    for k in ["page", "platform", "lang", "app_id"] {
        c[k] = session[k].clone()
    }
    if !val(&v, "contact").is_empty() {
        c["contact"] = json!(val(&v, "contact").chars().take(200).collect::<String>())
    }
    append(&st, t, c, &sender, "visitor", &v, vec![]).await
}
pub(super) async fn reply(State(st): State<AppState>, Auth(a): Auth, Json(v): Json<V>) -> Reply {
    let _lock = st.chat.write.lock().await;
    let c = load(&st, a.tid, C, id(&v, "conversation")?).await?;
    let sender = a.sub.to_string();
    if let Some(m) = duplicate(&st, a.tid, &c["visitor"], &sender, &v).await? {
        return Ok(Json(m));
    }
    if c["assignee"] != json!(a.sub) || c["status"] != "human" {
        return Err(conflict("CLAIM", "请先认领会话"));
    }
    append(&st, a.tid, c, &sender, "agent", &v, vec![]).await
}
pub(super) async fn action(State(st): State<AppState>, Auth(a): Auth, Json(v): Json<V>) -> Reply {
    let t = a.tid;
    let key = id(&v, "conversation")?;
    let op = val(&v, "action");
    if op == "lead" {
        return worker::manual(&st, t, key, a.sub, val(&v, "text")).await;
    }
    let _lock = st.chat.write.lock().await;
    let mut c = load(&st, t, C, key).await?;
    let mut extra = vec![];
    let mine = c["assignee"] == json!(a.sub);
    let free = c["assignee"].is_null();
    match op {
        "read" => {
            if c["seq"] != v["seq"] {
                return Ok(Json(c));
            }
            let mut r = find(&st, t, R, json!({"reader":a.sub,"conversation":key}))
                .await?
                .pop()
                .unwrap_or_else(|| json!({"id":uid(),"reader":a.sub,"conversation":key}));
            if r["incoming"] == c["incoming"] {
                return Ok(Json(c));
            }
            r["incoming"] = c["incoming"].clone();
            extra.push(row(R, &r));
            c["agent_read"] = c["seq"].clone();
        }
        _ if c["status"] == "closed" => return Err(conflict("CLOSED", "会话已结束")),
        "claim" if free => {
            c["status"] = json!("human");
            c["assigned_at"] = json!(chrono::Utc::now().timestamp_millis());
            c["assignee"] = json!(a.sub);
            c["handoff"] = json!(true)
        }
        "transfer" if mine => {
            let target = id(&v, "agent")?;
            let u: User = get_typed(&*st.store, "users", target)
                .await
                .ok_or_else(|| not_found("agent"))?;
            if u.tenant_id != t {
                return Err(not_found("agent"));
            }
            c["assigned_at"] = json!(chrono::Utc::now().timestamp_millis());
            c["assignee"] = json!(target);
        }
        "close" if mine || free => {
            c["status"] = json!("closed");
            c["closed"] = json!(chrono::Utc::now().timestamp_millis())
        }
        _ => return Err(conflict("ASSIGNED", "会话已被认领或操作无效")),
    }
    update(&st, t, c.clone(), extra).await?;
    if op != "read" {
        pipeline::audit(
            &st,
            t,
            Some(a.sub),
            "webchat.action",
            json!({"action":op,"conversation":key,"agent":c["assignee"]}),
        )
        .await;
    }
    Ok(Json(c))
}

pub(super) fn file_path(t: Uuid, key: Uuid) -> std::path::PathBuf {
    std::path::PathBuf::from(std::env::var("CHAT_FILE_DIR").unwrap_or_else(|_| "chat-files".into()))
        .join(t.to_string())
        .join(key.to_string())
}
async fn principal(st: &AppState, h: &HeaderMap) -> ApiResult<(Uuid, Uuid, bool)> {
    let token = bearer(h);
    if let Some(a) = crate::auth::verify_token(&st.config.jwt_secret, token) {
        return Ok((a.tid, a.sub, true));
    }
    let s = visitor(st, token).await?;
    Ok((id(&s, "tenant")?, id(&s, "visitor")?, false))
}
pub(super) async fn upload(State(st): State<AppState>, h: HeaderMap, mut body: Multipart) -> Reply {
    let (t, owner, agent) = principal(&st, &h).await?;
    st.chat.limit(format!("upload{owner}"), 12)?;
    let bad = || bad_request("IMAGE", "仅允许 5MB 内 JPEG、PNG、WebP");
    let field = body
        .next_field()
        .await
        .map_err(|_| bad())?
        .ok_or_else(bad)?;
    let bytes = field.bytes().await.map_err(|_| bad())?;
    if bytes.len() > 5 * 1024 * 1024 || bytes.len() < 24 {
        return Err(bad());
    }
    let mime = if bytes.starts_with(b"\x89PNG\r\n\x1a\n") && &bytes[12..16] == b"IHDR" {
        "image/png"
    } else if bytes.starts_with(&[255, 216, 255]) && bytes.ends_with(&[255, 217]) {
        "image/jpeg"
    } else if bytes.starts_with(b"RIFF") && &bytes[8..12] == b"WEBP" {
        "image/webp"
    } else {
        return Err(bad());
    };
    let key = uid();
    let path = file_path(t, key);
    let fail = |_| db_error("file".into());
    tokio::fs::create_dir_all(path.parent().unwrap())
        .await
        .map_err(fail)?;
    tokio::fs::write(&path, bytes).await.map_err(fail)?;
    let a = json!({"id":key,"owner":owner,"visitor":(!agent).then_some(owner),"mime":mime,"created":now_ts()});
    if let Err(e) = commit(&st, t, vec![row(A, &a)], None).await {
        let _ = tokio::fs::remove_file(path).await;
        return Err(e);
    }
    Ok(Json(json!({"id":key})))
}
pub(super) async fn download(
    State(st): State<AppState>,
    h: HeaderMap,
    Path(key): Path<Uuid>,
) -> ApiResult<Response> {
    let (t, owner, agent) = principal(&st, &h).await?;
    let a = load(&st, t, A, key).await?;
    if !agent && a["visitor"] != json!(owner) {
        return Err(not_found("file"));
    }
    let data = tokio::fs::read(file_path(t, key))
        .await
        .map_err(|_| not_found("file"))?;
    Ok((
        [
            ("content-type", val(&a, "mime")),
            ("cache-control", "private,no-store"),
            ("x-content-type-options", "nosniff"),
        ],
        data,
    )
        .into_response())
}
pub async fn channels(st: &AppState, t: Uuid, leads: &[Lead]) -> Vec<V> {
    let sites = find(st, t, S, json!({"bound":true}))
        .await
        .unwrap_or_default();
    if sites.is_empty() {
        return vec![];
    }
    let items = find(st, t, C, json!({})).await.unwrap_or_default();
    let online = st.chat.online(t).len();
    let start = now_ts() / 86400 * 86400;
    sites.iter().map(|s|{
 let site=rid(s);let rows:Vec<_>=items.iter().filter(|c|c["site"]==s["id"]).collect();
 json!({"channel_id":site,"source_id":site,"kind":"webchat","name":s["name"],"status":if s["enabled"]==true{"online"}else{"disabled"},"online":online,
 "today":rows.iter().filter(|c|number(c,"created")>=start*1000).count(),"waiting":rows.iter().filter(|c|matches!(val(c,"status"),"waiting"|"offline")).count(),"leads_today":leads.iter().filter(|l|l.source_id==Some(site)&&l.created_ts>=start).count(),"created_at":rfc3339_of(number(s,"created"))})
 }).collect()
}
pub(super) async fn stats(State(st): State<AppState>, Auth(a): Auth, Query(q): Query<V>) -> Reply {
    let mut all = find(&st, a.tid, C, json!({})).await?;
    let start = val(&q, "from").parse().unwrap_or(0);
    let end = val(&q, "to").parse().unwrap_or(i64::MAX);
    all.retain(|c| {
        (start..end).contains(&number(c, "created"))
            && ["site", "platform", "assignee"]
                .iter()
                .all(|k| val(&q, k).is_empty() || q[*k] == c[*k])
    });
    let leads: Vec<Lead> = list_typed(&*st.store, "leads", Some(a.tid)).await;
    let mut result = vec![];
    for c in all {
        let lead = leads.iter().find(|l| c["lead"] == json!(l.id));
        result.push(json!({"platform":c["platform"],"visitor":c["visitor"],"status":c["status"],"human":c["handoff"],"lead":c["lead"],"amount":lead.and_then(|l|l.deal_amount_cny),"response":c["first_reply"].as_i64().map(|n|n-number(&c,"created")),"duration":c["closed"].as_i64().map(|n|n-number(&c,"created")),"ai":c["outgoing"]!=0&&c["handoff"]!=true&&c["status"]=="closed"}))
    }
    Ok(Json(json!(result)))
}
