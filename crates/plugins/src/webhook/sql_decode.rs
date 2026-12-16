//! Signed Webhook Outbox SQL 行解码与错误转换辅助。

use super::types::{
    WebhookAttemptRecord, WebhookDeliveryStatus, WebhookOutboxError, WebhookOutboxRecord,
};
use sea_orm::QueryResult;
use std::collections::BTreeMap;

pub(super) fn decode_row(row: &QueryResult) -> Result<WebhookOutboxRecord, WebhookOutboxError> {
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
        request_id: row.try_get("", "request_id").map_err(store_err)?,
        traceparent: row.try_get("", "traceparent").map_err(store_err)?,
        partition_key: row.try_get("", "partition_key").ok().flatten(),
    })
}

pub(super) fn store_err(error: impl std::fmt::Display) -> WebhookOutboxError {
    WebhookOutboxError::Store(error.to_string())
}
