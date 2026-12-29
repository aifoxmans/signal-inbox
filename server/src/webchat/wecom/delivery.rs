use super::*;
use futures_util::{stream, StreamExt};
use std::sync::{Arc, OnceLock};
type Token = Arc<AsyncMutex<(String, i64, String)>>;
#[derive(Default)]
pub(in crate::webchat) struct Runtime {
    tokens: Mutex<HashMap<Uuid, Token>>,
    pub(super) status: Mutex<HashMap<Uuid, V>>,
}
impl Runtime {
    pub(super) fn clear(&self, t: Uuid) {
        self.tokens.lock().unwrap().remove(&t);
        self.status.lock().unwrap().remove(&t);
    }
}
fn endpoint() -> String {
    #[cfg(debug_assertions)]
    if let Ok(port) = std::env::var("WECOM_FIXTURE_PORT") {
        if let Ok(port) = port.parse::<u16>() {
            return format!("http://127.0.0.1:{port}");
        }
    }
    "https://qyapi.weixin.qq.com".into()
}
async fn request(req: reqwest::RequestBuilder) -> Result<V, String> {
    req.send()
        .await
        .and_then(|r| r.error_for_status())
        .map_err(|_| "企业微信请求失败，请检查出口网络".to_string())?
        .json()
        .await
        .map_err(|_| "企业微信响应异常".into())
}
fn check(v: &V) -> Result<(), String> {
    let code = v["errcode"].as_i64().unwrap_or(-1);
    if code != 0 {
        let hint = match code {
            60020 => "请配置企业可信 IP",
            40013 | 40001 | 40096 => "请核对企业 ID 和 AppSecret",
            40014 | 42001 => "访问凭证失效",
            40003 | 81013 => "请核对成员 UserID 和应用可见范围",
            40056 | 48002 => "请核对 AgentId 及应用权限",
            _ => "请核对自建应用配置",
        };
        return Err(format!("企业微信错误 {code}，{hint}"));
    }
    if !val(v, "invaliduser").is_empty() || !val(v, "unlicenseduser").is_empty() {
        return Err("部分成员无法接收，请检查 UserID、许可及可见范围".into());
    }
    Ok(())
}
pub(super) enum Request<'a> {
    Message(&'a str, V),
    Upload(&'a [u8], &'a str),
    Download(&'a str),
}
pub(super) async fn send(
    st: &AppState,
    t: Uuid,
    cfg: &V,
    to: &str,
    text: &str,
) -> Result<(), String> {
    invoke(
        st,
        t,
        cfg,
        Request::Message(to, json!({"msgtype":"text","text":{"content":text}})),
    )
    .await
    .map(|_| ())
}

pub(super) async fn invoke(
    st: &AppState,
    t: Uuid,
    cfg: &V,
    op: Request<'_>,
) -> Result<(V, Vec<u8>), String> {
    static HTTP: OnceLock<reqwest::Client> = OnceLock::new();
    let client = HTTP.get_or_init(|| {
        reqwest::Client::builder()
            .timeout(Duration::from_secs(6))
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .expect("WeCom client")
    });
    let cred = |k| unlock(st, cfg, k).map_err(|_| "请重新配置应用凭据".to_string());
    let agent = cred("app_id")?
        .parse::<u32>()
        .map_err(|_| "请核对 AgentId")?;
    let access = st
        .chat
        .wecom
        .tokens
        .lock()
        .unwrap()
        .entry(t)
        .or_default()
        .clone();
    let base = endpoint();
    for attempt in 0..2 {
        let mut cached = access.lock().await;
        if cached.1 <= now_ts() || cached.2 != val(cfg, "revision") {
            let v = request(client.get(format!("{base}/cgi-bin/gettoken")).query(&[
                ("corpid", val(cfg, "corp_id")),
                ("corpsecret", cred("app_secret")?.as_str()),
            ]))
            .await?;
            check(&v)?;
            if val(&v, "access_token").is_empty() {
                return Err("企业微信未返回凭证".into());
            }
            *cached = (
                val(&v, "access_token").into(),
                now_ts() + number(&v, "expires_in").clamp(60, 7200) - 60,
                val(cfg, "revision").to_owned(),
            );
        }
        let token = cached.0.clone();
        drop(cached);
        if saved(st, t).await.map_err(|_| "读取配置失败")?["revision"] != cfg["revision"] {
            return Err("配置已变更，请重新测试".into());
        }

        let v = match &op {
            Request::Message(to, body) => {
                let mut data = body.clone();
                data["agentid"] = json!(agent);
                data["touser"] = json!(to);
                data["enable_duplicate_check"] = json!(1);
                data["duplicate_check_interval"] = json!(60);
                request(
                    client
                        .post(format!("{base}/cgi-bin/message/send"))
                        .query(&[("access_token", &token)])
                        .json(&data),
                )
                .await?
            }
            Request::Upload(bytes, mime) => {
                let name = if *mime == "image/png" {
                    "image.png"
                } else {
                    "image.jpg"
                };
                let part = reqwest::multipart::Part::bytes(bytes.to_vec())
                    .file_name(name)
                    .mime_str(mime)
                    .map_err(|_| "图片类型错误")?;
                request(
                    client
                        .post(format!("{base}/cgi-bin/media/upload"))
                        .query(&[("access_token", token.as_str()), ("type", "image")])
                        .multipart(reqwest::multipart::Form::new().part("media", part)),
                )
                .await?
            }
            Request::Download(id) => {
                let mut res = client
                    .get(format!("{base}/cgi-bin/media/get"))
                    .query(&[("access_token", token.as_str()), ("media_id", *id)])
                    .send()
                    .await
                    .and_then(|r| r.error_for_status())
                    .map_err(|_| "下载企业微信图片失败")?;
                let mut bytes = vec![];
                while let Some(chunk) = res.chunk().await.map_err(|_| "读取企业微信图片失败")?
                {
                    if bytes.len() + chunk.len() > 10 * 1024 * 1024 {
                        return Err("企业微信图片超出 10 MiB".into());
                    }
                    bytes.extend_from_slice(&chunk)
                }
                if bytes.first() != Some(&b'{') {
                    return Ok((V::Null, bytes));
                }
                serde_json::from_slice(&bytes).map_err(|_| "图片素材不可用")?
            }
        };
        if attempt == 0 && matches!(number(&v, "errcode"), 40014 | 42001) {
            let mut current = access.lock().await;
            if current.0 == token {
                current.1 = 0
            }
            continue;
        }
        // Successful media/upload responses may omit errcode entirely.
        if matches!(op, Request::Upload(..))
            && v["errcode"].is_null()
            && !val(&v, "media_id").is_empty()
        {
            return Ok((v, vec![]));
        }
        check(&v)?;
        return Ok((v, vec![]));
    }
    Err("请检查企业微信应用凭据".into())
}
async fn deliver(st: &AppState, t: Uuid, event: &V) -> Result<(), String> {
    let cfg = active_config(st, t).await.map_err(|_| "读取配置失败")?;
    if cfg.is_null()
        || cfg["revision"] != event["revision"]
        || now_ts() - number(event, "created") > 600
    {
        return Ok(());
    }
    let c = load(
        st,
        t,
        C,
        id(event, "conversation").map_err(|_| "会话编号无效")?,
    )
    .await
    .map_err(|_| "会话已不可用")?;
    if c["status"] == "closed" || !event["agent"].is_null() && c["assignee"] != event["agent"] {
        return Ok(());
    }
    let site = load(st, t, S, id(&c, "site").map_err(|_| "无效站点")?)
        .await
        .map_err(|_| "读取站点失败")?;
    if site["enabled"] != true {
        return Ok(());
    }
    let users = agents(st, t).await;

    let mut targets = vec![];
    let mut actors = vec![];
    for b in bindings(&cfg) {
        if (c["assignee"].is_null() || b["agent"] == c["assignee"])
            && users.iter().any(|u| u["id"] == b["agent"])
        {
            targets.push(val(b, "userid"));
            actors.push(id(b, "agent").map_err(|_| "成员配置异常")?);
        }
    }
    if targets.is_empty() {
        return Ok(());
    }
    let to = targets.join("|");
    let label = code(&c);
    let title = clean(val(&site, "name"), 30);
    let Ok(mid) = id(event, "message") else {
        return send(
            st,
            t,
            &cfg,
            &to,
            &format!("【{title}】会话 #{label} 已转接给你。\n查看 {label}　·　进入 {label}"),
        )
        .await;
    };
    let msg = load(st, t, M, mid).await.map_err(|_| "消息已不可用")?;
    if msg["conversation"] != c["id"] || msg["role"] != "visitor" {
        return Ok(());
    }
    let pic = !msg["file"].is_null();
    let body = clean(val(&msg, "text"), 420);
    let words = if body.is_empty() {
        "📷 访客发来一张图片"
    } else {
        &body
    };
    let heading = if c["assignee"].is_null() {
        "待接待"
    } else {
        "接待中"
    };
    let focus = find(
        st,
        t,
        EVENTS,
        json!({"kind":"focus","revision":cfg["revision"]}),
    )
    .await
    .map_err(|_| "读取会话失败")?;
    let mut groups = std::collections::BTreeMap::<String, (Vec<&str>, Vec<Uuid>)>::new();
    for (user, actor) in targets.iter().zip(actors) {
        let pinned = focus
            .iter()
            .find(|r| r["actor"] == json!(actor))
            .and_then(|r| id(r, "conversation").ok());
        let hint = match pinned {
            Some(k) if k == rid(&c) => "已固定 · 直接回复文字或图片".to_string(),
            Some(k) => format!(
                "当前固定 #{}，切换请发「进入 {label}」",
                &k.simple().to_string()[..8]
            ),
            None => format!("单一访客 5 分钟内可直回 · 进入 {label}"),
        };
        let group = groups.entry(hint).or_default();
        group.0.push(user);
        group.1.push(actor);
    }
    for (hint, (recipients, actors)) in groups {
        let recipients = recipients.join("|");
        let meta = format!(
            "{title} · #{label} · {heading} · 第 {} 条",
            number(event, "seq")
        );
        let content = format!("**{words}**\n\n> <font color=\"comment\">{meta}</font>\n> {hint}");
        if invoke(
            st,
            t,
            &cfg,
            Request::Message(
                &recipients,
                json!({"msgtype":"markdown","markdown":{"content":content}}),
            ),
        )
        .await
        .is_err()
        {
            send(
                st,
                t,
                &cfg,
                &recipients,
                &format!("「{words}」\n\n{meta}\n{hint}"),
            )
            .await?;
        }
        commit(
            st,
            t,
            routing::recent(t, &cfg, &c, &actors, number(&msg, "ts_ms")),
            None,
        )
        .await
        .map_err(|_| "无法保存快捷回复目标")?;
    }
    if pic {
        if let Err(reason) = media::forward(st, t, &cfg, &to, &c, &msg).await {
            let _ = send(
                st,
                t,
                &cfg,
                &to,
                &format!("#{label} 图片无法展示，请在网页工作台查看。"),
            )
            .await;
            st.chat
                .wecom
                .status
                .lock()
                .unwrap()
                .insert(t, json!({"error":reason,"at":now_ts()}));
        }
    }
    Ok(())
}
// Keep visitor-controlled markup out of the assistant's controls.
fn clean(text: &str, n: usize) -> String {
    let mut out: String = text
        .chars()
        .take(n)
        .map(|ch| match ch {
            '<' => '＜',
            '>' => '＞',
            '*' => '＊',
            '[' => '［',
            ']' => '］',
            '`' => '｀',
            '#' => '＃',
            '\\' => '＼',
            '@' => '＠',
            c if c.is_control() => ' ',
            _ => ch,
        })
        .collect();
    if text.chars().count() > n {
        out.push('…')
    }
    out
}
async fn process(st: &AppState, t: Uuid, mut events: Vec<V>) {
    events.sort_by_key(|e| (number(e, "created"), number(e, "seq")));
    let mut blocked = HashSet::new();
    for mut e in events.into_iter().take(100) {
        if !blocked.insert(val(&e, "conversation").to_owned()) || number(&e, "next") > now_ts() {
            continue;
        }
        let retry = if let Err(error) = deliver(st, t, &e).await {
            st.chat
                .wecom
                .status
                .lock()
                .unwrap()
                .insert(t, json!({"error":error,"at":now_ts()}));
            let n = number(&e, "tries");
            e["tries"] = json!(n + 1);
            e["next"] = json!(now_ts() + 5 * (1 << n.min(4)));
            n < 4
        } else {
            blocked.remove(val(&e, "conversation"));
            false
        };
        let change = if retry {
            row(EVENTS, &e)
        } else {
            (EVENTS, rid(&e), None)
        };
        let _ = commit(st, t, vec![change], None).await;
    }
}
pub(in crate::webchat) fn start(st: AppState) {
    media::start(st.clone());
    tokio::spawn(async move {
        loop {
            // Only queued event references are read globally. Load credentials and
            // visitor content in deliver() under the tenant and revision of each job.
            let mut pending = HashMap::<Uuid, Vec<V>>::new();
            if let Ok(events) = st
                .store
                .chat_find(EVENTS, None, json!({"kind":"push"}))
                .await
            {
                for event in events {
                    if let Ok(t) = id(&event, "tenant") {
                        pending.entry(t).or_default().push(event);
                    }
                }
            }
            stream::iter(pending)
                .for_each_concurrent(8, |(t, events)| process(&st, t, events))
                .await;
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
    });
}
