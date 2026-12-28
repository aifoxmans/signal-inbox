-- Signal Inbox 001_init.sql
-- Core schema. Each table carries typed domain columns (for indexing /
-- reporting) plus a `payload jsonb` holding the full serialized record the
-- Rust Store trait reads/writes (sqlx runtime queries). Typed columns are
-- nullable mirrors; a future migration can backfill + promote them and drop
-- payload table-by-table without changing the API.
--
-- Row-Level Security:
--   * Every tenant-scoped table has RLS ENABLED + a policy
--     tenant_id = current_setting('app.current_tenant_id')::uuid.
--   * The application MUST connect as a NON-superuser, NON-BYPASSRLS role
--     (superusers bypass RLS silently).
--   * Per request/transaction the app must run:
--       SELECT set_config('app.current_tenant_id', '<tenant uuid>', true);
--     (SET LOCAL semantics: third arg true = transaction-scoped) before any
--     tenant query, inside the same transaction as the queries. Connection
--     pools must never leak the setting across requests -- use transaction
--     scope only, never session-level SET.
--   * The Rust PostgresStore also filters by tenant_id explicitly in every
--     query (defence in depth); RLS is the backstop if a filter is missed.
--   * Cross-tenant internal lookups (login by email, onebot token, ERP link)
--     need a separate restricted role/policy or SECURITY DEFINER functions;
--     do not widen the tenant policy for them.

CREATE EXTENSION IF NOT EXISTS pgcrypto;

CREATE TABLE IF NOT EXISTS tenants (
    id uuid PRIMARY KEY,
    tenant_id uuid NOT NULL,
    name text,
    plan text,
    payload jsonb NOT NULL DEFAULT '{}'::jsonb,
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX IF NOT EXISTS idx_tenants_tenant ON tenants(tenant_id);
ALTER TABLE tenants ENABLE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON tenants;
CREATE POLICY tenant_isolation ON tenants
    USING (tenant_id = current_setting('app.current_tenant_id', true)::uuid)
    WITH CHECK (tenant_id = current_setting('app.current_tenant_id', true)::uuid);

CREATE TABLE IF NOT EXISTS users (
    id uuid PRIMARY KEY,
    tenant_id uuid NOT NULL,
    email text,
    role text,
    payload jsonb NOT NULL DEFAULT '{}'::jsonb,
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX IF NOT EXISTS idx_users_tenant ON users(tenant_id);
ALTER TABLE users ENABLE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON users;
CREATE POLICY tenant_isolation ON users
    USING (tenant_id = current_setting('app.current_tenant_id', true)::uuid)
    WITH CHECK (tenant_id = current_setting('app.current_tenant_id', true)::uuid);

CREATE TABLE IF NOT EXISTS memberships (
    id uuid PRIMARY KEY,
    tenant_id uuid NOT NULL,
    user_id uuid,
    role text,
    payload jsonb NOT NULL DEFAULT '{}'::jsonb,
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX IF NOT EXISTS idx_memberships_tenant ON memberships(tenant_id);
ALTER TABLE memberships ENABLE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON memberships;
CREATE POLICY tenant_isolation ON memberships
    USING (tenant_id = current_setting('app.current_tenant_id', true)::uuid)
    WITH CHECK (tenant_id = current_setting('app.current_tenant_id', true)::uuid);

CREATE TABLE IF NOT EXISTS tenant_links (
    id uuid PRIMARY KEY,
    tenant_id uuid NOT NULL,
    erp_tenant_id text,
    payload jsonb NOT NULL DEFAULT '{}'::jsonb,
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX IF NOT EXISTS idx_tenant_links_tenant ON tenant_links(tenant_id);
ALTER TABLE tenant_links ENABLE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON tenant_links;
CREATE POLICY tenant_isolation ON tenant_links
    USING (tenant_id = current_setting('app.current_tenant_id', true)::uuid)
    WITH CHECK (tenant_id = current_setting('app.current_tenant_id', true)::uuid);

CREATE TABLE IF NOT EXISTS entitlements (
    id uuid PRIMARY KEY,
    tenant_id uuid NOT NULL,
    plan text,
    status text,
    payload jsonb NOT NULL DEFAULT '{}'::jsonb,
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX IF NOT EXISTS idx_entitlements_tenant ON entitlements(tenant_id);
ALTER TABLE entitlements ENABLE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON entitlements;
CREATE POLICY tenant_isolation ON entitlements
    USING (tenant_id = current_setting('app.current_tenant_id', true)::uuid)
    WITH CHECK (tenant_id = current_setting('app.current_tenant_id', true)::uuid);

CREATE TABLE IF NOT EXISTS sources (
    id uuid PRIMARY KEY,
    tenant_id uuid NOT NULL,
    kind text,
    tier int,
    name text,
    status text,
    last_heartbeat_at timestamptz,
    payload jsonb NOT NULL DEFAULT '{}'::jsonb,
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX IF NOT EXISTS idx_sources_tenant ON sources(tenant_id);
ALTER TABLE sources ENABLE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON sources;
CREATE POLICY tenant_isolation ON sources
    USING (tenant_id = current_setting('app.current_tenant_id', true)::uuid)
    WITH CHECK (tenant_id = current_setting('app.current_tenant_id', true)::uuid);

CREATE TABLE IF NOT EXISTS communities (
    id uuid PRIMARY KEY,
    tenant_id uuid NOT NULL,
    source_id uuid,
    platform text,
    external_id text,
    name text,
    enabled boolean,
    payload jsonb NOT NULL DEFAULT '{}'::jsonb,
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX IF NOT EXISTS idx_communities_tenant ON communities(tenant_id);
ALTER TABLE communities ENABLE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON communities;
CREATE POLICY tenant_isolation ON communities
    USING (tenant_id = current_setting('app.current_tenant_id', true)::uuid)
    WITH CHECK (tenant_id = current_setting('app.current_tenant_id', true)::uuid);

CREATE TABLE IF NOT EXISTS keyword_packs (
    id uuid PRIMARY KEY,
    tenant_id uuid NOT NULL,
    name text,
    payload jsonb NOT NULL DEFAULT '{}'::jsonb,
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX IF NOT EXISTS idx_keyword_packs_tenant ON keyword_packs(tenant_id);
ALTER TABLE keyword_packs ENABLE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON keyword_packs;
CREATE POLICY tenant_isolation ON keyword_packs
    USING (tenant_id = current_setting('app.current_tenant_id', true)::uuid)
    WITH CHECK (tenant_id = current_setting('app.current_tenant_id', true)::uuid);

CREATE TABLE IF NOT EXISTS keywords (
    id uuid PRIMARY KEY,
    tenant_id uuid NOT NULL,
    pack_id uuid,
    term text,
    kind text,
    enabled boolean,
    payload jsonb NOT NULL DEFAULT '{}'::jsonb,
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX IF NOT EXISTS idx_keywords_tenant ON keywords(tenant_id);
ALTER TABLE keywords ENABLE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON keywords;
CREATE POLICY tenant_isolation ON keywords
    USING (tenant_id = current_setting('app.current_tenant_id', true)::uuid)
    WITH CHECK (tenant_id = current_setting('app.current_tenant_id', true)::uuid);

CREATE TABLE IF NOT EXISTS offer_profiles (
    id uuid PRIMARY KEY,
    tenant_id uuid NOT NULL,
    payload jsonb NOT NULL DEFAULT '{}'::jsonb,
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX IF NOT EXISTS idx_offer_profiles_tenant ON offer_profiles(tenant_id);
ALTER TABLE offer_profiles ENABLE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON offer_profiles;
CREATE POLICY tenant_isolation ON offer_profiles
    USING (tenant_id = current_setting('app.current_tenant_id', true)::uuid)
    WITH CHECK (tenant_id = current_setting('app.current_tenant_id', true)::uuid);

CREATE TABLE IF NOT EXISTS messages_seen (
    id uuid PRIMARY KEY,
    tenant_id uuid NOT NULL,
    message_hash text,
    platform text,
    community_external_id text,
    payload jsonb NOT NULL DEFAULT '{}'::jsonb,
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX IF NOT EXISTS idx_messages_seen_tenant ON messages_seen(tenant_id);
ALTER TABLE messages_seen ENABLE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON messages_seen;
CREATE POLICY tenant_isolation ON messages_seen
    USING (tenant_id = current_setting('app.current_tenant_id', true)::uuid)
    WITH CHECK (tenant_id = current_setting('app.current_tenant_id', true)::uuid);

CREATE TABLE IF NOT EXISTS leads (
    id uuid PRIMARY KEY,
    tenant_id uuid NOT NULL,
    platform text,
    community_external_id text,
    author_external_id text,
    score int,
    status text,
    category text,
    message_hash text,
    payload jsonb NOT NULL DEFAULT '{}'::jsonb,
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX IF NOT EXISTS idx_leads_tenant ON leads(tenant_id);
ALTER TABLE leads ENABLE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON leads;
CREATE POLICY tenant_isolation ON leads
    USING (tenant_id = current_setting('app.current_tenant_id', true)::uuid)
    WITH CHECK (tenant_id = current_setting('app.current_tenant_id', true)::uuid);

CREATE TABLE IF NOT EXISTS lead_events (
    id uuid PRIMARY KEY,
    tenant_id uuid NOT NULL,
    lead_id uuid,
    event_type text,
    payload jsonb NOT NULL DEFAULT '{}'::jsonb,
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX IF NOT EXISTS idx_lead_events_tenant ON lead_events(tenant_id);
ALTER TABLE lead_events ENABLE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON lead_events;
CREATE POLICY tenant_isolation ON lead_events
    USING (tenant_id = current_setting('app.current_tenant_id', true)::uuid)
    WITH CHECK (tenant_id = current_setting('app.current_tenant_id', true)::uuid);

CREATE TABLE IF NOT EXISTS lead_feedback (
    id uuid PRIMARY KEY,
    tenant_id uuid NOT NULL,
    lead_id uuid,
    feedback text,
    payload jsonb NOT NULL DEFAULT '{}'::jsonb,
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX IF NOT EXISTS idx_lead_feedback_tenant ON lead_feedback(tenant_id);
ALTER TABLE lead_feedback ENABLE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON lead_feedback;
CREATE POLICY tenant_isolation ON lead_feedback
    USING (tenant_id = current_setting('app.current_tenant_id', true)::uuid)
    WITH CHECK (tenant_id = current_setting('app.current_tenant_id', true)::uuid);

CREATE TABLE IF NOT EXISTS jobs (
    id uuid PRIMARY KEY,
    tenant_id uuid NOT NULL,
    kind text,
    status text,
    attempts int,
    payload jsonb NOT NULL DEFAULT '{}'::jsonb,
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX IF NOT EXISTS idx_jobs_tenant ON jobs(tenant_id);
ALTER TABLE jobs ENABLE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON jobs;
CREATE POLICY tenant_isolation ON jobs
    USING (tenant_id = current_setting('app.current_tenant_id', true)::uuid)
    WITH CHECK (tenant_id = current_setting('app.current_tenant_id', true)::uuid);

CREATE TABLE IF NOT EXISTS alerts (
    id uuid PRIMARY KEY,
    tenant_id uuid NOT NULL,
    lead_id uuid,
    kind text,
    payload jsonb NOT NULL DEFAULT '{}'::jsonb,
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX IF NOT EXISTS idx_alerts_tenant ON alerts(tenant_id);
ALTER TABLE alerts ENABLE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON alerts;
CREATE POLICY tenant_isolation ON alerts
    USING (tenant_id = current_setting('app.current_tenant_id', true)::uuid)
    WITH CHECK (tenant_id = current_setting('app.current_tenant_id', true)::uuid);

CREATE TABLE IF NOT EXISTS alert_settings (
    id uuid PRIMARY KEY,
    tenant_id uuid NOT NULL,
    payload jsonb NOT NULL DEFAULT '{}'::jsonb,
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX IF NOT EXISTS idx_alert_settings_tenant ON alert_settings(tenant_id);
ALTER TABLE alert_settings ENABLE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON alert_settings;
CREATE POLICY tenant_isolation ON alert_settings
    USING (tenant_id = current_setting('app.current_tenant_id', true)::uuid)
    WITH CHECK (tenant_id = current_setting('app.current_tenant_id', true)::uuid);

CREATE TABLE IF NOT EXISTS suppressions (
    id uuid PRIMARY KEY,
    tenant_id uuid NOT NULL,
    platform text,
    external_id text,
    kind text,
    payload jsonb NOT NULL DEFAULT '{}'::jsonb,
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX IF NOT EXISTS idx_suppressions_tenant ON suppressions(tenant_id);
ALTER TABLE suppressions ENABLE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON suppressions;
CREATE POLICY tenant_isolation ON suppressions
    USING (tenant_id = current_setting('app.current_tenant_id', true)::uuid)
    WITH CHECK (tenant_id = current_setting('app.current_tenant_id', true)::uuid);

CREATE TABLE IF NOT EXISTS audit_logs (
    id uuid PRIMARY KEY,
    tenant_id uuid NOT NULL,
    actor_id uuid,
    action text,
    payload jsonb NOT NULL DEFAULT '{}'::jsonb,
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX IF NOT EXISTS idx_audit_logs_tenant ON audit_logs(tenant_id);
ALTER TABLE audit_logs ENABLE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON audit_logs;
CREATE POLICY tenant_isolation ON audit_logs
    USING (tenant_id = current_setting('app.current_tenant_id', true)::uuid)
    WITH CHECK (tenant_id = current_setting('app.current_tenant_id', true)::uuid);

CREATE TABLE IF NOT EXISTS qq_instances (
    id uuid PRIMARY KEY,
    tenant_id uuid NOT NULL,
    source_id uuid,
    state text,
    qq_uin text,
    driver text,
    last_heartbeat_at timestamptz,
    payload jsonb NOT NULL DEFAULT '{}'::jsonb,
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX IF NOT EXISTS idx_qq_instances_tenant ON qq_instances(tenant_id);
ALTER TABLE qq_instances ENABLE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON qq_instances;
CREATE POLICY tenant_isolation ON qq_instances
    USING (tenant_id = current_setting('app.current_tenant_id', true)::uuid)
    WITH CHECK (tenant_id = current_setting('app.current_tenant_id', true)::uuid);

CREATE TABLE IF NOT EXISTS instance_events (
    id uuid PRIMARY KEY,
    tenant_id uuid NOT NULL,
    instance_id uuid,
    event text,
    payload jsonb NOT NULL DEFAULT '{}'::jsonb,
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX IF NOT EXISTS idx_instance_events_tenant ON instance_events(tenant_id);
ALTER TABLE instance_events ENABLE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON instance_events;
CREATE POLICY tenant_isolation ON instance_events
    USING (tenant_id = current_setting('app.current_tenant_id', true)::uuid)
    WITH CHECK (tenant_id = current_setting('app.current_tenant_id', true)::uuid);

CREATE TABLE IF NOT EXISTS tg_sessions (
    id uuid PRIMARY KEY,
    tenant_id uuid NOT NULL,
    source_id uuid,
    state text,
    driver text,
    payload jsonb NOT NULL DEFAULT '{}'::jsonb,
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX IF NOT EXISTS idx_tg_sessions_tenant ON tg_sessions(tenant_id);
ALTER TABLE tg_sessions ENABLE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON tg_sessions;
CREATE POLICY tenant_isolation ON tg_sessions
    USING (tenant_id = current_setting('app.current_tenant_id', true)::uuid)
    WITH CHECK (tenant_id = current_setting('app.current_tenant_id', true)::uuid);

CREATE TABLE IF NOT EXISTS webhooks (
    id uuid PRIMARY KEY,
    tenant_id uuid NOT NULL,
    url text,
    enabled boolean,
    payload jsonb NOT NULL DEFAULT '{}'::jsonb,
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX IF NOT EXISTS idx_webhooks_tenant ON webhooks(tenant_id);
ALTER TABLE webhooks ENABLE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON webhooks;
CREATE POLICY tenant_isolation ON webhooks
    USING (tenant_id = current_setting('app.current_tenant_id', true)::uuid)
    WITH CHECK (tenant_id = current_setting('app.current_tenant_id', true)::uuid);

CREATE TABLE IF NOT EXISTS webhook_deliveries (
    id uuid PRIMARY KEY,
    tenant_id uuid NOT NULL,
    webhook_id uuid,
    event text,
    status text,
    idempotency_key text,
    payload jsonb NOT NULL DEFAULT '{}'::jsonb,
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX IF NOT EXISTS idx_webhook_deliveries_tenant ON webhook_deliveries(tenant_id);
ALTER TABLE webhook_deliveries ENABLE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON webhook_deliveries;
CREATE POLICY tenant_isolation ON webhook_deliveries
    USING (tenant_id = current_setting('app.current_tenant_id', true)::uuid)
    WITH CHECK (tenant_id = current_setting('app.current_tenant_id', true)::uuid);

CREATE TABLE IF NOT EXISTS billing_orders (
    id uuid PRIMARY KEY,
    tenant_id uuid NOT NULL,
    plan text,
    amount_cny int,
    status text,
    payload jsonb NOT NULL DEFAULT '{}'::jsonb,
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX IF NOT EXISTS idx_billing_orders_tenant ON billing_orders(tenant_id);
ALTER TABLE billing_orders ENABLE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON billing_orders;
CREATE POLICY tenant_isolation ON billing_orders
    USING (tenant_id = current_setting('app.current_tenant_id', true)::uuid)
    WITH CHECK (tenant_id = current_setting('app.current_tenant_id', true)::uuid);

CREATE TABLE IF NOT EXISTS erp_tickets (
    id uuid PRIMARY KEY,
    tenant_id uuid NOT NULL,
    user_id uuid,
    used boolean,
    payload jsonb NOT NULL DEFAULT '{}'::jsonb,
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX IF NOT EXISTS idx_erp_tickets_tenant ON erp_tickets(tenant_id);
ALTER TABLE erp_tickets ENABLE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON erp_tickets;
CREATE POLICY tenant_isolation ON erp_tickets
    USING (tenant_id = current_setting('app.current_tenant_id', true)::uuid)
    WITH CHECK (tenant_id = current_setting('app.current_tenant_id', true)::uuid);

-- extra indexes
CREATE INDEX IF NOT EXISTS idx_leads_tenant_status_score ON leads(tenant_id, status, score DESC);
CREATE INDEX IF NOT EXISTS idx_leads_tenant_created ON leads(tenant_id, created_at DESC);
CREATE UNIQUE INDEX IF NOT EXISTS uq_messages_seen_hash ON messages_seen(tenant_id, message_hash);
CREATE INDEX IF NOT EXISTS idx_jobs_status ON jobs(status, created_at);
CREATE INDEX IF NOT EXISTS idx_communities_source ON communities(source_id, external_id);
CREATE INDEX IF NOT EXISTS idx_keywords_tenant_kind ON keywords(tenant_id, kind) WHERE enabled;
CREATE UNIQUE INDEX IF NOT EXISTS uq_tenant_links_erp ON tenant_links(erp_tenant_id);
CREATE UNIQUE INDEX IF NOT EXISTS uq_users_email ON users(email);
CREATE INDEX IF NOT EXISTS idx_audit_cursor ON audit_logs(tenant_id, (payload->>'created_at') DESC, id DESC);
CREATE INDEX IF NOT EXISTS idx_audit_tenant_created ON audit_logs(tenant_id, created_at DESC);
CREATE INDEX IF NOT EXISTS idx_deliveries_tenant_created ON webhook_deliveries(tenant_id, created_at DESC);

-- llm_settings was missing: tenant LLM config saved via the API never
-- reached Postgres (unmapped collection -> memory fallback on put,
-- None on get), so settings appeared to vanish after save.
CREATE TABLE IF NOT EXISTS llm_settings (
    id uuid PRIMARY KEY,
    tenant_id uuid NOT NULL,
    payload jsonb NOT NULL DEFAULT '{}'::jsonb,
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX IF NOT EXISTS idx_llm_settings_tenant ON llm_settings(tenant_id);
ALTER TABLE llm_settings ENABLE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS tenant_isolation ON llm_settings;
CREATE POLICY tenant_isolation ON llm_settings
    USING (tenant_id = current_setting('app.current_tenant_id', true)::uuid)
    WITH CHECK (tenant_id = current_setting('app.current_tenant_id', true)::uuid);

-- Web chat: also executed on existing volumes by the production migrate job.
DO $$
DECLARE t text;
BEGIN
 FOREACH t IN ARRAY ARRAY['s3c_settings','audit_settings','channel_rooms','channel_events','chat_sites','chat_visitors','chat_visitor_sessions','chat_conversations',
 'chat_messages','chat_read_cursors','chat_knowledge','chat_quick_replies','chat_tasks','chat_attachments','wecom_settings','wecom_events'] LOOP
   EXECUTE format('CREATE TABLE IF NOT EXISTS %I (id uuid PRIMARY KEY, tenant_id uuid NOT NULL,
     payload jsonb NOT NULL, created_at timestamptz NOT NULL DEFAULT now(), updated_at timestamptz NOT NULL DEFAULT now())',t);
   EXECUTE format('CREATE INDEX IF NOT EXISTS %I ON %I(tenant_id, (payload->>''site''))',t||'_tenant_site',t);
   EXECUTE format('ALTER TABLE %I ENABLE ROW LEVEL SECURITY',t);
   EXECUTE format('DROP POLICY IF EXISTS tenant_isolation ON %I',t);
   EXECUTE format('CREATE POLICY tenant_isolation ON %I USING (tenant_id = nullif(current_setting(''app.current_tenant_id'',true),'''')::uuid)',t);
 END LOOP;
END $$;
CREATE UNIQUE INDEX IF NOT EXISTS channel_target ON channel_rooms(tenant_id,(payload->>'source'),(payload->>'kind'),(payload->>'peer'));
CREATE UNIQUE INDEX IF NOT EXISTS channel_delivery ON channel_events(tenant_id,(payload->>'room'),(payload->>'nonce'));
CREATE INDEX IF NOT EXISTS channel_cursor ON channel_events(tenant_id,(payload->>'room'),((payload->>'ts_ms')::bigint),id);
CREATE INDEX IF NOT EXISTS channel_event_find ON channel_events USING gin(payload jsonb_path_ops);
CREATE UNIQUE INDEX IF NOT EXISTS chat_seq ON chat_messages(tenant_id,(payload->>'conversation'),((payload->>'seq')::bigint));
CREATE INDEX IF NOT EXISTS wecom_callback_code ON chat_conversations USING gin(payload jsonb_path_ops);
CREATE INDEX IF NOT EXISTS wecom_event_find ON wecom_events USING gin(payload jsonb_path_ops);
CREATE UNIQUE INDEX IF NOT EXISTS chat_retry ON chat_messages(tenant_id,(payload->>'visitor'),(payload->>'sender'),(payload->>'client_id'));
CREATE UNIQUE INDEX IF NOT EXISTS chat_member ON chat_visitors(tenant_id,(payload->>'site'),(payload->>'member')) WHERE payload->>'member' IS NOT NULL;
CREATE UNIQUE INDEX IF NOT EXISTS chat_open ON chat_conversations(tenant_id,(payload->>'visitor')) WHERE payload->>'status' <> 'closed';
CREATE UNIQUE INDEX IF NOT EXISTS chat_one_lead ON leads(tenant_id,(payload->>'community_external_id')) WHERE payload->>'platform'='webchat';
CREATE INDEX IF NOT EXISTS chat_session_token ON chat_visitor_sessions((payload->>'hash'));
CREATE UNIQUE INDEX IF NOT EXISTS chat_identity_once ON chat_visitor_sessions(tenant_id,(payload->>'nonce')) WHERE payload->>'nonce' IS NOT NULL;
CREATE INDEX IF NOT EXISTS chat_thread_cursor ON chat_messages(tenant_id,(payload->>'conversation'),((payload->>'ts_ms')::bigint),id);
CREATE INDEX IF NOT EXISTS chat_visitor_cursor ON chat_messages(tenant_id,(payload->>'visitor'),((payload->>'ts_ms')::bigint),id);
CREATE INDEX IF NOT EXISTS chat_messages_filter ON chat_messages USING gin(payload jsonb_path_ops);
CREATE INDEX IF NOT EXISTS chat_visitors_filter ON chat_visitors USING gin(payload jsonb_path_ops);
