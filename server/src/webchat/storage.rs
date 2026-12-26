//! S3 Center index mode. The application handles control messages only.
//! Signed requests are never stored. Legacy disk files remain readable.
use super::*;
use reqwest::Method;
use std::{env, sync::OnceLock};

const MAX_BYTES: i64 = 5 * 1024 * 1024;
type Failure = (StatusCode, Json<V>);
fn unavailable() -> Failure {
    err(
        StatusCode::SERVICE_UNAVAILABLE,
        "STORAGE_UNAVAILABLE",
        "附件存储暂不可用，请稍后重试",
    )
}
fn invalid() -> Failure {
    err(
        StatusCode::BAD_GATEWAY,
        "STORAGE_MISMATCH",
        "存储服务返回的文件信息不匹配",
    )
}
fn secure(raw: &str) -> bool {
    url::Url::parse(raw).is_ok_and(|u| {
        u.host_str().is_some()
            && u.username().is_empty()
            && u.password().is_none()
            && (u.scheme() == "https"
                || (cfg!(debug_assertions)
                    && u.scheme() == "http"
                    && u.host_str() == Some("127.0.0.1")))
    })
}
mod settings;
pub(super) use settings::{probe, reset, save_settings, settings};
struct Control {
    tenant: bool,
    base: String,
    token: String,
    bucket: String,
    prefix: String,
}
impl Control {
    fn defaults() -> Self {
        let get = |name, default: &str| {
            env::var(name)
                .unwrap_or_else(|_| default.to_owned())
                .trim()
                .to_owned()
        };
        let base = get("S3_CENTER_BASE_URL", "https://s3-api.aiid.qzz.io")
            .trim_end_matches('/')
            .to_owned();
        let bucket = get("S3_CENTER_BUCKET", "assets");
        let prefix = get("S3_CENTER_PREFIX", "signal-inbox/")
            .trim_matches('/')
            .to_owned();
        let token = get("S3_CENTER_TOKEN", "");
        Self {
            base,
            token,
            bucket,
            prefix,
            tenant: false,
        }
    }
    fn checked(self) -> ApiResult<Self> {
        let Self {
            base,
            token,
            bucket,
            prefix,
            ..
        } = &self;
        if token.is_empty()
            || !secure(&base)
            || bucket.is_empty()
            || bucket.contains('/')
            || prefix.is_empty()
            || prefix.contains("..")
        {
            return Err(err(
                StatusCode::SERVICE_UNAVAILABLE,
                "STORAGE_NOT_CONFIGURED",
                "未配置 S3C 附件存储",
            ));
        }
        Ok(self)
    }
    async fn call(&self, method: Method, path: &str, body: V, idem: Option<&str>) -> ApiResult<V> {
        static CLIENT: OnceLock<reqwest::Client> = OnceLock::new();
        let http = CLIENT.get_or_init(|| {
            reqwest::Client::builder()
                .redirect(reqwest::redirect::Policy::none())
                .timeout(Duration::from_secs(10))
                .build()
                .expect("S3C client")
        });
        for attempt in 0..3 {
            if attempt > 0 {
                tokio::time::sleep(Duration::from_millis(150 * attempt)).await
            }
            let mut req = http
                .request(method.clone(), format!("{}/v1/{path}", self.base))
                .bearer_auth(&self.token);
            if let Some(key) = idem {
                req = req.header("Idempotency-Key", key)
            }
            if !body.is_null() {
                req = req.json(&body)
            }
            let Ok(res) = req.send().await else { continue };
            let code = res.status();
            if code == StatusCode::NO_CONTENT {
                return Ok(V::Null);
            }
            if code.is_success() {
                return res.json().await.map_err(|_| invalid());
            }
            if code.is_server_error() || matches!(code.as_u16(), 408 | 429) {
                continue;
            }
            if code == StatusCode::NOT_FOUND {
                return Err(not_found("object"));
            }
            if code == StatusCode::GONE {
                return Err(err(code, "UPLOAD_EXPIRED", "上传已过期"));
            }
            if code == StatusCode::CONFLICT {
                return Err(conflict("UPLOAD_CONFLICT", "上传会话状态冲突"));
            }
            return Err(unavailable());
        }
        Err(unavailable())
    }
}
fn signed(req: &V, method: &str) -> ApiResult<V> {
    if val(req, "method") != method
        || !secure(val(req, "url"))
        || !req["headers"].is_object()
        || parse_rfc3339(val(req, "expires_at")).is_none_or(|ts| ts <= now_ts())
    {
        return Err(invalid());
    }
    Ok(
        json!({"url":req["url"],"method":method,"headers":req["headers"],"expires_at":req["expires_at"]}),
    )
}
fn output(value: V) -> Response {
    ([("cache-control", "no-store")], Json(value)).into_response()
}
fn remote_id(record: &V) -> ApiResult<&str> {
    let s = val(record, "remote_id");
    if s.is_empty()
        || !s
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    {
        return Err(invalid());
    }
    Ok(s)
}
fn verified(a: &V, r: &V) -> ApiResult<()> {
    if r["status"] != "committed"
        || r["id"] != a["remote_id"]
        || r["logical_key"] != format!("{}/{}", val(a, "bucket"), val(a, "key"))
        || r["declared_bytes"] != a["size"]
    {
        return Err(invalid());
    }
    Ok(())
}
async fn persist(st: &AppState, t: Uuid, a: &V) -> ApiResult<()> {
    let _guard = st.chat.write.lock().await;
    let current = load(st, t, A, rid(a)).await?;
    if current["state"] == "deleting" || current["used"] == true {
        return Err(conflict("IN_USE", "附件状态已变更"));
    }
    commit(st, t, vec![row(A, a)], None).await
}
async fn issue(ctrl: &Control, a: &V) -> ApiResult<V> {
    ctrl.call(
        Method::POST,
        "uploads",
        json!({"bucket":a["bucket"],"key":a["key"],"size":a["size"],"content_type":a["mime"]}),
        Some(val(a, "idempotency")),
    )
    .await
}
pub(super) async fn create(
    State(st): State<AppState>,
    h: HeaderMap,
    Json(v): Json<V>,
) -> ApiResult<Response> {
    let (t, owner, agent) = principal(&st, &h).await?;
    let nonce = val(&v, "client_id");
    let size = number(&v, "size");
    let mime = val(&v, "content_type");
    let ext = match mime {
        "image/png" => "png",
        "image/jpeg" => "jpg",
        "image/webp" => "webp",
        _ => return Err(bad_request("IMAGE", "只支持 JPEG、PNG 和 WebP")),
    };
    if !(24..=MAX_BYTES).contains(&size) || !(8..=120).contains(&nonce.len()) {
        return Err(bad_request("IMAGE", "文件大小或上传编号不正确"));
    }
    let mut ctrl = Control::config(&st, t).await?;
    st.chat.limit(format!("upload{owner}"), 12)?;
    let digest = sha256_hex(format!("{t}/{owner}/{nonce}").as_bytes());
    let file = Uuid::parse_str(&digest[..32]).map_err(|_| invalid())?;
    let _upload = st.chat.uploads[file.as_bytes()[0] as usize % 64]
        .lock()
        .await;
    let mut a = {
        let _guard = st.chat.write.lock().await;
        if let Some(existing) = find(&st, t, A, json!({"id":file})).await?.pop() {
            if existing["owner"] != json!(owner)
                || existing["size"] != size
                || existing["mime"] != mime
                || existing["state"] == "deleting"
            {
                return Err(conflict("UPLOAD_CONFLICT", "请重新选择文件"));
            }
            ctrl = Control::for_file(&st, t, &existing).await?;
            existing
        } else {
            let a = json!({
                "id":file, "idempotency":uid(), "owner":owner, "visitor":(!agent).then_some(owner),
                "storage":"s3c","tenant_storage":ctrl.tenant,"provider":sha256_hex(ctrl.base.as_bytes()), "bucket":ctrl.bucket, "key":format!("{}/{t}/{file}.{ext}",ctrl.prefix),
                "mime":mime, "size":size, "created":now_ts(), "state":"pending"
            });
            commit(&st, t, vec![row(A, &a)], None).await?;
            a
        }
    };
    if a["state"] == "committed" {
        return Ok(output(json!({"id":file,"committed":true})));
    }
    if !a["remote_id"].is_null() {
        let info = ctrl
            .call(
                Method::GET,
                &format!("uploads/{}", remote_id(&a)?),
                V::Null,
                None,
            )
            .await?;
        if info["status"] == "committed" {
            verified(&a, &info)?;
            a["state"] = json!("committed");
            persist(&st, t, &a).await?;
            return Ok(output(json!({"id":file,"committed":true})));
        }
    }
    let issued = issue(&ctrl, &a).await?;
    if issued["declared_bytes"] != size
        || (!a["remote_id"].is_null() && a["remote_id"] != issued["id"])
    {
        return Err(invalid());
    }
    a["remote_id"] = issued["id"].clone();
    remote_id(&a)?;
    persist(&st, t, &a).await?;
    Ok(output(
        json!({"id":file,"upload":signed(&issued["upload"],"PUT")?}),
    ))
}
pub(super) async fn complete(
    State(st): State<AppState>,
    h: HeaderMap,
    Path(file): Path<Uuid>,
) -> ApiResult<Response> {
    let (t, owner, _) = principal(&st, &h).await?;
    let _upload = st.chat.uploads[file.as_bytes()[0] as usize % 64]
        .lock()
        .await;
    let mut a = load(&st, t, A, file).await?;
    if a["owner"] != json!(owner) || a["storage"] != "s3c" || a["state"] == "deleting" {
        return Err(not_found("file"));
    }
    if a["state"] != "committed" {
        let ctrl = Control::for_file(&st, t, &a).await?;
        let path = format!("uploads/{}", remote_id(&a)?);
        let response = match ctrl
            .call(Method::POST, &format!("{path}/complete"), V::Null, None)
            .await
        {
            Ok(v) => v,
            Err(e) => match ctrl.call(Method::GET, &path, V::Null, None).await {
                Ok(v) if v["status"] == "committed" => v,
                _ => return Err(e),
            },
        };
        verified(&a, &response)?;
        a["state"] = json!("committed");
        persist(&st, t, &a).await?;
    }
    Ok(output(json!({"id":file,"committed":true})))
}
pub(super) async fn access(
    State(st): State<AppState>,
    h: HeaderMap,
    Path(file): Path<Uuid>,
) -> ApiResult<Response> {
    let (t, owner, agent) = principal(&st, &h).await?;
    let a = load(&st, t, A, file).await?;
    if !agent && a["visitor"] != json!(owner) {
        return Err(not_found("file"));
    }
    if a["storage"] != "s3c" {
        return Ok(output(json!({"legacy":true,"mime":a["mime"]})));
    }
    if a["state"] != "committed" {
        return Err(not_found("file"));
    }
    let r = Control::for_file(&st, t, &a)
        .await?
        .call(
            Method::POST,
            "objects/presign",
            json!({"bucket":a["bucket"],"key":a["key"],"method":"GET"}),
            None,
        )
        .await?;
    if r["bucket"] != a["bucket"] || r["key"] != a["key"] || r["size_bytes"] != a["size"] {
        return Err(invalid());
    }
    Ok(output(
        json!({"request":signed(&r["request"],"GET")?,"mime":a["mime"]}),
    ))
}
pub(super) async fn abort(
    State(st): State<AppState>,
    h: HeaderMap,
    Path(file): Path<Uuid>,
) -> Reply {
    let (t, owner, _) = principal(&st, &h).await?;
    let _upload = st.chat.uploads[file.as_bytes()[0] as usize % 64]
        .lock()
        .await;
    let mut a = load(&st, t, A, file).await?;
    if a["owner"] != json!(owner) || a["storage"] != "s3c" || a["state"] != "pending" {
        return Err(not_found("upload"));
    }
    let ctrl = Control::for_file(&st, t, &a).await?;
    let path = format!("uploads/{}", remote_id(&a)?);
    let info = ctrl.call(Method::GET, &path, V::Null, None).await?;
    if info["status"] == "committed" {
        verified(&a, &info)?;
        a["state"] = json!("committed");
        persist(&st, t, &a).await?;
        return Err(conflict("COMMITTED", "文件已提交"));
    }
    cancel_pending(&ctrl, &path, &info).await?;
    let _guard = st.chat.write.lock().await;
    commit(&st, t, vec![(A, file, None)], None).await?;
    Ok(Json(json!({"ok":true})))
}
// A concurrent or uncertain commit must be reconciled before removing any local record.
async fn cancel_pending(ctrl: &Control, path: &str, info: &V) -> ApiResult<()> {
    match val(info, "status") {
        "url_issued" | "reserved" => {
            ctrl.call(Method::DELETE, path, V::Null, None).await?;
        }
        "aborted" | "expired" | "failed" => {}
        _ => return Err(conflict("UPLOAD_PENDING", "正在确认上传结果，请稍后重试")),
    }
    Ok(())
}
/// The tombstone is durable. Retry after restart, without holding the chat write lock during HTTP.
pub(super) async fn purge(st: &AppState, t: Uuid, file: Uuid) -> ApiResult<()> {
    let _upload = st.chat.uploads[file.as_bytes()[0] as usize % 64]
        .lock()
        .await;
    let a = load(st, t, A, file).await?;
    if a["state"] != "deleting" {
        return Ok(());
    }
    let ctrl = Control::for_file(st, t, &a).await?;
    if !a["remote_id"].is_null() && a["previous"] != "committed" {
        let path = format!("uploads/{}", remote_id(&a)?);
        match ctrl.call(Method::GET, &path, V::Null, None).await {
            Ok(info) if info["status"] == "committed" => verified(&a, &info)?,
            Ok(info) => cancel_pending(&ctrl, &path, &info).await?,
            Err((StatusCode::NOT_FOUND | StatusCode::GONE, _)) => {}
            Err(e) => return Err(e),
        }
    }
    match ctrl
        .call(
            Method::POST,
            "objects/delete",
            json!({"bucket":a["bucket"],"key":a["key"]}),
            None,
        )
        .await
    {
        Ok(_) | Err((StatusCode::NOT_FOUND, _)) => commit(st, t, vec![(A, file, None)], None).await,
        Err(e) => Err(e),
    }
}

// Platform webhook media has no browser uploader. The gateway is the S3C client
// and transfers the bounded bytes directly to the signed upstream URL.
pub(super) async fn archive(
    st: &AppState,
    t: Uuid,
    message: Uuid,
    data: Vec<u8>,
    mime: &str,
) -> ApiResult<V> {
    let ctrl = Control::config(st, t).await?;
    let id = uid();
    let ext = match mime {
        "image/png" => "png",
        "image/webp" => "webp",
        _ => "jpg",
    };
    let mut a = json!({"id":id,"storage":"s3c","tenant_storage":ctrl.tenant,"provider":sha256_hex(ctrl.base.as_bytes()),"bucket":ctrl.bucket,"idempotency":message,
 "key":format!("{}/{t}/channels/{message}.{ext}",ctrl.prefix),"mime":mime,
 "size":data.len(),"created":now_ts(),"state":"pending"});
    {
        let _guard = st.chat.write.lock().await;
        load(st, t, "channel_events", message).await?;
        commit(st, t, vec![row(A, &a)], None).await?;
    }
    let issued = issue(&ctrl, &a).await?;
    if issued["declared_bytes"] != a["size"] {
        return Err(invalid());
    }
    a["remote_id"] = issued["id"].clone();
    let path = format!("uploads/{}", remote_id(&a)?);
    persist(st, t, &a).await?;
    let ticket = signed(&issued["upload"], "PUT")?;
    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(25))
        .build()
        .map_err(|_| unavailable())?;
    let mut put = client.put(val(&ticket, "url"));
    for (name, values) in ticket["headers"].as_object().ok_or_else(invalid)? {
        if let Some(arr) = values.as_array() {
            for value in arr {
                put = put.header(name, value.as_str().ok_or_else(invalid)?);
            }
        } else {
            put = put.header(name, values.as_str().ok_or_else(invalid)?);
        }
    }
    let sent = put
        .body(data)
        .send()
        .await
        .is_ok_and(|res| res.status().is_success());
    if !sent {
        if let Ok(info) = ctrl.call(Method::GET, &path, V::Null, None).await {
            if matches!(val(&info, "status"), "reserved" | "url_issued") {
                let _ = cancel_pending(&ctrl, &path, &info).await;
            }
        }
        return Err(unavailable());
    }
    let receipt = match ctrl
        .call(Method::POST, &format!("{path}/complete"), V::Null, None)
        .await
    {
        Ok(v) => v,
        Err(_) => ctrl.call(Method::GET, &path, V::Null, None).await?,
    };
    verified(&a, &receipt)?;
    a["state"] = json!("committed");
    persist(st, t, &a).await?;
    Ok(a)
}
