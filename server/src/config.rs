use std::path::PathBuf;

#[derive(Clone, Debug)]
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
    pub health_check_secs: u64,
    /// Spawn background worker/reaper/health tasks (tests may disable and
    /// drive processing manually; default true).
    pub spawn_background: bool,
    /// Seed platform admin (both must be set; password only ever hashed).
    pub platform_admin_email: Option<String>,
    pub platform_admin_password: Option<String>,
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
            napcat_image: "mlikiowa/napcat-docker:latest".into(),
            docker_enabled: "auto".into(),
            health_check_secs: 60,
            spawn_background: true,
            platform_admin_email: None,
            platform_admin_password: None,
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
        c.platform_admin_email = env("PLATFORM_ADMIN_EMAIL").map(|v| v.trim().to_lowercase());
        c.platform_admin_password = env("PLATFORM_ADMIN_PASSWORD");
        if let Some(v) = env("HEALTH_CHECK_SECS") { c.health_check_secs = v.parse().unwrap_or(60).max(1); }
        c.web_dist = detect_web_dist(env("WEB_DIST"));
        c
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
