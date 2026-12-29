//! WeCom temporary media goes through authenticated API calls only. Never follow PicUrl.
use super::*;
use delivery::{invoke, Request};
use futures_util::{stream, StreamExt};
use image::{codecs::jpeg::JpegEncoder, ImageFormat, ImageReader, Limits};
use std::io::Cursor;

const LIMIT: usize = 2 * 1024 * 1024;
fn convert(bytes: Vec<u8>) -> Result<(Vec<u8>, &'static str), String> {
    let bad = "图片无效或尺寸过大";
    let format = image::guess_format(&bytes).map_err(|_| bad)?;
    if !matches!(
        format,
        ImageFormat::Jpeg | ImageFormat::Png | ImageFormat::WebP
    ) {
        return Err("仅支持 JPEG、PNG、WebP".into());
    }
    let (width, height) = ImageReader::with_format(Cursor::new(&bytes), format)
        .into_dimensions()
        .map_err(|_| bad)?;
    if width == 0
        || height == 0
        || width > 10000
        || height > 10000
        || width.saturating_mul(height) > 24_000_000
    {
        return Err(bad.into());
    }
    let mut reader = ImageReader::with_format(Cursor::new(&bytes), format);
    let mut limits = Limits::default();
    limits.max_alloc = Some(128 * 1024 * 1024);
    reader.limits(limits);
    let mut img = reader.decode().map_err(|_| bad)?;
    if format != ImageFormat::WebP && bytes.len() <= LIMIT {
        return Ok((
            bytes,
            if format == ImageFormat::Png {
                "image/png"
            } else {
                "image/jpeg"
            },
        ));
    }
    if img.color().has_alpha() {
        let mut rgba = img.into_rgba8();
        for p in rgba.pixels_mut() {
            let a = p[3] as u16;
            for v in &mut p.0[..3] {
                *v = ((*v as u16 * a + 255 * (255 - a)) / 255) as u8
            }
            p[3] = 255;
        }
        img = image::DynamicImage::ImageRgba8(rgba);
    }
    for (side, quality) in [(2560, 88), (1920, 80), (1280, 75), (900, 70)] {
        if img.width().max(img.height()) > side {
            img = img.thumbnail(side, side)
        }
        let mut out = vec![];
        JpegEncoder::new_with_quality(&mut out, quality)
            .encode_image(&img.to_rgb8())
            .map_err(|_| bad)?;
        if out.len() <= LIMIT {
            return Ok((out, "image/jpeg"));
        }
    }
    Err("图片压缩失败".into())
}
async fn prepare(bytes: Vec<u8>) -> Result<(Vec<u8>, &'static str), String> {
    static SLOTS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(2);
    let permit = SLOTS.acquire().await.map_err(|_| "图片处理繁忙")?;
    tokio::task::spawn_blocking(move || {
        let _permit = permit;
        convert(bytes)
    })
    .await
    .map_err(|_| "图片处理失败")?
}
pub(super) async fn forward(
    st: &AppState,
    t: Uuid,
    cfg: &V,
    to: &str,
    c: &V,
    msg: &V,
) -> Result<(), String> {
    let bytes = storage::image_bytes(st, t, msg)
        .await
        .map_err(|_| "无法读取站点图片")?;
    let (data, mime) = prepare(bytes).await?;
    let (v, _) = invoke(st, t, cfg, Request::Upload(&data, mime)).await?;
    let media = val(&v, "media_id");
    if media.is_empty() {
        return Err("企业微信未返回图片凭证".into());
    }
    let latest = load(st, t, C, rid(c)).await.map_err(|_| "会话已不可用")?;
    if latest["status"] == "closed" {
        return Ok(());
    }
    // The recipient may have claimed the conversation while the media was uploading.
    let to = if latest["assignee"] != c["assignee"] || latest["assigned_at"] != c["assigned_at"] {
        let Some(b) = bindings(cfg).find(|b| {
            b["agent"] == latest["assignee"] && to.split('|').any(|uid| uid == val(b, "userid"))
        }) else {
            return Ok(());
        };
        val(b, "userid")
    } else {
        to
    };
    invoke(
        st,
        t,
        cfg,
        Request::Message(to, json!({"msgtype":"image","image":{"media_id":media}})),
    )
    .await?;
    Ok(())
}
async fn accept(st: &AppState, t: Uuid, cfg: &V, e: &V, actor: Uuid) -> ApiResult<()> {
    let key = id(e, "conversation")?;
    let media = unlock(st, e, "media")?;
    let (_, raw) = invoke(st, t, cfg, Request::Download(&media))
        .await
        .map_err(|_| bad_request("MEDIA", "无法从企业微信下载图片"))?;
    let (bytes, mime) = prepare(raw)
        .await
        .map_err(|msg| bad_request("IMAGE", &msg))?;
    let file = storage::archive_media(st, t, rid(e), bytes, mime, Some((actor, id(e, "visitor")?)))
        .await?;
    let guard = st.chat.write.lock().await;
    let c = load(st, t, C, key).await?;
    let user: User = get_typed(&*st.store, "users", actor)
        .await
        .ok_or_else(|| not_found("agent"))?;
    if user.tenant_id != t
        || !routing::mine(&c, actor)
        || c["visitor"] != e["visitor"]
        || c["assigned_at"] != e["assigned_at"]
        || active_config(st, t).await?["revision"] != e["revision"]
        || load(st, t, EVENTS, rid(e)).await?["kind"] != "photo"
    {
        return Err(conflict("STALE", "会话或配置已变更"));
    }
    let done = json!({"id":e["id"],"kind":"done","created":now_ts()});
    let _ = append(
        st,
        t,
        c,
        &actor.to_string(),
        "agent",
        &json!({"file":file["id"],"client_id":format!("wecom-photo-{}",rid(e))}),
        vec![row(EVENTS, &done)],
    )
    .await?;
    drop(guard);
    pipeline::audit(
        st,
        t,
        Some(actor),
        "wecom.reply",
        json!({"conversation":key,"type":"image"}),
    )
    .await;
    Ok(())
}
async fn process(st: &AppState, e: V) -> ApiResult<()> {
    let t = id(&e, "tenant")?;
    let actor = id(&e, "actor")?;
    let cfg = active_config(st, t).await?;
    let target = bindings(&cfg)
        .find(|b| b["agent"] == e["actor"])
        .map(|b| val(b, "userid"));
    if cfg["revision"] != e["revision"]
        || target.is_none()
        || number(&e, "created") < now_ts() - 600
    {
        return commit(st, t, vec![(EVENTS, rid(&e), None)], None).await;
    }
    let label = &val(&e, "conversation")[..8];
    let reply = match accept(st, t, &cfg, &e, actor).await {
        Ok(()) => format!("图片已发送至 #{label}。"),
        Err(_) => {
            let guard = st.chat.write.lock().await;
            if load(st, t, EVENTS, rid(&e)).await?["kind"] != "photo" {
                return Ok(());
            }
            let done = json!({"id":e["id"],"kind":"done","created":now_ts()});
            commit(st, t, vec![row(EVENTS, &done)], None).await?;
            drop(guard);
            format!("图片未发送至 #{label}，请检查会话归属、图片格式和 S3C 配置。")
        }
    };
    let _ = delivery::send(st, t, &cfg, target.unwrap(), &reply).await;
    Ok(())
}
pub(super) fn start(st: AppState) {
    tokio::spawn(async move {
        loop {
            if let Ok(mut jobs) = st
                .store
                .chat_find(EVENTS, None, json!({"kind":"photo"}))
                .await
            {
                jobs.sort_by_key(|j| number(j, "created"));
                let mut groups = HashMap::<String, Vec<V>>::new();
                for e in jobs {
                    groups
                        .entry(val(&e, "conversation").into())
                        .or_default()
                        .push(e)
                }
                let state = &st;
                stream::iter(groups.into_values())
                    .for_each_concurrent(4, |group| async move {
                        for e in group {
                            let _ = process(state, e).await;
                        }
                    })
                    .await;
            }
            tokio::time::sleep(Duration::from_millis(650)).await;
        }
    });
}
#[test]
fn convert_webp_and_oversized_png() {
    let img = image::RgbImage::from_fn(1024, 1024, |x, y| {
        let v = (x + y * 1024).wrapping_mul(2654435761);
        image::Rgb([v as u8, (v >> 11) as u8, (v >> 21) as u8])
    });
    let mut webp = vec![];
    image::DynamicImage::ImageRgb8(img.clone())
        .thumbnail(5, 5)
        .write_to(&mut Cursor::new(&mut webp), ImageFormat::WebP)
        .unwrap();
    let (out, mime) = convert(webp).unwrap();
    assert_eq!(mime, "image/jpeg");
    assert!(out.starts_with(&[255, 216]));
    let mut png = vec![];
    img.write_to(&mut Cursor::new(&mut png), ImageFormat::Png)
        .unwrap();
    assert!(png.len() > LIMIT);
    assert!(convert(png).unwrap().0.len() <= LIMIT);
    assert!(convert(b"not an image".to_vec()).is_err());
}
