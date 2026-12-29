use super::*;
use aes::cipher::{block_padding::NoPadding, BlockDecryptMut, BlockEncryptMut, KeyIvInit};
use base64::{
    engine::{
        general_purpose::{NO_PAD, STANDARD},
        GeneralPurpose,
    },
    Engine,
};
use serde::Deserialize;
use sha1::{Digest, Sha1};
use subtle::ConstantTimeEq;

#[derive(Deserialize)]
pub(super) struct Params {
    timestamp: String,
    nonce: String,
    msg_signature: String,
    echostr: Option<String>,
}
#[derive(Deserialize)]
struct Envelope {
    #[serde(rename = "Encrypt")]
    encrypted: String,
}
#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Incoming {
    to_user_name: String,
    from_user_name: String,
    msg_type: String,
    #[serde(default)]
    msg_id: String,
    #[serde(default)]
    content: String,
    #[serde(default)]
    media_id: String,
    #[serde(rename = "AgentID")]
    agent_id: String,
}
pub(super) fn key(s: &str) -> Option<[u8; 32]> {
    if s.len() != 43 {
        return None;
    }
    // Management consoles can generate 43 random base64 characters, including
    // non-zero unused bits in the last symbol.
    GeneralPurpose::new(
        &base64::alphabet::STANDARD,
        NO_PAD.with_decode_allow_trailing_bits(true),
    )
    .decode(s)
    .ok()?
    .try_into()
    .ok()
}
struct Wire {
    key: [u8; 32],
    token: String,
    corp: String,
}
impl Wire {
    fn new(st: &AppState, cfg: &V) -> Option<Self> {
        Some(Self {
            key: key(&unlock(st, cfg, "aes_key").ok()?)?,
            token: unlock(st, cfg, "token").ok()?,
            corp: val(cfg, "corp_id").to_owned(),
        })
    }
    fn signature(&self, ts: &str, nonce: &str, cipher: &str) -> String {
        let mut fields = [self.token.as_str(), ts, nonce, cipher];
        fields.sort_unstable();
        format!("{:x}", Sha1::digest(fields.concat().as_bytes()))
    }
    fn open(&self, p: &Params, encoded: &str) -> Option<String> {
        if now_ts().abs_diff(p.timestamp.parse().ok()?) > 300
            || p.nonce.is_empty()
            || p.nonce.len() > 128
        {
            return None;
        }
        let sig = self.signature(&p.timestamp, &p.nonce, encoded);
        if !bool::from(sig.as_bytes().ct_eq(p.msg_signature.as_bytes())) {
            return None;
        }
        let mut data = STANDARD.decode(encoded).ok()?;
        if data.is_empty() || data.len() % 32 != 0 {
            return None;
        }
        let plain = cbc::Decryptor::<aes::Aes256>::new_from_slices(&self.key, &self.key[..16])
            .ok()?
            .decrypt_padded_mut::<NoPadding>(&mut data)
            .ok()?;
        let pad = *plain.last()? as usize;
        if !(1..=32).contains(&pad) || !plain.ends_with(&vec![pad as u8; pad]) {
            return None;
        }
        let plain = &plain[..plain.len() - pad];
        let end = 20 + u32::from_be_bytes(plain.get(16..20)?.try_into().ok()?) as usize;
        if plain.get(end..)? != self.corp.as_bytes() {
            return None;
        }
        String::from_utf8(plain.get(20..end)?.to_vec()).ok()
    }
    fn respond(&self, user: &str, text: &str) -> Option<String> {
        let now = now_ts().to_string();
        let content = quick_xml::escape::escape(text);
        let body=format!("<xml><ToUserName>{user}</ToUserName><FromUserName>{}</FromUserName><CreateTime>{now}</CreateTime><MsgType>text</MsgType><Content>{content}</Content></xml>",self.corp);
        let mut data = uid().as_bytes().to_vec();
        data.extend_from_slice(&(body.len() as u32).to_be_bytes());
        data.extend_from_slice(body.as_bytes());
        data.extend_from_slice(self.corp.as_bytes());
        let pad = 32 - data.len() % 32;
        data.resize(data.len() + pad, pad as u8);
        let n = data.len();
        let cipher = cbc::Encryptor::<aes::Aes256>::new_from_slices(&self.key, &self.key[..16])
            .ok()?
            .encrypt_padded_mut::<NoPadding>(&mut data, n)
            .ok()?;
        let encoded = STANDARD.encode(cipher);
        let nonce = uid().simple().to_string();
        let sig = self.signature(&now, &nonce, &encoded);
        Some(format!("<xml><Encrypt><![CDATA[{encoded}]]></Encrypt><MsgSignature><![CDATA[{sig}]]></MsgSignature><TimeStamp>{now}</TimeStamp><Nonce><![CDATA[{nonce}]]></Nonce></xml>"))
    }
}
type ResultHttp = Result<Response, StatusCode>;
const DENY: StatusCode = StatusCode::FORBIDDEN;
pub(super) async fn verify(
    State(st): State<AppState>,
    Path(t): Path<Uuid>,
    Query(p): Query<Params>,
) -> ResultHttp {
    let cfg = saved(&st, t).await.map_err(|_| DENY)?;
    let wire = Wire::new(&st, &cfg).ok_or(DENY)?;
    let echo = wire
        .open(&p, p.echostr.as_deref().ok_or(DENY)?)
        .ok_or(DENY)?;
    Ok(([("cache-control", "no-store")], echo).into_response())
}
pub(super) async fn receive(
    State(st): State<AppState>,
    Path(t): Path<Uuid>,
    Query(p): Query<Params>,
    body: String,
) -> ResultHttp {
    let cfg = active_config(&st, t).await.map_err(|_| DENY)?;
    let wire = Wire::new(&st, &cfg).ok_or(DENY)?;
    let envelope: Envelope = quick_xml::de::from_str(&body).map_err(|_| DENY)?;
    let plain = wire.open(&p, &envelope.encrypted).ok_or(DENY)?;
    let m: Incoming = quick_xml::de::from_str(&plain).map_err(|_| DENY)?;
    if m.to_user_name != wire.corp || m.agent_id != unlock(&st, &cfg, "app_id").map_err(|_| DENY)? {
        return Err(DENY);
    }
    let Some(binding) = bindings(&cfg).find(|b| val(b, "userid") == m.from_user_name) else {
        return Ok(().into_response());
    };
    if m.msg_type == "event" {
        return Ok(().into_response());
    }
    let actor = id(binding, "agent").map_err(|_| DENY)?;
    if m.msg_id.is_empty() || m.msg_id.len() > 64 || !m.msg_id.bytes().all(|b| b.is_ascii_digit()) {
        return Err(DENY);
    }
    let guard = st.chat.write.lock().await;
    if saved(&st, t).await.map_err(|_| DENY)?["revision"] != cfg["revision"] {
        return Err(DENY);
    }
    let u: User = get_typed(&*st.store, "users", actor).await.ok_or(DENY)?;
    if u.tenant_id != t {
        return Err(DENY);
    }
    let result = if !matches!(m.msg_type.as_str(), "text" | "image") {
        "请发送文字或图片。发送「帮助」查看接待指令。".into()
    } else {
        match command(&st, t, &cfg, actor, &m).await {
            Ok(s) => s,
            Err((status, Json(e))) if status.is_client_error() => {
                val(&e["error"], "message").to_owned()
            }
            Err(_) => return Err(StatusCode::SERVICE_UNAVAILABLE),
        }
    };
    drop(guard);
    let xml = wire
        .respond(&m.from_user_name, &result)
        .ok_or(StatusCode::INTERNAL_SERVER_ERROR)?;
    Ok((
        [
            ("content-type", "application/xml; charset=utf-8"),
            ("cache-control", "no-store"),
        ],
        xml,
    )
        .into_response())
}

const HELP:&str="客服指令\n5 分钟内仅一位访客发消息时，直接发文字或图片即可回复并认领。\n进入 编号　固定接待，直至退出、转接或结束\n当前　查看回复对象\n退出　解除固定，保留认领\n列表　待接待和我的会话\n认领 编号\n查看 编号\n回复 编号 内容\n转接 编号 成员UserID\n结束 编号";
pub(super) fn preview(m: &V, n: usize) -> String {
    let mut text = val(m, "text").replace(['<', '>'], " ").replace('\r', "");
    if text.chars().count() > n {
        text = text.chars().take(n).collect::<String>() + "…"
    }
    if !m["file"].is_null() {
        text.push_str(" [图片]")
    }
    text
}
fn split(s: &str) -> (&str, &str) {
    let s = s.trim();
    s.split_once(char::is_whitespace)
        .map(|(a, b)| (a, b.trim()))
        .unwrap_or((s, ""))
}
async fn command(st: &AppState, t: Uuid, cfg: &V, actor: Uuid, m: &Incoming) -> ApiResult<String> {
    let fingerprint =
        sha256_hex(format!("{t}:{}:{}:{}", m.agent_id, m.from_user_name, m.msg_id).as_bytes());
    let receipt = Uuid::parse_str(&fingerprint[..32]).unwrap();
    if !find(st, t, EVENTS, json!({"id":receipt})).await?.is_empty() {
        return Ok("该指令已处理，无需重发。".into());
    }

    let done = json!({"id":receipt,"kind":"done","created":now_ts()});
    let mut extra = vec![row(EVENTS, &done)];
    let (op, tail) = split(&m.content);
    let (raw, body) = split(tail);
    let label = raw.trim_start_matches('#').to_ascii_lowercase();
    let mine = |c: &V| routing::mine(c, actor);
    let pending = routing::pending;
    if m.msg_type == "image" || !is_command(op) {
        let mut c = match routing::resolve(st, t, cfg, actor).await? {
            routing::Target::Fixed(c) | routing::Target::Quick(c) => c,
            routing::Target::None(reason) => {
                commit(st, t, extra, None).await?;
                return Ok(format!("未发送。{reason}"));
            }
        };
        let claim = pending(&c);
        if claim {
            assign(&mut c, actor)
        }
        let label = code(&c);
        if m.msg_type == "image" {
            if m.media_id.is_empty() || m.media_id.len() > 1024 {
                return Ok("图片凭证无效，请重新发送。".into());
            }
            st.chat.limit(format!("wecom-photo-{actor}"), 12)?;
            let job = json!({"id":receipt,"kind":"photo","actor":actor,"tenant":t,"revision":cfg["revision"],
           "conversation":c["id"],"visitor":c["visitor"],"assigned_at":c["assigned_at"],"seq":c["seq"],
           "media":proxy::encrypt_password(&st.config.jwt_secret,&m.media_id),"created":now_ts()});
            update(st, t, c, vec![row(EVENTS, &job)]).await?;
            return Ok(format!("正在发送图片至 #{label}。"));
        }
        return text_reply(st, t, actor, c, &m.content, &fingerprint, extra).await;
    }
    if op == "当前" {
        return Ok(routing::resolve(st, t, cfg, actor).await?.describe());
    }
    if op == "退出" {
        extra.push(routing::focus(t, actor, cfg, &V::Null));
        commit(st, t, extra, None).await?;
        return Ok("已退出固定会话，保留认领。收到新的访客消息后可快捷回复。".into());
    }
    if op == "列表" {
        let mut rows = find(st, t, C, json!({"status":"waiting"})).await?;
        rows.extend(find(st, t, C, json!({"status":"offline"})).await?);
        rows.extend(find(st, t, C, json!({"assignee":actor,"status":"human"})).await?);
        rows.retain(|c| mine(c) || pending(c));
        rows.sort_by_key(|c| std::cmp::Reverse(number(c, "updated")));
        let mut answer = format!("待接待和我的会话共 {} 条，最近 10 条", rows.len());
        for c in rows.iter().take(10) {
            answer.push_str(&format!(
                "\n{} #{} {}",
                if mine(c) { "我的" } else { "待接待" },
                code(c),
                val(c, "preview")
                    .chars()
                    .take(26)
                    .collect::<String>()
                    .replace(['\n', '<', '>'], " ")
            ));
        }
        return Ok(answer);
    }
    if !matches!(op, "进入" | "认领" | "查看" | "回复" | "结束" | "转接")
        || label.len() != 8
        || !label.bytes().all(|b| b.is_ascii_hexdigit())
        || (!matches!(op, "回复" | "转接") && !body.is_empty())
    {
        return Ok(HELP.into());
    }
    let mut rows = find(st, t, C, json!({"wecom_code":label})).await?;
    if rows.is_empty() {
        // Pre-existing conversations acquire their indexed short code on the next update.
        rows = find(st, t, C, json!({}))
            .await?
            .into_iter()
            .filter(|c| c["wecom_code"].is_null() && code(c) == label)
            .collect();
    }
    if rows.len() != 1 {
        return Ok("编号无效或重复，请在工作台确认。".into());
    }
    let c = rows.pop().unwrap();
    let key = rid(&c);
    if c["status"] == "closed" {
        return Ok("会话已结束。".into());
    }
    if !mine(&c) && !pending(&c) {
        return Ok("会话当前不可接待或已由其他客服认领。".into());
    }
    if op == "查看" {
        let history = st
            .store
            .chat_page(t, json!({"conversation":key}), None, false, 6)
            .await
            .map_err(db_error)?;
        let mut out = format!("#{label} 最近消息");
        for msg in history {
            let role = match val(&msg, "role") {
                "visitor" => "访客",
                "agent" => "客服",
                _ => "AI",
            };
            out.push_str(&format!("\n{role}：{}", preview(&msg, 70)));
        }
        return Ok(out);
    }

    if op == "进入" {
        let mut c = c;
        if pending(&c) {
            assign(&mut c, actor)
        }
        extra.push(routing::focus(t, actor, cfg, &c));
        update(st, t, c, extra).await?;
        pipeline::audit(
            st,
            t,
            Some(actor),
            "wecom.enter",
            json!({"conversation":key}),
        )
        .await;
        return Ok(format!(
            "已进入 #{label}，文字和图片将直接发给这位访客。发送「退出」解除固定。"
        ));
    }
    if op != "认领" && !mine(&c) {
        return Ok(format!("请先发送「认领 {label}」。"));
    }
    let mut args = json!({});
    let (action, answer) = match op {
        "认领" if mine(&c) => return Ok(format!("你已认领 #{label}。")),
        "认领" => (
            "claim",
            format!("已认领 #{label}，发送「进入 {label}」可固定接待。"),
        ),
        "回复" => return text_reply(st, t, actor, c, body, &fingerprint, extra).await,
        "转接" => {
            let Some(target) =
                bindings(cfg).find(|b| b["userid"] == body && b["agent"] != json!(actor))
            else {
                return Ok("请填写另一位已绑定客服的 UserID。".into());
            };
            args["agent"] = target["agent"].clone();
            ("transfer", format!("已转接 #{label}。"))
        }
        "结束" => ("close", format!("已结束 #{label}。")),
        _ => return Ok(HELP.into()),
    };
    let _ = action_locked(st, t, actor, key, action, &args, extra).await?;
    Ok(answer)
}
fn is_command(op: &str) -> bool {
    matches!(
        op,
        "帮助" | "列表" | "当前" | "进入" | "退出" | "认领" | "查看" | "回复" | "转接" | "结束"
    ) || op.starts_with(['/', '#', '!', '！'])
        || op.is_empty()
        || ["进入", "认领", "查看", "回复", "转接", "结束"]
            .iter()
            .any(|cmd| {
                op.strip_prefix(*cmd).is_some_and(|s| {
                    s.starts_with(['#', ':', '：'])
                        || s.len() == 8 && s.bytes().all(|b| b.is_ascii_hexdigit())
                })
            })
}
async fn text_reply(
    st: &AppState,
    t: Uuid,
    actor: Uuid,
    c: V,
    body: &str,
    fingerprint: &str,
    extra: Vec<ChatWrite>,
) -> ApiResult<String> {
    if body.trim().is_empty() {
        return Ok("请填写回复内容。".into());
    }
    let label = code(&c);
    let key = rid(&c);
    let client = format!("wecom-{fingerprint}");
    let _ = append(
        st,
        t,
        c,
        &actor.to_string(),
        "agent",
        &json!({"text":body,"client_id":client}),
        extra,
    )
    .await?;
    pipeline::audit(
        st,
        t,
        Some(actor),
        "wecom.reply",
        json!({"conversation":key}),
    )
    .await;
    Ok(format!("已回复 #{label}。"))
}
