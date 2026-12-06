//! 基于 SeaORM 的持久化 Signed Webhook Outbox 存储（开启 `reliable-push-sql` feature 可用）。

use super::types::{
    WebhookAttemptRecord, WebhookDeliveryStatus, WebhookOutboxError, WebhookOutboxRecord,
    WebhookOutboxStore,
};
use crate::seaorm::sql::statement;
use crate::seaorm::{dialect, schema_current, SqlDialect};
use futures_util::future::BoxFuture;
use sea_orm::{ConnectionTrait, DatabaseConnection, DbErr, QueryResult, Value};
use sea_orm_migration::{MigrationName, MigrationTrait, SchemaManager};
use std::collections::BTreeMap;

/// Webhook Outbox 持久化表名。
pub const WEBHOOK_OUTBOX_TABLE: &str = "kxed_webhook_outbox";
const OUTBOX_DUE_INDEX: &str = "kxed_webhook_outbox_due";

/// 基于 `SeaOrmPlugin` 的持久化 Webhook Outbox 存储；仅保存脱敏请求头与脱敏留痕，绝不落明文密钥。
#[derive(Clone, Debug)]
pub struct SqlWebhookOutboxStore {
    database: DatabaseConnection,
}

impl SqlWebhookOutboxStore {
    pub fn new(database: DatabaseConnection) -> Self {
        Self { database }
    }

    /// 幂等建表与索引，适用于 SQLite、PostgreSQL、MySQL 与 TiDB。
    pub async fn migrate(database: &DatabaseConnection) -> Result<(), DbErr> {
        let probes = [
            "SELECT id, url, event_type, payload, headers_masked, status, attempts, \
             next_attempt_at_ms, last_status_code, last_error, attempt_history, \
             created_at_ms, updated_at_ms FROM kxed_webhook_outbox WHERE 1 = 0",
        ];
        let sql_dialect = dialect(database).await?;
        if schema_current(database, &probes, &[OUTBOX_DUE_INDEX]).await? {
            return Ok(());
        }
        execute_create(database, sql_dialect).await
    }
}

/// 返回 Webhook Outbox 表的 SeaORM 迁移条目，可并入应用 `Migrator::migrations()`。
pub fn webhook_outbox_migrations() -> Vec<Box<dyn MigrationTrait>> {
    vec![Box::new(WebhookOutboxTable)]
}

struct WebhookOutboxTable;

impl MigrationName for WebhookOutboxTable {
    fn name(&self) -> &str {
        "m20261206_000001_kxed_webhook_outbox"
    }
}

#[sea_orm_migration::async_trait::async_trait]
impl MigrationTrait for WebhookOutboxTable {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        let sql_dialect = dialect(db).await?;
        execute_create(db, sql_dialect).await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared(&format!("DROP TABLE IF EXISTS {WEBHOOK_OUTBOX_TABLE}"))
            .await?;
        Ok(())
    }
}

async fn execute_create(
    connection: &impl ConnectionTrait,
    sql_dialect: SqlDialect,
) -> Result<(), DbErr> {
    let mysql = sql_dialect.is_mysql_family();
    let create = if mysql {
        format!(
            "CREATE TABLE IF NOT EXISTS {WEBHOOK_OUTBOX_TABLE} (\
                id VARCHAR(128) NOT NULL PRIMARY KEY, \
                url VARCHAR(2048) NOT NULL, \
                event_type VARCHAR(255) NOT NULL, \
                payload MEDIUMBLOB NOT NULL, \
                headers_masked TEXT NOT NULL, \
                status VARCHAR(32) NOT NULL, \
                attempts INT NOT NULL DEFAULT 0, \
                next_attempt_at_ms BIGINT NOT NULL, \
                last_status_code INT NULL, \
                last_error TEXT NULL, \
                attempt_history MEDIUMTEXT NOT NULL, \
                created_at_ms BIGINT NOT NULL, \
                updated_at_ms BIGINT NOT NULL, \
                INDEX {OUTBOX_DUE_INDEX} (status, next_attempt_at_ms)\
            ) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_bin"
        )
    } else {
        format!(
            "CREATE TABLE IF NOT EXISTS {WEBHOOK_OUTBOX_TABLE} (\
                id TEXT NOT NULL PRIMARY KEY, \
                url TEXT NOT NULL, \
                event_type TEXT NOT NULL, \
                payload BLOB NOT NULL, \
                headers_masked TEXT NOT NULL, \
                status TEXT NOT NULL, \
                attempts INTEGER NOT NULL DEFAULT 0, \
                next_attempt_at_ms BIGINT NOT NULL, \
                last_status_code INTEGER NULL, \
                last_error TEXT NULL, \
                attempt_history TEXT NOT NULL, \
                created_at_ms BIGINT NOT NULL, \
                updated_at_ms BIGINT NOT NULL\
            )"
        )
    };
    let create = if sql_dialect == SqlDialect::Postgres {
        create.replace("payload BLOB NOT NULL", "payload BYTEA NOT NULL")
    } else {
        create
    };
    connection.execute_unprepared(&create).await?;
    if !mysql {
        connection
            .execute_unprepared(&format!(
                "CREATE INDEX IF NOT EXISTS {OUTBOX_DUE_INDEX} ON {WEBHOOK_OUTBOX_TABLE} (status, next_attempt_at_ms)"
            ))
            .await?;
    }
    Ok(())
}

impl WebhookOutboxStore for SqlWebhookOutboxStore {
    fn enqueue(
        &self,
        record: WebhookOutboxRecord,
    ) -> BoxFuture<'_, Result<(), WebhookOutboxError>> {
        Box::pin(async move {
            let backend = self.database.get_database_backend();
            let headers_json = serde_json::to_string(&record.headers_masked).map_err(store_err)?;
            let history_json = serde_json::to_string(&record.attempt_history).map_err(store_err)?;
            let sql = format!(
                "INSERT INTO {WEBHOOK_OUTBOX_TABLE} \
                 (id, url, event_type, payload, headers_masked, status, attempts, next_attempt_at_ms, \
                  last_status_code, last_error, attempt_history, created_at_ms, updated_at_ms) \
                 VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)"
            );
            let stmt = statement(
                backend,
                &sql,
                vec![
                    record.id.into(),
                    record.url.into(),
                    record.event_type.into(),
                    record.payload.into(),
                    headers_json.into(),
                    record.status.as_str().into(),
                    (record.attempts as i32).into(),
                    record.next_attempt_at_ms.into(),
                    record.last_status_code.map(i32::from).into(),
                    record.last_error.into(),
                    history_json.into(),
                    record.created_at_ms.into(),
                    record.updated_at_ms.into(),
                ],
            );
            self.database.execute_raw(stmt).await.map_err(store_err)?;
            Ok(())
        })
    }

    fn claim_due(
        &self,
        now_ms: i64,
        limit: usize,
    ) -> BoxFuture<'_, Result<Vec<WebhookOutboxRecord>, WebhookOutboxError>> {
        Box::pin(async move {
            let backend = self.database.get_database_backend();
            let sql = format!(
                "SELECT id, url, event_type, payload, headers_masked, status, attempts, \
                 next_attempt_at_ms, last_status_code, last_error, attempt_history, \
                 created_at_ms, updated_at_ms FROM {WEBHOOK_OUTBOX_TABLE} \
                 WHERE status = ? AND next_attempt_at_ms <= ? \
                 ORDER BY next_attempt_at_ms ASC, created_at_ms ASC LIMIT ?"
            );
            let stmt = statement(
                backend,
                &sql,
                vec![
                    WebhookDeliveryStatus::Pending.as_str().into(),
                    now_ms.into(),
                    (limit.min(i64::MAX as usize) as i64).into(),
                ],
            );
            let rows = self.database.query_all_raw(stmt).await.map_err(store_err)?;
            rows.iter().map(decode_row).collect()
        })
    }

    fn mark_delivered(
        &self,
        id: &str,
        attempt: WebhookAttemptRecord,
    ) -> BoxFuture<'_, Result<(), WebhookOutboxError>> {
        let id = id.to_owned();
        Box::pin(async move {
            self.update_outcome(&id, WebhookDeliveryStatus::Delivered, None, attempt)
                .await
        })
    }

    fn schedule_retry(
        &self,
        id: &str,
        next_attempt_at_ms: i64,
        attempt: WebhookAttemptRecord,
    ) -> BoxFuture<'_, Result<(), WebhookOutboxError>> {
        let id = id.to_owned();
        Box::pin(async move {
            self.update_outcome(
                &id,
                WebhookDeliveryStatus::Pending,
                Some(next_attempt_at_ms),
                attempt,
            )
            .await
        })
    }

    fn mark_dead_letter(
        &self,
        id: &str,
        attempt: WebhookAttemptRecord,
    ) -> BoxFuture<'_, Result<(), WebhookOutboxError>> {
        let id = id.to_owned();
        Box::pin(async move {
            self.update_outcome(&id, WebhookDeliveryStatus::DeadLetter, None, attempt)
                .await
        })
    }

    fn get(
        &self,
        id: &str,
    ) -> BoxFuture<'_, Result<Option<WebhookOutboxRecord>, WebhookOutboxError>> {
        let id = id.to_owned();
        Box::pin(async move {
            let backend = self.database.get_database_backend();
            let sql = format!(
                "SELECT id, url, event_type, payload, headers_masked, status, attempts, \
                 next_attempt_at_ms, last_status_code, last_error, attempt_history, \
                 created_at_ms, updated_at_ms FROM {WEBHOOK_OUTBOX_TABLE} WHERE id = ?"
            );
            let stmt = statement(backend, &sql, vec![id.into()]);
            let row = self.database.query_one_raw(stmt).await.map_err(store_err)?;
            row.as_ref().map(decode_row).transpose()
        })
    }
}

impl SqlWebhookOutboxStore {
    async fn update_outcome(
        &self,
        id: &str,
        status: WebhookDeliveryStatus,
        next_attempt_at_ms: Option<i64>,
        attempt: WebhookAttemptRecord,
    ) -> Result<(), WebhookOutboxError> {
        let mut current = self.get(id).await?.ok_or_else(|| {
            WebhookOutboxError::Store(format!("webhook outbox record `{id}` not found"))
        })?;
        current.attempt_history.push(attempt.clone());
        let history_json = serde_json::to_string(&current.attempt_history).map_err(store_err)?;
        let backend = self.database.get_database_backend();
        let next_ms = next_attempt_at_ms.unwrap_or(current.next_attempt_at_ms);
        let sql = format!(
            "UPDATE {WEBHOOK_OUTBOX_TABLE} \
             SET status = ?, attempts = ?, next_attempt_at_ms = ?, last_status_code = ?, \
                 last_error = ?, attempt_history = ?, updated_at_ms = ? \
             WHERE id = ?"
        );
        let stmt = statement(
            backend,
            &sql,
            vec![
                status.as_str().into(),
                (attempt.attempt as i32).into(),
                next_ms.into(),
                attempt.status_code.map(i32::from).into(),
                attempt.error.into(),
                history_json.into(),
                attempt.attempted_at_ms.into(),
                Value::from(id.to_owned()),
            ],
        );
        self.database.execute_raw(stmt).await.map_err(store_err)?;
        Ok(())
    }
}

fn decode_row(row: &QueryResult) -> Result<WebhookOutboxRecord, WebhookOutboxError> {
    let status_raw: String = row.try_get("", "status").map_err(store_err)?;
    let status = WebhookDeliveryStatus::parse(&status_raw)
        .ok_or_else(|| WebhookOutboxError::Store(format!("unknown status `{status_raw}`")))?;
    let headers_json: String = row.try_get("", "headers_masked").map_err(store_err)?;
    let history_json: String = row.try_get("", "attempt_history").map_err(store_err)?;
    let headers_masked: BTreeMap<String, String> =
        serde_json::from_str(&headers_json).map_err(store_err)?;
    let attempt_history: Vec<WebhookAttemptRecord> =
        serde_json::from_str(&history_json).map_err(store_err)?;
    let attempts: i32 = row.try_get("", "attempts").map_err(store_err)?;
    let last_status: Option<i32> = row.try_get("", "last_status_code").map_err(store_err)?;
    Ok(WebhookOutboxRecord {
        id: row.try_get("", "id").map_err(store_err)?,
        url: row.try_get("", "url").map_err(store_err)?,
        event_type: row.try_get("", "event_type").map_err(store_err)?,
        payload: row.try_get("", "payload").map_err(store_err)?,
        headers_masked,
        status,
        attempts: u32::try_from(attempts).unwrap_or_default(),
        next_attempt_at_ms: row.try_get("", "next_attempt_at_ms").map_err(store_err)?,
        last_status_code: last_status.and_then(|code| u16::try_from(code).ok()),
        last_error: row.try_get("", "last_error").map_err(store_err)?,
        attempt_history,
        created_at_ms: row.try_get("", "created_at_ms").map_err(store_err)?,
        updated_at_ms: row.try_get("", "updated_at_ms").map_err(store_err)?,
    })
}

fn store_err(error: impl std::fmt::Display) -> WebhookOutboxError {
    WebhookOutboxError::Store(error.to_string())
}
