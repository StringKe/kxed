use super::{
    SqlWebhookOutboxStore, WebhookAttemptRecord, WebhookDeliveryStatus, WebhookOutboxError,
    statement, store_err,
};
use futures_util::future::BoxFuture;
use sea_orm::{ConnectionTrait, Value};

impl SqlWebhookOutboxStore {
    pub(super) fn batch_owner(&self) -> Result<Option<&str>, WebhookOutboxError> {
        match &self.batch {
            Some(batch) => batch
                .get()
                .map(|owner| Some(owner.as_str()))
                .ok_or_else(|| WebhookOutboxError::Store("webhook batch not claimed".to_owned())),
            None => Ok(None),
        }
    }

    pub(super) fn guard_batch(
        &self,
        sql: &mut String,
        values: &mut Vec<Value>,
    ) -> Result<(), WebhookOutboxError> {
        if let Some(owner) = self.batch_owner()? {
            sql.push_str(" AND lease_owner = ?");
            values.push(owner.into());
        }
        Ok(())
    }

    pub(super) fn spawn_outcome(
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
