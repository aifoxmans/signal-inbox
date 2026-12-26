use super::*;
use serde_json::{json, Value};
use std::collections::BTreeMap;

// All audit writes use UTC, second precision. Include id to disambiguate ties.
pub struct AuditPage {
    pub from: String,
    pub until: String,
    pub action: String,
    pub before: (String, Uuid),
    pub size: usize,
    pub compact: bool,
}
#[async_trait]
pub trait AuditStore: Send + Sync {
    async fn audit_page(&self, t: Uuid, q: &AuditPage) -> Result<Vec<Value>, String>;
    async fn prune_audit(&self, t: Uuid, before: &str, limit: usize) -> Result<usize, String>;
}
#[async_trait]
impl AuditStore for MemoryStore {
    async fn audit_page(&self, t: Uuid, q: &AuditPage) -> Result<Vec<Value>, String> {
        let data = self.inner.read().unwrap();
        let mut page = BTreeMap::new();
        for ((name, id), (tid, v)) in data.iter() {
            if name != "audit_logs" || *tid != t {
                continue;
            }
            let Some(ts) = v["created_at"].as_str() else {
                continue;
            };
            if ts < q.from.as_str()
                || ts >= q.until.as_str()
                || (ts, *id) >= (q.before.0.as_str(), q.before.1)
                || !v["action"].as_str().unwrap_or("").contains(&q.action)
            {
                continue;
            }
            page.insert((ts, *id), v);
            if page.len() > q.size {
                page.pop_first();
            }
        }
        Ok(page.into_values().rev().map(|v|if q.compact {
        json!({"id":v["id"],"created_at":v["created_at"],"action":v["action"],"preview":v["detail"].to_string().chars().take(100).collect::<String>()})
    }else{v.clone()}).collect())
    }
    async fn prune_audit(&self, t: Uuid, before: &str, limit: usize) -> Result<usize, String> {
        let mut data = self.inner.write().unwrap();
        let mut deleted = 0;
        data.retain(|(name, _), (tid, v)| {
            if deleted < limit
                && name == "audit_logs"
                && *tid == t
                && v["created_at"]
                    .as_str()
                    .is_some_and(|s| !s.is_empty() && s < before)
            {
                deleted += 1;
                false
            } else {
                true
            }
        });
        Ok(deleted)
    }
}
#[cfg(feature = "postgres")]
#[async_trait]
impl AuditStore for PostgresStore {
    async fn audit_page(&self, t: Uuid, q: &AuditPage) -> Result<Vec<Value>, String> {
        let mut tx = self.pool.begin().await.map_err(|_| "db")?;
        Self::set_tenant_local(&mut tx, t).await.map_err(|_| "db")?;
        let rows=sqlx::query_scalar("SELECT CASE WHEN $8 THEN jsonb_build_object('id',id,'created_at',payload->>'created_at','action',payload->>'action','preview',left((payload->'detail')::text,100)) ELSE payload END
        FROM audit_logs WHERE tenant_id=$1 AND payload->>'created_at'>=$2 AND payload->>'created_at'<$3
        AND (payload->>'created_at',id)<($4,$5) AND ($6='' OR strpos(payload->>'action',$6)>0)
        ORDER BY payload->>'created_at' DESC,id DESC LIMIT $7")
        .bind(t).bind(&q.from).bind(&q.until).bind(&q.before.0).bind(q.before.1).bind(&q.action).bind(q.size as i64).bind(q.compact)
        .fetch_all(&mut *tx).await.map_err(|_|"db")?;
        tx.commit().await.map_err(|_| "db")?;
        Ok(rows)
    }
    async fn prune_audit(&self, t: Uuid, before: &str, limit: usize) -> Result<usize, String> {
        let mut tx = self.pool.begin().await.map_err(|_| "db")?;
        Self::set_tenant_local(&mut tx, t).await.map_err(|_| "db")?;
        let n=sqlx::query("DELETE FROM audit_logs WHERE tenant_id=$1 AND id IN (
        SELECT id FROM audit_logs WHERE tenant_id=$1 AND payload->>'created_at' < $2 AND payload->>'created_at' <> ''
        ORDER BY payload->>'created_at',id LIMIT $3 FOR UPDATE SKIP LOCKED)")
        .bind(t).bind(before).bind(limit as i64).execute(&mut *tx).await.map_err(|_|"db")?.rows_affected();
        tx.commit().await.map_err(|_| "db")?;
        Ok(n as usize)
    }
}
