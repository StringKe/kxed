//! 基于 SeaORM 的持久化 Signed Webhook Outbox 存储（开启 `reliable-push-sql` feature 可用）。

use super::sql_schema::migrate_table;
pub use super::sql_schema::{webhook_outbox_migrations, WEBHOOK_OUTBOX_TABLE};
use super::types::{
    WebhookAttemptRecord, WebhookDeliveryStatus, WebhookOutboxError, WebhookOutboxRecord,
    WebhookOutboxStore,
};
use crate::seaorm::sql::statement;
use futures_util::future::BoxFuture;
use sea_orm::{ConnectionTrait, DatabaseConnection, DbErr, QueryResult, Value};
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

const DEFAULT_LEASE_DURATION_MS: i64 = 30_000;
const RECORD_COLUMNS: &str = "id, url, event_type, payload, headers_masked, status, attempts, \
    next_attempt_at_ms, last_status_code, last_error, attempt_history, created_at_ms, updated_at_ms";

static INSTANCE_SEQ: AtomicU64 = AtomicU64::new(1);
static LEASE_SEQ: AtomicU64 = AtomicU64::new(1);

/// 基于 `SeaOrmPlugin` 的持久化 Webhook Outbox 存储；仅保存脱敏请求头与脱敏留痕，绝不落明文密钥。
#[derive(Clone, Debug)]
pub struct SqlWebhookOutboxStore {
    database: DatabaseConnection,
    lease_owner: String,
    lease_duration_ms: i64,
}

impl SqlWebhookOutboxStore {
    /// 构造持久化存储实例，自动分配唯一租约拥有者标识与默认 30 秒租约时长。
    pub fn new(database: DatabaseConnection) -> Self {
        let seq = INSTANCE_SEQ.fetch_add(1, Ordering::Relaxed);
        Self {
            database,
            lease_owner: format!("wh_outbox_{seq}"),
            lease_duration_ms: DEFAULT_LEASE_DURATION_MS,
        }
    }

    /// 显式指定多副本场景下的租约拥有者前缀。
    #[must_use]
    pub fn with_lease_owner(mut self, owner: impl Into<String>) -> Self {
        let owner = owner.into();
        if !owner.trim().is_empty() {
            self.lease_owner = owner;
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

    /// 幂等建表与索引，适用于 SQLite、PostgreSQL、MySQL 与 TiDB。
    pub async fn migrate(database: &DatabaseConnection) -> Result<(), DbErr> {
        migrate_table(database).await
    }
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
                  lease_owner, lease_until_ms, last_status_code, last_error, attempt_history, \
                  created_at_ms, updated_at_ms) \
                 VALUES (?, ?, ?, ?, ?, ?, ?, ?, NULL, NULL, ?, ?, ?, ?, ?)"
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
            if limit == 0 {
                return Ok(Vec::new());
            }
            let backend = self.database.get_database_backend();
            let pending = WebhookDeliveryStatus::Pending.as_str();
            let candidate_sql = format!(
                "SELECT id FROM {WEBHOOK_OUTBOX_TABLE} \
                 WHERE status = ? AND next_attempt_at_ms <= ? \
                   AND (lease_until_ms IS NULL OR lease_until_ms <= ?) \
                 ORDER BY next_attempt_at_ms ASC, created_at_ms ASC LIMIT ?"
            );
            let candidate_stmt = statement(
                backend,
                &candidate_sql,
                vec![
                    pending.into(),
                    now_ms.into(),
                    now_ms.into(),
                    (limit.min(i64::MAX as usize) as i64).into(),
                ],
            );
            let candidate_rows = self
                .database
                .query_all_raw(candidate_stmt)
                .await
                .map_err(store_err)?;
            if candidate_rows.is_empty() {
                return Ok(Vec::new());
            }
            let ids: Vec<String> = candidate_rows
                .iter()
                .map(|row| row.try_get("", "id").map_err(store_err))
                .collect::<Result<_, _>>()?;

            let claim_token = format!(
                "{}:{}",
                self.lease_owner,
                LEASE_SEQ.fetch_add(1, Ordering::Relaxed)
            );
            let lease_until_ms = now_ms.saturating_add(self.lease_duration_ms);
            let placeholders = vec!["?"; ids.len()].join(", ");
            let update_sql = format!(
                "UPDATE {WEBHOOK_OUTBOX_TABLE} \
                 SET lease_owner = ?, lease_until_ms = ? \
                 WHERE status = ? AND (lease_until_ms IS NULL OR lease_until_ms <= ?) \
                   AND id IN ({placeholders})"
            );
            let mut update_values = Vec::with_capacity(4 + ids.len());
            update_values.push(Value::from(claim_token.clone()));
            update_values.push(Value::from(lease_until_ms));
            update_values.push(Value::from(pending));
            update_values.push(Value::from(now_ms));
            for id in ids {
                update_values.push(Value::from(id));
            }
            let update_stmt = statement(backend, &update_sql, update_values);
            let updated = self
                .database
                .execute_raw(update_stmt)
                .await
                .map_err(store_err)?;
            if updated.rows_affected() == 0 {
                return Ok(Vec::new());
            }

            let fetch_sql = format!(
                "SELECT {RECORD_COLUMNS} FROM {WEBHOOK_OUTBOX_TABLE} \
                 WHERE status = ? AND lease_owner = ? \
                 ORDER BY next_attempt_at_ms ASC, created_at_ms ASC"
            );
            let fetch_stmt = statement(
                backend,
                &fetch_sql,
                vec![pending.into(), claim_token.into()],
            );
            let rows = self
                .database
                .query_all_raw(fetch_stmt)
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
            let sql = format!("SELECT {RECORD_COLUMNS} FROM {WEBHOOK_OUTBOX_TABLE} WHERE id = ?");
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
             SET status = ?, attempts = ?, next_attempt_at_ms = ?, \
                 lease_owner = NULL, lease_until_ms = NULL, \
                 last_status_code = ?, last_error = ?, attempt_history = ?, updated_at_ms = ? \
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
