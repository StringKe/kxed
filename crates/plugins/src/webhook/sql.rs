//! 基于 SeaORM 与统一 `outbox::sql` 底座的持久化 Signed Webhook Outbox 存储（开启 `webhook-sql` feature 可用）。

use super::sql_decode::{decode_row, store_err};
use super::sql_schema::migrate_table;
pub use super::sql_schema::{webhook_outbox_migrations, webhook_outbox_migrations_with_tables};
use super::tables::{WebhookTables, WebhookTablesError};
use super::types::{
    WebhookAttemptRecord, WebhookDeliveryStatus, WebhookOutboxError, WebhookOutboxRecord,
    WebhookOutboxStore,
};
use crate::outbox::LeaseOwner;
use crate::seaorm::sql::{placeholders, statement};
use futures_util::future::BoxFuture;
use sea_orm::{ConnectionTrait, DatabaseConnection, DbErr, Value};
use std::sync::OnceLock;
use std::time::Duration;

const DEFAULT_LEASE_DURATION_MS: i64 = 30_000;
const RECORD_COLUMNS: &str = "id, url, event_type, payload, headers_masked, status, attempts, \
    next_attempt_at_ms, last_status_code, last_error, attempt_history, created_at_ms, \
    updated_at_ms, request_id, traceparent, partition_key";
const ORDER_BY: &str = "next_attempt_at_ms ASC, created_at_ms ASC";

/// 基于 `SeaOrmPlugin` 的持久化 Webhook Outbox 存储；仅保存脱敏请求头与脱敏留痕，绝不落明文密钥。
#[derive(Clone, Debug)]
pub struct SqlWebhookOutboxStore {
    database: DatabaseConnection,
    lease_owner: LeaseOwner,
    batch: Option<OnceLock<String>>,
    lease_duration_ms: i64,
    tables: WebhookTables,
}

impl SqlWebhookOutboxStore {
    /// 构造持久化存储实例，自动分配唯一租约拥有者标识、默认 30 秒租约时长与默认 `kxed_webhook_outbox` 表名。
    pub fn new(database: DatabaseConnection) -> Self {
        Self {
            database,
            lease_owner: LeaseOwner::generated("wh_outbox"),
            batch: None,
            lease_duration_ms: DEFAULT_LEASE_DURATION_MS,
            tables: WebhookTables::default(),
        }
    }

    /// 配置自定义表名，严格校验标识符格式。
    pub fn with_tables(mut self, tables: WebhookTables) -> Result<Self, WebhookTablesError> {
        tables.validate()?;
        self.tables = tables;
        Ok(self)
    }

    /// 返回当前生效的表名配置。
    pub fn tables(&self) -> &WebhookTables {
        &self.tables
    }

    /// 显式指定多副本场景下的租约拥有者前缀。
    #[must_use]
    pub fn with_lease_owner(mut self, owner: impl Into<String>) -> Self {
        let owner = owner.into();
        if !owner.trim().is_empty() {
            self.lease_owner = LeaseOwner::with_prefix(owner);
        }
        self
    }

    /// 配置单次认领的租约时长（最小 1 毫秒）；超时未结算的行将自动被其他副本回收。
    #[must_use]
    pub fn with_lease_duration(mut self, duration: Duration) -> Self {
        let ms = duration.as_millis().min(i64::MAX as u128) as i64;
        self.lease_duration_ms = ms.max(1);
        self
    }

    /// 幂等建表与索引（默认表名 `kxed_webhook_outbox`），适用于 SQLite、PostgreSQL、MySQL 与 TiDB。
    pub async fn migrate(database: &DatabaseConnection) -> Result<(), DbErr> {
        Self::migrate_with_tables(database, &WebhookTables::default()).await
    }

    /// 幂等建立自定义表名 [`WebhookTables`] 对应的表与索引。
    pub async fn migrate_with_tables(
        database: &DatabaseConnection,
        tables: &WebhookTables,
    ) -> Result<(), DbErr> {
        migrate_table(database, tables).await
    }
}

impl WebhookOutboxStore for SqlWebhookOutboxStore {
    fn delivery_batch(&self) -> Option<Box<dyn WebhookOutboxStore + '_>> {
        Some(Box::new(Self {
            batch: Some(OnceLock::new()),
            ..self.clone()
        }))
    }

    fn enqueue(
        &self,
        record: WebhookOutboxRecord,
    ) -> BoxFuture<'_, Result<(), WebhookOutboxError>> {
        Box::pin(async move {
            let table = &self.tables.outbox;
            let backend = self.database.get_database_backend();
            let headers_json = serde_json::to_string(&record.headers_masked).map_err(store_err)?;
            let history_json = serde_json::to_string(&record.attempt_history).map_err(store_err)?;
            let sql = format!(
                "INSERT INTO {table} \
                 (id, url, event_type, payload, headers_masked, status, attempts, next_attempt_at_ms, \
                  lease_owner, lease_until_ms, last_status_code, last_error, attempt_history, \
                  created_at_ms, updated_at_ms, request_id, traceparent, partition_key) \
                 VALUES (?, ?, ?, ?, ?, ?, ?, ?, NULL, NULL, ?, ?, ?, ?, ?, ?, ?, ?)"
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
                    record.request_id.into(),
                    record.traceparent.into(),
                    record.partition_key.into(),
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
            let limit = u32::try_from(limit).unwrap_or(u32::MAX);
            if limit == 0 {
                return Ok(Vec::new());
            }
            let table = &self.tables.outbox;
            let backend = self.database.get_database_backend();
            let claim_token = self.lease_owner.next_token();
            if let Some(batch) = &self.batch {
                batch.set(claim_token.clone()).map_err(|_| {
                    WebhookOutboxError::Store("webhook batch already claimed".to_owned())
                })?;
            }
            let lease_until_ms = now_ms.saturating_add(self.lease_duration_ms);
            let pending = WebhookDeliveryStatus::Pending.as_str();

            let cand_sql = format!(
                "SELECT id FROM {table} \
                 WHERE status = ? AND next_attempt_at_ms <= ? AND (lease_until_ms IS NULL OR lease_until_ms <= ?) \
                 ORDER BY {ORDER_BY} LIMIT ?"
            );
            let cand_rows = self
                .database
                .query_all_raw(statement(
                    backend,
                    &cand_sql,
                    vec![
                        Value::from(pending),
                        Value::from(now_ms),
                        Value::from(now_ms),
                        Value::from(i64::from(limit)),
                    ],
                ))
                .await
                .map_err(store_err)?;
            let ids: Vec<Value> = cand_rows
                .iter()
                .map(|row| row.try_get_by_index::<String>(0).map(Value::from))
                .collect::<Result<_, _>>()
                .map_err(store_err)?;
            if ids.is_empty() {
                return Ok(Vec::new());
            }

            let update_sql = format!(
                "UPDATE {table} SET lease_owner = ?, lease_until_ms = ? \
                 WHERE status = ? AND next_attempt_at_ms <= ? AND (lease_until_ms IS NULL OR lease_until_ms <= ?) \
                 AND id IN ({})",
                placeholders(ids.len())
            );
            let mut update_vals = vec![
                Value::from(claim_token.as_str()),
                Value::from(lease_until_ms),
                Value::from(pending),
                Value::from(now_ms),
                Value::from(now_ms),
            ];
            update_vals.extend(ids);
            let updated = self
                .database
                .execute_raw(statement(backend, &update_sql, update_vals))
                .await
                .map_err(store_err)?;
            if updated.rows_affected() == 0 {
                return Ok(Vec::new());
            }

            let read_sql = format!(
                "SELECT {RECORD_COLUMNS} FROM {table} WHERE status = ? AND lease_owner = ? ORDER BY {ORDER_BY}"
            );
            let rows = self
                .database
                .query_all_raw(statement(
                    backend,
                    &read_sql,
                    vec![Value::from(pending), Value::from(claim_token.as_str())],
                ))
                .await
                .map_err(store_err)?;
            rows.iter().map(decode_row).collect()
        })
    }

    fn mark_delivered(
        &self,
        id: &str,
        attempt: WebhookAttemptRecord,
    ) -> BoxFuture<'_, Result<(), WebhookOutboxError>> {
        self.spawn_outcome(id, WebhookDeliveryStatus::Delivered, None, attempt)
    }

    fn schedule_retry(
        &self,
        id: &str,
        next_attempt_at_ms: i64,
        attempt: WebhookAttemptRecord,
    ) -> BoxFuture<'_, Result<(), WebhookOutboxError>> {
        self.spawn_outcome(
            id,
            WebhookDeliveryStatus::Pending,
            Some(next_attempt_at_ms),
            attempt,
        )
    }

    fn mark_dead_letter(
        &self,
        id: &str,
        attempt: WebhookAttemptRecord,
    ) -> BoxFuture<'_, Result<(), WebhookOutboxError>> {
        self.spawn_outcome(id, WebhookDeliveryStatus::DeadLetter, None, attempt)
    }

    fn get(
        &self,
        id: &str,
    ) -> BoxFuture<'_, Result<Option<WebhookOutboxRecord>, WebhookOutboxError>> {
        let id = id.to_owned();
        Box::pin(async move {
            let table = &self.tables.outbox;
            let backend = self.database.get_database_backend();
            let sql = format!("SELECT {RECORD_COLUMNS} FROM {table} WHERE id = ?");
            let stmt = statement(backend, &sql, vec![id.into()]);
            let row = self.database.query_one_raw(stmt).await.map_err(store_err)?;
            row.as_ref().map(decode_row).transpose()
        })
    }

    fn release_claimed(&self, ids: &[String]) -> BoxFuture<'_, Result<(), WebhookOutboxError>> {
        let ids: Vec<String> = ids.to_vec();
        Box::pin(async move {
            if ids.is_empty() {
                return Ok(());
            }
            let table = &self.tables.outbox;
            let backend = self.database.get_database_backend();
            let mut sql = format!(
                "UPDATE {table} SET lease_owner = NULL, lease_until_ms = NULL \
                 WHERE status = ? AND id IN ({})",
                placeholders(ids.len())
            );
            let mut vals = vec![Value::from(WebhookDeliveryStatus::Pending.as_str())];
            vals.extend(ids.into_iter().map(Value::from));
            self.guard_batch(&mut sql, &mut vals)?;
            self.database
                .execute_raw(statement(backend, &sql, vals))
                .await
                .map_err(store_err)?;
            Ok(())
        })
    }
}

impl SqlWebhookOutboxStore {
    fn guard_batch(
        &self,
        sql: &mut String,
        values: &mut Vec<Value>,
    ) -> Result<(), WebhookOutboxError> {
        if let Some(batch) = &self.batch {
            let owner = batch
                .get()
                .ok_or_else(|| WebhookOutboxError::Store("webhook batch not claimed".to_owned()))?;
            sql.push_str(" AND lease_owner = ?");
            values.push(owner.as_str().into());
        }
        Ok(())
    }

    fn spawn_outcome(
        &self,
        id: &str,
        status: WebhookDeliveryStatus,
        next_attempt_at_ms: Option<i64>,
        attempt: WebhookAttemptRecord,
    ) -> BoxFuture<'_, Result<(), WebhookOutboxError>> {
        let id = id.to_owned();
        Box::pin(async move {
            let table = &self.tables.outbox;
            let backend = self.database.get_database_backend();
            let select_sql =
                format!("SELECT next_attempt_at_ms, attempt_history FROM {table} WHERE id = ?");
            let row = self
                .database
                .query_one_raw(statement(
                    backend,
                    &select_sql,
                    vec![Value::from(id.as_str())],
                ))
                .await
                .map_err(store_err)?
                .ok_or_else(|| {
                    WebhookOutboxError::Store(format!("webhook outbox record `{id}` not found"))
                })?;
            let current_next_ms: i64 = row.try_get("", "next_attempt_at_ms").map_err(store_err)?;
            let history_raw: String = row.try_get("", "attempt_history").map_err(store_err)?;
            let mut attempt_history: Vec<WebhookAttemptRecord> =
                serde_json::from_str(&history_raw).map_err(store_err)?;
            attempt_history.push(attempt.clone());
            let history_json = serde_json::to_string(&attempt_history).map_err(store_err)?;
            let next_ms = next_attempt_at_ms.unwrap_or(current_next_ms);
            let mut sql = format!(
                "UPDATE {table} SET status = ?, attempts = ?, next_attempt_at_ms = ?, \
                 lease_owner = NULL, lease_until_ms = NULL, last_status_code = ?, last_error = ?, \
                 attempt_history = ?, updated_at_ms = ? WHERE id = ?"
            );
            let mut values = vec![
                status.as_str().into(),
                (attempt.attempt as i32).into(),
                next_ms.into(),
                attempt.status_code.map(i32::from).into(),
                attempt.error.into(),
                history_json.into(),
                attempt.attempted_at_ms.into(),
                Value::from(id),
            ];
            self.guard_batch(&mut sql, &mut values)?;
            let stmt = statement(backend, &sql, values);
            let result = self.database.execute_raw(stmt).await.map_err(store_err)?;
            if self.batch.is_some() && result.rows_affected() != 1 {
                return Err(WebhookOutboxError::Store(
                    "webhook delivery no longer owns the lease".to_owned(),
                ));
            }
            Ok(())
        })
    }
}
