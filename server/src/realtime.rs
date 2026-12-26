//! Realtime push to the web UI over socket.io (socketioxide tower layer
//! on the same axum app, path `/socket.io`).
//!
//! Contract:
//! - Handshake auth: client sends `auth: { token: <JWT> }`; a connect
//!   middleware verifies it with the same secret as REST. Invalid or
//!   missing token -> `connect_error`, socket never joins a room.
//! - Tenant isolation: each socket joins exactly one room,
//!   `tenant:{tid}` taken from the JWT claims (never from client input).
//!   Every emit is addressed to one tenant room only.
//! - REST stays the source of truth for initial load and mutations;
//!   socket events carry full view objects so the UI can merge
//!   incrementally without refetching:
//!     `ready`            {tenant_id}                 (on connect)
//!     `channel.updated`  {channel}                   (unchanged site logo omitted)
//!     `channel.removed`  {channel_id}
//!     `qq.instance`      {instance}                  (QR/state changes)
//!     `lead.created`     {lead}
//!     `lead.updated`     {lead}
//!     `notify`           {msg, kind}                 (toast)
//!     `system.status`    {..}                        (sidebar badges)
//! - Channel/QQ-instance changes are detected by a lightweight diff
//!   watcher (spawn_watcher) so every state transition — REST mutation,
//!   NapCat poller, recovery patrol, TG update loop, health check —
//!   reaches the UI through one path instead of dozens of call sites.
//!   Lead creation/updates and notifications are emitted explicitly at
//!   their source for immediacy.

use crate::models::{Lead, QqInstance, Tenant};
use crate::store::list_typed;
use crate::{auth, pipeline, qq, routes, AppState};
use serde::Deserialize;
use serde_json::{json, Value};
use socketioxide::extract::{Data, SocketRef};
use socketioxide::handler::ConnectHandler;
use socketioxide::layer::SocketIoLayer;
use socketioxide::SocketIo;
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{Arc, Mutex};
use uuid::Uuid;

pub fn tenant_room(tid: Uuid) -> String { format!("tenant:{tid}") }

#[derive(Clone, Default)]
pub struct RealtimeHub {
    io: Arc<Mutex<Option<SocketIo>>>,
    /// Recent emits (tenant, event, payload), capped. Lets tests assert
    /// tenant isolation / event contents without a live socket client,
    /// and gives a small debugging trail. Never contains secrets:
    /// payloads are the same views REST returns.
    recent: Arc<Mutex<VecDeque<(Uuid, String, Value)>>>,
}

impl RealtimeHub {
    fn set_io(&self, io: SocketIo) { *self.io.lock().unwrap() = Some(io); }

    /// Emit one event to one tenant room. Non-blocking: the actual
    /// socket.io broadcast runs on a spawned task so pipeline/REST
    /// paths never wait on slow clients.
    pub fn emit(&self, tid: Uuid, event: &str, payload: Value) {
        {
            let mut recent = self.recent.lock().unwrap();
            recent.push_back((tid, event.to_string(), payload.clone()));
            while recent.len() > 200 { recent.pop_front(); }
        }
        let io = self.io.lock().unwrap().clone();
        if let Some(io) = io {
            if tokio::runtime::Handle::try_current().is_ok() {
                let room = tenant_room(tid);
                let event = event.to_string();
                tokio::spawn(async move {
                    io.to(room).emit(event.as_str(), &payload).await.ok();
                });
            }
        }
    }

    pub fn notify(&self, tid: Uuid, msg: impl Into<String>, kind: &str) {
        self.emit(tid, "notify", json!({ "msg": msg.into(), "kind": kind }));
    }

    pub fn recent(&self) -> Vec<(Uuid, String, Value)> {
        self.recent.lock().unwrap().iter().cloned().collect()
    }
    pub fn clear_recent(&self) { self.recent.lock().unwrap().clear(); }
}

/// Convenience: push a full lead view.
pub fn emit_lead(state: &AppState, event: &str, lead: &Lead) {
    state.realtime.emit(lead.tenant_id, event,
        json!({ "lead": pipeline::lead_view(lead) }));
}

#[derive(Debug, Deserialize)]
struct AuthPayload { token: Option<String> }

/// Build the socket.io tower layer and register the default namespace
/// with JWT handshake auth + tenant room join.
pub fn layer(state: &AppState) -> SocketIoLayer {
    let (layer, io) = SocketIo::builder()
        .req_path("/socket.io")
        .ping_interval(std::time::Duration::from_secs(20))
        .ping_timeout(std::time::Duration::from_secs(20))
        .build_layer();

    let secret = state.config.jwt_secret.clone();
    let handler = {
        let secret = secret.clone();
        async move |s: SocketRef, Data(auth): Data<AuthPayload>| {
            // Middleware already verified; re-derive claims for the room.
            if let Some(claims) = auth.token.as_deref()
                .and_then(|t| auth::verify_token(&secret, t))
            {
                s.join(tenant_room(claims.tid));
                s.emit("ready", &json!({ "tenant_id": claims.tid })).ok();
            }
        }
    };
    let auth_mw = {
        let secret = secret.clone();
        async move |Data(auth): Data<AuthPayload>| -> Result<(), String> {
            match auth.token.as_deref()
                .and_then(|t| auth::verify_token(&secret, t))
            {
                Some(_) => Ok(()),
                None => Err("UNAUTHORIZED".to_string()),
            }
        }
    };
    io.ns("/", handler.with(auth_mw));
    state.realtime.set_io(io);
    layer
}

/// Signature of a channel card for diffing: everything the UI renders
/// except the heartbeat timestamp (which changes constantly; the UI
/// renders it as relative time and re-renders locally). A heartbeat
/// that goes stale still surfaces via status/raw_state transitions
/// from the health check.
#[derive(PartialEq, Debug)]
struct ChannelSig {
    fields: String,
    logo: Option<String>,
}
fn channel_sig(c: &Value) -> ChannelSig {
    let mut c = c.clone();
    let fields = c.as_object_mut().expect("channel card");
    fields.remove("last_heartbeat_at");
    // Avoid caching and rebroadcasting large Base64 strings on each counter update.
    let logo = fields.remove("logo").and_then(|v| {
        v.as_str().map(|src| crate::util::sha256_hex(src.as_bytes()))
    });
    ChannelSig { fields: c.to_string(), logo }
}

fn qq_sig(i: &QqInstance) -> String {
    format!("{}|{:?}|{:?}|{:?}|{:?}", i.state, i.qr_payload, i.qq_uin,
        i.last_error, i.qr_expires_at)
}

/// Diff watcher: every tick, rebuild each tenant's channel cards and
/// QQ instance views, emit only what changed. First tick primes the
/// cache silently (clients REST-load initial state themselves).
pub fn spawn_watcher(state: AppState) {
    tokio::spawn(async move {
        let mut chan_cache: HashMap<Uuid, HashMap<String, ChannelSig>> = HashMap::new();
        let mut qq_cache: HashMap<Uuid, HashMap<Uuid, String>> = HashMap::new();
        let mut primed = false;
        let mut tick = tokio::time::interval(std::time::Duration::from_secs(3));
        loop {
            tick.tick().await;
            let tenants: Vec<Tenant> = list_typed(&*state.store, "tenants", None).await;
            for t in &tenants {
                let channels = routes::build_channels(&state, t.id).await;
                let mut next = HashMap::new();
                for mut c in channels {
                    let id = c["channel_id"].as_str().unwrap_or_default().to_string();
                    let sig = channel_sig(&c);
                    let previous = chan_cache.get(&t.id).and_then(|m| m.get(&id));
                    if primed && previous != Some(&sig) {
                        if previous.is_some_and(|old| old.logo == sig.logo) {
                            c.as_object_mut().unwrap().remove("logo");
                        }
                        state.realtime.emit(t.id, "channel.updated",
                            json!({ "channel": c }));
                    }
                    next.insert(id, sig);
                }
                if primed {
                    if let Some(old) = chan_cache.get(&t.id) {
                        for id in old.keys() {
                            if !next.contains_key(id) {
                                state.realtime.emit(t.id, "channel.removed",
                                    json!({ "channel_id": id }));
                            }
                        }
                    }
                }
                chan_cache.insert(t.id, next);

                let instances: Vec<QqInstance> =
                    list_typed(&*state.store, "qq_instances", Some(t.id)).await;
                let mut qnext: HashMap<Uuid, String> = HashMap::new();
                for i in &instances {
                    let sig = qq_sig(i);
                    if primed && qq_cache.get(&t.id)
                        .and_then(|m| m.get(&i.id)) != Some(&sig)
                    {
                        state.realtime.emit(t.id, "qq.instance",
                            json!({ "instance": qq::instance_view(i) }));
                    }
                    qnext.insert(i.id, sig);
                }
                qq_cache.insert(t.id, qnext);
            }
            // Drop cache for deleted tenants so it cannot grow forever.
            let live: HashSet<Uuid> = tenants.iter().map(|t| t.id).collect();
            chan_cache.retain(|k, _| live.contains(k));
            qq_cache.retain(|k, _| live.contains(k));
            primed = true;
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tenant_room_is_scoped() {
        let (a, b) = (Uuid::new_v4(), Uuid::new_v4());
        assert_ne!(tenant_room(a), tenant_room(b));
        assert!(tenant_room(a).starts_with("tenant:"));
    }

    #[test]
    fn emit_records_per_tenant_only() {
        let hub = RealtimeHub::default();
        let (a, b) = (Uuid::new_v4(), Uuid::new_v4());
        hub.emit(a, "lead.created", json!({"lead": {"id": 1}}));
        hub.notify(b, "hello", "info");
        let recent = hub.recent();
        assert_eq!(recent.len(), 2);
        assert_eq!(recent[0].0, a);
        assert_eq!(recent[1].0, b);
        // tenant A's events are never recorded under tenant B
        assert!(recent.iter().filter(|(t, _, _)| *t == a)
            .all(|(_, e, _)| e == "lead.created"));
    }

    #[test]
    fn channel_sig_detects_logo_change_without_caching_image_data() {
        let mut card = json!({"channel_id": "1", "logo":"data:image/png;base64,aaaa"});
        let sig = channel_sig(&card);
        assert!(!sig.fields.contains("base64"));
        card["logo"] = json!("data:image/png;base64,bbbb");
        assert_ne!(sig, channel_sig(&card));
        card["logo"] = json!("");
        assert_ne!(sig, channel_sig(&card));
    }

    #[test]
    fn channel_sig_ignores_heartbeat_only() {
        let a = json!({"channel_id": "1", "status": "online",
            "last_heartbeat_at": "2026-12-12T01:54:11Z"});
        let b = json!({"channel_id": "1", "status": "online",
            "last_heartbeat_at": "2026-12-12T01:55:11Z"});
        let c = json!({"channel_id": "1", "status": "degraded",
            "last_heartbeat_at": "2026-12-12T01:54:11Z"});
        assert_eq!(channel_sig(&a), channel_sig(&b));
        assert_ne!(channel_sig(&a), channel_sig(&c));
    }
}
