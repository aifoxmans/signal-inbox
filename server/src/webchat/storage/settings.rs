use super::*;
const SETTINGS: &str = "s3c_settings";

// Only deployment-trusted control planes may issue URLs used by the gateway.
fn bases() -> Vec<String> {
    let mut list = vec![Control::defaults().base];
    if let Ok(extra) = env::var("S3_CENTER_ALLOWED_BASE_URLS") {
        list.extend(
            extra
                .split(',')
                .map(|s| s.trim().trim_end_matches('/').to_owned()),
        );
    }
    list.retain(|s| secure(s) && !s.contains(['?', '#']));
    list.dedup();
    list
}
async fn saved(st: &AppState, t: Uuid) -> ApiResult<Option<V>> {
    Ok(find(st, t, SETTINGS, json!({"id":t})).await?.pop())
}
impl Control {
    fn tenant_config(st: &AppState, v: &V, raw: &str) -> ApiResult<Self> {
        let base = val(v, "base_url").trim_end_matches('/').to_owned();
        let bucket = val(v, "bucket").to_owned();
        let prefix = val(v, "prefix").trim_matches('/').to_owned();
        if !bases().contains(&base) {
            return Err(bad_request("S3C_URL", "请选择服务端已授权的控制地址"));
        }
        if bucket.is_empty()
            || bucket.len() > 128
            || bucket.contains("..")
            || !bucket
                .bytes()
                .all(|x| x.is_ascii_alphanumeric() || b"-_.".contains(&x))
            || prefix.len() > 512
            || prefix.contains("..")
            || prefix.contains(['\\', '?', '#', '%'])
            || prefix.chars().any(char::is_control)
            || prefix.split('/').any(|s| s.is_empty() || s == ".")
        {
            return Err(bad_request("S3C_PATH", "请检查逻辑桶及对象前缀"));
        }
        let token = if raw.is_empty() {
            proxy::decrypt_password(&st.config.jwt_secret, val(v, "secret"))
                .map_err(|_| bad_request("S3C_TOKEN", "请重新输入专用 Token"))?
        } else {
            raw.to_owned()
        };
        if token.is_empty() || token.len() > 4096 || !token.bytes().all(|b| b.is_ascii_graphic()) {
            return Err(bad_request(
                "S3C_TOKEN",
                "请填写专用 Token，无需 Bearer 前缀",
            ));
        }
        Self {
            base,
            token,
            bucket,
            prefix,
            tenant: true,
        }
        .checked()
    }
    pub(super) async fn config(st: &AppState, t: Uuid) -> ApiResult<Self> {
        match saved(st, t).await? {
            Some(v) => Self::tenant_config(st, &v, "").map_err(|_| unavailable()),
            None => Self::defaults().checked(),
        }
    }
    pub(super) async fn for_file(st: &AppState, t: Uuid, a: &V) -> ApiResult<Self> {
        // Environment-owned objects keep their original credentials after an override.
        let ctrl = if a["tenant_storage"] != true && !Self::defaults().token.is_empty() {
            Self::defaults().checked()?
        } else {
            Self::config(st, t).await?
        };
        // Never send an old upload ID or delete request to a different provider.
        if a["provider"].is_string() && a["provider"] != sha256_hex(ctrl.base.as_bytes()) {
            return Err(unavailable());
        }
        Ok(ctrl)
    }
    async fn candidate(st: &AppState, t: Uuid, v: &V, testing: bool) -> ApiResult<Self> {
        let old = saved(st, t).await?;
        let mut fields = v.clone();
        let raw = val(v, "token");
        if raw.is_empty() {
            let Some(old) = old else {
                let d = Self::defaults();
                if testing
                    && !d.token.is_empty()
                    && val(v, "base_url") == d.base
                    && val(v, "bucket") == d.bucket
                    && val(v, "prefix").trim_matches('/') == d.prefix
                {
                    return d.checked();
                }
                return Err(bad_request("S3C_TOKEN", "首次保存请填写租户专用 Token"));
            };
            if val(&old, "base_url") != val(v, "base_url") {
                return Err(bad_request("S3C_TOKEN", "更换控制地址需重新填写 Token"));
            }
            fields["secret"] = old["secret"].clone();
        }
        Self::tenant_config(st, &fields, raw)
    }
}
pub(in crate::webchat) async fn settings(
    State(st): State<AppState>,
    Auth(c): Auth,
) -> ApiResult<Response> {
    if admin(&c).is_err() {
        return Ok(output(json!({"can_manage":false})));
    }
    let (base, bucket, prefix, configured, source) = if let Some(v) = saved(&st, c.tid).await? {
        (
            val(&v, "base_url").to_owned(),
            val(&v, "bucket").to_owned(),
            val(&v, "prefix").to_owned(),
            Control::tenant_config(&st, &v, "").is_ok(),
            "tenant",
        )
    } else {
        let d = Control::defaults();
        let ok = Control::defaults().checked().is_ok();
        (
            d.base,
            d.bucket,
            d.prefix,
            ok,
            if ok { "env" } else { "none" },
        )
    };
    Ok(output(
        json!({"can_manage":true,"configured":configured,"base_url":base,"base_urls":bases(),"bucket":bucket,"prefix":prefix,"source":source}),
    ))
}
pub(in crate::webchat) async fn save_settings(
    State(st): State<AppState>,
    Auth(c): Auth,
    Json(v): Json<V>,
) -> Reply {
    admin(&c)?;
    let guard = st.chat.write.lock().await;
    let ctrl = Control::candidate(&st, c.tid, &v, false).await?;
    let record = json!({"id":c.tid,"base_url":ctrl.base,"bucket":ctrl.bucket,"prefix":ctrl.prefix,"secret":proxy::encrypt_password(&st.config.jwt_secret,&ctrl.token)});
    commit(&st, c.tid, vec![row(SETTINGS, &record)], None).await?;
    drop(guard);
    pipeline::audit(
        &st,
        c.tid,
        Some(c.sub),
        "s3c.updated",
        json!({"token_changed":!val(&v,"token").is_empty()}),
    )
    .await;
    Ok(Json(json!({"ok":true})))
}
pub(in crate::webchat) async fn reset(State(st): State<AppState>, Auth(c): Auth) -> Reply {
    admin(&c)?;
    let guard = st.chat.write.lock().await;
    commit(&st, c.tid, vec![(SETTINGS, c.tid, None)], None).await?;
    drop(guard);
    pipeline::audit(&st, c.tid, Some(c.sub), "s3c.reset", json!({})).await;
    Ok(Json(json!({"ok":true})))
}
pub(in crate::webchat) async fn probe(
    State(st): State<AppState>,
    Auth(c): Auth,
    Json(v): Json<V>,
) -> Reply {
    admin(&c)?;
    st.chat.limit(format!("s3c-probe-{}", c.tid), 6)?;
    let ctrl = Control::candidate(&st, c.tid, &v, true).await?;
    let key = format!("{}/{}/probe-{}.png", ctrl.prefix, c.tid, uid());
    let mut a =
        json!({"bucket":ctrl.bucket,"key":key,"size":24,"mime":"image/png","idempotency":uid()});
    let r = issue(&ctrl, &a).await.map_err(|_| {
        bad_request(
            "S3C_PROBE",
            "申请签名失败，请检查控制地址、Token、桶和前缀授权",
        )
    })?;
    a["remote_id"] = r["id"].clone();
    ctrl.call(
        Method::DELETE,
        &format!("uploads/{}", remote_id(&a)?),
        V::Null,
        None,
    )
    .await
    .map_err(|_| bad_request("S3C_ABORT", "签名已申请，取消测试会话失败，请检查权限"))?;
    signed(&r["upload"], "PUT")?;
    if r["declared_bytes"] != 24 {
        return Err(invalid());
    }
    Ok(Json(json!({"ok":true})))
}
