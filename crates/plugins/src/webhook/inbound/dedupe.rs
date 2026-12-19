//! 入站 Webhook 幂等去重存储：支持内存实现与 SeaORM 跨方言事务内去重抢占。

use super::InboundWebhookError;
use futures_util::future::BoxFuture;
use parking_lot::Mutex;
use std::collections::HashMap;
use std::time::{Duration, Instant};

#[cfg(feature = "webhook-sql")]
use super::super::tables::WebhookTables;
#[cfg(feature = "webhook-sql")]
use crate::outbox::sql::MYSQL_OPTIONS;
#[cfg(feature = "webhook-sql")]
use crate::seaorm::sql::statement;
#[cfg(feature = "webhook-sql")]
use crate::seaorm::{dialect, SqlDialect};
#[cfg(feature = "webhook-sql")]
use sea_orm::{ConnectionTrait, DatabaseConnection, DbErr, Value};
#[cfg(feature = "webhook-sql")]
use sea_orm_migration::{MigrationName, MigrationTrait, SchemaManager};

/// 入站去重默认 SQL 表名。
#[cfg(feature = "webhook-sql")]
pub const WEBHOOK_INBOUND_DEDUPE_TABLE: &str = "kxed_webhook_inbound_dedupe";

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

    pub fn table(&self) -> &str {
        &self.table
    }

    /// 幂等建表，适用于 SQLite、PostgreSQL、MySQL 与 TiDB。
    pub async fn migrate(database: &DatabaseConnection) -> Result<(), DbErr> {
        Self::migrate_table(database, WEBHOOK_INBOUND_DEDUPE_TABLE).await
    }

    pub async fn migrate_table(database: &DatabaseConnection, table: &str) -> Result<(), DbErr> {
        validate_dedupe_table(table).map_err(|err| DbErr::Custom(err.to_string()))?;
        let sql_dialect = dialect(database).await?;
        let ddl = create_dedupe_table_ddl(sql_dialect, table);
        database.execute_unprepared(&ddl).await?;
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
            let expires_at_ms = now_ms.saturating_add(ttl.as_millis().min(i64::MAX as u128) as i64);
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

/// 在外部事务（或连接）内以唯一键原子抢占 `(scope, event_id)`；重复时返回 `Duplicate` 不抛 500。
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
        Err(err) if is_duplicate_key_error(&err) => Ok(InboundClaimOutcome::Duplicate),
        Err(err) => Err(InboundWebhookError::Store(err.to_string())),
    }
}

/// 返回入站去重表的 SeaORM 建表与注释补齐迁移，可并入应用 `Migrator::migrations()`。
#[cfg(feature = "webhook-sql")]
pub fn inbound_dedupe_migrations(table: Option<&str>) -> Vec<Box<dyn MigrationTrait>> {
    let table = table.unwrap_or(WEBHOOK_INBOUND_DEDUPE_TABLE).to_owned();
    let migration_name = format!("m20261216_000001_{table}");
    let comments_name = format!("m20261220_000009_{table}_comments");
    vec![
        Box::new(InboundDedupeMigration {
            table: table.clone(),
            migration_name,
        }),
        Box::new(InboundDedupeComments {
            table,
            migration_name: comments_name,
        }),
    ]
}

#[cfg(feature = "webhook-sql")]
struct InboundDedupeComments {
    table: String,
    migration_name: String,
}

#[cfg(feature = "webhook-sql")]
impl MigrationName for InboundDedupeComments {
    fn name(&self) -> &str {
        &self.migration_name
    }
}

#[cfg(feature = "webhook-sql")]
#[sea_orm_migration::async_trait::async_trait]
impl MigrationTrait for InboundDedupeComments {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        validate_dedupe_table(&self.table).map_err(|err| DbErr::Custom(err.to_string()))?;
        let db = manager.get_connection();
        let sql_dialect = dialect(db).await?;
        super::super::sql_comments::ensure_dedupe_comments(db, sql_dialect, &self.table).await
    }

    async fn down(&self, _manager: &SchemaManager) -> Result<(), DbErr> {
        Ok(())
    }
}

#[cfg(feature = "webhook-sql")]
struct InboundDedupeMigration {
    table: String,
    migration_name: String,
}

#[cfg(feature = "webhook-sql")]
impl MigrationName for InboundDedupeMigration {
    fn name(&self) -> &str {
        &self.migration_name
    }
}

#[cfg(feature = "webhook-sql")]
#[sea_orm_migration::async_trait::async_trait]
impl MigrationTrait for InboundDedupeMigration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        validate_dedupe_table(&self.table).map_err(|err| DbErr::Custom(err.to_string()))?;
        let db = manager.get_connection();
        let sql_dialect = dialect(db).await?;
        db.execute_unprepared(&create_dedupe_table_ddl(sql_dialect, &self.table))
            .await?;
        super::super::sql_comments::ensure_dedupe_comments(db, sql_dialect, &self.table).await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        validate_dedupe_table(&self.table).map_err(|err| DbErr::Custom(err.to_string()))?;
        manager
            .get_connection()
            .execute_unprepared(&format!("DROP TABLE IF EXISTS {}", self.table))
            .await?;
        Ok(())
    }
}

#[cfg(feature = "webhook-sql")]
fn create_dedupe_table_ddl(sql_dialect: SqlDialect, table: &str) -> String {
    if sql_dialect.is_mysql_family() {
        use crate::seaorm::sql::comments::{column_comment, table_comment};
        format!(
            "CREATE TABLE IF NOT EXISTS {table} (\
                scope VARCHAR(128) NOT NULL{}, \
                event_id VARCHAR(191) NOT NULL{}, \
                received_at_ms BIGINT NOT NULL{}, \
                expires_at_ms BIGINT NOT NULL{}, \
                PRIMARY KEY (scope, event_id), \
                INDEX idx_{table}_expires (expires_at_ms){}\
            ){MYSQL_OPTIONS}{}",
            column_comment(sql_dialect, "去重范围，区分不同来源或接入点"),
            column_comment(sql_dialect, "外部事件 ID"),
            column_comment(sql_dialect, "首次接收时刻，Unix 毫秒 UTC"),
            column_comment(sql_dialect, "去重记录过期时刻，Unix 毫秒 UTC"),
            column_comment(sql_dialect, "按过期时刻清理入站去重记录"),
            table_comment(
                sql_dialect,
                super::super::sql_comments::DEDUPE_TABLE_COMMENT
            )
        )
    } else {
        format!(
            "CREATE TABLE IF NOT EXISTS {table} (\
                scope TEXT NOT NULL, \
                event_id TEXT NOT NULL, \
                received_at_ms BIGINT NOT NULL, \
                expires_at_ms BIGINT NOT NULL, \
                PRIMARY KEY (scope, event_id)\
            )"
        )
    }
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
fn validate_dedupe_table(table: &str) -> Result<(), InboundWebhookError> {
    WebhookTables {
        outbox: table.to_owned(),
    }
    .validate()
    .map_err(|err| InboundWebhookError::Store(err.to_string()))
}

#[cfg(feature = "webhook-sql")]
fn current_time_ms() -> i64 {
    kxed_core::clock::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis().min(i64::MAX as u128) as i64)
}
