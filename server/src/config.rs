use std::path::PathBuf;

#[derive(Clone)]
pub struct Config {
    pub port: u16,
    pub jwt_secret: String,
    pub demo_mode: bool,
    pub store_kind: String, // memory | postgres
    pub database_url: Option<String>,
    pub llm_base_url: Option<String>,
    pub llm_api_key: Option<String>,
    pub llm_model: String,
    pub erp_base_url: Option<String>,
    pub erp_shared_secret: Option<String>,
    /// Extra hostnames allowed for alert/webhook URLs (SSRF allowlist).
    /// In demo this may contain 127.0.0.1 / localhost for local mocks;
    /// plain http is only accepted for allowlisted hosts.
    pub alert_webhook_allowlist: Vec<String>,
    pub web_dist: Option<PathBuf>,
    pub napcat_image: String,
    /// auto | true | false
    pub docker_enabled: String,
    /// Docker network NapCat instances join to reach this server
    /// (QQ_DOCKER_NETWORK, default "signal-inbox_default", the compose
    /// default network; project name derives from the deploy directory).
    pub qq_docker_network: String,
    /// Hostname NapCat uses to reach this server on that network
    /// (QQ_SERVER_HOST, default compose service name "server").
    pub qq_server_host: String,
    /// External docker network hosting a shared proxy container (e.g.
    /// xray on "my-shared-net"). The server joins it in prod compose so
    /// proxy test / TG can resolve the proxy by container service name.
    /// PROXY_SHARED_NETWORK, default "my-shared-net"; "none"/"off"
    /// disables (compose must then drop the network too).
    pub proxy_shared_network: Option<String>,
    /// Network NapCat containers additionally join when their proxy host
    /// is a container service name. QQ_PROXY_NETWORK; defaults to
    /// proxy_shared_network; "none"/"off" disables the extra join.
    pub qq_proxy_network: Option<String>,
    pub health_check_secs: u64,
    /// Spawn background worker/reaper/health tasks (tests may disable and
    /// drive processing manually; default true).
    pub spawn_background: bool,
    /// Seed platform admin (both must be set; password only ever hashed).
    pub platform_admin_email: Option<String>,
    pub platform_admin_password: Option<String>,
    /// Telegram MTProto app credentials (my.telegram.org). Both must be
    /// set (and DEMO_MODE off, telegram-mtproto feature built) for real
    /// user-account login; otherwise TG login is mock (demo) or refused.
    pub tg_api_id: Option<i32>,
    pub tg_api_hash: Option<String>,
    /// Directory holding per-tenant/account grammers session files.
    pub tg_session_dir: PathBuf,
}

/// Manual Debug: secrets (jwt, api keys, tg_api_hash, passwords) are
/// redacted so a stray `{:?}` can never leak them into logs.
impl std::fmt::Debug for Config {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Config")
            .field("port", &self.port)
            .field("jwt_secret", &"<redacted>")
            .field("demo_mode", &self.demo_mode)
            .field("store_kind", &self.store_kind)
            .field("database_url", &self.database_url.as_ref().map(|_| "<redacted>"))
            .field("llm_base_url", &self.llm_base_url)
            .field("llm_api_key", &self.llm_api_key.as_ref().map(|_| "<redacted>"))
            .field("llm_model", &self.llm_model)
            .field("erp_base_url", &self.erp_base_url)
            .field("erp_shared_secret", &self.erp_shared_secret.as_ref().map(|_| "<redacted>"))
            .field("alert_webhook_allowlist", &self.alert_webhook_allowlist)
            .field("web_dist", &self.web_dist)
            .field("napcat_image", &self.napcat_image)
            .field("docker_enabled", &self.docker_enabled)
            .field("qq_docker_network", &self.qq_docker_network)
            .field("qq_server_host", &self.qq_server_host)
            .field("proxy_shared_network", &self.proxy_shared_network)
            .field("qq_proxy_network", &self.qq_proxy_network)
            .field("health_check_secs", &self.health_check_secs)
            .field("spawn_background", &self.spawn_background)
            .field("platform_admin_email", &self.platform_admin_email)
            .field("platform_admin_password",
                   &self.platform_admin_password.as_ref().map(|_| "<redacted>"))
            .field("tg_api_id", &self.tg_api_id)
            .field("tg_api_hash", &self.tg_api_hash.as_ref().map(|_| "<redacted>"))
            .field("tg_session_dir", &self.tg_session_dir)
            .finish()
    }
}

/// Network env value: "none"/"off" (any case) disables, else the name.
fn network_setting(v: &str) -> Option<String> {
    let v = v.trim();
    if v.eq_ignore_ascii_case("none") || v.eq_ignore_ascii_case("off") {
        None
    } else {
        Some(v.to_string())
    }
}

fn env(key: &str) -> Option<String> {
    std::env::var(key).ok().filter(|v| !v.trim().is_empty())
}

impl Default for Config {
    fn default() -> Self {
        Config {
            port: 8080,
            jwt_secret: "dev-only-change-me".into(),
            demo_mode: true,
            store_kind: "memory".into(),
            database_url: None,
            llm_base_url: None,
            llm_api_key: None,
            llm_model: "gpt-4o-mini".into(),
            erp_base_url: None,
            erp_shared_secret: None,
            alert_webhook_allowlist: vec![],
            web_dist: None,
            napcat_image: "mlikiowa/napcat-docker:v4.18.42".into(),
            docker_enabled: "auto".into(),
            qq_docker_network: "signal-inbox_default".into(),
            qq_server_host: "server".into(),
            proxy_shared_network: Some("my-shared-net".into()),
            qq_proxy_network: Some("my-shared-net".into()),
            health_check_secs: 60,
            spawn_background: true,
            platform_admin_email: None,
            platform_admin_password: None,
            tg_api_id: None,
            tg_api_hash: None,
            tg_session_dir: PathBuf::from("data/tg-sessions"),
        }
    }
}

impl Config {
    pub fn from_env() -> Self {
        let mut c = Config::default();
        if let Some(v) = env("PORT") { c.port = v.parse().unwrap_or(8080); }
        if let Some(v) = env("JWT_SECRET") { c.jwt_secret = v; }
        if let Some(v) = env("DEMO_MODE") { c.demo_mode = v != "false" && v != "0"; }
        if let Some(v) = env("STORE") { c.store_kind = v.to_lowercase(); }
        c.database_url = env("DATABASE_URL");
        c.llm_base_url = env("LLM_BASE_URL").map(|v| v.trim_end_matches('/').to_string());
        c.llm_api_key = env("LLM_API_KEY");
        if let Some(v) = env("LLM_MODEL") { c.llm_model = v; }
        c.erp_base_url = env("ERP_BASE_URL").map(|v| v.trim_end_matches('/').to_string());
        c.erp_shared_secret = env("ERP_SHARED_SECRET");
        if let Some(v) = env("ALERT_WEBHOOK_ALLOWLIST") {
            c.alert_webhook_allowlist = v.split(',').map(|s| s.trim().to_lowercase())
                .filter(|s| !s.is_empty()).collect();
        }
        if let Some(v) = env("NAPCAT_IMAGE") { c.napcat_image = v; }
        if let Some(v) = env("DOCKER_ENABLED") { c.docker_enabled = v.to_lowercase(); }
        if let Some(v) = env("QQ_DOCKER_NETWORK") { c.qq_docker_network = v; }
        if let Some(v) = env("QQ_SERVER_HOST") { c.qq_server_host = v; }
        if let Some(v) = env("PROXY_SHARED_NETWORK") {
            c.proxy_shared_network = network_setting(&v);
            // QQ follows the shared network unless explicitly overridden.
            c.qq_proxy_network = c.proxy_shared_network.clone();
        }
        if let Some(v) = env("QQ_PROXY_NETWORK") {
            c.qq_proxy_network = network_setting(&v);
        }
        c.platform_admin_email = env("PLATFORM_ADMIN_EMAIL").map(|v| v.trim().to_lowercase());
        c.platform_admin_password = env("PLATFORM_ADMIN_PASSWORD");
        c.tg_api_id = env("TG_API_ID").and_then(|v| v.trim().parse::<i32>().ok())
            .filter(|id| *id > 0);
        c.tg_api_hash = env("TG_API_HASH").map(|v| v.trim().to_string());
        if let Some(v) = env("TG_SESSION_DIR") { c.tg_session_dir = PathBuf::from(v); }
        if let Some(v) = env("HEALTH_CHECK_SECS") { c.health_check_secs = v.parse().unwrap_or(60).max(1); }
        c.web_dist = detect_web_dist(env("WEB_DIST"));
        c
    }
    pub fn tg_configured(&self) -> bool {
        self.tg_api_id.is_some() && self.tg_api_hash.is_some()
    }
    pub fn llm_configured(&self) -> bool {
        self.llm_base_url.is_some() && self.llm_api_key.is_some()
    }
}

/// WEB_DIST explicit, else probe common locations relative to CWD / exe.
pub fn detect_web_dist(explicit: Option<String>) -> Option<PathBuf> {
    if let Some(p) = explicit {
        let pb = PathBuf::from(p);
        if pb.join("index.html").exists() { return Some(pb); }
        return Some(pb); // honour explicit path even if not built yet
    }
    for cand in ["web/dist", "../web/dist", "../../web/dist"] {
        let pb = PathBuf::from(cand);
        if pb.join("index.html").exists() { return Some(pb); }
    }
    None
}
