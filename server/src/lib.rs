pub mod audit;
pub mod auth;
pub mod config;
pub mod error;
pub mod integration;
pub mod models;
pub mod pipeline;
pub mod proxy;
pub mod qq;
pub mod realtime;
pub mod routes;
pub mod store;
pub mod telegram;
pub mod util;
pub mod webchat;

use axum::{routing::{delete, get, post, put}, Router};
use config::Config;
use pipeline::PipelineState;
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use store::Store;
use tower_http::cors::CorsLayer;
use uuid::Uuid;

#[derive(Clone)]
pub struct AppState {
    pub config: Arc<Config>,
    pub store: Arc<dyn Store>,
    pub pipeline: Arc<PipelineState>,
    pub http: reqwest::Client,
    /// live OneBot WS senders by instance id, with a connection
    /// generation so a stale socket's cleanup cannot evict the sender
    /// of a newer reconnected socket for the same instance
    pub qq_ws: Arc<Mutex<HashMap<Uuid, (u64, tokio::sync::mpsc::UnboundedSender<String>)>>>,
    /// last QQ auto-recovery attempt per instance: (ts, consecutive
    /// attempts without a WS reconnect) — exponential cooldown guard so
    /// a truly-offline account is not container-restarted in a loop
    pub qq_recover_attempts: Arc<Mutex<HashMap<Uuid, (i64, u32)>>>,
    /// tombstones of destroyed TG sessions: update loop / heartbeat /
    /// mark_online check this before writing, so a destroyed session
    /// can never be resurrected by an in-flight task after its rows
    /// are deleted
    pub tg_destroyed: Arc<Mutex<HashSet<Uuid>>>,
    /// waiters for OneBot action responses, keyed by echo: registered
    /// before dispatch so a fast echo response cannot race past the
    /// waiter (qq::sync_group_list). Notified by handle_onebot_event
    /// after the response has been persisted.
    pub qq_pending: Arc<Mutex<HashMap<String, tokio::sync::oneshot::Sender<()>>>>,
    /// in-flight QQ guild syncs keyed by sync token (qq::sync_guild_list):
    /// completed by the get_guild_list / get_guild_channel_list echo
    /// handlers once every channel list has landed (or failed).
    pub qq_guild_sync: Arc<Mutex<HashMap<String, qq::GuildSyncWaiter>>>,
    /// guild_id -> guild_name per QQ instance, remembered from the last
    /// get_guild_list response so channel rows can be named
    /// "频道名 / 子频道名" when the channel list arrives separately.
    pub qq_guild_names: Arc<Mutex<HashMap<(Uuid, String), String>>>,
    /// telegram session leases: session_id -> (owner, expires_ts)
    pub tg_leases: Arc<Mutex<HashMap<Uuid, (String, i64)>>>,
    /// in-flight real TG logins (client + login token, memory only;
    /// codes/2FA passwords are never stored here or anywhere)
    pub tg_pending: Arc<Mutex<HashMap<Uuid, telegram::PendingLogin>>>,
    /// session ids with a live update-loop task (duplicate-loop guard)
    pub tg_running: Arc<Mutex<HashSet<Uuid>>>,
    /// session ids asked to reconnect (proxy change): the update loop
    /// notices on its idle tick, drops the client and reconnects with
    /// the source's current proxy config.
    pub tg_restart: Arc<Mutex<HashSet<Uuid>>>,
    /// socket.io realtime push hub (tenant-room scoped)
    pub realtime: realtime::RealtimeHub,
    pub chat: Arc<webchat::Hub>,
    pub started_ts: i64,
}

impl AppState {
    pub fn new(config: Config, store: Arc<dyn Store>) -> Self {
        AppState {
            config: Arc::new(config),
            store,
            pipeline: Arc::new(PipelineState::default()),
            http: reqwest::Client::builder()
                .timeout(std::time::Duration::from_secs(10))
                .build().expect("http client"),
            qq_ws: Arc::new(Mutex::new(HashMap::new())),
            qq_recover_attempts: Arc::new(Mutex::new(HashMap::new())),
            tg_destroyed: Arc::new(Mutex::new(HashSet::new())),
            qq_pending: Arc::new(Mutex::new(HashMap::new())),
            qq_guild_sync: Arc::new(Mutex::new(HashMap::new())),
            qq_guild_names: Arc::new(Mutex::new(HashMap::new())),
            tg_leases: Arc::new(Mutex::new(HashMap::new())),
            tg_pending: Arc::new(Mutex::new(HashMap::new())),
            tg_running: Arc::new(Mutex::new(HashSet::new())),
            tg_restart: Arc::new(Mutex::new(HashSet::new())),
            realtime: realtime::RealtimeHub::default(),
            chat: Arc::new(webchat::Hub::default()),
            started_ts: util::now_ts(),
        }
    }
    pub fn memory(config: Config) -> Self {
        Self::new(config, Arc::new(store::MemoryStore::new()))
    }
}

pub fn build_app(state: AppState) -> Router {
    use integration as i;
    use routes as r;
    Router::new()
        .route("/healthz", get(i::healthz))
        .route("/onebot/v11/ws", get(qq::ws_handler))
        .route("/webhooks/discord", post(i::discord_webhook))
        // auth
        .route("/api/auth/register", post(r::register))
        .route("/api/auth/login", post(r::login))
        .route("/api/me", get(r::me))
        .route("/api/platform/tenants", get(r::platform_tenants))
        .route("/api/platform/health", get(r::platform_health))
        // entitlements / billing
        .route("/api/entitlements", get(r::get_entitlements))
        .route("/api/billing/plans", get(r::billing_plans))
        .route("/api/billing/checkout", post(r::billing_checkout))
        .route("/api/billing/orders", get(r::billing_orders))
        .route("/api/billing/orders/:id/confirm-stub", post(r::billing_confirm_stub))
        // sources / communities
        .route("/api/channels", get(r::list_channels))
        .route("/api/llm-settings", get(r::get_llm_settings).put(r::put_llm_settings))
        .route("/api/llm-settings/test", post(r::test_llm_settings))
        .route("/api/sources", get(r::list_sources).post(r::create_source))
        .route("/api/sources/:id", delete(r::delete_source))
        .route("/api/sources/:id/proxy", put(r::put_source_proxy))
        .route("/api/sources/:id/reconnect", post(r::reconnect_source))
        .route("/api/proxy/test", post(r::proxy_test))
        .route("/api/sources/:id/communities",
            get(r::list_communities).post(r::create_community))
        .route("/api/communities/:id", put(r::update_community))
        // QQ instances
        .route("/api/qq/instances", get(r::list_qq_instances).post(r::create_qq_instance))
        .route("/api/qq/instances/:id", get(r::get_qq_instance).delete(r::qq_delete))
        .route("/api/qq/instances/:id/login-qrcode", get(r::qq_login_qrcode))
        .route("/api/qq/instances/:id/groups", get(r::qq_groups).put(r::qq_update_groups))
        .route("/api/qq/instances/:id/restart", post(r::qq_restart))
        .route("/api/qq/instances/:id/purge", delete(r::qq_purge))
        .route("/api/qq/instances/:id/action", post(r::qq_action))
        .route("/api/qq/instances/:id/mock-login", post(r::qq_mock_login))
        .route("/api/qq/instances/:id/mock-event", post(r::qq_mock_event))
        // Telegram
        .route("/api/telegram/sessions", get(r::list_tg_sessions).post(r::create_tg_session))
        .route("/api/telegram/sessions/:id", delete(r::tg_delete))
        .route("/api/telegram/sessions/:id/verify", post(r::verify_tg_session))
        .route("/api/telegram/sessions/:id/reconnect", post(r::tg_reconnect))
        .route("/api/telegram/sessions/:id/chats", get(r::tg_chats).put(r::tg_update_chats))
        // Discord / Reddit / manual
        .route("/api/discord/connect", post(i::discord_connect))
        .route("/api/reddit/connect", post(i::reddit_connect))
        .route("/api/reddit/poll-now", post(i::reddit_poll_now))
        .route("/api/manual/submit", post(i::manual_submit))
        // keywords / offer
        .route("/api/keywords", get(r::list_keywords).post(r::create_keyword))
        .route("/api/keywords/:id", delete(r::delete_keyword))
        .route("/api/offer-profile", get(r::get_offer_profile).put(r::put_offer_profile))
        // leads
        .route("/api/leads", get(r::list_leads))
        .route("/api/leads/:id", get(r::get_lead))
        .route("/api/leads/:id/status", post(r::lead_status))
        .route("/api/leads/:id/feedback", post(r::lead_feedback))
        .route("/api/leads/:id/draft", post(r::lead_draft))
        .route("/api/leads/:id/assign", post(r::lead_assign))
        .route("/api/leads/:id/push-erp", post(r::lead_push_erp))
        .route("/api/leads/:id/suppress-author", post(r::lead_suppress_author))
        // alerts / suppressions / audit / health / roi / export
        .route("/api/alerts", get(r::list_alerts))
        .route("/api/alerts/test", post(r::alert_test))
        .route("/api/alerts/daily-digest", post(r::alert_daily_digest))
        .route("/api/alert-settings", get(r::get_alert_settings).put(r::put_alert_settings))
        .route("/api/suppressions", get(r::list_suppressions).post(r::create_suppression))
        .route("/api/suppressions/:id", delete(r::delete_suppression))
        .route("/api/audit-logs", get(audit::list))
        .route("/api/audit-logs/:id", get(audit::detail))
        .route("/api/audit-settings", get(audit::settings).put(audit::save))
        .route("/api/audit-cleanup", post(audit::manual))
        .route("/api/health/connections", get(r::health_connections))
        .route("/api/stats/roi", get(r::stats_roi))
        .route("/api/stats/weekly-report", get(r::stats_weekly_report))
        .route("/api/export", get(r::export_tenant))
        .route("/api/tenant/data", delete(r::delete_tenant_data))
        // open webhooks
        .route("/api/webhooks", get(r::list_webhooks).post(r::create_webhook))
        .route("/api/webhooks/deliveries", get(r::list_webhook_deliveries))
        .route("/api/webhooks/:id", delete(r::delete_webhook))
        // ERP integration
        .route("/api/integration/erp/tenants", post(i::erp_create_tenant))
        .route("/api/integration/erp/ticket", post(i::erp_ticket))
        .route("/api/integration/erp/ticket/exchange", post(i::erp_ticket_exchange))
        .route("/api/integration/erp/entitlements", post(i::erp_entitlements))
        // system
        .route("/api/system/status", get(i::system_status))
        .fallback(i::static_fallback)
        .layer(CorsLayer::permissive()) // demo; tighten origins in production
        // Visitors use a first-party iframe or native transport. Do not expose
        // chat REST responses to arbitrary browser origins via the demo CORS layer.
        .merge(webchat::router())
        .with_state(state.clone())
        // socket.io realtime layer (/socket.io, JWT handshake auth)
        .layer(realtime::layer(&state))
}

/// Background tasks: job worker, QR reaper, health check, hourly digest check.
pub fn spawn_background(state: AppState) {
    audit::start(state.clone());
    webchat::start(state.clone());
    pipeline::spawn_worker(state.clone());
    realtime::spawn_watcher(state.clone());
    // Startup reconcile: source.status mirrors instance truth after
    // service/host restart; QQ recovery patrol + TG restore below
    // bring instances themselves back.
    let st = state.clone();
    tokio::spawn(async move {
        let n = routes::reconcile_source_statuses(&st).await;
        if n > 0 { println!("reconciled {} source statuses on startup", n); }
        qq::recover_docker_instances(&st).await;
    });
    // Resume real Telegram sessions persisted on the data volume.
    let st = state.clone();
    tokio::spawn(async move { telegram::restore_sessions(&st).await; });
    // NapCat WebUI poller: real QR payload + login detection for
    // docker-driver QQ instances (no-op for mock/demo instances).
    let st = state.clone();
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(std::time::Duration::from_secs(10));
        loop { tick.tick().await; qq::poll_docker_instances(&st).await; qq::recover_docker_instances(&st).await; }
    });
    let health_secs = state.config.health_check_secs;
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(std::time::Duration::from_secs(health_secs));
        let mut last_digest_day = String::new();
        loop {
            tick.tick().await;
            qq::reap_expired_qr(&state).await;
            pipeline::health_check(&state).await;
            // daily digest skeleton: once a day at 09:00 UTC for all tenants
            let now = chrono::Utc::now();
            let today = now.format("%Y-%m-%d").to_string();
            if now.format("%H").to_string() == "09" && last_digest_day != today {
                last_digest_day = today;
                let tenants: Vec<models::Tenant> =
                    store::list_typed(&*state.store, "tenants", None).await;
                for t in tenants {
                    pipeline::daily_digest(&state, t.id).await;
                }
            }
        }
    });
}

pub async fn run() -> Result<(), Box<dyn std::error::Error>> {
    let config = Config::from_env();
    let store: Arc<dyn Store> = match config.store_kind.as_str() {
        "postgres" => {
            #[cfg(feature = "postgres")]
            {
                let url = config.database_url.clone()
                    .ok_or("STORE=postgres requires DATABASE_URL")?;
                Arc::new(store::PostgresStore::connect(&url).await?)
            }
            #[cfg(not(feature = "postgres"))]
            {
                return Err("STORE=postgres but binary built without --features postgres".into());
            }
        }
        _ => Arc::new(store::MemoryStore::new()),
    };
    let port = config.port;
    let state = AppState::new(config, store);
    if routes::seed_platform_admin(&state).await {
        println!("platform admin seeded from env");
    }
    if state.config.spawn_background {
        spawn_background(state.clone());
    }
    let app = build_app(state);
    let listener = tokio::net::TcpListener::bind(("0.0.0.0", port)).await?;
    println!("signal-inbox listening on http://0.0.0.0:{}", port);
    axum::serve(listener, app).await?;
    Ok(())
}
