//! Shared approval stores for the Inspector's operator actions (O3).
//!
//! The Inspector keeps pending approval requests in memory by default
//! (`ranvier_inspector::approval::ApprovalQueue`): a restart drops them and
//! each instance has its own queue. These stores keep them in PostgreSQL or
//! Redis, so requests survive a restart and every Inspector instance that
//! shares the store sees and approves the same requests
//! (`Inspector::with_approval_store`). Approval is atomic in both: a request
//! is checked and removed in one transaction (PostgreSQL) or one script
//! (Redis), so it is applied at most once.

#[cfg(any(feature = "persistence-postgres", feature = "persistence-redis"))]
use ranvier_inspector::approval::{
    ApprovalError, ApprovalStore, MAX_PENDING_APPROVALS, PendingApproval,
};

#[cfg(any(feature = "persistence-postgres", feature = "persistence-redis"))]
fn unavailable(operation: &str, error: impl std::fmt::Display) -> ApprovalError {
    tracing::warn!(operation, error = %error, "approval store unavailable");
    ApprovalError::StoreUnavailable
}

/// Approval requests in a PostgreSQL table `{prefix}_approvals`. Call
/// [`PostgresApprovalStore::ensure_schema`] once at startup.
#[cfg(feature = "persistence-postgres")]
#[derive(Debug, Clone)]
pub struct PostgresApprovalStore {
    pool: sqlx::Pool<sqlx::Postgres>,
    table: String,
}

#[cfg(feature = "persistence-postgres")]
impl PostgresApprovalStore {
    /// Table `ranvier_approvals`.
    pub fn new(pool: sqlx::Pool<sqlx::Postgres>) -> Self {
        Self {
            pool,
            table: "ranvier_approvals".into(),
        }
    }

    /// Table `{prefix}_approvals`. The prefix is lower-case ASCII letters,
    /// digits and `_`, starting with a letter or `_`, at most 40 bytes.
    pub fn with_table_prefix(
        pool: sqlx::Pool<sqlx::Postgres>,
        prefix: &str,
    ) -> anyhow::Result<Self> {
        let valid = !prefix.is_empty()
            && prefix.len() <= 40
            && prefix
                .chars()
                .next()
                .is_some_and(|c| c.is_ascii_lowercase() || c == '_')
            && prefix
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_');
        if !valid {
            anyhow::bail!("invalid approval table prefix {prefix:?}");
        }
        Ok(Self {
            pool,
            table: format!("{prefix}_approvals"),
        })
    }

    pub async fn ensure_schema(&self) -> anyhow::Result<()> {
        let create = format!(
            "CREATE TABLE IF NOT EXISTS {} (
                id TEXT PRIMARY KEY,
                record JSONB NOT NULL,
                requested_by TEXT NOT NULL,
                hash TEXT NOT NULL,
                created_at_ms BIGINT NOT NULL,
                expires_at_ms BIGINT NOT NULL
            )",
            self.table
        );
        sqlx::query(&create).execute(&self.pool).await?;
        Ok(())
    }

    fn record(row_record: serde_json::Value) -> Result<PendingApproval, ApprovalError> {
        serde_json::from_value(row_record).map_err(|error| unavailable("decode", error))
    }
}

#[cfg(feature = "persistence-postgres")]
#[async_trait::async_trait]
impl ApprovalStore for PostgresApprovalStore {
    async fn insert(&self, item: PendingApproval, now_ms: u64) -> Result<(), ApprovalError> {
        let record = serde_json::to_value(&item).map_err(|e| unavailable("encode", e))?;
        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|e| unavailable("insert", e))?;
        // Serialize inserts so the queue limit holds across instances.
        sqlx::query("SELECT pg_advisory_xact_lock(hashtext($1))")
            .bind(&self.table)
            .execute(&mut *tx)
            .await
            .map_err(|e| unavailable("insert", e))?;
        sqlx::query(&format!(
            "DELETE FROM {} WHERE expires_at_ms <= $1",
            self.table
        ))
        .bind(now_ms as i64)
        .execute(&mut *tx)
        .await
        .map_err(|e| unavailable("insert", e))?;
        let count: i64 = sqlx::query_scalar(&format!("SELECT COUNT(*) FROM {}", self.table))
            .fetch_one(&mut *tx)
            .await
            .map_err(|e| unavailable("insert", e))?;
        if count as usize >= MAX_PENDING_APPROVALS {
            return Err(ApprovalError::QueueFull);
        }
        sqlx::query(&format!(
            "INSERT INTO {} (id, record, requested_by, hash, created_at_ms, expires_at_ms)
             VALUES ($1, $2, $3, $4, $5, $6)",
            self.table
        ))
        .bind(&item.id)
        .bind(&record)
        .bind(&item.requested_by)
        .bind(&item.hash)
        .bind(item.created_at_ms as i64)
        .bind(item.expires_at_ms as i64)
        .execute(&mut *tx)
        .await
        .map_err(|e| unavailable("insert", e))?;
        tx.commit().await.map_err(|e| unavailable("insert", e))
    }

    async fn pending(&self, now_ms: u64) -> Result<Vec<PendingApproval>, ApprovalError> {
        let rows: Vec<(serde_json::Value,)> = sqlx::query_as(&format!(
            "SELECT record FROM {} WHERE expires_at_ms > $1 ORDER BY created_at_ms, id",
            self.table
        ))
        .bind(now_ms as i64)
        .fetch_all(&self.pool)
        .await
        .map_err(|e| unavailable("list", e))?;
        rows.into_iter()
            .map(|(record,)| Self::record(record))
            .collect()
    }

    async fn take(
        &self,
        id: &str,
        approver: &str,
        hash: &str,
        now_ms: u64,
    ) -> Result<PendingApproval, ApprovalError> {
        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|e| unavailable("take", e))?;
        let row: Option<(serde_json::Value,)> = sqlx::query_as(&format!(
            "SELECT record FROM {} WHERE id = $1 FOR UPDATE",
            self.table
        ))
        .bind(id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(|e| unavailable("take", e))?;
        let Some((record,)) = row else {
            return Err(ApprovalError::NotFound);
        };
        let item = Self::record(record)?;
        let checked = item.check_approval(approver, hash, now_ms);
        if matches!(checked, Ok(()) | Err(ApprovalError::Expired)) {
            sqlx::query(&format!("DELETE FROM {} WHERE id = $1", self.table))
                .bind(id)
                .execute(&mut *tx)
                .await
                .map_err(|e| unavailable("take", e))?;
            tx.commit().await.map_err(|e| unavailable("take", e))?;
        }
        checked.map(|()| item)
    }

    async fn remove(&self, id: &str) -> Result<PendingApproval, ApprovalError> {
        let row: Option<(serde_json::Value,)> = sqlx::query_as(&format!(
            "DELETE FROM {} WHERE id = $1 RETURNING record",
            self.table
        ))
        .bind(id)
        .fetch_optional(&self.pool)
        .await
        .map_err(|e| unavailable("remove", e))?;
        match row {
            Some((record,)) => Self::record(record),
            None => Err(ApprovalError::NotFound),
        }
    }
}

/// Approval requests in Redis: one key per request
/// (`{prefix}:approval:{id}`, expiring with the request) and a sorted set
/// `{prefix}:approvals` ordered by creation time.
#[cfg(feature = "persistence-redis")]
#[derive(Clone)]
pub struct RedisApprovalStore {
    manager: redis::aio::ConnectionManager,
    prefix: String,
}

#[cfg(feature = "persistence-redis")]
impl std::fmt::Debug for RedisApprovalStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RedisApprovalStore")
            .field("prefix", &self.prefix)
            .finish_non_exhaustive()
    }
}

#[cfg(feature = "persistence-redis")]
const REDIS_INSERT: &str = r#"
local index, key = KEYS[1], KEYS[2]
local now, max, id, value, ttl, created = tonumber(ARGV[1]), tonumber(ARGV[2]), ARGV[3], ARGV[4], tonumber(ARGV[5]), tonumber(ARGV[6])
for _, member in ipairs(redis.call('ZRANGE', index, 0, -1)) do
  if redis.call('EXISTS', ARGV[7] .. member) == 0 then redis.call('ZREM', index, member) end
end
if redis.call('ZCARD', index) >= max then return 0 end
redis.call('SET', key, value, 'PX', ttl)
redis.call('ZADD', index, created, id)
return 1
"#;

/// Returns the stored value when approved, or an error code string.
#[cfg(feature = "persistence-redis")]
const REDIS_TAKE: &str = r#"
local index, key = KEYS[1], KEYS[2]
local value = redis.call('GET', key)
if not value then redis.call('ZREM', index, ARGV[1]) return {err = 'approval_not_found'} end
local item = cjson.decode(value)
local now = tonumber(ARGV[4])
if tonumber(item['expires_at_ms']) <= now then
  redis.call('DEL', key) redis.call('ZREM', index, ARGV[1])
  return {err = 'approval_expired'}
end
if item['requested_by'] == ARGV[2] then return {err = 'approver_is_requester'} end
if item['hash'] ~= ARGV[3] then return {err = 'approval_hash_mismatch'} end
redis.call('DEL', key) redis.call('ZREM', index, ARGV[1])
return value
"#;

#[cfg(feature = "persistence-redis")]
const REDIS_REMOVE: &str = r#"
local value = redis.call('GET', KEYS[2])
redis.call('DEL', KEYS[2]) redis.call('ZREM', KEYS[1], ARGV[1])
return value
"#;

#[cfg(feature = "persistence-redis")]
impl RedisApprovalStore {
    /// Keys under `ranvier:approvals`.
    pub async fn connect(url: &str) -> anyhow::Result<Self> {
        let client = redis::Client::open(url)?;
        let manager = redis::aio::ConnectionManager::new_with_config(
            client,
            crate::persistence::redis_connection_config(),
        )
        .await?;
        Ok(Self::with_prefix(manager, "ranvier:approvals"))
    }

    pub fn with_prefix(manager: redis::aio::ConnectionManager, prefix: impl Into<String>) -> Self {
        Self {
            manager,
            prefix: prefix.into(),
        }
    }

    fn index(&self) -> String {
        format!("{}:index", self.prefix)
    }

    fn item_prefix(&self) -> String {
        format!("{}:item:", self.prefix)
    }

    fn key(&self, id: &str) -> String {
        format!("{}{}", self.item_prefix(), id)
    }

    async fn bounded<T>(
        operation: &'static str,
        future: impl std::future::Future<Output = redis::RedisResult<T>>,
    ) -> Result<T, ApprovalError> {
        match tokio::time::timeout(crate::persistence::REDIS_OPERATION_TIMEOUT, future).await {
            Ok(Ok(value)) => Ok(value),
            Ok(Err(error)) => Err(unavailable(operation, error)),
            Err(_) => Err(unavailable(operation, "timed out")),
        }
    }
}

#[cfg(feature = "persistence-redis")]
#[async_trait::async_trait]
impl ApprovalStore for RedisApprovalStore {
    async fn insert(&self, item: PendingApproval, now_ms: u64) -> Result<(), ApprovalError> {
        let value = serde_json::to_string(&item).map_err(|e| unavailable("encode", e))?;
        // The key outlives the request by a grace period: expiry is decided by
        // the request's own `expires_at_ms` (checked in the scripts), and
        // Redis only cleans up afterwards.
        let ttl = item
            .expires_at_ms
            .saturating_sub(now_ms)
            .saturating_add(60_000);
        let mut conn = self.manager.clone();
        let inserted: i64 = Self::bounded(
            "insert",
            redis::Script::new(REDIS_INSERT)
                .key(self.index())
                .key(self.key(&item.id))
                .arg(now_ms)
                .arg(MAX_PENDING_APPROVALS)
                .arg(&item.id)
                .arg(value)
                .arg(ttl)
                .arg(item.created_at_ms)
                .arg(self.item_prefix())
                .invoke_async(&mut conn),
        )
        .await?;
        if inserted == 1 {
            Ok(())
        } else {
            Err(ApprovalError::QueueFull)
        }
    }

    async fn pending(&self, now_ms: u64) -> Result<Vec<PendingApproval>, ApprovalError> {
        let mut conn = self.manager.clone();
        let ids: Vec<String> = Self::bounded(
            "list",
            redis::cmd("ZRANGE")
                .arg(self.index())
                .arg(0)
                .arg(-1)
                .query_async(&mut conn),
        )
        .await?;
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let keys: Vec<String> = ids.iter().map(|id| self.key(id)).collect();
        let values: Vec<Option<String>> =
            Self::bounded("list", redis::cmd("MGET").arg(&keys).query_async(&mut conn)).await?;
        let mut items = Vec::new();
        for value in values.into_iter().flatten() {
            let item: PendingApproval =
                serde_json::from_str(&value).map_err(|e| unavailable("decode", e))?;
            if item.expires_at_ms > now_ms {
                items.push(item);
            }
        }
        items.sort_by(|a, b| (a.created_at_ms, &a.id).cmp(&(b.created_at_ms, &b.id)));
        Ok(items)
    }

    async fn take(
        &self,
        id: &str,
        approver: &str,
        hash: &str,
        now_ms: u64,
    ) -> Result<PendingApproval, ApprovalError> {
        let mut conn = self.manager.clone();
        let result: redis::RedisResult<String> = tokio::time::timeout(
            crate::persistence::REDIS_OPERATION_TIMEOUT,
            redis::Script::new(REDIS_TAKE)
                .key(self.index())
                .key(self.key(id))
                .arg(id)
                .arg(approver)
                .arg(hash)
                .arg(now_ms)
                .invoke_async(&mut conn),
        )
        .await
        .map_err(|_| unavailable("take", "timed out"))?;
        match result {
            Ok(value) => serde_json::from_str(&value).map_err(|e| unavailable("decode", e)),
            Err(error) => {
                let text = error.to_string();
                Err(
                    match [
                        "approval_not_found",
                        "approval_expired",
                        "approver_is_requester",
                        "approval_hash_mismatch",
                    ]
                    .into_iter()
                    .find(|code| text.contains(code))
                    {
                        Some("approval_not_found") => ApprovalError::NotFound,
                        Some("approval_expired") => ApprovalError::Expired,
                        Some("approver_is_requester") => ApprovalError::SelfApproval,
                        Some(_) => ApprovalError::HashMismatch,
                        None => unavailable("take", error),
                    },
                )
            }
        }
    }

    async fn remove(&self, id: &str) -> Result<PendingApproval, ApprovalError> {
        let mut conn = self.manager.clone();
        let value: Option<String> = Self::bounded(
            "remove",
            redis::Script::new(REDIS_REMOVE)
                .key(self.index())
                .key(self.key(id))
                .arg(id)
                .invoke_async(&mut conn),
        )
        .await?;
        match value {
            Some(value) => serde_json::from_str(&value).map_err(|e| unavailable("decode", e)),
            None => Err(ApprovalError::NotFound),
        }
    }
}
