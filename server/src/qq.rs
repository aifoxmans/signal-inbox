//! QQ Mode-B: OneBot v11 reverse-WS gateway + instance manager.
//! The general action API remains read-only. Explicitly enrolled conversations
//! have a separate scoped, audited reply path in webchat::dialog.
//!
//! QQ频道 (guild): verified against the pinned NapCat v4.18.42 image
//! bundle (napcat.mjs inside NapCat.Shell.zip): get_guild_list and
//! get_guild_service_profile are empty stubs (`async _handle() {}`,
//! returnSchema Null), there is no get_guild_channel_list action, and
//! the message parser only converts GROUP/C2C/TEMP chat types to
//! OneBot events (guild chatType=4 is dropped inside NapCat). So with
//! this NapCat build, guild sync returns no data and guild messages
//! never reach this gateway. The gateway side below implements the
//! go-cqhttp guild extension shapes tolerantly (multiple field names)
//! so it works unchanged if a future/other OneBot implementation
//! actually emits them; sync failures surface as a UI note + audit
//! instead of breaking group sync. Real guild delivery is UNVERIFIED
//! until an instance actually returns channels / a guild message.

use crate::error::*;
use crate::models::*;
use crate::pipeline;
use crate::proxy::{self, ProxyConfig};
use crate::store::*;
use crate::util::*;
use crate::AppState;
use axum::{extract::{Query, State, WebSocketUpgrade}, http::{HeaderMap, StatusCode},
           response::IntoResponse, Json};
use futures_util::{SinkExt, StreamExt};
use std::collections::HashMap;
use uuid::Uuid;

pub const MOCK_GROUPS: &[(&str, &str)] = &[
    ("10001", "跨境卖家交流群"),
    ("10002", "TikTok Shop运营群"),
    ("10003", "海外仓物流群"),
];
pub const ALLOWED_ACTIONS: &[&str] = &["get_login_info", "get_group_list",
    "get_guild_list", "get_guild_channel_list"];
/// Mock guild sub-channels (demo only): (guild_id, guild_name, channel_id, channel_name)
pub const MOCK_GUILD_CHANNELS: &[(&str, &str, &str, &str)] = &[
    ("90001", "跨境卖家频道", "91001", "求购专区"),
];

// ---------- 8-state machine ----------
pub fn valid_transition(from: &str, to: &str) -> bool {
    matches!((from, to),
        ("provisioning", "awaiting_qr") | ("provisioning", "archived")
        | ("awaiting_qr", "qr_scanned") | ("awaiting_qr", "needs_verify")
        | ("awaiting_qr", "online") | ("awaiting_qr", "archived")
        | ("qr_scanned", "needs_verify") | ("qr_scanned", "online")
        | ("qr_scanned", "awaiting_qr") | ("qr_scanned", "archived")
        | ("needs_verify", "online") | ("needs_verify", "awaiting_qr")
        | ("needs_verify", "archived")
        | ("online", "degraded") | ("online", "offline") | ("online", "archived")
        | ("degraded", "online") | ("degraded", "offline") | ("degraded", "archived")
        // manual restart / kicked-account rescan: degraded must be able
        // to re-enter the QR flow (routes restart walks provisioning ->
        // awaiting_qr; recovery surfaces the QR directly)
        | ("degraded", "provisioning") | ("degraded", "awaiting_qr")
        | ("offline", "provisioning") | ("offline", "awaiting_qr")
        | ("offline", "online") | ("offline", "archived"))
        || from == to
}

pub async fn set_state(state: &AppState, inst: &mut QqInstance, to: &str) -> Result<(), String> {
    if !valid_transition(&inst.state, to) {
        return Err(format!("illegal transition {} -> {}", inst.state, to));
    }
    let from = inst.state.clone();
    inst.state = to.into();
    put_typed(&*state.store, "qq_instances", inst.id, inst.tenant_id, inst).await;
    let ev = InstanceEvent { id: new_id(), tenant_id: inst.tenant_id, instance_id: inst.id,
        event: "state_change".into(),
        detail: serde_json::json!({"from": from, "to": to}), created_at: now_rfc3339() };
    put_typed(&*state.store, "instance_events", ev.id, inst.tenant_id, &ev).await;
    Ok(())
}

// ---------- drivers ----------
/// OneBot token is derived (HMAC of instance id under JWT_SECRET) so the
/// manager can re-inject config / recreate containers without storing a
/// plaintext token. Gateway still only stores/compares its hash.
pub fn derive_onebot_token(config: &crate::config::Config, instance_id: Uuid) -> String {
    hmac_sha256_hex(&config.jwt_secret, format!("onebot:{}", instance_id).as_bytes())
}
pub fn onebot_ws_url(config: &crate::config::Config, token: &str) -> String {
    format!("ws://{}:{}/onebot/v11/ws?token={}",
        config.qq_server_host, config.port, token)
}
/// NapCat onebot11 config: reverse-WS client only. No HTTP/WS servers are
/// enabled, so the instance exposes no action surface at all; the gateway
/// additionally hard-rejects send-class actions. reportSelfMessage=false.
pub fn onebot11_config_json(ws_url: &str, token: &str) -> String {
    serde_json::json!({
        "network": {
            "httpServers": [], "httpSseServers": [], "httpClients": [],
            "websocketServers": [],
            "websocketClients": [{
                "name": "signal-inbox", "enable": true, "url": ws_url,
                "messagePostFormat": "array", "reportSelfMessage": false,
                "reconnectInterval": 5000, "token": token, "heartInterval": 30000
            }]
        },
        "musicSignUrl": "", "enableLocalFile2Url": false, "parseMultMsg": false
    }).to_string()
}
pub fn webui_config_json(token: &str) -> String {
    serde_json::json!({"host": "0.0.0.0", "port": 6099, "token": token,
        "loginRate": 3}).to_string()
}

/// o3Hook + anti-detection (bypass) config, verified against the pinned
/// NapCat v4.18.42 bundle (napcat.mjs): at startup NapCat reads ONLY the
/// global `napcat.json` in its config dir — `o3HookMode === 1` enables
/// o3Hook and `bypass` is passed to `enableAllBypasses` (keys hook /
/// window / module / process / container / js). The WebUI system-config
/// page instead reads/writes `napcat_<uin>.json` (falling back to the
/// global file only when the per-uin file does not exist), so writing
/// just one of the two leaves the other showing/applying defaults —
/// both files are always written with the same values. `packetBackend`
/// stays "auto" (the schema default). Config is read at container
/// start only: it takes effect on instance create / restart / recreate,
/// never by restarting a healthy online instance just for this.
pub const BYPASS_KEYS: &[&str] =
    &["hook", "window", "module", "process", "container", "js"];

/// Merge the anti-detection settings into an existing napcat.json body,
/// preserving every unrelated field (including unknown bypass keys).
/// Missing / unparseable / non-object input starts from an empty object
/// (NapCat itself falls back to schema defaults on a bad file).
pub fn merge_napcat_config(existing: Option<&str>) -> String {
    let mut obj = existing
        .and_then(|s| serde_json::from_str::<serde_json::Value>(s).ok())
        .and_then(|v| v.as_object().cloned())
        .unwrap_or_default();
    obj.insert("o3HookMode".into(), serde_json::json!(1));
    obj.insert("packetBackend".into(), serde_json::json!("auto"));
    let mut bypass = obj.get("bypass")
        .and_then(|v| v.as_object().cloned())
        .unwrap_or_default();
    for key in BYPASS_KEYS {
        bypass.insert(key.to_string(), serde_json::json!(true));
    }
    obj.insert("bypass".into(), serde_json::Value::Object(bypass));
    serde_json::Value::Object(obj).to_string()
}

/// Config files that must carry the anti-detection settings: always the
/// global file, plus the per-uin file once the QQ number is known.
/// A non-numeric uin is ignored (never interpolated into a filename).
pub fn napcat_config_filenames(uin: Option<&str>) -> Vec<String> {
    let mut files = vec!["napcat.json".to_string()];
    if let Some(u) = uin.filter(|u| !u.is_empty()
        && u.chars().all(|c| c.is_ascii_digit())) {
        files.push(format!("napcat_{u}.json"));
    }
    files
}

/// Read-only anti-detection status for API/UI display. The settings are
/// written on every create/restart/recreate (and post-login), so a
/// stock instance picks them up on its next restart; the UI labels it
/// as such instead of claiming a live container already runs them.
pub fn anti_detect_view() -> serde_json::Value {
    serde_json::json!({"o3_hook": true, "bypass": true,
        "packet_backend": "auto", "applies_on": "create_or_restart"})
}
pub fn container_name(inst: &QqInstance) -> String {
    format!("signal-qq-{}", inst.id.simple())
}
fn config_volume(inst: &QqInstance) -> String { format!("signal-qq-cfg-{}", inst.id.simple()) }
fn qq_volume(inst: &QqInstance) -> String { format!("signal-qq-data-{}", inst.id.simple()) }

#[async_trait::async_trait]
pub trait InstanceDriver: Send + Sync {
    fn name(&self) -> &'static str;
    /// Provision; returns (QR payload if immediately known (mock), else
    /// None and the background poller fills qr_payload from NapCat,
    /// non-fatal warning for last_error, e.g. proxy-network join failed).
    async fn provision(&self, state: &AppState, inst: &QqInstance, onebot_token: &str)
        -> Result<(Option<String>, Option<String>), String>;
    async fn destroy(&self, inst: &QqInstance) -> Result<(), String>;
    /// Irreversible purge of an archived instance: container AND named
    /// volumes (NapCat config + QQ login state). Missing container/volume
    /// is success (already gone); any other docker failure is an error so
    /// the caller keeps the record and can retry.
    async fn purge(&self, inst: &QqInstance) -> Result<(), String>;
    async fn restart(&self, state: &AppState, inst: &QqInstance)
        -> Result<(Option<String>, Option<String>), String>;
}

pub struct MockDriver;
#[async_trait::async_trait]
impl InstanceDriver for MockDriver {
    fn name(&self) -> &'static str { "mock" }
    async fn provision(&self, _s: &AppState, inst: &QqInstance, _t: &str)
        -> Result<(Option<String>, Option<String>), String> {
        // Mock QR payload (scannable text; NOT a real QQ login code).
        Ok((Some(format!("napcat://login/{}?mock=1", inst.id)), None))
    }
    async fn destroy(&self, _inst: &QqInstance) -> Result<(), String> { Ok(()) }
    async fn purge(&self, _inst: &QqInstance) -> Result<(), String> { Ok(()) }
    async fn restart(&self, s: &AppState, inst: &QqInstance)
        -> Result<(Option<String>, Option<String>), String> {
        self.provision(s, inst, "").await
    }
}

pub struct DockerDriver;
/// `docker run` args for one NapCat instance. Joins the compose network
/// (default signal-inbox_default) and dials the gateway by service name; no ports
/// are published (WebUI 6099 is only reachable inside that network).
/// Config is injected three ways (seeded volume files, image env vars,
/// post-login onebot11_<uin>.json rewrite) because which mechanism a
/// given NapCat build honors pre-login is not documented reliably.
/// NOTE: no --read-only/--cap-drop: the NapCat entrypoint chowns volumes
/// and switches users; those flags broke real instances in testing of
/// similar images. Isolation is per-instance volumes + network + limits.
/// Proxy env injected into the NapCat container. Standard
/// ALL_PROXY/HTTP_PROXY/HTTPS_PROXY (+ lowercase) with credentials, plus
/// NapCat's own NAPCAT_PROXY_ADDRESS/PORT (mentioned in NapCat v4.5.22+
/// release notes as controlling its "socket proxy"; protocol/auth
/// semantics undocumented, so only host/port are passed there).
/// IMPORTANT: whether NTQQ/NapCat actually routes QQ login/message
/// traffic through any of these is NOT verified in this deployment —
/// UI/docs label it as such. NO_PROXY keeps the reverse-WS to this
/// server (and localhost) direct so the gateway link cannot be proxied
/// away. The env values contain the plaintext proxy password: container
/// env is visible via `docker inspect` on the host (same trust level as
/// WEBUI_TOKEN already injected this way); never log these args.
pub fn proxy_env_args(config: &crate::config::Config, proxy: &ProxyConfig) -> Vec<String> {
    let url = proxy::url(proxy);
    let mut args = Vec::new();
    for key in ["ALL_PROXY", "HTTP_PROXY", "HTTPS_PROXY",
                "all_proxy", "http_proxy", "https_proxy"] {
        args.push("-e".into());
        args.push(format!("{key}={url}"));
    }
    args.push("-e".into());
    args.push(format!("NAPCAT_PROXY_ADDRESS={}", proxy.host));
    args.push("-e".into());
    args.push(format!("NAPCAT_PROXY_PORT={}", proxy.port));
    let no_proxy = format!("localhost,127.0.0.1,{}", config.qq_server_host);
    args.push("-e".into());
    args.push(format!("NO_PROXY={no_proxy}"));
    args.push("-e".into());
    args.push(format!("no_proxy={no_proxy}"));
    args
}

/// Extra `docker network connect` needed so a NapCat container can
/// resolve a proxy hosted as a container service name (e.g. xray on the
/// external shared network my-shared-net) while its primary network
/// stays the compose default for the reverse-WS to this server.
/// Only when: a proxy is configured, its host is a hostname (an IP
/// needs no DNS / extra network), a proxy network is configured, and
/// it differs from the primary network (already joined via --network).
pub fn proxy_network_connect_args(config: &crate::config::Config, inst: &QqInstance,
                                  proxy: Option<&ProxyConfig>)
    -> Option<Vec<String>>
{
    let proxy = proxy?;
    if proxy.host.parse::<std::net::IpAddr>().is_ok() {
        return None;
    }
    let net = config.qq_proxy_network.as_ref()?;
    if net == &config.qq_docker_network {
        return None;
    }
    Some(vec!["network".into(), "connect".into(), net.clone(),
              container_name(inst)])
}

pub fn docker_run_args(config: &crate::config::Config, inst: &QqInstance, onebot_token: &str,
                       proxy: Option<&ProxyConfig>)
    -> Vec<String>
{
    let ws_url = onebot_ws_url(config, onebot_token);
    let mut args = vec![
        "run".into(), "-d".into(), "--name".into(), container_name(inst),
        "--hostname".into(), container_name(inst),
        "--network".into(), config.qq_docker_network.clone(),
        "--label".into(), "signal-inbox.qq-instance=1".into(),
        "--label".into(), format!("signal-inbox.instance-id={}", inst.id),
        "--memory".into(), "1g".into(),
        "--cpus".into(), "0.5".into(),
        "--pids-limit".into(), "512".into(),
        "-v".into(), format!("{}:/app/napcat/config", config_volume(inst)),
        "-v".into(), format!("{}:/app/.config/QQ", qq_volume(inst)),
        "-e".into(), "NAPCAT_UID=0".into(),
        "-e".into(), "NAPCAT_GID=0".into(),
        "-e".into(), format!("WEBUI_TOKEN={}", inst.webui_token),
        "-e".into(), format!("NAPCAT_WEB_TOKEN={}", inst.webui_token),
        "-e".into(), format!("NAPCAT_REVERSE_WS_POST={}", ws_url),
        "-e".into(), format!("NAPCAT_REVERSE_WS_TOKEN={}", onebot_token),
        "-e".into(), format!("SIGNAL_ONEBOT_WS_URL={}", ws_url),
        "--restart".into(), "unless-stopped".into(),
    ];
    if let Some(p) = proxy {
        args.extend(proxy_env_args(config, p));
    }
    args.push(config.napcat_image.clone());
    args
}

/// Resolve this instance's proxy from its source config (decrypted).
/// Err only when a stored password cannot be decrypted — surfaced to
/// the caller instead of silently starting direct / unauthenticated.
pub async fn instance_proxy(state: &AppState, inst: &QqInstance)
    -> Result<Option<ProxyConfig>, String>
{
    match get_typed::<Source>(&*state.store, "sources", inst.source_id).await {
        Some(src) => proxy::from_config(&src.config, &state.config.jwt_secret),
        None => Ok(None),
    }
}
async fn docker_cmd(args: &[String]) -> Result<String, String> {
    let out = tokio::process::Command::new("docker").args(args).output().await
        .map_err(|e| format!("docker CLI spawn failed (is docker CLI in the image?): {e}"))?;
    if !out.status.success() {
        return Err(format!("docker {} failed: {}", args.first().cloned().unwrap_or_default(),
            String::from_utf8_lossy(&out.stderr).trim()));
    }
    Ok(String::from_utf8_lossy(&out.stdout).to_string())
}
/// docker_cmd variant where "already gone" stderr counts as success
/// (idempotent purge / retry after partial failure).
async fn docker_cmd_allow_missing(args: &[String], missing_markers: &[&str])
    -> Result<(), String>
{
    match docker_cmd(args).await {
        Ok(_) => Ok(()),
        Err(e) if missing_markers.iter().any(|m| e.contains(m)) => Ok(()),
        Err(e) => Err(e),
    }
}
/// Purge dispatch follows the driver recorded on the instance (not the
/// current config), so a docker instance is really cleaned up even if
/// the server later runs in demo mode, and a mock instance never shells
/// out to docker.
pub async fn purge_instance(inst: &QqInstance) -> Result<(), String> {
    if inst.driver == "docker" {
        DockerDriver.purge(inst).await
    } else {
        MockDriver.purge(inst).await
    }
}
/// Read files from the instance config volume via a one-shot helper
/// container (the NapCat image itself; python3 is present in it).
/// Returns filename -> contents (None = file does not exist yet).
async fn read_config_volume_files(config: &crate::config::Config, inst: &QqInstance,
                                  filenames: &[String])
    -> Result<std::collections::HashMap<String, Option<String>>, String>
{
    let script = "import json,os,sys\n\
        out={}\n\
        for f in sys.argv[1:]:\n\
        \x20   try: out[f]=open(os.path.join('/app/napcat/config',f),encoding='utf-8').read()\n\
        \x20   except Exception: out[f]=None\n\
        print(json.dumps(out))";
    let mut args = vec![
        "run".into(), "--rm".into(), "--entrypoint".into(), "python3".into(),
        "-v".into(), format!("{}:/app/napcat/config", config_volume(inst)),
        config.napcat_image.clone(), "-c".into(), script.into(),
    ];
    args.extend(filenames.iter().cloned());
    let out = docker_cmd(&args).await?;
    let v: serde_json::Value = serde_json::from_str(out.trim())
        .map_err(|e| format!("config volume read: bad helper output: {e}"))?;
    Ok(filenames.iter().map(|f| (f.clone(),
        v.get(f).and_then(|c| c.as_str().map(|s| s.to_string())))).collect())
}

/// Write files into the instance config volume via a one-shot helper
/// container; contents travel via env vars so no shell quoting of
/// tokens/URLs/JSON is involved. Filenames are ours (fixed names or
/// digits-only uin), never user input.
async fn write_config_volume_files(config: &crate::config::Config, inst: &QqInstance,
                                   files: &[(String, String)]) -> Result<(), String> {
    let script = "import os,sys\n\
        os.makedirs('/app/napcat/config',exist_ok=True)\n\
        for i,f in enumerate(sys.argv[1:]):\n\
        \x20   open(os.path.join('/app/napcat/config',f),'w',encoding='utf-8')\
        .write(os.environ['SIGNAL_FILE_%d'%i])";
    let mut args = vec![
        "run".into(), "--rm".into(), "--entrypoint".into(), "python3".into(),
        "-v".into(), format!("{}:/app/napcat/config", config_volume(inst)),
    ];
    for (i, (_, content)) in files.iter().enumerate() {
        args.push("-e".into());
        args.push(format!("SIGNAL_FILE_{i}={content}"));
    }
    args.push(config.napcat_image.clone());
    args.push("-c".into());
    args.push(script.into());
    args.extend(files.iter().map(|(f, _)| f.clone()));
    docker_cmd(&args).await.map(|_| ())
}

/// Ensure o3Hook + bypass are written into BOTH napcat.json and (once
/// known) napcat_<uin>.json in the config volume, merging with whatever
/// is already there. Takes effect at the next container start; callers
/// invoke this only on create / restart / recreate / post-login-restart
/// / recovery start-or-restart paths, never against a healthy online
/// instance on its own.
pub async fn apply_napcat_anti_detect(config: &crate::config::Config,
                                      inst: &QqInstance,
                                      uin: Option<&str>) -> Result<(), String> {
    let filenames = napcat_config_filenames(uin.or(inst.qq_uin.as_deref()));
    let existing = read_config_volume_files(config, inst, &filenames).await?;
    let files: Vec<(String, String)> = filenames.iter().map(|f| {
        let cur = existing.get(f).and_then(|c| c.as_deref());
        (f.clone(), merge_napcat_config(cur))
    }).collect();
    write_config_volume_files(config, inst, &files).await
}

/// Seed the config volume (webui.json + generic onebot11.json +
/// napcat.json[/napcat_<uin>.json] with o3Hook/bypass merged in) using
/// the NapCat image itself as a one-shot helper.
async fn seed_config_volume(config: &crate::config::Config, inst: &QqInstance,
                            onebot_token: &str) -> Result<(), String> {
    let napcat_files = napcat_config_filenames(inst.qq_uin.as_deref());
    let existing = read_config_volume_files(config, inst, &napcat_files).await?;
    let mut files: Vec<(String, String)> = vec![
        ("webui.json".into(), webui_config_json(&inst.webui_token)),
        ("onebot11.json".into(), onebot11_config_json(
            &onebot_ws_url(config, onebot_token), onebot_token)),
    ];
    for f in &napcat_files {
        let cur = existing.get(f).and_then(|c| c.as_deref());
        files.push((f.clone(), merge_napcat_config(cur)));
    }
    write_config_volume_files(config, inst, &files).await
}
#[async_trait::async_trait]
impl InstanceDriver for DockerDriver {
    fn name(&self) -> &'static str { "docker" }
    async fn provision(&self, state: &AppState, inst: &QqInstance, onebot_token: &str)
        -> Result<(Option<String>, Option<String>), String>
    {
        if !std::path::Path::new("/var/run/docker.sock").exists() {
            return Err("docker.sock not mounted into server container \
                (see docker-compose.prod.yml); refusing to fake a QQ instance".into());
        }
        // Idempotent re-provision: drop any stale container, keep volumes
        // (QQ session) so a restart does not force a fresh QR scan.
        let proxy_cfg = instance_proxy(state, inst).await?;
        let _ = docker_cmd(&["rm".into(), "-f".into(), container_name(inst)]).await;
        seed_config_volume(&state.config, inst, onebot_token).await?;
        docker_cmd(&docker_run_args(&state.config, inst, onebot_token,
            proxy_cfg.as_ref())).await?;
        // Join the shared proxy network so a service-name proxy host
        // (e.g. xray) resolves inside the container. Failure is a
        // warning, not fatal: the instance still runs (direct / proxy
        // unreachable until the network exists), surfaced via
        // last_error + audit instead of failing creation.
        let mut warning = None;
        if let Some(args) = proxy_network_connect_args(
            &state.config, inst, proxy_cfg.as_ref()) {
            if let Err(e) = docker_cmd(&args).await {
                let msg = format!(
                    "代理共享网络连接失败（{}）：{e}；代理 host 为容器服务名时将无法解析",
                    state.config.qq_proxy_network.as_deref().unwrap_or(""));
                pipeline::audit(state, inst.tenant_id, None,
                    "qq.proxy_network_connect_failed",
                    serde_json::json!({"instance_id": inst.id, "error": msg})).await;
                warning = Some(msg);
            }
        }
        // QR arrives asynchronously; poller fills qr_payload.
        Ok((None, warning))
    }
    async fn destroy(&self, inst: &QqInstance) -> Result<(), String> {
        let _ = docker_cmd(&["rm".into(), "-f".into(), container_name(inst)]).await;
        // volumes intentionally retained for session reuse unless purged
        Ok(())
    }
    async fn purge(&self, inst: &QqInstance) -> Result<(), String> {
        // Container first (volumes cannot be removed while in use), then
        // both named volumes: config + QQ login state. "No such ..."
        // means already deleted (e.g. archive-time destroy / retry) and
        // counts as success; anything else aborts with the record kept.
        docker_cmd_allow_missing(
            &["rm".into(), "-f".into(), container_name(inst)],
            &["No such container"]).await?;
        for vol in [config_volume(inst), qq_volume(inst)] {
            docker_cmd_allow_missing(
                &["volume".into(), "rm".into(), vol],
                &["No such volume", "no such volume"]).await?;
        }
        Ok(())
    }
    async fn restart(&self, state: &AppState, inst: &QqInstance)
        -> Result<(Option<String>, Option<String>), String> {
        // Recreate (not `docker restart`) so a changed proxy config is
        // applied via fresh env; volumes (QQ session) are retained, so
        // NapCat quick-login is expected without a new QR scan.
        let token = derive_onebot_token(&state.config, inst.id);
        self.provision(state, inst, &token).await
    }
}

pub fn docker_available() -> bool {
    std::env::var_os("PATH").map(|paths| {
        std::env::split_paths(&paths).any(|p| p.join("docker").exists())
    }).unwrap_or(false)
}
/// Mock is DEMO_MODE only. In production the docker driver is always used
/// and failures surface as explicit errors (never a fake mock instance),
/// unless DOCKER_ENABLED=true forces docker even in demo.
pub fn pick_driver(config: &crate::config::Config) -> Box<dyn InstanceDriver> {
    if config.demo_mode && config.docker_enabled != "true" {
        Box::new(MockDriver)
    } else {
        Box::new(DockerDriver)
    }
}

// ---------- instance lifecycle ----------
pub async fn create_instance(state: &AppState, tenant_id: Uuid, actor: Uuid, name: Option<String>,
                             proxy_cfg: Option<&ProxyConfig>)
    -> Result<(QqInstance, String), (StatusCode, Json<serde_json::Value>)>
{
    let ent: Entitlements = get_typed(&*state.store, "entitlements", tenant_id).await
        .ok_or_else(|| not_found("entitlements"))?;
    let existing: Vec<QqInstance> = list_typed(&*state.store, "qq_instances", Some(tenant_id)).await;
    let active = existing.iter().filter(|i| i.state != "archived").count() as i64;
    if active >= ent.max_qq_accounts {
        return Err(conflict("QUOTA_EXCEEDED",
            &format!("max_qq_accounts={} reached", ent.max_qq_accounts)));
    }
    let source = Source { id: new_id(), tenant_id, kind: "qq".into(), tier: 2,
        name: name.clone().unwrap_or_else(|| "QQ账号".into()), status: "pending".into(),
        authorized_by: Some(actor), authorized_at: Some(now_rfc3339()),
        risk_ack_version: Some("v1".into()), last_heartbeat_at: None,
        last_message_at: None, error_code: None,
        config: proxy::config_with_proxy(serde_json::json!({}), proxy_cfg,
            &state.config.jwt_secret),
        created_at: now_rfc3339() };
    put_typed(&*state.store, "sources", source.id, tenant_id, &source).await;

    let driver = pick_driver(&state.config);
    let inst_id = new_id();
    let token = derive_onebot_token(&state.config, inst_id);
    let mut inst = QqInstance { id: inst_id, tenant_id, source_id: source.id,
        name: source.name.clone(), state: "provisioning".into(),
        onebot_token_hash: sha256_hex(token.as_bytes()), qq_uin: None,
        qr_payload: None, qr_expires_at: None, qr_expires_ts: 0,
        last_heartbeat_at: None, last_heartbeat_ts: 0,
        driver: driver.name().into(),
        container_name: if driver.name() == "docker" {
            Some(format!("signal-qq-{}", inst_id.simple())) } else { None },
        webui_token: random_token(), last_error: None,
        private_dropped: 0, unlisted_dropped: 0, created_at: now_rfc3339() };
    put_typed(&*state.store, "qq_instances", inst.id, tenant_id, &inst).await;
    match driver.provision(state, &inst, &token).await {
        Ok((qr, warning)) => {
            inst.qr_payload = qr; // docker: None until poller fetches real QR
            inst.last_error = warning;
            inst.qr_expires_ts = now_ts() + 300; // 5-minute QR window
            inst.qr_expires_at = Some(rfc3339_of(inst.qr_expires_ts));
            set_state(state, &mut inst, "awaiting_qr").await
                .map_err(|e| bad_request("STATE", &e))?;
        }
        Err(e) => {
            // Production docker failure is explicit: no silent mock fallback.
            inst.last_error = Some(e.clone());
            put_typed(&*state.store, "qq_instances", inst.id, tenant_id, &inst).await;
            touch_source(state, &inst, Some("error")).await;
            pipeline::audit(state, tenant_id, Some(actor), "qq.provision_failed",
                serde_json::json!({"instance_id": inst.id, "driver": inst.driver,
                    "error": e})).await;
            return Err(err(StatusCode::BAD_GATEWAY, "QQ_PROVISION_FAILED",
                &format!("QQ instance provisioning failed: {e}")));
        }
    }
    pipeline::audit(state, tenant_id, Some(actor), "qq.instance_created",
        serde_json::json!({"instance_id": inst.id, "driver": inst.driver,
            "proxy": proxy::view(&source.config)})).await;
    Ok((inst, token))
}

pub fn instance_view(inst: &QqInstance) -> serde_json::Value {
    let mut v = serde_json::to_value(inst).unwrap_or_default();
    if let Some(o) = v.as_object_mut() {
        o.remove("onebot_token_hash");
        o.remove("webui_token");
        o.insert("anti_detect".into(), anti_detect_view());
    }
    v
}

pub async fn seed_mock_groups(state: &AppState, inst: &QqInstance) {
    upsert_groups(state, inst, MOCK_GROUPS.iter()
        .map(|(id, name)| (id.to_string(), name.to_string())).collect()).await;
    upsert_guild_channels(state, inst, MOCK_GUILD_CHANNELS.iter()
        .map(|(gid, gname, cid, cname)| (guild_external_id(gid, cid),
            format!("{gname} / {cname}"))).collect()).await;
}

/// Community external_id for a guild sub-channel. Prefixed so a channel
/// id can never collide with a numeric QQ group id in the whitelist.
pub fn guild_external_id(guild_id: &str, channel_id: &str) -> String {
    format!("guild:{guild_id}:{channel_id}")
}
pub fn is_guild_external_id(external_id: &str) -> bool {
    external_id.starts_with("guild:")
}

pub async fn upsert_groups(state: &AppState, inst: &QqInstance, groups: Vec<(String, String)>) {
    upsert_communities(state, inst, "group", groups).await;
}
pub async fn upsert_guild_channels(state: &AppState, inst: &QqInstance,
                                   channels: Vec<(String, String)>) {
    upsert_communities(state, inst, "guild_channel", channels).await;
}

/// Upsert whitelist candidates of one kind. New rows default disabled;
/// existing rows keep their enabled flag (and kind), only the display
/// name is refreshed.
pub async fn upsert_communities(state: &AppState, inst: &QqInstance, kind: &str,
                                items: Vec<(String, String)>) {
    let existing: Vec<Community> = list_typed(&*state.store, "communities", Some(inst.tenant_id)).await;
    for (external_id, name) in items {
        if let Some(mut c) = existing.iter()
            .find(|c| c.source_id == inst.source_id && c.external_id == external_id).cloned() {
            if c.name != name && !name.is_empty() {
                c.name = name;
                put_typed(&*state.store, "communities", c.id, inst.tenant_id, &c).await;
            }
        } else {
            let c = Community { id: new_id(), tenant_id: inst.tenant_id,
                source_id: inst.source_id, platform: "qq".into(), external_id, name,
                enabled: false, kind: kind.into(), created_at: now_rfc3339() };
            put_typed(&*state.store, "communities", c.id, inst.tenant_id, &c).await;
        }
    }
}

/// Mock login completion (demo simulator / WS login event).
pub async fn mock_login(state: &AppState, inst: &mut QqInstance) -> Result<(), String> {
    if inst.state == "archived" { return Err("instance archived".into()); }
    inst.qq_uin = Some(format!("88{:06}", (inst.id.as_u128() % 1_000_000) as u64));
    inst.last_heartbeat_ts = now_ts();
    inst.last_heartbeat_at = Some(now_rfc3339());
    if inst.state != "online" {
        // walk through legal intermediate states if needed
        if inst.state == "provisioning" { set_state(state, inst, "awaiting_qr").await?; }
        set_state(state, inst, "online").await?;
    } else {
        put_typed(&*state.store, "qq_instances", inst.id, inst.tenant_id, inst).await;
    }
    seed_mock_groups(state, inst).await;
    touch_source(state, inst, Some("online")).await;
    Ok(())
}

async fn touch_source(state: &AppState, inst: &QqInstance, status: Option<&str>) {
    if let Some(mut src) = get_typed::<Source>(&*state.store, "sources", inst.source_id).await {
        src.last_heartbeat_at = Some(now_rfc3339());
        if let Some(s) = status { src.status = s.into(); src.error_code = None; }
        put_typed(&*state.store, "sources", src.id, src.tenant_id, &src).await;
    }
}

/// Reap instances whose QR window (5 min) expired without login.
/// A previously-logged-in instance (qq_uin known) is NEVER reaped: the
/// owner may rescan hours later, and archiving it would also block the
/// restart button. Instead keep it in awaiting_qr, drop the stale QR
/// payload and extend the window so the poller fetches a fresh QR.
pub async fn reap_expired_qr(state: &AppState) -> usize {
    let instances: Vec<QqInstance> = list_typed(&*state.store, "qq_instances", None).await;
    let mut n = 0;
    for mut inst in instances {
        if matches!(inst.state.as_str(), "awaiting_qr" | "qr_scanned" | "needs_verify")
            && inst.qr_expires_ts > 0 && now_ts() > inst.qr_expires_ts {
            if inst.qq_uin.is_some() {
                inst.qr_payload = None;
                inst.qr_expires_ts = now_ts() + 300;
                inst.qr_expires_at = Some(rfc3339_of(inst.qr_expires_ts));
                if inst.state != "awaiting_qr" {
                    let _ = set_state(state, &mut inst, "awaiting_qr").await;
                }
                inst.last_error = Some(
                    "QQ 已掉线，等待重新扫码登录（二维码自动刷新）".into());
                put_typed(&*state.store, "qq_instances", inst.id,
                    inst.tenant_id, &inst).await;
                touch_source(state, &inst, Some("degraded")).await;
                continue;
            }
            let driver = pick_driver(&state.config);
            let _ = driver.destroy(&inst).await;
            if set_state(state, &mut inst, "archived").await.is_ok() {
                touch_source(state, &inst, Some("offline")).await;
                n += 1;
            }
        }
    }
    n
}


// ---------- NapCat WebUI poller (real QR + login detection) ----------
// WebUI API shape (NapCat v4.18.x, from its frontend/backend source):
//   POST /api/auth/login {"hash": sha256(token + ".napcat")}
//     -> {code:0, data:{Credential: "..."}}  (Bearer for later calls)
//   GET  /api/QQLogin/CheckLoginStatus -> {data:{isLogin, isOffline}}
//   GET  /api/QQLogin/GetQQLoginQrcode -> {data:{qrcode: "data:image/..."}}
//   GET  /api/QQLogin/GetQQLoginInfo   -> {data:{uin, nick}}
// Endpoint spellings have drifted between builds, so several variants are
// tried, with container-log / qrcode.png extraction as final fallbacks.
// The poller runs only for docker-driver instances awaiting login.
fn webui_base(inst: &QqInstance) -> String {
    format!("http://{}:6099", container_name(inst))
}
async fn webui_credential(state: &AppState, inst: &QqInstance) -> Option<String> {
    let hash = sha256_hex(format!("{}.napcat", inst.webui_token).as_bytes());
    let resp = state.http.post(format!("{}/api/auth/login", webui_base(inst)))
        .json(&serde_json::json!({"hash": hash}))
        .timeout(std::time::Duration::from_secs(5)).send().await.ok()?;
    let v: serde_json::Value = resp.json().await.ok()?;
    v["data"]["Credential"].as_str()
        .or_else(|| v["data"]["credential"].as_str())
        .map(|s| s.to_string())
}
async fn webui_get(state: &AppState, inst: &QqInstance, cred: &str, paths: &[&str])
    -> Option<serde_json::Value>
{
    for path in paths {
        if let Ok(resp) = state.http.get(format!("{}{}", webui_base(inst), path))
            .header("Authorization", format!("Bearer {cred}"))
            .timeout(std::time::Duration::from_secs(5)).send().await {
            if resp.status().is_success() {
                if let Ok(v) = resp.json::<serde_json::Value>().await {
                    if v["code"].as_i64() == Some(0) || v.get("data").is_some() {
                        return Some(v);
                    }
                }
            }
        }
    }
    None
}
/// Extract QR payload from a WebUI response of unknown exact shape:
/// data.qrcode / data.url / data (string), data URI or http(s) URL.
pub fn extract_qr_payload(v: &serde_json::Value) -> Option<String> {
    let cands = [&v["data"]["qrcode"], &v["data"]["url"], &v["data"]["qrCode"],
                 &v["data"], &v["qrcode"]];
    for c in cands {
        if let Some(s) = c.as_str() {
            if s.starts_with("data:image") || s.starts_with("http") {
                return Some(s.to_string());
            }
        }
    }
    None
}
async fn qr_from_container(inst: &QqInstance) -> Option<String> {
    // Fallback 1: qrcode.png NapCat saves under its cache dir.
    let script = "f=$(find /app -name qrcode.png -mmin -10 2>/dev/null | head -1); \
                  [ -n \"$f\" ] && base64 -w0 \"$f\"";
    if let Ok(out) = docker_cmd(&["exec".into(), container_name(inst),
        "sh".into(), "-c".into(), script.into()]).await {
        let b64 = out.trim();
        if b64.len() > 100 {
            return Some(format!("data:image/png;base64,{b64}"));
        }
    }
    // Fallback 2: login URL printed in container logs.
    if let Ok(logs) = docker_cmd(&["logs".into(), "--tail".into(), "200".into(),
        container_name(inst)]).await {
        for line in logs.lines().rev() {
            if let Some(pos) = line.find("https://") {
                let url: String = line[pos..].chars()
                    .take_while(|c| !c.is_whitespace() && *c != '"' && *c != '\'')
                    .collect();
                if url.contains("qrcode") || url.contains("ptlogin") {
                    return Some(url);
                }
            }
        }
    }
    None
}
/// After QQ login, (re)write onebot11_<uin>.json with our reverse-WS
/// client and restart the container so NapCat picks it up (quick-login
/// from the retained QQ volume; no second QR scan expected). This is the
/// deterministic config path when pre-login generic config was ignored.
async fn inject_onebot_config_and_restart(state: &AppState, inst: &QqInstance, uin: &str)
    -> Result<(), String>
{
    let token = derive_onebot_token(&state.config, inst.id);
    let cfg = onebot11_config_json(&onebot_ws_url(&state.config, &token), &token);
    let script = format!(
        "mkdir -p /app/napcat/config && printf '%s' \"$SIGNAL_ONEBOT_JSON\" \
         > /app/napcat/config/onebot11_{uin}.json");
    docker_cmd(&["exec".into(), "-e".into(), format!("SIGNAL_ONEBOT_JSON={cfg}"),
        container_name(inst), "sh".into(), "-c".into(), script]).await?;
    // The uin is known now: also write napcat_<uin>.json (and refresh
    // the global file) so WebUI system config and startup config agree
    // on o3Hook/bypass. The restart below is already happening for the
    // onebot config, so this costs no extra bounce; a failure here is
    // reported but must not block the restart that picks up onebot.
    let anti = apply_napcat_anti_detect(&state.config, inst, Some(uin)).await;
    docker_cmd(&["restart".into(), container_name(inst)]).await?;
    anti.map_err(|e| format!("o3Hook/反检测配置写入失败: {e}"))
}

/// One poll pass over docker instances awaiting login. Called every ~10s
/// from background tasks; no-op in demo/mock.
pub async fn poll_docker_instances(state: &AppState) {
    let instances: Vec<QqInstance> = list_typed(&*state.store, "qq_instances", None).await;
    for mut inst in instances {
        if inst.driver != "docker"
            || !matches!(inst.state.as_str(), "provisioning" | "awaiting_qr" | "qr_scanned") {
            continue;
        }
        let cred = match webui_credential(state, &inst).await {
            Some(c) => c,
            None => continue, // WebUI not up yet
        };
        // Login status
        if let Some(v) = webui_get(state, &inst, &cred,
            &["/api/QQLogin/CheckLoginStatus", "/api/QQLogin/checkLoginStatus"]).await {
            let is_login = v["data"]["isLogin"].as_bool().unwrap_or(false);
            if is_login {
                let uin = webui_get(state, &inst, &cred,
                    &["/api/QQLogin/GetQQLoginInfo", "/api/QQLogin/getQQLoginInfo"]).await
                    .and_then(|info| info["data"]["uin"].as_str().map(|s| s.to_string())
                        .or_else(|| info["data"]["uin"].as_i64().map(|n| n.to_string())));
                if let Some(uin) = uin {
                    if inst.qq_uin.as_deref() != Some(uin.as_str()) {
                        inst.qq_uin = Some(uin.clone());
                        // Give the seeded/env config a chance first: only
                        // rewrite+restart if the WS has not connected
                        // (state would already be online via heartbeat).
                        match inject_onebot_config_and_restart(state, &inst, &uin).await {
                            Ok(()) => { inst.last_error = None; }
                            Err(e) => { inst.last_error = Some(format!(
                                "onebot config inject failed: {e}")); }
                        }
                        put_typed(&*state.store, "qq_instances", inst.id,
                            inst.tenant_id, &inst).await;
                    }
                }
                continue;
            }
        }
        // Not logged in: refresh QR payload
        let qr = match webui_get(state, &inst, &cred,
            &["/api/QQLogin/GetQQLoginQrcode", "/api/QQLogin/getQQLoginQrcode",
              "/api/QQLogin/GetQRCode"]).await {
            Some(v) => extract_qr_payload(&v),
            None => None,
        };
        let qr = match qr { Some(q) => Some(q), None => qr_from_container(&inst).await };
        if let Some(qr) = qr {
            if inst.qr_payload.as_deref() != Some(qr.as_str()) {
                inst.qr_payload = Some(qr);
                inst.qr_expires_ts = now_ts() + 300;
                inst.qr_expires_at = Some(rfc3339_of(inst.qr_expires_ts));
                inst.last_error = None;
                if inst.state == "provisioning" {
                    let _ = set_state(state, &mut inst, "awaiting_qr").await;
                }
                put_typed(&*state.store, "qq_instances", inst.id, inst.tenant_id, &inst).await;
            }
        }
    }
}


// ---------- auto-recovery after server restart / WS drop ----------
// NapCat's reverse-WS client is configured with reconnectInterval=5s
// (onebot11_config_json), but in practice a logged-in instance can sit
// in `degraded` forever after a server deploy: the WS never comes back
// (client gave up / stale DNS / half-open socket) and nothing probed
// the container. The recovery pass below runs every 10s alongside the
// QR poller and drives a previously-logged-in docker instance back to
// online without human intervention:
//   WS connected            -> ensure state online
//   WS absent, hb fresh     -> wait (normal reconnect window)
//   container missing       -> recreate (volumes keep QQ session)
//   container stopped       -> docker start
//   running, WebUI logged in, WS absent past grace -> docker restart
//        (forces a fresh reverse-WS dial; quick-login from volume)
//   running, WebUI not logged in -> docker restart once per cooldown
//        (quick-login attempt), state degraded + last_error meanwhile
// Attempts are cooled down per instance so a truly dead account is
// retried at most once per RECOVER_COOLDOWN_SECS, not in a loop.
pub const RECOVER_GRACE_SECS: i64 = 90;
pub const RECOVER_COOLDOWN_SECS: i64 = 600;
pub const RECOVER_COOLDOWN_MAX_SECS: i64 = 3600;

/// Exponential recovery cooldown: 10min, 20min, 40min, capped 1h.
/// A container restart that doesn't bring the WS back (account kicked,
/// quick-login dead) must not loop every 10 minutes for hours.
pub fn recovery_cooldown_secs(consecutive_attempts: u32) -> i64 {
    let shift = consecutive_attempts.saturating_sub(1).min(3);
    (RECOVER_COOLDOWN_SECS << shift).min(RECOVER_COOLDOWN_MAX_SECS)
}

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum RecoveryAction {
    Noop,
    EnsureOnline,
    RecreateContainer,
    StartContainer,
    RestartContainer,
    /// Quick-login already tried and WebUI still says not logged in:
    /// the account was kicked / login expired. Stop restarting the
    /// container and surface the QR scan instead (awaiting_qr; the
    /// poller fetches the QR, the reaper keeps known-uin instances
    /// there until the owner rescans).
    SurfaceQr,
}

/// After a recovery restart, give NapCat this long to quick-login
/// before concluding the login is dead and surfacing the QR.
pub const QUICK_LOGIN_WINDOW_SECS: i64 = 180;

/// Pure recovery decision, unit-tested without docker.
/// `container_running`: None = container does not exist.
/// `webui_login`: None = WebUI unreachable / unknown.
pub fn recovery_decision(state: &str, ws_connected: bool,
                         heartbeat_age_secs: i64,
                         container_running: Option<bool>,
                         webui_login: Option<bool>,
                         secs_since_attempt: Option<i64>,
                         cooldown_secs: i64,
                         consecutive_attempts: u32) -> RecoveryAction {
    if !matches!(state, "online" | "degraded" | "offline") {
        return RecoveryAction::Noop;
    }
    if ws_connected {
        return if state == "online" { RecoveryAction::Noop }
               else { RecoveryAction::EnsureOnline };
    }
    // No WS: give NapCat's own 5s reconnect a grace window first
    // (covers the seconds right after a server restart).
    if heartbeat_age_secs < RECOVER_GRACE_SECS {
        return RecoveryAction::Noop;
    }
    // A recovery restart already happened and WebUI still reports not
    // logged in past the quick-login window: kicked / expired login.
    // Restarting again cannot fix it — surface the QR (this bypasses
    // the restart cooldown; it is not another restart).
    if consecutive_attempts >= 1 && webui_login == Some(false)
        && container_running == Some(true)
        && secs_since_attempt.map(|s| s >= QUICK_LOGIN_WINDOW_SECS)
            .unwrap_or(false) {
        return RecoveryAction::SurfaceQr;
    }
    if let Some(since) = secs_since_attempt {
        if since < cooldown_secs {
            return RecoveryAction::Noop;
        }
    }
    match container_running {
        None => RecoveryAction::RecreateContainer,
        Some(false) => RecoveryAction::StartContainer,
        Some(true) => {
            // Running but no WS past grace: whether WebUI says logged
            // in (WS client stuck) or not (quick-login may revive it)
            // or is unreachable, a container restart is the one action
            // that re-dials the reverse WS. Cooldown above bounds it.
            let _ = webui_login;
            RecoveryAction::RestartContainer
        }
    }
}

/// A fresh reverse-WS connection proves QQ login (NapCat connects the
/// OneBot client only post-login): flip degraded/offline/awaiting back
/// to online and re-sync login info + groups.
pub async fn mark_ws_connected(state: &AppState, instance_id: Uuid) {
    let mut inst: QqInstance = match get_typed(&*state.store, "qq_instances", instance_id).await {
        Some(i) => i,
        None => return,
    };
    if inst.state == "archived" { return; }
    state.qq_recover_attempts.lock().unwrap().remove(&instance_id);
    inst.last_heartbeat_ts = now_ts();
    inst.last_heartbeat_at = Some(now_rfc3339());
    if inst.state != "online" {
        if inst.state == "provisioning" {
            let _ = set_state(state, &mut inst, "awaiting_qr").await;
        }
        if set_state(state, &mut inst, "online").await.is_ok() {
            inst.qr_payload = None;
            inst.last_error = None;
            put_typed(&*state.store, "qq_instances", inst.id, inst.tenant_id, &inst).await;
            touch_source(state, &inst, Some("online")).await;
            let _ = dispatch_action(state, &inst, "get_login_info", None).await;
            let _ = dispatch_action(state, &inst, "get_group_list", None).await;
            let _ = dispatch_action(state, &inst, "get_guild_list", None).await;
            return;
        }
    }
    // already online: still clear any stale recovery error text
    inst.last_error = None;
    put_typed(&*state.store, "qq_instances", inst.id, inst.tenant_id, &inst).await;
    touch_source(state, &inst, Some("online")).await;
}

async fn container_running(inst: &QqInstance) -> Option<bool> {
    match docker_cmd(&["inspect".into(), "-f".into(),
                       "{{.State.Running}}".into(), container_name(inst)]).await {
        Ok(out) => Some(out.trim() == "true"),
        Err(_) => None, // no such container (or docker unavailable)
    }
}

async fn webui_is_login(state: &AppState, inst: &QqInstance) -> Option<bool> {
    let cred = webui_credential(state, inst).await?;
    let v = webui_get(state, inst, &cred,
        &["/api/QQLogin/CheckLoginStatus", "/api/QQLogin/checkLoginStatus"]).await?;
    v["data"]["isLogin"].as_bool()
}

/// One recovery pass over previously-logged-in docker instances.
/// Called every ~10s from background tasks; no-op for mock/demo.
pub async fn recover_docker_instances(state: &AppState) {
    let instances: Vec<QqInstance> = list_typed(&*state.store, "qq_instances", None).await;
    for mut inst in instances {
        // Only instances that have logged in before (qq_uin known) and
        // are expected to be online; awaiting_qr etc. belong to the
        // QR poller / reaper.
        if inst.driver != "docker" || inst.qq_uin.is_none()
            || !matches!(inst.state.as_str(), "online" | "degraded" | "offline") {
            continue;
        }
        let ws_connected = state.qq_ws.lock().unwrap().contains_key(&inst.id);
        let hb_age = if inst.last_heartbeat_ts > 0 {
            now_ts() - inst.last_heartbeat_ts
        } else { i64::MAX / 2 };
        let (since_attempt, consecutive) = state.qq_recover_attempts.lock().unwrap()
            .get(&inst.id).map(|(t, n)| (Some(now_ts() - t), *n))
            .unwrap_or((None, 0));
        let cooldown = recovery_cooldown_secs(consecutive);
        // Cheap pre-check before shelling out to docker: only probe
        // when the decision could actually act.
        let pre = recovery_decision(&inst.state, ws_connected, hb_age,
                                    Some(true), None, since_attempt, cooldown,
                                    consecutive);
        // Even inside the restart cooldown, probe once the quick-login
        // window has passed: WebUI may prove the login is dead, which
        // surfaces the QR instead of waiting out the cooldown.
        let probe_for_qr = consecutive >= 1
            && since_attempt.map(|s| s >= QUICK_LOGIN_WINDOW_SECS)
                .unwrap_or(false);
        if pre == RecoveryAction::Noop && !ws_connected && !probe_for_qr {
            continue;
        }
        if ws_connected {
            // WS is back: recovery succeeded, reset the backoff ladder
            state.qq_recover_attempts.lock().unwrap().remove(&inst.id);
            if inst.state != "online" || inst.last_error.is_some() {
                mark_ws_connected(state, inst.id).await;
            }
            continue;
        }
        let running = container_running(&inst).await;
        let login = if running == Some(true) {
            webui_is_login(state, &inst).await
        } else { None };
        let action = recovery_decision(&inst.state, false, hb_age,
                                       running, login, since_attempt, cooldown,
                                       consecutive);
        if action == RecoveryAction::Noop { continue; }
        if action == RecoveryAction::SurfaceQr {
            // Login is dead; stop the restart ladder and hand over to
            // the QR poller. Attempts reset so a later drop starts the
            // quick-login try afresh.
            state.qq_recover_attempts.lock().unwrap().remove(&inst.id);
            if inst.state == "online" {
                let _ = set_state(state, &mut inst, "degraded").await;
            }
            inst.qr_payload = None;
            inst.qr_expires_ts = now_ts() + 300;
            inst.qr_expires_at = Some(rfc3339_of(inst.qr_expires_ts));
            inst.last_error = Some(
                "QQ 已掉线（快速登录失败），请扫码重新登录".into());
            let _ = set_state(state, &mut inst, "awaiting_qr").await;
            put_typed(&*state.store, "qq_instances", inst.id,
                inst.tenant_id, &inst).await;
            touch_source(state, &inst, Some("degraded")).await;
            pipeline::audit(state, inst.tenant_id, None, "qq.needs_qr_rescan",
                serde_json::json!({"instance_id": inst.id,
                    "consecutive_attempts": consecutive,
                    "heartbeat_age_secs": hb_age})).await;
            continue;
        }
        let consecutive = consecutive + 1;
        state.qq_recover_attempts.lock().unwrap()
            .insert(inst.id, (now_ts(), consecutive));
        // A start/restart is already happening for recovery, so this is
        // the moment to (re)write o3Hook/bypass into both napcat config
        // files — a stock instance created before this feature picks it
        // up here without ever bouncing a healthy online instance.
        // Recreate goes through provision/seed, which already merges.
        // Failure is audited but never blocks the recovery itself.
        if matches!(action, RecoveryAction::StartContainer
            | RecoveryAction::RestartContainer) {
            if let Err(e) = apply_napcat_anti_detect(
                &state.config, &inst, None).await {
                pipeline::audit(state, inst.tenant_id, None,
                    "qq.anti_detect_apply_failed",
                    serde_json::json!({"instance_id": inst.id, "error": e})).await;
            }
        }
        let result: Result<(), String> = match action {
            RecoveryAction::RecreateContainer => {
                let driver = DockerDriver;
                let token = derive_onebot_token(&state.config, inst.id);
                driver.provision(state, &inst, &token).await.map(|_| ())
            }
            RecoveryAction::StartContainer => {
                docker_cmd(&["start".into(), container_name(&inst)]).await.map(|_| ())
            }
            RecoveryAction::RestartContainer => {
                docker_cmd(&["restart".into(), container_name(&inst)]).await.map(|_| ())
            }
            _ => Ok(()),
        };
        // Reflect truth in state: not online until WS/heartbeat proves
        // it (mark_ws_connected / heartbeat flips it back). A WebUI
        // "not logged in" means the account really dropped and may
        // need a fresh QR scan if quick-login fails.
        if inst.state == "online" {
            let _ = set_state(state, &mut inst, "degraded").await;
        }
        inst.last_error = Some(match (&result, login) {
            (Err(e), _) => format!("QQ 自动恢复失败（{:?}）：{e}", action),
            (Ok(()), _) if consecutive >= 3 => format!(
                "连接中断，自动恢复已重试 {} 次仍未连上（下次重试间隔 {} 分钟）；\
                 账号可能已掉线，请重启实例重新扫码", consecutive,
                recovery_cooldown_secs(consecutive) / 60),
            (Ok(()), Some(false)) =>
                "QQ 已掉线，正在尝试快速登录恢复；若持续降级请重启实例重新扫码".into(),
            (Ok(()), _) =>
                "连接中断，正在自动恢复（重启 NapCat 容器重连）".into(),
        });
        put_typed(&*state.store, "qq_instances", inst.id, inst.tenant_id, &inst).await;
        touch_source(state, &inst, Some("degraded")).await;
        pipeline::audit(state, inst.tenant_id, None, "qq.recovery_attempt",
            serde_json::json!({"instance_id": inst.id, "action": format!("{:?}", action),
                "container_running": running, "webui_login": login,
                "heartbeat_age_secs": hb_age, "consecutive_attempts": consecutive,
                "error": result.err()})).await;
    }
}

// ---------- OneBot gateway ----------
fn extract_text(event: &serde_json::Value) -> String {
    if !event["message"].is_array(){
        if let Some(s) = event["raw_message"].as_str() { return s.to_string(); }
    }
    match &event["message"] {
        serde_json::Value::String(s) => s.clone(),
        serde_json::Value::Array(segs) => segs.iter()
            .filter(|s| s["type"].as_str() == Some("text"))
            .filter_map(|s| s["data"]["text"].as_str())
            .collect::<Vec<_>>().join(""),
        _ => String::new(),
    }
}


// ---------- QQ guild (频道) parsing, go-cqhttp extension shapes ----------
// Field names vary between OneBot implementations, so every lookup is
// tolerant: ids may be numbers or strings under several key spellings.
fn id_field(v: &serde_json::Value, keys: &[&str]) -> Option<String> {
    for k in keys {
        if let Some(n) = v[*k].as_i64() { return Some(n.to_string()); }
        if let Some(s) = v[*k].as_str() {
            if !s.is_empty() { return Some(s.to_string()); }
        }
    }
    None
}
fn name_field(v: &serde_json::Value, keys: &[&str]) -> String {
    for k in keys {
        if let Some(s) = v[*k].as_str() {
            if !s.is_empty() { return s.to_string(); }
        }
    }
    String::new()
}

/// get_guild_list response data -> [(guild_id, guild_name)].
/// go-cqhttp: [{"guild_id":"..","guild_name":"..","guild_display_id":".."}]
pub fn parse_guild_list(data: &serde_json::Value) -> Vec<(String, String)> {
    let Some(arr) = data.as_array() else { return Vec::new() };
    arr.iter().filter_map(|g| {
        let id = id_field(g, &["guild_id", "guildId", "id"])?;
        let name = name_field(g, &["guild_name", "guildName", "name"]);
        Some((id, name))
    }).collect()
}

/// get_guild_channel_list response data ->
/// [(community external_id, "频道名 / 子频道名")].
/// go-cqhttp: [{"owner_guild_id":"..","channel_id":"..",
///              "channel_type":1,"channel_name":".."}]
pub fn parse_guild_channels(data: &serde_json::Value, guild_id: &str, guild_name: &str)
    -> Vec<(String, String)>
{
    let Some(arr) = data.as_array() else { return Vec::new() };
    arr.iter().filter_map(|c| {
        let cid = id_field(c, &["channel_id", "channelId", "id"])?;
        let gid = id_field(c, &["owner_guild_id", "guild_id", "guildId"])
            .unwrap_or_else(|| guild_id.to_string());
        let cname = name_field(c, &["channel_name", "channelName", "name"]);
        let gname = {
            let n = name_field(c, &["guild_name", "guildName"]);
            if !n.is_empty() { n }
            else if !guild_name.is_empty() { guild_name.to_string() }
            else { gid.clone() }
        };
        let display = if cname.is_empty() { format!("{gname} / {cid}") }
                      else { format!("{gname} / {cname}") };
        Some((guild_external_id(&gid, &cid), display))
    }).collect()
}

/// A guild message event's (guild_id, channel_id), if this event is one.
/// Recognised shapes: message_type "guild"/"channel" (go-cqhttp /
/// OneBot guild extension), or any message carrying both guild and
/// channel ids (some implementations label it "group"). A plain
/// private/group message has neither and returns None.
pub fn guild_event_ids(event: &serde_json::Value) -> Option<(String, String)> {
    let gid = id_field(event, &["guild_id", "guildId"]);
    let cid = id_field(event, &["channel_id", "channelId"]);
    match (gid, cid) {
        (Some(g), Some(c)) => Some((g, c)),
        _ => None,
    }
}
pub fn is_guild_message(event: &serde_json::Value) -> bool {
    matches!(event["message_type"].as_str(), Some("guild") | Some("channel"))
        || guild_event_ids(event).is_some()
}

/// Outcome of one guild sync attempt, surfaced to the UI as a note when
/// NapCat cannot provide guild data (see module docs: v4.18.42 stubs).
#[derive(Clone, Debug)]
pub struct GuildSyncOutcome {
    pub ok: bool,
    pub guilds: usize,
    pub channels: usize,
    pub note: Option<String>,
}
impl GuildSyncOutcome {
    fn failed(note: &str) -> Self {
        GuildSyncOutcome { ok: false, guilds: 0, channels: 0,
            note: Some(note.to_string()) }
    }
}

/// Waiter for one in-flight guild sync, completed by echo handlers.
/// `remaining` is None until the guild list arrives, then counts the
/// channel-list responses still outstanding.
pub struct GuildSyncWaiter {
    remaining: Option<usize>,
    guilds: usize,
    channels: usize,
    note: Option<String>,
    tx: Option<tokio::sync::oneshot::Sender<GuildSyncOutcome>>,
}

fn complete_guild_sync(state: &AppState, token: &str, outcome: GuildSyncOutcome) {
    if token == "auto" { return; }
    if let Some(mut w) = state.qq_guild_sync.lock().unwrap().remove(token) {
        if let Some(tx) = w.tx.take() { let _ = tx.send(outcome); }
    }
}

/// One channel-list echo landed (successfully or not): count it, and
/// complete the sync when none are outstanding.
fn guild_channel_echo_done(state: &AppState, token: &str, channels: usize,
                           note: Option<String>) {
    if token == "auto" { return; }
    let done = {
        let mut reg = state.qq_guild_sync.lock().unwrap();
        let Some(w) = reg.get_mut(token) else { return };
        w.channels += channels;
        if w.note.is_none() { w.note = note; }
        match w.remaining {
            Some(r) if r > 1 => { w.remaining = Some(r - 1); None }
            _ => reg.remove(token).map(|mut w| {
                let outcome = GuildSyncOutcome { ok: w.note.is_none(),
                    guilds: w.guilds, channels: w.channels, note: w.note.take() };
                (w.tx.take(), outcome)
            }),
        }
    };
    if let Some((Some(tx), outcome)) = done { let _ = tx.send(outcome); }
}


fn echo_failed(event: &serde_json::Value) -> bool {
    event["status"].as_str() == Some("failed")
        || matches!(event["retcode"].as_i64(), Some(c) if c != 0)
}

/// get_guild_list echo: remember guild names, then ask for every
/// guild's sub-channels. NapCat v4.18.42's stub returns data=null
/// (see module docs): that completes the sync with an explanatory
/// note and an audit entry, never an error for group sync.
async fn handle_guild_list_echo(state: &AppState, inst: &QqInstance,
                                token: &str, event: &serde_json::Value) {
    let guilds = if echo_failed(event) { Vec::new() }
                 else { parse_guild_list(&event["data"]) };
    if guilds.is_empty() {
        let note = "NapCat 未返回 QQ 频道列表（当前 NapCat 版本 get_guild_list 为空实现），频道同步不可用，群聊同步不受影响";
        eprintln!("qq guild sync: instance={} no guilds returned (status={:?} retcode={:?})",
            inst.id, event["status"].as_str(), event["retcode"].as_i64());
        pipeline::audit(state, inst.tenant_id, None, "qq.guild_sync_unavailable",
            serde_json::json!({"instance_id": inst.id,
                "status": event["status"], "retcode": event["retcode"]})).await;
        complete_guild_sync(state, token, GuildSyncOutcome::failed(note));
        return;
    }
    {
        let mut names = state.qq_guild_names.lock().unwrap();
        for (gid, gname) in &guilds {
            if !gname.is_empty() {
                names.insert((inst.id, gid.clone()), gname.clone());
            }
        }
    }
    if token != "auto" {
        let mut reg = state.qq_guild_sync.lock().unwrap();
        if let Some(w) = reg.get_mut(token) {
            w.guilds = guilds.len();
            w.remaining = Some(guilds.len());
        }
    }
    for (gid, _) in &guilds {
        let echo = format!("get_guild_channel_list:{token}:{gid}:{}",
            Uuid::new_v4().simple());
        let dispatched = dispatch_action_with_echo(state, inst,
            "get_guild_channel_list", None, &echo,
            serde_json::json!({"guild_id": gid})).await
            .map(|v| v["dispatched"].as_bool().unwrap_or(false))
            .unwrap_or(false);
        if !dispatched {
            guild_channel_echo_done(state, token, 0,
                Some("频道子频道列表请求未送达实例".into()));
        }
    }
}

/// get_guild_channel_list echo: upsert sub-channels as whitelist
/// candidates (default disabled) named "频道名 / 子频道名".
async fn handle_guild_channel_echo(state: &AppState, inst: &QqInstance,
                                   token: &str, guild_id: &str,
                                   event: &serde_json::Value) {
    if echo_failed(event) || !event["data"].is_array() {
        eprintln!("qq guild sync: instance={} guild={} channel list unavailable (status={:?} retcode={:?})",
            inst.id, guild_id, event["status"].as_str(), event["retcode"].as_i64());
        pipeline::audit(state, inst.tenant_id, None, "qq.guild_sync_unavailable",
            serde_json::json!({"instance_id": inst.id, "guild_id": guild_id,
                "status": event["status"], "retcode": event["retcode"]})).await;
        guild_channel_echo_done(state, token, 0,
            Some("NapCat 未返回频道子频道列表（当前版本不支持），群聊同步不受影响".into()));
        return;
    }
    let guild_name = state.qq_guild_names.lock().unwrap()
        .get(&(inst.id, guild_id.to_string())).cloned().unwrap_or_default();
    let channels = parse_guild_channels(&event["data"], guild_id, &guild_name);
    let n = channels.len();
    upsert_guild_channels(state, inst, channels).await;
    guild_channel_echo_done(state, token, n, None);
}

/// Single gateway entry point shared by the real reverse-WS handler and the
/// DEMO_MODE mock-event endpoint (simulator).
pub async fn handle_onebot_event(state: &AppState, instance_id: Uuid, event: &serde_json::Value)
    -> serde_json::Value
{
    let mut inst: QqInstance = match get_typed(&*state.store, "qq_instances", instance_id).await {
        Some(i) => i,
        None => return serde_json::json!({"ok": false, "reason": "instance_not_found"}),
    };
    // action response (echo)
    if event.get("echo").is_some() && (event.get("status").is_some() || event.get("retcode").is_some()) {
        let echo = event["echo"].as_str().unwrap_or("");
        if echo.starts_with("dialog:"){state.chat.dialogs.ack(inst.id,echo,event);return serde_json::json!({"ok":true,"reason":"dialog_ack"})}
        if echo.starts_with("get_group_list") {
            if let Some(groups) = event["data"].as_array() {
                let parsed: Vec<(String, String)> = groups.iter().filter_map(|g| {
                    let id = g["group_id"].as_i64().map(|n| n.to_string())
                        .or_else(|| g["group_id"].as_str().map(|s| s.to_string()))?;
                    let name = g["group_name"].as_str().unwrap_or("").to_string();
                    Some((id, name))
                }).collect();
                upsert_groups(state, &inst, parsed).await;
            }
        } else if echo.starts_with("get_login_info") {
            if let Some(uid) = event["data"]["user_id"].as_i64() {
                inst.qq_uin = Some(uid.to_string());
                put_typed(&*state.store, "qq_instances", inst.id, inst.tenant_id, &inst).await;
            }
        } else if let Some(token) = echo.strip_prefix("get_guild_list:") {
            handle_guild_list_echo(state, &inst, token, event).await;
        } else if let Some(rest) = echo.strip_prefix("get_guild_channel_list:") {
            // echo = get_guild_channel_list:{token}:{guild_id}:{uuid}
            let mut parts = rest.splitn(3, ':');
            let token = parts.next().unwrap_or("auto").to_string();
            let guild_id = parts.next().unwrap_or("").to_string();
            handle_guild_channel_echo(state, &inst, &token, &guild_id, event).await;
        }
        // Wake any waiter (sync_group_list) only after the response has
        // been persisted above, so its follow-up read sees the new data.
        // No waiter registered for this echo -> no-op.
        if let Some(tx) = state.qq_pending.lock().unwrap().remove(echo) {
            let _ = tx.send(());
        }
        return serde_json::json!({"ok": true, "reason": "action_response"});
    }

    let post_type = event["post_type"].as_str().unwrap_or("");
    // simulated login event (mock driver)
    let is_login = event["meta_event_type"].as_str() == Some("login")
        || event["notice_type"].as_str() == Some("login")
        || event["login"].as_bool() == Some(true);
    if is_login && inst.driver == "mock" {
        return match mock_login(state, &mut inst).await {
            Ok(()) => serde_json::json!({"ok": true, "reason": "mock_login", "state": "online"}),
            Err(e) => serde_json::json!({"ok": false, "reason": e}),
        };
    }
    if post_type == "meta_event" {
        inst.last_heartbeat_ts = now_ts();
        inst.last_heartbeat_at = Some(now_rfc3339());
        // Reverse-WS connected + heartbeating == logged in and online.
        // (NapCat only opens the OneBot WS client after QQ login.)
        let was_online = inst.state == "online";
        if !was_online && inst.driver == "docker" {
            if inst.state == "provisioning" {
                let _ = set_state(state, &mut inst, "awaiting_qr").await;
            }
            if set_state(state, &mut inst, "online").await.is_ok() {
                inst.qr_payload = None;
                inst.last_error = None;
                put_typed(&*state.store, "qq_instances", inst.id, inst.tenant_id, &inst).await;
                touch_source(state, &inst, Some("online")).await;
                // Read-only sync only (allowed actions).
                let _ = dispatch_action(state, &inst, "get_login_info", None).await;
                let _ = dispatch_action(state, &inst, "get_group_list", None).await;
                let _ = dispatch_action(state, &inst, "get_guild_list", None).await;
                return serde_json::json!({"ok": true, "reason": "online"});
            }
        }
        if was_online { inst.last_error = None; }
        put_typed(&*state.store, "qq_instances", inst.id, inst.tenant_id, &inst).await;
        touch_source(state, &inst, if was_online { Some("online") } else { None }).await;
        return serde_json::json!({"ok": true, "reason": "heartbeat"});
    }
    if post_type != "message" {
        return serde_json::json!({"ok": true, "reason": "ignored"});
    }
    // Only the account-bound gateway can supply sender, peer and message IDs.
    if !is_guild_message(event) && matches!(event["message_type"].as_str(),Some("group"|"private")) {
        use crate::webchat::dialog::{accept,Incoming,Photo};
        let user=id_field(event,&["user_id"]).unwrap_or_default();
        let me=id_field(event,&["self_id"]).or_else(||inst.qq_uin.clone()).unwrap_or_default();
        if inst.qq_uin.as_ref().is_some_and(|account|account!=&me){return serde_json::json!({"ok":false,"reason":"account_changed"})}
        if !me.is_empty() && user==me{return serde_json::json!({"ok":true,"reason":"outgoing_dropped"})}
        let private=event["message_type"]=="private";
        let peer=if private{user.clone()}else{id_field(event,&["group_id"]).unwrap_or_default()};
        let parts=event["message"].as_array();
        let mut mentions=false;
        let mut reply=None;
        let mut photo=None;
        let mut text=String::new();
        if let Some(parts)=parts {
            for p in parts {
                let d=&p["data"];
                match p["type"].as_str(){
                    Some("text")=>text.push_str(d["text"].as_str().unwrap_or("")),
                    Some("at")=>mentions|=!me.is_empty() && id_field(d,&["qq"]).as_ref()==Some(&me),
                    Some("reply")=>reply=id_field(d,&["id"]),
                    Some("image") if photo.is_none()=>photo=Some(Photo::Qq(d["url"].as_str().unwrap_or_default().into())),
                    _=>{}
                }
            }
        }else{text=extract_text(event)}
        let msg=InboundMessage{tenant_id:inst.tenant_id,source_id:Some(inst.source_id),platform:"qq".into(),
          community_external_id:peer,community_name:String::new(),author_external_id:user,author_name:name_field(&event["sender"],&["card","nickname"]),
          text,occurred_at:event["time"].as_i64().unwrap_or_else(now_ts),external_msg_id:id_field(event,&["message_id"]).unwrap_or_default(),preauthorized:false};
        if accept(state,Incoming{msg,private,mentioned:mentions,reply,photo}).await{
            if let Some(mut src)=get_typed::<Source>(&*state.store,"sources",inst.source_id).await{
                src.last_heartbeat_at=Some(now_rfc3339());src.last_message_at=Some(now_rfc3339());
                put_typed(&*state.store,"sources",src.id,src.tenant_id,&src).await;
            }
            return serde_json::json!({"ok":true,"reason":"dialog"})
        }
    }
    // Unenrolled private chats remain excluded.
    let guild_ids = if is_guild_message(event) { guild_event_ids(event) } else { None };
    if guild_ids.is_none() && event["message_type"].as_str() != Some("group") {
        // private chat: dropped, counted, never stored
        inst.private_dropped += 1;
        put_typed(&*state.store, "qq_instances", inst.id, inst.tenant_id, &inst).await;
        state.pipeline.bump("qq_private_dropped");
        return serde_json::json!({"ok": true, "reason": "private_dropped"});
    }
    let (external_id, platform) = match &guild_ids {
        Some((gid, cid)) => (guild_external_id(gid, cid), "qq_guild"),
        None => (event["group_id"].as_i64().map(|n| n.to_string())
            .or_else(|| event["group_id"].as_str().map(|s| s.to_string()))
            .unwrap_or_default(), "qq"),
    };
    // whitelist gate: only explicitly enabled communities enter the pipeline
    let communities: Vec<Community> =
        list_typed(&*state.store, "communities", Some(inst.tenant_id)).await;
    let community = communities.iter()
        .find(|c| c.source_id == inst.source_id && c.external_id == external_id);
    let community = match community {
        Some(c) if c.enabled => c.clone(),
        _ => {
            inst.unlisted_dropped += 1;
            put_typed(&*state.store, "qq_instances", inst.id, inst.tenant_id, &inst).await;
            state.pipeline.bump("qq_unlisted_dropped");
            return serde_json::json!({"ok": true, "reason": "community_not_enabled"});
        }
    };
    // guild senders may only carry a tiny_id; group senders a user_id
    let author_id = id_field(event, &["user_id", "tiny_id", "sender_id"])
        .or_else(|| id_field(&event["sender"], &["user_id", "tiny_id"]))
        .unwrap_or_default();
    let author_name = event["sender"]["card"].as_str().filter(|s| !s.is_empty())
        .or_else(|| event["sender"]["nickname"].as_str()).unwrap_or("").to_string();
    let msg = InboundMessage {
        tenant_id: inst.tenant_id, source_id: Some(inst.source_id),
        platform: platform.into(),
        community_external_id: external_id, community_name: community.name.clone(),
        author_external_id: author_id, author_name,
        text: extract_text(event),
        occurred_at: event["time"].as_i64().unwrap_or_else(now_ts),
        external_msg_id: event["message_id"].as_i64().map(|n| n.to_string())
            .or_else(|| event["message_id"].as_str().map(|s| s.to_string())).unwrap_or_default(),
        preauthorized: false,
    };
    // heartbeat / last message on source
    if let Some(mut src) = get_typed::<Source>(&*state.store, "sources", inst.source_id).await {
        src.last_heartbeat_at = Some(now_rfc3339());
        src.last_message_at = Some(now_rfc3339());
        put_typed(&*state.store, "sources", src.id, src.tenant_id, &src).await;
    }
    let outcome = pipeline::ingest(state, msg).await;
    if outcome.accepted {
        let st = state.clone();
        tokio::spawn(async move { pipeline::process_pending(&st).await; });
    }
    serde_json::json!({"ok": true, "reason": outcome.reason, "job_id": outcome.job_id})
}

/// Dispatch an action to a connected instance. Only read-only actions exist
/// here; anything else is rejected + audited (no send path in this codebase
/// for QQ either).
pub async fn dispatch_action(state: &AppState, inst: &QqInstance, action: &str,
                             actor: Option<Uuid>)
    -> Result<serde_json::Value, (StatusCode, Json<serde_json::Value>)>
{
    // guild list syncs carry a token in the echo so the echo handler
    // can complete the right waiter; auto-syncs use token "auto".
    let echo = if action == "get_guild_list" {
        "get_guild_list:auto".to_string()
    } else {
        format!("{}:{}", action, Uuid::new_v4().simple())
    };
    dispatch_action_with_echo(state, inst, action, actor, &echo,
        serde_json::json!({})).await
}

/// dispatch_action with a caller-chosen echo, so the caller can register
/// a qq_pending waiter for that echo *before* the frame goes out.
async fn dispatch_action_with_echo(state: &AppState, inst: &QqInstance, action: &str,
                             actor: Option<Uuid>, echo: &str,
                             params: serde_json::Value)
    -> Result<serde_json::Value, (StatusCode, Json<serde_json::Value>)>
{
    if !ALLOWED_ACTIONS.contains(&action) {
        pipeline::audit(state, inst.tenant_id, actor, "qq.action_forbidden",
            serde_json::json!({"instance_id": inst.id, "action": action})).await;
        return Err(forbidden("ACTION_FORBIDDEN",
            "only get_login_info/get_group_list/get_guild_list/get_guild_channel_list are allowed; send actions are hard-rejected"));
    }
    let echo = echo.to_string();
    let frame = serde_json::json!({"action": action, "params": params, "echo": echo}).to_string();
    let sent = {
        let reg = state.qq_ws.lock().unwrap();
        reg.get(&inst.id).map(|(_, tx)| tx.send(frame).is_ok()).unwrap_or(false)
    };
    if sent {
        return Ok(serde_json::json!({"ok": true, "dispatched": true, "action": action, "echo": echo}));
    }
    // no live WS: mock result
    match action {
        "get_login_info" => Ok(serde_json::json!({"ok": true, "dispatched": false, "mock": true,
            "data": {"user_id": inst.qq_uin, "nickname": inst.name}})),
        "get_guild_list" => Ok(serde_json::json!({"ok": true, "dispatched": false,
            "mock": true, "data": MOCK_GUILD_CHANNELS.iter()
                .map(|(gid, gname, _, _)| serde_json::json!(
                    {"guild_id": gid, "guild_name": gname})).collect::<Vec<_>>() })),
        "get_guild_channel_list" => Ok(serde_json::json!({"ok": true,
            "dispatched": false, "mock": true, "data": []})),
        _ => {
            let communities: Vec<Community> =
                list_typed(&*state.store, "communities", Some(inst.tenant_id)).await;
            let groups: Vec<_> = communities.iter()
                .filter(|c| c.source_id == inst.source_id && c.kind == "group")
                .map(|c| serde_json::json!({"group_id": c.external_id, "group_name": c.name,
                    "enabled": c.enabled})).collect();
            Ok(serde_json::json!({"ok": true, "dispatched": false, "mock": true, "data": groups}))
        }
    }
}

/// Ask a live instance for its group list and wait (up to `timeout`) for
/// the echo response to land in the store, so a caller reading
/// communities right after sees newly joined groups in the same request
/// instead of only on the next one. Returns true iff the response
/// arrived in time. Send failure (no live WS / mock fallback) and
/// timeout both clean up the waiter registration and return false
/// without hanging; a late response still upserts via the echo handler,
/// it just finds no waiter.
/// Removes a qq_pending registration on drop, so a cancelled waiter
/// (client disconnect mid-wait) cannot leak its entry. Removal is a
/// no-op when the echo handler / timeout path already removed it.
struct PendingGuard { state: AppState, echo: String }
impl Drop for PendingGuard {
    fn drop(&mut self) {
        if let Ok(mut reg) = self.state.qq_pending.lock() {
            reg.remove(&self.echo);
        }
    }
}

pub async fn sync_group_list(state: &AppState, inst: &QqInstance, actor: Option<Uuid>,
                             timeout: std::time::Duration) -> bool {
    let echo = format!("get_group_list:{}", Uuid::new_v4().simple());
    let (tx, rx) = tokio::sync::oneshot::channel::<()>();
    // Register before dispatch: the response may come back immediately.
    state.qq_pending.lock().unwrap().insert(echo.clone(), tx);
    let _guard = PendingGuard { state: state.clone(), echo: echo.clone() };
    let dispatched = dispatch_action_with_echo(state, inst, "get_group_list", actor, &echo,
            serde_json::json!({}))
        .await
        .map(|v| v["dispatched"].as_bool().unwrap_or(false))
        .unwrap_or(false);
    if !dispatched {
        state.qq_pending.lock().unwrap().remove(&echo);
        return false;
    }
    match tokio::time::timeout(timeout, rx).await {
        Ok(Ok(())) => true,
        _ => {
            state.qq_pending.lock().unwrap().remove(&echo);
            false
        }
    }
}


/// Ask a live instance for its guild list (+ every guild's channels)
/// and wait up to `timeout` for the whole chain to land. Never fails
/// hard: NapCat builds without guild support complete with ok=false
/// and an explanatory note (group sync is unaffected).
pub async fn sync_guild_list(state: &AppState, inst: &QqInstance, actor: Option<Uuid>,
                             timeout: std::time::Duration) -> GuildSyncOutcome {
    let token = Uuid::new_v4().simple().to_string();
    let (tx, rx) = tokio::sync::oneshot::channel::<GuildSyncOutcome>();
    state.qq_guild_sync.lock().unwrap().insert(token.clone(), GuildSyncWaiter {
        remaining: None, guilds: 0, channels: 0, note: None, tx: Some(tx) });
    let echo = format!("get_guild_list:{token}");
    let dispatched = dispatch_action_with_echo(state, inst, "get_guild_list",
        actor, &echo, serde_json::json!({})).await
        .map(|v| v["dispatched"].as_bool().unwrap_or(false))
        .unwrap_or(false);
    if !dispatched {
        state.qq_guild_sync.lock().unwrap().remove(&token);
        return GuildSyncOutcome::failed(
            "实例未连接，QQ 频道未同步（群聊列表为上次同步结果）");
    }
    match tokio::time::timeout(timeout, rx).await {
        Ok(Ok(outcome)) => outcome,
        _ => {
            state.qq_guild_sync.lock().unwrap().remove(&token);
            GuildSyncOutcome::failed(
                "QQ 频道同步超时（NapCat 可能不支持频道接口），群聊同步不受影响")
        }
    }
}

/// Sync groups and guild channels concurrently (same timeout each).
pub async fn sync_communities(state: &AppState, inst: &QqInstance,
                              actor: Option<Uuid>, timeout: std::time::Duration)
    -> (bool, GuildSyncOutcome)
{
    tokio::join!(
        sync_group_list(state, inst, actor, timeout),
        sync_guild_list(state, inst, actor, timeout))
}

// ---------- reverse WS endpoint ----------
pub async fn ws_handler(
    State(state): State<AppState>,
    Query(params): Query<HashMap<String, String>>,
    headers: HeaderMap,
    ws: WebSocketUpgrade,
) -> impl IntoResponse {
    let token = params.get("token").cloned()
        .or_else(|| headers.get(axum::http::header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.strip_prefix("Bearer ").map(|s| s.to_string())))
        .unwrap_or_default();
    let hash = sha256_hex(token.as_bytes());
    let instances: Vec<QqInstance> = list_typed(&*state.store, "qq_instances", None).await;
    let inst = instances.into_iter()
        .find(|i| i.onebot_token_hash == hash && i.state != "archived");
    let inst = match inst {
        Some(i) => i,
        None => return (StatusCode::UNAUTHORIZED,
            Json(serde_json::json!({"error":{"code":"UNAUTHORIZED","message":"invalid onebot token"}})))
            .into_response(),
    };
    let instance_id = inst.id;
    ws.on_upgrade(move |socket| async move {
        let (mut sink, mut stream) = socket.split();
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<String>();
        // Generation guards cleanup: if NapCat reconnects (e.g. after a
        // server deploy) before the old socket's close is processed,
        // the old task must not evict the new connection's sender.
        static WS_GEN: std::sync::atomic::AtomicU64 =
            std::sync::atomic::AtomicU64::new(1);
        let gen = WS_GEN.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        state.qq_ws.lock().unwrap().insert(instance_id, (gen, tx));
        // NapCat only opens the reverse WS after QQ login, so a fresh
        // connection is itself proof of online: recover degraded/
        // offline (e.g. heartbeat went stale across a server restart)
        // immediately instead of waiting for the first heartbeat.
        mark_ws_connected(&state, instance_id).await;
        // Keepalive: ping every 30s and drop the socket after 100s with
        // no inbound frame (NapCat meta-heartbeats every 30s, pongs count
        // too). Without this a half-open socket (container network /
        // NAT silently dead after hours) stayed registered forever:
        // recovery saw "WS connected" and never acted while no message
        // or heartbeat ever arrived again. Closing here makes NapCat's
        // reconnectInterval=5s redial a fresh socket.
        let mut ping_tick = tokio::time::interval(
            std::time::Duration::from_secs(30));
        ping_tick.tick().await; // consume immediate first tick
        let mut last_inbound = std::time::Instant::now();
        loop {
            tokio::select! {
                frame = rx.recv() => {
                    match frame {
                        Some(f) => {
                            if sink.send(axum::extract::ws::Message::Text(f))
                                .await.is_err() { break; }
                        }
                        None => break,
                    }
                }
                _ = ping_tick.tick() => {
                    if last_inbound.elapsed()
                        > std::time::Duration::from_secs(100) {
                        eprintln!("qq ws idle timeout instance={} closing \
                                   for reconnect", instance_id);
                        break;
                    }
                    if sink.send(axum::extract::ws::Message::Ping(vec![]))
                        .await.is_err() { break; }
                }
                msg = stream.next() => {
                    match msg {
                        Some(Ok(axum::extract::ws::Message::Text(text))) => {
                            last_inbound = std::time::Instant::now();
                            if let Ok(event) = serde_json::from_str::<
                                serde_json::Value>(&text) {
                                handle_onebot_event(
                                    &state, instance_id, &event).await;
                            }
                        }
                        Some(Ok(axum::extract::ws::Message::Close(_))) => break,
                        Some(Ok(_)) => {
                            last_inbound = std::time::Instant::now();
                        }
                        _ => break,
                    }
                }
            }
        }
        {
            let mut reg = state.qq_ws.lock().unwrap();
            if reg.get(&instance_id).map(|(g, _)| *g) == Some(gen) {
                reg.remove(&instance_id);
            }
        }
    }).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn state_machine_rejects_illegal() {
        assert!(valid_transition("provisioning", "awaiting_qr"));
        assert!(valid_transition("awaiting_qr", "online"));
        assert!(valid_transition("online", "degraded"));
        // kicked-account rescan paths
        assert!(valid_transition("degraded", "provisioning"));
        assert!(valid_transition("degraded", "awaiting_qr"));
        assert!(!valid_transition("archived", "online"));
        assert!(!valid_transition("provisioning", "online"));
        assert!(!valid_transition("online", "awaiting_qr"));
    }
    #[test]
    fn onebot_config_reverse_ws_only() {
        let v: serde_json::Value = serde_json::from_str(
            &onebot11_config_json("ws://server:8080/onebot/v11/ws?token=t", "t")).unwrap();
        let clients = v["network"]["websocketClients"].as_array().unwrap();
        assert_eq!(clients.len(), 1);
        assert_eq!(clients[0]["enable"], true);
        assert_eq!(clients[0]["reportSelfMessage"], false);
        // no servers => no inbound action surface
        assert!(v["network"]["httpServers"].as_array().unwrap().is_empty());
        assert!(v["network"]["websocketServers"].as_array().unwrap().is_empty());
    }
    #[test]
    fn recovery_decision_matrix() {
        use RecoveryAction::*;
        // WS back -> recover degraded/offline, leave online alone
        assert_eq!(recovery_decision("degraded", true, 9999, Some(true), Some(true), None, RECOVER_COOLDOWN_SECS, 0), EnsureOnline);
        assert_eq!(recovery_decision("offline", true, 9999, Some(true), None, None, RECOVER_COOLDOWN_SECS, 0), EnsureOnline);
        assert_eq!(recovery_decision("online", true, 10, Some(true), Some(true), None, RECOVER_COOLDOWN_SECS, 0), Noop);
        // grace window right after server restart: NapCat reconnects itself
        assert_eq!(recovery_decision("online", false, 30, Some(true), Some(true), None, RECOVER_COOLDOWN_SECS, 0), Noop);
        // WS absent past grace, container running (logged in or not) -> restart
        assert_eq!(recovery_decision("degraded", false, 3600, Some(true), Some(true), None, RECOVER_COOLDOWN_SECS, 0), RestartContainer);
        assert_eq!(recovery_decision("degraded", false, 3600, Some(true), Some(false), None, RECOVER_COOLDOWN_SECS, 0), RestartContainer);
        assert_eq!(recovery_decision("online", false, 3600, Some(true), None, None, RECOVER_COOLDOWN_SECS, 0), RestartContainer);
        // container stopped / missing
        assert_eq!(recovery_decision("degraded", false, 3600, Some(false), None, None, RECOVER_COOLDOWN_SECS, 0), StartContainer);
        assert_eq!(recovery_decision("offline", false, 3600, None, None, None, RECOVER_COOLDOWN_SECS, 0), RecreateContainer);
        // cooldown bounds retries of a truly dead account
        assert_eq!(recovery_decision("degraded", false, 3600, Some(true), Some(false), Some(60), RECOVER_COOLDOWN_SECS, 1), Noop);
        assert_eq!(recovery_decision("degraded", false, 3600, Some(true), Some(true),
            Some(RECOVER_COOLDOWN_SECS + 1), RECOVER_COOLDOWN_SECS, 1), RestartContainer);
        // kicked / expired login: one restart tried, WebUI still not
        // logged in past the quick-login window -> surface QR, even
        // inside the restart cooldown; before the window, keep waiting
        assert_eq!(recovery_decision("degraded", false, 3600, Some(true), Some(false),
            Some(QUICK_LOGIN_WINDOW_SECS), RECOVER_COOLDOWN_SECS, 1), SurfaceQr);
        assert_eq!(recovery_decision("degraded", false, 3600, Some(true), Some(false),
            Some(QUICK_LOGIN_WINDOW_SECS - 1), RECOVER_COOLDOWN_SECS, 1), Noop);
        // first drop (no restart tried yet) still gets the quick-login try
        assert_eq!(recovery_decision("degraded", false, 3600, Some(true), Some(false),
            Some(3600), RECOVER_COOLDOWN_SECS, 0), RestartContainer);
        // exponential cooldown: later attempts wait longer, capped at 1h
        assert_eq!(recovery_cooldown_secs(1), 600);
        assert_eq!(recovery_cooldown_secs(2), 1200);
        assert_eq!(recovery_cooldown_secs(3), 2400);
        assert_eq!(recovery_cooldown_secs(9), RECOVER_COOLDOWN_MAX_SECS);
        assert_eq!(recovery_decision("degraded", false, 3600, Some(true), Some(true),
            Some(900), recovery_cooldown_secs(2), 2), Noop);
        // non-online-expected states are not recovery's business
        assert_eq!(recovery_decision("awaiting_qr", false, 3600, Some(true), Some(false), None, RECOVER_COOLDOWN_SECS, 0), Noop);
        assert_eq!(recovery_decision("archived", false, 3600, None, None, None, RECOVER_COOLDOWN_SECS, 0), Noop);
    }
    #[test]
    fn guild_parse_variants() {
        // go-cqhttp shapes
        let guilds = parse_guild_list(&serde_json::json!([
            {"guild_id": "90001", "guild_name": "跨境卖家频道", "guild_display_id": "123"},
            {"guildId": 90002, "name": "物流频道"},
            {"guild_name": "无ID跳过"},
        ]));
        assert_eq!(guilds, vec![("90001".into(), "跨境卖家频道".into()),
                                ("90002".into(), "物流频道".into())]);
        // NapCat v4.18.42 stub returns null data
        assert!(parse_guild_list(&serde_json::Value::Null).is_empty());
        let channels = parse_guild_channels(&serde_json::json!([
            {"owner_guild_id": "90001", "channel_id": "91001",
             "channel_type": 1, "channel_name": "求购专区"},
            {"channelId": 91002, "name": "公告"},
        ]), "90001", "跨境卖家频道");
        assert_eq!(channels, vec![
            ("guild:90001:91001".into(), "跨境卖家频道 / 求购专区".into()),
            ("guild:90001:91002".into(), "跨境卖家频道 / 公告".into())]);
        assert!(is_guild_external_id("guild:90001:91001"));
        assert!(!is_guild_external_id("10001"));
    }
    #[test]
    fn guild_message_detection() {
        assert!(is_guild_message(&serde_json::json!(
            {"message_type": "guild", "guild_id": "1", "channel_id": "2"})));
        assert!(is_guild_message(&serde_json::json!(
            {"message_type": "channel", "guildId": "1", "channelId": "2"})));
        // some implementations label guild messages "group"
        assert!(is_guild_message(&serde_json::json!(
            {"message_type": "group", "guild_id": "1", "channel_id": "2"})));
        assert!(!is_guild_message(&serde_json::json!(
            {"message_type": "private", "user_id": 42})));
        assert!(!is_guild_message(&serde_json::json!(
            {"message_type": "group", "group_id": 10001})));
        assert_eq!(guild_event_ids(&serde_json::json!(
            {"guild_id": 90001, "channel_id": 91001})),
            Some(("90001".into(), "91001".into())));
    }
    #[test]
    fn extract_qr_variants() {
        assert_eq!(extract_qr_payload(&serde_json::json!(
            {"code":0,"data":{"qrcode":"data:image/png;base64,AAA"}})).unwrap(),
            "data:image/png;base64,AAA");
        assert_eq!(extract_qr_payload(&serde_json::json!(
            {"data":{"url":"https://x/qrcode"}})).unwrap(), "https://x/qrcode");
        assert!(extract_qr_payload(&serde_json::json!({"data":{}})).is_none());
    }
    #[test]
    fn docker_args_hardened() {
        let inst = QqInstance { id: Uuid::new_v4(), tenant_id: Uuid::new_v4(),
            source_id: Uuid::new_v4(), name: "x".into(), state: "provisioning".into(),
            onebot_token_hash: "".into(), qq_uin: None, qr_payload: None,
            qr_expires_at: None, qr_expires_ts: 0, last_heartbeat_at: None,
            last_heartbeat_ts: 0, driver: "docker".into(), container_name: None,
            webui_token: "wtok".into(), last_error: None,
            private_dropped: 0, unlisted_dropped: 0, created_at: "".into() };
        let cfg = crate::config::Config::default();
        let args = docker_run_args(&cfg, &inst, "tok", None).join(" ");
        for needle in ["--network signal-inbox_default", "--memory 1g",
                       "ws://server:8080/onebot/v11/ws?token=tok",
                       "NAPCAT_REVERSE_WS_POST=", "WEBUI_TOKEN=wtok",
                       "/app/napcat/config", "/app/.config/QQ",
                       "mlikiowa/napcat-docker:v4.18.42"] {
            assert!(args.contains(needle), "missing {needle} in {args}");
        }
        assert!(!args.contains("ALL_PROXY"), "direct by default: {args}");
    }
    #[test]
    fn docker_args_carry_proxy_env() {
        let inst = QqInstance { id: Uuid::new_v4(), tenant_id: Uuid::new_v4(),
            source_id: Uuid::new_v4(), name: "x".into(), state: "provisioning".into(),
            onebot_token_hash: "".into(), qq_uin: None, qr_payload: None,
            qr_expires_at: None, qr_expires_ts: 0, last_heartbeat_at: None,
            last_heartbeat_ts: 0, driver: "docker".into(), container_name: None,
            webui_token: "wtok".into(), last_error: None,
            private_dropped: 0, unlisted_dropped: 0, created_at: "".into() };
        let cfg = crate::config::Config::default();
        let p = ProxyConfig { scheme: "socks5".into(), host: "proxy.example.com".into(),
            port: 1080, username: Some("u".into()), password: Some("p@ss".into()) };
        let args = docker_run_args(&cfg, &inst, "tok", Some(&p)).join(" ");
        for needle in [
            "ALL_PROXY=socks5://u:p%40ss@proxy.example.com:1080",
            "HTTP_PROXY=socks5://u:p%40ss@proxy.example.com:1080",
            "HTTPS_PROXY=socks5://u:p%40ss@proxy.example.com:1080",
            "all_proxy=socks5://", "http_proxy=socks5://", "https_proxy=socks5://",
            "NAPCAT_PROXY_ADDRESS=proxy.example.com", "NAPCAT_PROXY_PORT=1080",
            "NO_PROXY=localhost,127.0.0.1,server",
        ] {
            assert!(args.contains(needle), "missing {needle} in {args}");
        }
    }
    #[test]
    fn proxy_network_connect_only_for_service_name_host() {
        let inst = QqInstance { id: Uuid::new_v4(), tenant_id: Uuid::new_v4(),
            source_id: Uuid::new_v4(), name: "x".into(), state: "provisioning".into(),
            onebot_token_hash: "".into(), qq_uin: None, qr_payload: None,
            qr_expires_at: None, qr_expires_ts: 0, last_heartbeat_at: None,
            last_heartbeat_ts: 0, driver: "docker".into(), container_name: None,
            webui_token: "wtok".into(), last_error: None,
            private_dropped: 0, unlisted_dropped: 0, created_at: "".into() };
        let cfg = crate::config::Config::default();
        let named = ProxyConfig { scheme: "socks5".into(), host: "xray".into(),
            port: 1080, username: None, password: None };
        // service-name host on shared network => connect args
        let args = proxy_network_connect_args(&cfg, &inst, Some(&named)).unwrap();
        assert_eq!(args[..3], ["network", "connect", "my-shared-net"]);
        assert_eq!(args[3], container_name(&inst));
        // no proxy => no join
        assert!(proxy_network_connect_args(&cfg, &inst, None).is_none());
        // IP host needs no DNS => no join
        let ip = ProxyConfig { host: "10.0.0.8".into(), ..named.clone() };
        assert!(proxy_network_connect_args(&cfg, &inst, Some(&ip)).is_none());
        let ip6 = ProxyConfig { host: "::1".into(), ..named.clone() };
        assert!(proxy_network_connect_args(&cfg, &inst, Some(&ip6)).is_none());
        // disabled network => no join
        let mut off = cfg.clone();
        off.qq_proxy_network = None;
        assert!(proxy_network_connect_args(&off, &inst, Some(&named)).is_none());
        // same as primary network => already joined
        let mut same = cfg.clone();
        same.qq_proxy_network = Some(same.qq_docker_network.clone());
        assert!(proxy_network_connect_args(&same, &inst, Some(&named)).is_none());
    }
    #[test]
    fn napcat_config_merge_enables_o3hook_and_bypass() {
        // fresh file (does not exist yet)
        let v: serde_json::Value =
            serde_json::from_str(&merge_napcat_config(None)).unwrap();
        assert_eq!(v["o3HookMode"], 1);
        assert_eq!(v["packetBackend"], "auto");
        for k in BYPASS_KEYS {
            assert_eq!(v["bypass"][k], true, "bypass.{k}");
        }
        // existing file: unrelated + unknown fields preserved, our
        // keys forced on even if previously off
        let existing = r#"{"consoleLog":false,"fileLogLevel":"info",
            "packetServer":"example:1234","o3HookMode":0,
            "packetBackend":"disable","futureField":{"x":1},
            "bypass":{"hook":false,"futureBypass":true}}"#;
        let v: serde_json::Value =
            serde_json::from_str(&merge_napcat_config(Some(existing))).unwrap();
        assert_eq!(v["consoleLog"], false);
        assert_eq!(v["fileLogLevel"], "info");
        assert_eq!(v["packetServer"], "example:1234");
        assert_eq!(v["futureField"]["x"], 1);
        assert_eq!(v["bypass"]["futureBypass"], true);
        assert_eq!(v["o3HookMode"], 1);
        assert_eq!(v["packetBackend"], "auto");
        for k in BYPASS_KEYS {
            assert_eq!(v["bypass"][k], true, "bypass.{k}");
        }
        // unparseable / non-object input falls back to a clean object
        for bad in ["not json", "[1,2]", "\"str\"", ""] {
            let v: serde_json::Value =
                serde_json::from_str(&merge_napcat_config(Some(bad))).unwrap();
            assert_eq!(v["o3HookMode"], 1, "input {bad:?}");
            assert_eq!(v["bypass"]["js"], true, "input {bad:?}");
        }
        // idempotent
        let once = merge_napcat_config(Some(existing));
        assert_eq!(merge_napcat_config(Some(&once)), once);
    }
    #[test]
    fn napcat_config_both_files_consistent() {
        // global + per-uin files are merged independently (each keeps
        // its own unrelated fields) but the anti-detection values —
        // the part startup and WebUI must agree on — are identical.
        let global = merge_napcat_config(Some(
            r#"{"consoleLogLevel":"info"}"#));
        let per_uin = merge_napcat_config(Some(
            r#"{"consoleLogLevel":"debug","o3HookMode":0}"#));
        let g: serde_json::Value = serde_json::from_str(&global).unwrap();
        let p: serde_json::Value = serde_json::from_str(&per_uin).unwrap();
        for key in ["o3HookMode", "packetBackend", "bypass"] {
            assert_eq!(g[key], p[key], "{key} must agree across files");
        }
        assert_eq!(g["consoleLogLevel"], "info");
        assert_eq!(p["consoleLogLevel"], "debug");
        // filenames: global always, per-uin only for a numeric uin
        assert_eq!(napcat_config_filenames(None), ["napcat.json"]);
        assert_eq!(napcat_config_filenames(Some("10001")),
            ["napcat.json", "napcat_10001.json"]);
        assert_eq!(napcat_config_filenames(Some("../evil")),
            ["napcat.json"]);
        assert_eq!(napcat_config_filenames(Some("")), ["napcat.json"]);
    }

}
