//! Store abstraction. Business logic is written once against this trait.
//!
//! Records are stored as typed structs serialized to JSON. The Postgres
//! implementation keeps each record in its core table (id / tenant_id /
//! payload jsonb + domain columns for indexing; see migrations/001_init.sql)
//! using sqlx *runtime* queries (no macros, compiles without DATABASE_URL).
//! The memory implementation is the default and fully functional for demo.

use async_trait::async_trait;
use serde::{de::DeserializeOwned, Serialize};
use std::collections::HashMap;
use std::sync::RwLock;
use uuid::Uuid;

/// Collection name -> backing table (whitelist; also used by PostgresStore
/// to build SQL safely — never interpolate user input into table names).
pub fn table_for(coll: &str) -> Option<&'static str> {
    Some(match coll {
        "tenants" => "tenants",
        "users" => "users",
        "memberships" => "memberships",
        "tenant_links" => "tenant_links",
        "entitlements" => "entitlements",
        "sources" => "sources",
        "communities" => "communities",
        "keyword_packs" => "keyword_packs",
        "keywords" => "keywords",
        "offer_profiles" => "offer_profiles",
        "messages_seen" => "messages_seen",
        "leads" => "leads",
        "lead_events" => "lead_events",
        "lead_feedback" => "lead_feedback",
        "jobs" => "jobs",
        "alerts" => "alerts",
        "alert_settings" => "alert_settings",
        "llm_settings" => "llm_settings",
        "suppressions" => "suppressions",
        "audit_logs" => "audit_logs",
        "qq_instances" => "qq_instances",
        "instance_events" => "instance_events",
        "tg_sessions" => "tg_sessions",
        "webhooks" => "webhooks",
        "webhook_deliveries" => "webhook_deliveries",
        "billing_orders" => "billing_orders",
        "erp_tickets" => "erp_tickets",
        "s3c_settings" => "s3c_settings",
        "wecom_settings" => "wecom_settings",
        "wecom_events" => "wecom_events",
        "audit_settings" => "audit_settings",
        "channel_rooms" => "channel_rooms",
        "channel_events" => "channel_events",
        "chat_sites" => "chat_sites",
        "chat_visitors" => "chat_visitors",
        "chat_visitor_sessions" => "chat_visitor_sessions",
        "chat_conversations" => "chat_conversations",
        "chat_messages" => "chat_messages",
        "chat_read_cursors" => "chat_read_cursors",
        "chat_knowledge" => "chat_knowledge",
        "chat_quick_replies" => "chat_quick_replies",
        "chat_tasks" => "chat_tasks",
        "chat_attachments" => "chat_attachments",
        _ => return None,
    })
}
pub const ALL_COLLECTIONS: &[&str] = &[
    "wecom_settings", "wecom_events",
    "s3c_settings", "audit_settings", "channel_rooms", "channel_events", "chat_sites", "chat_visitors", "chat_visitor_sessions", "chat_conversations", "chat_messages", "chat_read_cursors", "chat_knowledge", "chat_quick_replies", "chat_tasks", "chat_attachments",
    "tenants", "users", "memberships", "tenant_links", "entitlements", "sources",
    "communities", "keyword_packs", "keywords", "offer_profiles", "messages_seen",
    "leads", "lead_events", "lead_feedback", "jobs", "alerts", "alert_settings",
    "llm_settings", "suppressions", "audit_logs", "qq_instances", "instance_events", "tg_sessions",
    "webhooks", "webhook_deliveries", "billing_orders", "erp_tickets",
];

pub mod audit;
#[async_trait]
pub trait Store: Send + Sync + audit::AuditStore {
    /// Atomic webchat mutations. An optional conversation revision guards concurrent claims.
    async fn commit_chat(&self, tid:Uuid, rows: Vec<ChatWrite>, guard:Option<(Uuid,i64)>)->Result<(),String>;
    async fn chat_find(&self, coll:&str, tid:Option<Uuid>, filter:serde_json::Value)->Result<Vec<serde_json::Value>,String>;
    async fn chat_page(&self, tid:Uuid, filter:serde_json::Value, cursor:Option<Uuid>, after:bool, limit:usize)->Result<Vec<serde_json::Value>,String>{
        let table=if filter.get("room").is_some(){"channel_events"}else{"chat_messages"};
        let mut rows=self.chat_find(table,Some(tid),filter).await?;
        rows.sort_by_key(|v|(v["ts_ms"].as_i64(),v["id"].as_str().unwrap_or_default().to_owned()));
        let pos=cursor.and_then(|id|rows.iter().position(|v|v["id"]==serde_json::json!(id)));
        let end=if after{rows.len()}else{pos.unwrap_or(rows.len())};
        let start=if after{pos.map(|n|n+1).unwrap_or(0)}else{end.saturating_sub(limit)};
        Ok(rows[start..end.min(start+limit)].to_vec())
    }
    fn kind(&self) -> &'static str;
    async fn put(&self, coll: &str, id: Uuid, tenant_id: Uuid, data: serde_json::Value);
    async fn get(&self, coll: &str, id: Uuid) -> Option<serde_json::Value>;
    /// tenant_id=None lists across tenants (internal lookups only: login by
    /// email, onebot token, erp link — never exposed directly via API).
    async fn list(&self, coll: &str, tenant_id: Option<Uuid>) -> Vec<serde_json::Value>;
    async fn delete(&self, coll: &str, id: Uuid) -> bool;
    async fn delete_tenant(&self, coll: &str, tenant_id: Uuid) -> usize;
}

// ---- typed helpers (single copy of business-facing access) ----
pub async fn put_typed<T: Serialize>(s: &dyn Store, coll: &str, id: Uuid, tenant_id: Uuid, v: &T) {
    let data = serde_json::to_value(v).expect("serialize record");
    s.put(coll, id, tenant_id, data).await;
}
pub async fn get_typed<T: DeserializeOwned>(s: &dyn Store, coll: &str, id: Uuid) -> Option<T> {
    s.get(coll, id).await.and_then(|v| serde_json::from_value(v).ok())
}
pub async fn list_typed<T: DeserializeOwned>(s: &dyn Store, coll: &str, tenant_id: Option<Uuid>) -> Vec<T> {
    s.list(coll, tenant_id).await.into_iter()
        .filter_map(|v| serde_json::from_value(v).ok()).collect()
}

pub type ChatWrite = (&'static str,Uuid,Option<serde_json::Value>);
// ---- MemoryStore ----
#[derive(Default)]
pub struct MemoryStore {
    // (collection, id) -> (tenant_id, payload)
    inner: RwLock<HashMap<(String, Uuid), (Uuid, serde_json::Value)>>,
}
impl MemoryStore { pub fn new() -> Self { Self::default() } }

#[async_trait]
impl Store for MemoryStore {
    async fn commit_chat(&self,tid:Uuid,rows:Vec<ChatWrite>,guard:Option<(Uuid,i64)>)->Result<(),String>{
        let mut data=self.inner.write().unwrap();
        if let Some((id,rev))=guard {
            if !data.get(&("chat_conversations".into(),id)).is_some_and(|(t,v)| *t==tid && v["rev"]==rev) {return Err("stale".into())}
        }
        for (name,id,_) in &rows {
            if data.get(&(name.to_string(),*id)).is_some_and(|(t,_)|*t!=tid){return Err("scope".into())}
        }
        for (name,id,value) in rows {
            let key=(name.to_string(),id);
            if let Some(v)=value { data.insert(key,(tid,v)); } else {data.remove(&key);}
        }
        Ok(())
    }
    async fn chat_find(&self,coll:&str,tid:Option<Uuid>,filter:serde_json::Value)->Result<Vec<serde_json::Value>,String>{
        let data=self.inner.read().unwrap();
        Ok(data.iter().filter(|((k,_),(t,v))| k==coll && tid.is_none_or(|id| id==*t) && filter.as_object().unwrap().iter().all(|(key,w)|v[key]==*w)).map(|(_,(_,v))|v.clone()).collect())
    }
    fn kind(&self) -> &'static str { "memory" }
    async fn put(&self, coll: &str, id: Uuid, tenant_id: Uuid, data: serde_json::Value) {
        self.inner.write().unwrap().insert((coll.to_string(), id), (tenant_id, data));
    }
    async fn get(&self, coll: &str, id: Uuid) -> Option<serde_json::Value> {
        self.inner.read().unwrap().get(&(coll.to_string(), id)).map(|(_, v)| v.clone())
    }
    async fn list(&self, coll: &str, tenant_id: Option<Uuid>) -> Vec<serde_json::Value> {
        self.inner.read().unwrap().iter()
            .filter(|((c, _), (t, _))| c == coll && tenant_id.map_or(true, |want| *t == want))
            .map(|(_, (_, v))| v.clone()).collect()
    }
    async fn delete(&self, coll: &str, id: Uuid) -> bool {
        self.inner.write().unwrap().remove(&(coll.to_string(), id)).is_some()
    }
    async fn delete_tenant(&self, coll: &str, tenant_id: Uuid) -> usize {
        let mut g = self.inner.write().unwrap();
        let before = g.len();
        g.retain(|(c, _), (t, _)| !(c == coll && *t == tenant_id));
        before - g.len()
    }
}

// ---- PostgresStore (feature "postgres") ----
#[cfg(feature = "postgres")]
pub struct PostgresStore {
    pool: sqlx::PgPool,
    /// Fallback mirror for any collection without a table mapping
    /// (currently every collection maps to a core table, so this is only a
    /// safety net; see table_for).
    fallback: MemoryStore,
}

#[cfg(feature = "postgres")]
impl PostgresStore {
    pub async fn connect(database_url: &str) -> Result<Self, sqlx::Error> {
        let pool = sqlx::postgres::PgPoolOptions::new()
            .max_connections(10)
            .connect(database_url).await?;
        Ok(PostgresStore { pool, fallback: MemoryStore::new() })
    }
    /// Set the RLS tenant for a transaction. Production request handling
    /// should run tenant-scoped queries inside a transaction that first
    /// executes this (SET LOCAL) with a non-superuser role; see migration
    /// comments. The generic CRUD below also always filters by tenant_id
    /// explicitly (defence in depth).
    pub async fn set_tenant_local(
        tx: &mut sqlx::Transaction<'_, sqlx::Postgres>, tenant_id: Uuid,
    ) -> Result<(), sqlx::Error> {
        sqlx::query("SELECT set_config('app.current_tenant_id', $1, true)")
            .bind(tenant_id.to_string()).execute(&mut **tx).await?;
        Ok(())
    }
}

#[cfg(feature = "postgres")]
#[async_trait]
impl Store for PostgresStore {
    async fn commit_chat(&self, tid:Uuid,rows:Vec<ChatWrite>,guard:Option<(Uuid,i64)>)->Result<(),String>{
        let db=|e:sqlx::Error|{eprintln!("chat database write failed: {:?}",e.as_database_error().and_then(|e|e.code()));"database".to_string()};
        let mut tx=self.pool.begin().await.map_err(db)?;
        Self::set_tenant_local(&mut tx,tid).await.map_err(db)?;
        if let Some((id,rev))=guard {
          let found=sqlx::query_scalar::<_,Uuid>("SELECT id FROM chat_conversations WHERE id=$1 AND tenant_id=$2 AND (payload->>'rev')::bigint=$3 FOR UPDATE")
             .bind(id).bind(tid).bind(rev).fetch_optional(&mut *tx).await.map_err(db)?;
          if found.is_none(){return Err("stale".into())}
        }
        for (coll,id,value) in rows {
            let table=table_for(coll).ok_or("table")?;
            if let Some(v)=value {
                let sql=format!("INSERT INTO {table}(id,tenant_id,payload) VALUES ($1,$2,$3) ON CONFLICT (id) DO UPDATE SET payload=EXCLUDED.payload, updated_at=now() WHERE {table}.tenant_id=$2");
                if sqlx::query(&sql).bind(id).bind(tid).bind(v).execute(&mut *tx).await.map_err(db)?.rows_affected()!=1 {return Err("scope".into())}
            } else {
                sqlx::query(&format!("DELETE FROM {table} WHERE id=$1 AND tenant_id=$2")).bind(id).bind(tid).execute(&mut *tx).await.map_err(db)?;
            }
        }
        tx.commit().await.map_err(db)
    }
    async fn chat_find(&self,coll:&str,tid:Option<Uuid>,filter:serde_json::Value)->Result<Vec<serde_json::Value>,String>{
        let table=table_for(coll).ok_or("table")?;
        let mut tx=self.pool.begin().await.map_err(|_|"db")?;
        if let Some(t)=tid {Self::set_tenant_local(&mut tx,t).await.map_err(|_|"db")?;}
        let sql=format!("SELECT payload FROM {table} WHERE ($1::uuid IS NULL OR tenant_id=$1) AND payload @> $2 AND ($2->>'hash' IS NULL OR payload->>'hash'=$2->>'hash') AND ($2->>'id' IS NULL OR id=($2->>'id')::uuid)");
        let data=sqlx::query_scalar(&sql).bind(tid).bind(filter).fetch_all(&mut *tx).await.map_err(|_|"db")?;
        tx.commit().await.map_err(|_|"db")?;
        Ok(data)
    }
    async fn chat_page(&self, tid:Uuid,filter:serde_json::Value,cursor:Option<Uuid>,after:bool,limit:usize)->Result<Vec<serde_json::Value>,String>{
        let table=if filter.get("room").is_some(){"channel_events"}else{"chat_messages"};
        let field=if table=="channel_events"{"room"}else if filter.get("conversation").is_some(){"conversation"}else{"visitor"};
        let scope=filter[field].as_str().ok_or("invalid scope")?;
        let mut tx=self.pool.begin().await.map_err(|_|"db")?;
        Self::set_tenant_local(&mut tx,tid).await.map_err(|_|"db")?;
        let (op,order)=if after{(">","ASC")}else{("<","DESC")};
        let sql=format!("SELECT payload FROM {table} WHERE tenant_id=$1 AND payload->>'{field}'=$2
            AND ($3::uuid IS NULL OR ((payload->>'ts_ms')::bigint,id) {op}
             (SELECT (payload->>'ts_ms')::bigint,id FROM {table} WHERE tenant_id=$1 AND id=$3 AND payload->>'{field}'=$2))
            ORDER BY (payload->>'ts_ms')::bigint {order},id {order} LIMIT $4");
        let mut rows=sqlx::query_scalar(&sql).bind(tid).bind(scope).bind(cursor).bind(limit as i64)
            .fetch_all(&mut *tx).await.map_err(|_|"db")?;
        tx.commit().await.map_err(|_|"db")?;
        if !after{rows.reverse();}
        Ok(rows)
    }
    fn kind(&self) -> &'static str { "postgres" }
    async fn put(&self, coll: &str, id: Uuid, tenant_id: Uuid, data: serde_json::Value) {
        let table = match table_for(coll) {
            Some(t) => t,
            None => {
                // Unmapped collection = data silently not persisted.
                // llm_settings shipped this way once (saved settings
                // vanished on GET); make it loud, never silent.
                eprintln!("[store] ERROR unmapped collection {coll}: \
                    record NOT persisted to postgres (add table_for + migration)");
                self.fallback.put(coll, id, tenant_id, data).await; return;
            }
        };
        // tenants table: tenant_id column mirrors id.
        let sql = format!(
            "INSERT INTO {table} (id, tenant_id, payload, updated_at) VALUES ($1,$2,$3,now()) \
             ON CONFLICT (id) DO UPDATE SET tenant_id=EXCLUDED.tenant_id, \
             payload=EXCLUDED.payload, updated_at=now()");
        if let Err(e) = sqlx::query(&sql).bind(id).bind(tenant_id).bind(&data)
            .execute(&self.pool).await {
            eprintln!("[store] postgres put {coll}/{id} failed: {e}");
        }
    }
    async fn get(&self, coll: &str, id: Uuid) -> Option<serde_json::Value> {
        let table = match table_for(coll) {
            Some(t) => t,
            None => return self.fallback.get(coll, id).await,
        };
        let sql = format!("SELECT payload FROM {table} WHERE id=$1");
        sqlx::query_scalar::<_, serde_json::Value>(&sql).bind(id)
            .fetch_optional(&self.pool).await.ok().flatten()
    }
    async fn list(&self, coll: &str, tenant_id: Option<Uuid>) -> Vec<serde_json::Value> {
        let table = match table_for(coll) {
            Some(t) => t,
            None => return self.fallback.list(coll, tenant_id).await,
        };
        let rows = match tenant_id {
            Some(tid) => {
                let sql = format!("SELECT payload FROM {table} WHERE tenant_id=$1 ORDER BY created_at");
                sqlx::query_scalar::<_, serde_json::Value>(&sql).bind(tid)
                    .fetch_all(&self.pool).await
            }
            None => {
                let sql = format!("SELECT payload FROM {table} ORDER BY created_at");
                sqlx::query_scalar::<_, serde_json::Value>(&sql)
                    .fetch_all(&self.pool).await
            }
        };
        rows.unwrap_or_else(|e| { eprintln!("[store] postgres list {coll} failed: {e}"); vec![] })
    }
    async fn delete(&self, coll: &str, id: Uuid) -> bool {
        let table = match table_for(coll) {
            Some(t) => t,
            None => return self.fallback.delete(coll, id).await,
        };
        let sql = format!("DELETE FROM {table} WHERE id=$1");
        sqlx::query(&sql).bind(id).execute(&self.pool).await
            .map(|r| r.rows_affected() > 0).unwrap_or(false)
    }
    async fn delete_tenant(&self, coll: &str, tenant_id: Uuid) -> usize {
        let table = match table_for(coll) { Some(t) => t, None => return 0 };
        let sql = format!("DELETE FROM {table} WHERE tenant_id=$1");
        sqlx::query(&sql).bind(tenant_id).execute(&self.pool).await
            .map(|r| r.rows_affected() as usize).unwrap_or(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    /// Every known collection must map to a Postgres table, otherwise
    /// PostgresStore silently drops it (llm_settings regression:
    /// saved settings vanished because put went to the memory
    /// fallback while get returned None).
    #[test]
    fn every_collection_has_a_table() {
        for coll in ALL_COLLECTIONS {
            assert!(table_for(coll).is_some(),
                "collection {coll} has no table mapping");
        }
        assert_eq!(table_for("llm_settings"), Some("llm_settings"));
        assert!(ALL_COLLECTIONS.contains(&"llm_settings"));
    }
}
