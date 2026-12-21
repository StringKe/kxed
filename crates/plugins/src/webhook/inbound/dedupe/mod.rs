//! 入站 Webhook 幂等去重存储：支持内存实现与 SeaORM 跨方言事务内去重抢占及过期分批清理。

#[cfg(feature = "webhook-sql")]
mod migration;

#[cfg(feature = "webhook-sql")]
pub use migration::inbound_dedupe_migrations;

use super::InboundWebhookError;
use futures_util::future::BoxFuture;
use parking_lot::Mutex;
use std::collections::HashMap;
use std::time::{Duration, Instant};

#[cfg(feature = "webhook-sql")]
use super::super::tables::WebhookTables;
#[cfg(feature = "webhook-sql")]
pub use super::super::tables::WEBHOOK_INBOUND_DEDUPE_TABLE;
#[cfg(feature = "webhook-sql")]
use crate::seaorm::dialect;
#[cfg(feature = "webhook-sql")]
use crate::seaorm::sql::statement;
#[cfg(feature = "webhook-sql")]
use kxed_core::database::validate_table_name;
#[cfg(feature = "webhook-sql")]
use sea_orm::{ConnectionTrait, DatabaseConnection, DbErr, Value};

/// 入站事件幂等抢占结果。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InboundClaimOutcome {
    /// 首次收到该 `(scope, event_id)`，允许继续处理业务逻辑。
    Claimed,
    /// 已处理过该 `(scope, event_id)`，调用方应幂等返回 200 且跳过重复执行。
    Duplicate,
}

/// 入站 Webhook 幂等去重存储抽象。
pub trait InboundDedupeStore: Send + Sync {
    fn claim(
        &self,
        scope: &str,
        event_id: &str,
        ttl: Duration,
    ) -> BoxFuture<'_, Result<InboundClaimOutcome, InboundWebhookError>>;
}

/// 进程内内存幂等去重存储（带 TTL 过期清理），适用于单实例与单元测试。
#[derive(Debug, Default)]
pub struct MemoryInboundDedupeStore {
    entries: Mutex<HashMap<(String, String), Instant>>,
}

impl MemoryInboundDedupeStore {
    pub fn new() -> Self {
        Self::default()
    }
}

impl InboundDedupeStore for MemoryInboundDedupeStore {
    fn claim(
        &self,
        scope: &str,
        event_id: &str,
        ttl: Duration,
    ) -> BoxFuture<'_, Result<InboundClaimOutcome, InboundWebhookError>> {
        let key = (scope.to_owned(), event_id.to_owned());
        Box::pin(async move {
            let now = Instant::now();
            let mut guard = self.entries.lock();
            guard.retain(|_, expires_at| *expires_at > now);
            if guard.contains_key(&key) {
                return Ok(InboundClaimOutcome::Duplicate);
            }
            guard.insert(key, now + ttl.max(Duration::from_secs(1)));
            Ok(InboundClaimOutcome::Claimed)
        })
    }
}

/// 基于 SeaORM 的跨方言入站 Webhook 幂等去重存储（兼容 SQLite、PostgreSQL、MySQL 与 TiDB）。
#[cfg(feature = "webhook-sql")]
#[derive(Clone, Debug)]
pub struct SqlInboundDedupeStore {
    database: DatabaseConnection,
    table: String,
}

#[cfg(feature = "webhook-sql")]
impl SqlInboundDedupeStore {
    pub fn new(database: DatabaseConnection) -> Self {
        Self {
            database,
            table: WEBHOOK_INBOUND_DEDUPE_TABLE.to_owned(),
        }
    }

    pub fn with_table(mut self, table: impl Into<String>) -> Result<Self, InboundWebhookError> {
        let table = table.into();
        validate_dedupe_table(&table)?;
        self.table = table;
        Ok(self)
    }

    /// 绑定与 [`WebhookTables`] 一致的入站去重表名（随 `with_table_prefix` 联动）。
    pub fn with_tables(
        database: DatabaseConnection,
        tables: &WebhookTables,
    ) -> Result<Self, InboundWebhookError> {
        tables
            .validate()
            .map_err(|err| InboundWebhookError::Store(err.to_string()))?;
        Ok(Self {
            database,
            table: tables.inbound_dedupe.clone(),
        })
    }

    /// 按统一表名前缀构造入站去重存储（如 `"app"` -> `app_webhook_inbound_dedupe`）。
    pub fn with_table_prefix(
        database: DatabaseConnection,
        prefix: impl AsRef<str>,
    ) -> Result<Self, InboundWebhookError> {
        let tables = WebhookTables::with_prefix(prefix.as_ref())
            .map_err(|err| InboundWebhookError::Store(err.to_string()))?;
        Self::with_tables(database, &tables)
    }

    pub fn table(&self) -> &str {
        &self.table
    }

    /// 分批清理 `expires_at_ms <= now_ms` 的过期入站去重记录，避免单次全表删除锁表。
    pub async fn prune_expired(&self, now_ms: i64, limit: u32) -> Result<u64, InboundWebhookError> {
        prune_expired_inbound_dedupe(&self.database, &self.table, now_ms, limit).await
    }

    /// 幂等建表，适用于 SQLite、PostgreSQL、MySQL 与 TiDB。
    pub async fn migrate(database: &DatabaseConnection) -> Result<(), DbErr> {
        Self::migrate_table(database, WEBHOOK_INBOUND_DEDUPE_TABLE).await
    }

    pub async fn migrate_table(database: &DatabaseConnection, table: &str) -> Result<(), DbErr> {
        validate_dedupe_table(table).map_err(|err| DbErr::Custom(err.to_string()))?;
        let sql_dialect = dialect(database).await?;
        for sql in migration::create_dedupe_statements(sql_dialect, table) {
            database.execute_unprepared(&sql).await?;
        }
        super::super::sql_comments::ensure_dedupe_comments(database, sql_dialect, table).await
    }
}

#[cfg(feature = "webhook-sql")]
impl InboundDedupeStore for SqlInboundDedupeStore {
    fn claim(
        &self,
        scope: &str,
        event_id: &str,
        ttl: Duration,
    ) -> BoxFuture<'_, Result<InboundClaimOutcome, InboundWebhookError>> {
        let scope = scope.to_owned();
        let event_id = event_id.to_owned();
        Box::pin(async move {
            let now_ms = current_time_ms();
            let expires_at_ms = now_ms.saturating_add(kxed_utils::time::duration_ms_i64(ttl));
            claim_inbound_dedupe_in_tx(
                &self.database,
                &self.table,
                &scope,
                &event_id,
                now_ms,
                expires_at_ms,
            )
            .await
        })
    }
}

/// 在外部事务（或连接）内以唯一键原子抢占 `(scope, event_id)`；若旧记录已过期则原子续期并重新占领，未过期返回 `Duplicate`。
#[cfg(feature = "webhook-sql")]
pub async fn claim_inbound_dedupe_in_tx<C: ConnectionTrait>(
    conn: &C,
    table: &str,
    scope: &str,
    event_id: &str,
    now_ms: i64,
    expires_at_ms: i64,
) -> Result<InboundClaimOutcome, InboundWebhookError> {
    validate_dedupe_table(table)?;
    let backend = conn.get_database_backend();
    let sql = format!(
        "INSERT INTO {table} (scope, event_id, received_at_ms, expires_at_ms) \
         VALUES (?, ?, ?, ?)"
    );
    let stmt = statement(
        backend,
        &sql,
        vec![
            Value::from(scope),
            Value::from(event_id),
            Value::from(now_ms),
            Value::from(expires_at_ms),
        ],
    );
    match conn.execute_raw(stmt).await {
        Ok(_) => Ok(InboundClaimOutcome::Claimed),
        Err(err) if is_duplicate_key_error(&err) => {
            let reclaim_sql = format!(
                "UPDATE {table} SET received_at_ms = ?, expires_at_ms = ? \
                 WHERE scope = ? AND event_id = ? AND expires_at_ms <= ?"
            );
            let reclaimed = conn
                .execute_raw(statement(
                    backend,
                    &reclaim_sql,
                    vec![
                        Value::from(now_ms),
                        Value::from(expires_at_ms),
                        Value::from(scope),
                        Value::from(event_id),
                        Value::from(now_ms),
                    ],
                ))
                .await
                .map_err(|e| InboundWebhookError::Store(e.to_string()))?;
            if reclaimed.rows_affected() > 0 {
                Ok(InboundClaimOutcome::Claimed)
            } else {
                Ok(InboundClaimOutcome::Duplicate)
            }
        }
        Err(err) => Err(InboundWebhookError::Store(err.to_string())),
    }
}

/// 分批删除已过期的入站去重记录（`expires_at_ms <= now_ms`），兼容 SQLite、PostgreSQL、MySQL 与 TiDB 且避免长事务全表锁。
#[cfg(feature = "webhook-sql")]
pub async fn prune_expired_inbound_dedupe<C: ConnectionTrait>(
    conn: &C,
    table: &str,
    now_ms: i64,
    limit: u32,
) -> Result<u64, InboundWebhookError> {
    validate_dedupe_table(table)?;
    if limit == 0 {
        return Ok(0);
    }
    let backend = conn.get_database_backend();
    let select_sql = format!(
        "SELECT scope, event_id FROM {table} WHERE expires_at_ms <= ? ORDER BY expires_at_ms ASC LIMIT ?"
    );
    let rows = conn
        .query_all_raw(statement(
            backend,
            &select_sql,
            vec![Value::from(now_ms), Value::from(i64::from(limit))],
        ))
        .await
        .map_err(|err| InboundWebhookError::Store(err.to_string()))?;
    if rows.is_empty() {
        return Ok(0);
    }
    let mut deleted = 0_u64;
    let delete_sql =
        format!("DELETE FROM {table} WHERE scope = ? AND event_id = ? AND expires_at_ms <= ?");
    for row in rows {
        let scope: String = row
            .try_get_by_index(0)
            .map_err(|err| InboundWebhookError::Store(err.to_string()))?;
        let event_id: String = row
            .try_get_by_index(1)
            .map_err(|err| InboundWebhookError::Store(err.to_string()))?;
        let res = conn
            .execute_raw(statement(
                backend,
                &delete_sql,
                vec![
                    Value::from(scope),
                    Value::from(event_id),
                    Value::from(now_ms),
                ],
            ))
            .await
            .map_err(|err| InboundWebhookError::Store(err.to_string()))?;
        deleted = deleted.saturating_add(res.rows_affected());
    }
    Ok(deleted)
}

#[cfg(feature = "webhook-sql")]
fn is_duplicate_key_error(err: &DbErr) -> bool {
    let text = err.to_string().to_ascii_lowercase();
    text.contains("unique constraint")
        || text.contains("duplicate entry")
        || text.contains("duplicate key")
        || text.contains("1062")
        || text.contains("23505")
}

#[cfg(feature = "webhook-sql")]
pub(super) fn validate_dedupe_table(table: &str) -> Result<(), InboundWebhookError> {
    validate_table_name(table).map_err(|err| InboundWebhookError::Store(err.to_string()))
}

#[cfg(feature = "webhook-sql")]
fn current_time_ms() -> i64 {
    kxed_core::clock::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, kxed_utils::time::duration_ms_i64)
}
