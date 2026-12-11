use serde::{Deserialize, Serialize};
use uuid::Uuid;

pub fn new_id() -> Uuid { Uuid::new_v4() }

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Tenant {
    pub id: Uuid,
    pub name: String,
    pub plan: String,
    pub created_at: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct User {
    pub id: Uuid,
    pub tenant_id: Uuid,
    pub email: String,
    #[serde(default)]
    pub password_hash: String,
    pub role: String, // owner | admin | member | platform_admin
    pub created_at: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Membership {
    pub id: Uuid,
    pub tenant_id: Uuid,
    pub user_id: Uuid,
    pub role: String,
    pub created_at: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TenantLink {
    pub id: Uuid,
    pub tenant_id: Uuid,
    pub erp_tenant_id: String,
    pub created_at: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Entitlements {
    pub id: Uuid, // == tenant_id
    pub tenant_id: Uuid,
    pub plan: String,
    pub max_qq_accounts: i64,
    pub max_tg_accounts: i64,
    pub max_communities: i64,
    pub max_seats: i64,
    pub llm_daily_limit: i64,
    pub retention_days: i64,
    #[serde(default)]
    pub llm_used_today: i64,
    #[serde(default)]
    pub llm_usage_date: String,
    pub status: String, // active | past_due | cancelled
    pub current_period_end: Option<String>,
}

/// plan -> (qq, tg, communities, seats, llm_daily, retention_days, price_cny)
pub fn plan_spec(plan: &str) -> (i64, i64, i64, i64, i64, i64, i64) {
    match plan {
        "basic" => (1, 1, 20, 2, 1000, 90, 299),
        "pro" => (3, 3, 50, 5, 5000, 365, 599),
        "erp_addon" => (1, 1, 20, 2, 1000, 90, 199),
        _ => (1, 1, 20, 2, 200, 30, 0), // trial
    }
}
impl Entitlements {
    pub fn for_plan(tenant_id: Uuid, plan: &str) -> Self {
        let (qq, tg, comm, seats, llm, retention, _) = plan_spec(plan);
        Entitlements {
            id: tenant_id, tenant_id, plan: plan.into(),
            max_qq_accounts: qq, max_tg_accounts: tg, max_communities: comm,
            max_seats: seats, llm_daily_limit: llm, retention_days: retention,
            llm_used_today: 0, llm_usage_date: crate::util::today(),
            status: "active".into(), current_period_end: None,
        }
    }
    pub fn apply_plan(&mut self, plan: &str) {
        let keep_used = self.llm_used_today;
        let keep_date = self.llm_usage_date.clone();
        *self = Entitlements::for_plan(self.tenant_id, plan);
        self.llm_used_today = keep_used;
        self.llm_usage_date = keep_date;
        self.status = "active".into();
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Source {
    pub id: Uuid,
    pub tenant_id: Uuid,
    pub kind: String, // qq|telegram|discord|reddit|manual
    pub tier: i64,    // 1 official, 2 user-account (risk ack required)
    pub name: String,
    pub status: String, // pending|online|degraded|offline|error
    pub authorized_by: Option<Uuid>,
    pub authorized_at: Option<String>,
    pub risk_ack_version: Option<String>,
    pub last_heartbeat_at: Option<String>,
    #[serde(default)]
    pub last_message_at: Option<String>,
    #[serde(default)]
    pub error_code: Option<String>,
    #[serde(default)]
    pub config: serde_json::Value,
    pub created_at: String,
}
pub fn tier_of(kind: &str) -> i64 {
    match kind { "qq" | "telegram" => 2, _ => 1 }
}

fn default_community_kind() -> String { "group".into() }

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Community {
    pub id: Uuid,
    pub tenant_id: Uuid,
    pub source_id: Uuid,
    pub platform: String,
    pub external_id: String,
    pub name: String,
    pub enabled: bool,
    /// group | guild_channel (QQ频道子频道) | channel; rows written
    /// before this field existed deserialize as "group".
    #[serde(default = "default_community_kind")]
    pub kind: String,
    pub created_at: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct KeywordPack {
    pub id: Uuid,
    pub tenant_id: Uuid,
    pub name: String,
    pub created_at: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Keyword {
    pub id: Uuid,
    pub tenant_id: Uuid,
    pub pack_id: Uuid,
    pub term: String,
    pub kind: String, // include|intent|exclude
    pub weight: f64,
    pub enabled: bool,
    pub created_at: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct OfferProfile {
    pub id: Uuid, // == tenant_id
    pub tenant_id: Uuid,
    pub content: String,
    pub hook: String,
    pub forbidden_words: Vec<String>,
    pub updated_at: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MessageSeen {
    pub id: Uuid,
    pub tenant_id: Uuid,
    pub message_hash: String,
    pub platform: String,
    pub community_external_id: String,
    pub created_at: String,
    #[serde(default)]
    pub created_ts: i64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Lead {
    pub id: Uuid,
    pub tenant_id: Uuid,
    pub source_id: Option<Uuid>,
    pub platform: String,
    pub community_external_id: String,
    pub community_name: String,
    pub author_external_id: String,
    pub author_name: String,
    pub text: String,
    pub context_before: Vec<String>,
    pub score: i64,
    pub intent_type: String,
    pub category: String,
    pub urgency: String, // low|medium|high
    pub budget_signal: String,
    pub reason: String,
    pub reply_angle: String,
    pub status: String,
    pub assignee_id: Option<Uuid>,
    pub feedback: Option<String>,
    pub created_at: String,
    #[serde(default)]
    pub created_ts: i64,
    pub first_replied_at: Option<String>,
    pub deal_amount_cny: Option<f64>,
    pub erp_pushed: bool,
    #[serde(default)]
    pub erp_ref: Option<String>,
    pub scoring_degraded: bool,
    #[serde(default)]
    pub message_hash: String,
    #[serde(default)]
    pub occurred_at: i64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct LeadEvent {
    pub id: Uuid,
    pub tenant_id: Uuid,
    pub lead_id: Uuid,
    pub event_type: String,
    pub from_status: Option<String>,
    pub to_status: Option<String>,
    pub actor_id: Option<Uuid>,
    pub note: Option<String>,
    pub created_at: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct LeadFeedback {
    pub id: Uuid,
    pub tenant_id: Uuid,
    pub lead_id: Uuid,
    pub feedback: String,
    pub actor_id: Option<Uuid>,
    pub created_at: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Job {
    pub id: Uuid,
    pub tenant_id: Uuid,
    pub kind: String, // score_message
    pub status: String, // pending|running|done|dead
    pub attempts: i64,
    pub payload: serde_json::Value, // inbound message snapshot
    #[serde(default)]
    pub result: Option<serde_json::Value>,
    #[serde(default)]
    pub last_error: Option<String>,
    pub created_at: String,
    #[serde(default)]
    pub created_ts: i64,
    #[serde(default)]
    pub updated_ts: i64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Alert {
    pub id: Uuid,
    pub tenant_id: Uuid,
    pub lead_id: Option<Uuid>,
    pub kind: String, // high_score|daily_digest|health|test
    pub title: String,
    pub body: String,
    pub community_external_id: String,
    pub author_external_id: String,
    pub channels: Vec<String>,
    pub delivered: Vec<String>,
    pub merged_count: i64,
    pub created_at: String,
    #[serde(default)]
    pub created_ts: i64,
}

fn default_threshold() -> i64 { 70 }
fn default_cooldown() -> i64 { 30 }
fn default_true() -> bool { true }
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AlertSettings {
    pub id: Uuid, // == tenant_id
    pub tenant_id: Uuid,
    pub wecom_webhook_url: Option<String>,
    pub email: Option<String>,
    pub web_push_enabled: bool,
    #[serde(default = "default_threshold")]
    pub high_score_threshold: i64,
    #[serde(default = "default_cooldown")]
    pub cooldown_minutes: i64,
    #[serde(default = "default_true")]
    pub alert_on_health: bool,
    pub updated_at: String,
}

/// Tenant LLM config (OpenAI-compatible). api_key stored AES-GCM
/// encrypted (same mechanism as proxy passwords), never returned.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct LlmSettings {
    pub id: Uuid, // == tenant_id
    pub tenant_id: Uuid,
    pub base_url: String,
    #[serde(default)]
    pub api_key_enc: String,
    pub model: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
    pub updated_at: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Suppression {
    pub id: Uuid,
    pub tenant_id: Uuid,
    pub platform: String,
    pub external_id: String,
    pub kind: String, // author|community
    pub note: Option<String>,
    pub created_at: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AuditLog {
    pub id: Uuid,
    pub tenant_id: Uuid,
    pub actor_id: Option<Uuid>,
    pub action: String,
    pub detail: serde_json::Value,
    pub created_at: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct QqInstance {
    pub id: Uuid,
    pub tenant_id: Uuid,
    pub source_id: Uuid,
    pub name: String,
    pub state: String, // provisioning|awaiting_qr|qr_scanned|needs_verify|online|degraded|offline|archived
    #[serde(default)]
    pub onebot_token_hash: String,
    pub qq_uin: Option<String>,
    pub qr_payload: Option<String>,
    pub qr_expires_at: Option<String>,
    #[serde(default)]
    pub qr_expires_ts: i64,
    pub last_heartbeat_at: Option<String>,
    #[serde(default)]
    pub last_heartbeat_ts: i64,
    pub driver: String, // mock|docker
    pub container_name: Option<String>,
    /// Per-instance NapCat WebUI token (server-side only; stripped from
    /// API views). Used to poll QR/login status on the internal network.
    #[serde(default)]
    pub webui_token: String,
    /// Last provisioning/runtime error, surfaced instead of silently
    /// falling back to mock outside DEMO_MODE.
    #[serde(default)]
    pub last_error: Option<String>,
    #[serde(default)]
    pub private_dropped: i64,
    #[serde(default)]
    pub unlisted_dropped: i64,
    pub created_at: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct InstanceEvent {
    pub id: Uuid,
    pub tenant_id: Uuid,
    pub instance_id: Uuid,
    pub event: String,
    pub detail: serde_json::Value,
    pub created_at: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TgSession {
    pub id: Uuid,
    pub tenant_id: Uuid,
    pub source_id: Uuid,
    pub phone_masked: String,
    #[serde(default)]
    pub phone_hash: String,
    pub state: String, // awaiting_code|needs_password|online|degraded|offline|destroyed
    pub flood_wait_until: Option<String>,
    #[serde(default)]
    pub flood_wait_ts: i64,
    #[serde(default)]
    pub verify_attempts: i64,
    /// 2FA password hint from Telegram (account.getPassword), shown
    /// while awaiting_password so the user can tell WHICH password is
    /// being asked for. Not a secret; cleared once online.
    #[serde(default)]
    pub password_hint: Option<String>,
    pub last_heartbeat_at: Option<String>,
    #[serde(default)]
    pub last_heartbeat_ts: i64,
    pub driver: String, // mock|grammers
    pub created_at: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Webhook {
    pub id: Uuid,
    pub tenant_id: Uuid,
    pub url: String,
    #[serde(default)]
    pub secret: String,
    pub events: Vec<String>,
    pub enabled: bool,
    pub created_at: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct WebhookDelivery {
    pub id: Uuid,
    pub tenant_id: Uuid,
    pub webhook_id: Uuid,
    pub event: String,
    pub status: String, // pending|delivered|failed
    pub attempts: i64,
    pub last_error: Option<String>,
    pub idempotency_key: String,
    pub created_at: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BillingOrder {
    pub id: Uuid,
    pub tenant_id: Uuid,
    pub plan: String,
    pub amount_cny: i64,
    pub status: String, // pending|paid|cancelled
    pub stub: bool,
    pub created_at: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ErpTicket {
    pub id: Uuid,
    pub tenant_id: Uuid,
    pub user_id: Uuid,
    #[serde(default)]
    pub ticket_hash: String,
    pub expires_ts: i64,
    pub used: bool,
    pub created_at: String,
}

/// Unified inbound message fed into the pipeline by every gateway.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct InboundMessage {
    pub tenant_id: Uuid,
    pub source_id: Option<Uuid>,
    pub platform: String,
    pub community_external_id: String,
    #[serde(default)]
    pub community_name: String,
    pub author_external_id: String,
    pub author_name: String,
    pub text: String,
    pub occurred_at: i64,
    #[serde(default)]
    pub external_msg_id: String,
    /// manual / reddit poll submissions are explicitly authorized by the
    /// tenant, so they skip the community-whitelist gate (gateways enforce
    /// the whitelist before calling ingest for qq/telegram).
    #[serde(default)]
    pub preauthorized: bool,
}
