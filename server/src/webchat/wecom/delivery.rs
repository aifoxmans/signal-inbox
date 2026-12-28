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
pub(super) async fn send(
    st: &AppState,
    t: Uuid,
    cfg: &V,
    to: &str,
    text: &str,
) -> Result<(), String> {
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
        let data = json!({"touser":to,"agentid":agent,"msgtype":"text","text":{"content":text},"enable_duplicate_check":1,"duplicate_check_interval":60});
        let v = request(
            client
                .post(format!("{base}/cgi-bin/message/send"))
                .query(&[("access_token", &token)])
                .json(&data),
        )
        .await?;
        if attempt == 0 && matches!(number(&v, "errcode"), 40014 | 42001) {
            let mut current = access.lock().await;
            if current.0 == token {
                current.1 = 0
            }
            continue;
        }
        return check(&v);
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
    if c["status"] == "closed" || c["assignee"] != event["agent"] {
        return Ok(());
    }
    let site = load(st, t, S, id(&c, "site").map_err(|_| "无效站点")?)
        .await
        .map_err(|_| "读取站点失败")?;
    if site["enabled"] != true {
        return Ok(());
    }
    let users = agents(st, t).await;
    let to = bindings(&cfg)
        .filter(|b| {
            (c["assignee"].is_null() || b["agent"] == c["assignee"])
                && users.iter().any(|u| u["id"] == b["agent"])
        })
        .map(|b| val(b, "userid"))
        .collect::<Vec<_>>()
        .join("|");
    if to.is_empty() {
        return Ok(());
    }
    let label = code(&c);
    let title = val(&site, "name").chars().take(30).collect::<String>();
    let body = if let Ok(mid) = id(event, "message") {
        let msg = load(st, t, M, mid).await.map_err(|_| "消息已不可用")?;
        super::callback::preview(&msg, 420)
    } else {
        "会话已转接给你，发送「查看 ".to_owned() + &label + "」查阅记录"
    };
    let hint = if c["assignee"].is_null() {
        format!("认领 {label}")
    } else {
        format!("回复 {label} 内容")
    };
    let text = format!(
        "【{title}】#{label} · {}\n访客：{body}\n——\n{hint}",
        number(event, "seq")
    );
    send(st, t, &cfg, &to, &text).await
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
