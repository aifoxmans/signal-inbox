use super::*;
use tokio::sync::oneshot;

#[derive(Default)]
pub(crate) struct Transport {
    pending: Mutex<HashMap<(Uuid, String), oneshot::Sender<Option<String>>>>,
    #[cfg(feature = "telegram-mtproto")]
    pub(crate) telegram: Mutex<HashMap<Uuid, grammers_client::Client>>,
    pub(super) processing: [AsyncMutex<()>; 32],
}
impl Transport {
    pub(crate) fn ack(&self, instance: Uuid, echo: &str, event: &V) {
        if let Some(tx) = self
            .pending
            .lock()
            .unwrap()
            .remove(&(instance, echo.into()))
        {
            let mid = &event["data"]["message_id"];
            let ok = event["status"] == "ok" && event["retcode"] == 0;
            let _ = tx.send(if ok {
                mid.as_i64()
                    .map(|n| n.to_string())
                    .or_else(|| mid.as_str().map(str::to_owned))
            } else {
                None
            });
        }
    }
}
enum Receipt {
    Sent(String),
    Simulated,
    Failed,
    Unknown,
}
async fn qq(st: &AppState, t: Uuid, r: &V, text: &str, quote: Option<&str>) -> Receipt {
    let Some(i) = list_typed::<QqInstance>(&*st.store, "qq_instances", Some(t))
        .await
        .into_iter()
        .find(|i| {
            r["source"] == json!(i.source_id)
                && r["account"] == json!(i.qq_uin)
                && r["instance"] == json!(i.id)
                && i.state == "online"
        })
    else {
        return Receipt::Failed;
    };
    let socket = st.qq_ws.lock().unwrap().get(&i.id).map(|(_, s)| s.clone());
    let Some(socket) = socket else {
        return if i.driver == "mock" && st.config.demo_mode {
            Receipt::Simulated
        } else {
            Receipt::Failed
        };
    };
    let Ok(peer) = val(r, "peer").parse::<i64>() else {
        return Receipt::Failed;
    };
    let mut segments = vec![];
    if let Some(mid) = quote {
        segments.push(json!({"type":"reply","data":{"id":mid}}))
    }
    segments.push(json!({"type":"text","data":{"text":text}}));
    let (action, param) = if r["kind"] == "group" {
        ("send_group_msg", "group_id")
    } else {
        ("send_private_msg", "user_id")
    };
    let echo = format!("dialog:{}", uid());
    let key = (i.id, echo.clone());
    let (tx, rx) = oneshot::channel();
    st.chat
        .dialogs
        .pending
        .lock()
        .unwrap()
        .insert(key.clone(), tx);
    let frame = json!({"action":action,"echo":echo,"params":{(param):peer,"message":segments}});
    let result = if socket.send(frame.to_string()).is_err() {
        Receipt::Failed
    } else {
        match tokio::time::timeout(Duration::from_secs(12), rx).await {
            Ok(Ok(Some(mid))) => Receipt::Sent(mid),
            Ok(Ok(None)) => Receipt::Failed,
            _ => Receipt::Unknown,
        }
    };
    st.chat.dialogs.pending.lock().unwrap().remove(&key);
    result
}
async fn telegram(st: &AppState, t: Uuid, r: &V, _text: &str, _quote: Option<&str>) -> Receipt {
    let Some(session) = list_typed::<TgSession>(&*st.store, "tg_sessions", Some(t))
        .await
        .into_iter()
        .find(|s| {
            r["source"] == json!(s.source_id) && s.state == "online" && s.flood_wait_ts <= now_ts()
        })
    else {
        return Receipt::Failed;
    };
    if session.driver == "mock" && st.config.demo_mode {
        return Receipt::Simulated;
    }
    #[cfg(feature = "telegram-mtproto")]
    {
        use grammers_client::types::{Chat, InputMessage};
        let client = st
            .chat
            .dialogs
            .telegram
            .lock()
            .unwrap()
            .get(&session.id)
            .cloned();
        let Some(client) = client else {
            return Receipt::Failed;
        };
        let mut dialogs = client.iter_dialogs();
        while let Ok(Some(d)) = dialogs.next().await {
            let chat = d.chat();
            let kind = match chat {
                Chat::User(_) => "private",
                Chat::Group(_) => "group",
                Chat::Channel(_) => continue,
            };
            if r["kind"] != kind
                || !(r["peer"] == chat.id().to_string()
                    || kind == "group" && r["peer"] == format!("-100{}", chat.id()))
            {
                continue;
            }
            if crate::telegram::is_destroyed(st, session.id) || !still_authorized(st, t, r).await {
                return Receipt::Failed;
            }
            let message = InputMessage::text(_text).reply_to(_quote.and_then(|s| s.parse().ok()));
            return match client.send_message(chat.pack(), message).await {
                Ok(m) => Receipt::Sent(m.id().to_string()),
                Err(e) => {
                    if let Some(secs) = crate::telegram::mtproto::flood_wait_secs(&e) {
                        crate::telegram::record_dialog_flood(st, session.id, secs).await;
                        Receipt::Failed
                    } else {
                        Receipt::Unknown
                    }
                }
            };
        }
    }
    Receipt::Failed
}
async fn still_authorized(st: &AppState, t: Uuid, r: &V) -> bool {
    let Ok(current) = load(st, t, ROOMS, rid(r)).await else {
        return false;
    };
    current["version"] == r["version"]
        && current["assignee"] == r["assignee"]
        && current["handoff"] == r["handoff"]
        && (!r["assignee"].is_null() || current["seq"] == r["seq"])
        && active_room(st, t, &current).await.is_ok()
}
pub(super) async fn deliver(st: &AppState, t: Uuid, key: Uuid, actor: Option<Uuid>, v: V) -> Reply {
    let text = val(&v, "text");
    let client = val(&v, "client_id");
    if text.is_empty() || text.chars().count() > 2000 || !(8..=120).contains(&client.len()) {
        return Err(bad_request("TEXT", "请输入 1–2000 个字符和发送编号"));
    }
    let nonce = format!("out:{client}");
    let (r, m, quote) = {
        let _g = st.chat.write.lock().await;
        let mut r = load(st, t, ROOMS, key).await?;
        active_room(st, t, &r).await?;
        if let Some(prev) = find(st, t, EVENTS, json!({"room":key,"nonce":nonce}))
            .await?
            .pop()
        {
            if prev["actor"] != json!(actor)
                || val(&prev, "text") != text
                || prev["reply"] != v["reply"]
            {
                return Err(conflict("DUPLICATE", "发送编号已被其他消息使用"));
            }
            return Ok(Json(prev));
        }
        let manual = actor.is_some();
        if r["mode"] == "monitor"
            || r["assignee"] != json!(actor)
            || (!manual
                && (r["mode"] != "auto"
                    || r["consent"] != true
                    || r["version"] != v["version"]
                    || r["handoff"] != v["handoff"]
                    || r["seq"] != v["seq"]
                    || r["waiting"] == true))
        {
            return Err(forbidden("CLAIM", "请认领可发送的会话，或检查自动接待状态"));
        }
        if r["kind"] == "private" && r["received"] != r["version"] {
            return Err(forbidden("PRIVATE", "启用后需等待对方先发消息"));
        }
        let mut quoted = V::Null;
        if !v["reply"].is_null() {
            quoted = load(st, t, EVENTS, id(&v, "reply")?).await?;
            if quoted["room"] != r["id"]
                || quoted["role"] != "in"
                || val(&quoted, "external").is_empty()
            {
                return Err(bad_request("REPLY", "引用消息无效"));
            }
        }
        if blocked(st, t, &r, val(&quoted, "author")).await {
            return Err(forbidden("BLOCKED", "会话或联系人已屏蔽"));
        }
        if !manual && load(st, t, S, id(&r, "site")?).await?["enabled"] != true {
            return Err(forbidden("SITE", "知识库站点已停用"));
        }
        let now = millis().max(number(&r, "updated") + 1);
        let wait = if manual {
            2
        } else {
            number(&r, "cooldown").max(5)
        };
        if now < number(&r, "sent") + wait * 1000 {
            return Err(conflict("COOLDOWN", "发送过于频繁，稍后再试"));
        }
        st.chat.limit(format!("channel:{}", r["source"]), 20)?;
        let seq = number(&r, "seq") + 1;
        let m = json!({"id":uid(),"room":key,"nonce":nonce,"version":r["version"],"role":if manual{"agent"}else{"ai"},"actor":actor,"text":text,"ts_ms":now,"seq":seq,"reply":v["reply"],"quote":quote_text(&quoted),"state":"sending"});
        r["seq"] = json!(seq);
        r["read"] = json!(seq);
        r["sent"] = json!(now);
        r["updated"] = json!(now);
        r["preview"] = json!(trim(text, 90));
        save(st, t, &r, vec![row(EVENTS, &m)]).await?;
        (r, m, quoted)
    };
    let mid = quote["external"].as_str();
    let outcome = if !still_authorized(st, t, &r).await {
        Receipt::Failed
    } else if r["platform"] == "qq" {
        qq(st, t, &r, text, mid).await
    } else {
        tokio::time::timeout(Duration::from_secs(25), telegram(st, t, &r, text, mid))
            .await
            .unwrap_or(Receipt::Unknown)
    };
    let _g = st.chat.write.lock().await;
    let mut room = load(st, t, ROOMS, key).await?;
    let mut event = load(st, t, EVENTS, rid(&m)).await?;
    event["state"] = match outcome {
        Receipt::Sent(remote) => {
            event["external"] = json!(remote);
            json!("sent")
        }
        Receipt::Simulated => json!("simulated"),
        Receipt::Failed => json!("failed"),
        Receipt::Unknown => json!("unknown"),
    };
    if matches!(val(&event, "state"), "failed" | "unknown") && room["version"] == r["version"] {
        room["waiting"] = json!(true)
    }
    save(st, t, &room, vec![row(EVENTS, &event)]).await?;
    pipeline::audit(
        st,
        t,
        actor,
        "dialog.send",
        json!({"room":key,"message":event["id"],"state":event["state"]}),
    )
    .await;
    Ok(Json(event))
}
