use crate::domain_events::error::DomainEventError;
use crate::domain_events::types::{OutboxRecord, OutboxStatus};
use crate::seaorm::sql::statement;
use sea_orm::{ConnectionTrait, DatabaseConnection, QueryResult, Value};

pub(crate) const OUTBOX_SELECT_COLS: &str = "id, event_id, source_service, event_name, \
    schema_version, idempotency_key, partition_key, entity_key, payload_json, occurred_at_ms, \
    source_updated_at_ms, status, attempts, max_attempts, next_attempt_at_ms, lease_owner, \
    lease_until_ms, last_error, created_at_ms, sent_at_ms, request_id, traceparent";

pub(crate) async fn list_dead_letters_sql(
    db: &DatabaseConnection,
    outbox_table: &str,
    limit: u32,
) -> Result<Vec<OutboxRecord>, DomainEventError> {
    let sql = format!(
        "SELECT {OUTBOX_SELECT_COLS} FROM {outbox_table} \
         WHERE status = 'dead_letter' ORDER BY id LIMIT ?"
    );
    let rows = db
        .query_all_raw(statement(
            db.get_database_backend(),
            &sql,
            vec![Value::from(i64::from(limit))],
        ))
        .await
        .map_err(|err| DomainEventError::store("list_dead_letters", err))?;
    rows.iter().map(decode_outbox_row).collect()
}

pub(crate) async fn retry_dead_letter_sql(
    db: &DatabaseConnection,
    outbox_table: &str,
    event_id: &str,
    now_ms: i64,
) -> Result<bool, DomainEventError> {
    let sql = format!(
        "UPDATE {outbox_table} \
         SET status = 'pending', attempts = 0, next_attempt_at_ms = ?, \
         lease_owner = NULL, lease_until_ms = 0, last_error = NULL \
         WHERE status = 'dead_letter' AND event_id = ?"
    );
    let res = db
        .execute_raw(statement(
            db.get_database_backend(),
            &sql,
            vec![Value::from(now_ms), Value::from(event_id)],
        ))
        .await
        .map_err(|err| DomainEventError::store("retry_dead_letter", err))?;
    Ok(res.rows_affected() > 0)
}

pub(crate) async fn retry_all_dead_letters_sql(
    db: &DatabaseConnection,
    outbox_table: &str,
    now_ms: i64,
) -> Result<u64, DomainEventError> {
    let sql = format!(
        "UPDATE {outbox_table} \
         SET status = 'pending', attempts = 0, next_attempt_at_ms = ?, \
         lease_owner = NULL, lease_until_ms = 0, last_error = NULL \
         WHERE status = 'dead_letter'"
    );
    let res = db
        .execute_raw(statement(
            db.get_database_backend(),
            &sql,
            vec![Value::from(now_ms)],
        ))
        .await
        .map_err(|err| DomainEventError::store("retry_all_dead_letters", err))?;
    Ok(res.rows_affected())
}

pub(crate) async fn list_sent_for_replay_sql(
    db: &DatabaseConnection,
    outbox_table: &str,
    event_name: &str,
    from_occurred_at_ms: Option<i64>,
    to_occurred_at_ms: Option<i64>,
    limit: u32,
) -> Result<Vec<OutboxRecord>, DomainEventError> {
    let mut sql = format!(
        "SELECT {OUTBOX_SELECT_COLS} FROM {outbox_table} \
         WHERE status = 'sent' AND event_name = ?"
    );
    let mut values = vec![Value::from(event_name)];
    if let Some(from) = from_occurred_at_ms {
        sql.push_str(" AND occurred_at_ms >= ?");
        values.push(Value::from(from));
    }
    if let Some(to) = to_occurred_at_ms {
        sql.push_str(" AND occurred_at_ms <= ?");
        values.push(Value::from(to));
    }
    sql.push_str(" ORDER BY occurred_at_ms ASC, id ASC LIMIT ?");
    values.push(Value::from(i64::from(limit)));
    let rows = db
        .query_all_raw(statement(db.get_database_backend(), &sql, values))
        .await
        .map_err(|err| DomainEventError::store("list_sent_for_replay", err))?;
    rows.iter().map(decode_outbox_row).collect()
}

pub(crate) fn decode_outbox_row(row: &QueryResult) -> Result<OutboxRecord, DomainEventError> {
    let status_raw = col_text(row, 11)?;
    let status = OutboxStatus::parse(&status_raw).ok_or_else(|| {
        DomainEventError::store("decode_outbox", format!("unknown status `{status_raw}`"))
    })?;
    Ok(OutboxRecord {
        id: col_i64(row, 0)?,
        event_id: col_text(row, 1)?,
        source_service: col_text(row, 2)?,
        event_name: col_text(row, 3)?,
        schema_version: col_u32(row, 4)?,
        idempotency_key: col_text(row, 5)?,
        partition_key: col_text(row, 6)?,
        entity_key: col_opt_text(row, 7)?,
        payload_json: col_text(row, 8)?,
        occurred_at_ms: col_i64(row, 9)?,
        source_updated_at_ms: col_i64(row, 10)?,
        status,
        attempts: col_u32(row, 12)?,
        max_attempts: col_u32(row, 13)?,
        next_attempt_at_ms: col_i64(row, 14)?,
        lease_owner: col_opt_text(row, 15)?,
        lease_until_ms: col_i64(row, 16)?,
        last_error: col_opt_text(row, 17)?,
        created_at_ms: col_i64(row, 18)?,
        sent_at_ms: col_opt_i64(row, 19)?,
        request_id: col_opt_text(row, 20)?,
        traceparent: col_opt_text(row, 21)?,
    })
}

pub(crate) fn col_i64(row: &QueryResult, idx: usize) -> Result<i64, DomainEventError> {
    row.try_get_by_index::<i64>(idx)
        .map_err(|err| DomainEventError::store("decode_i64", err))
}

pub(crate) fn col_u32(row: &QueryResult, idx: usize) -> Result<u32, DomainEventError> {
    let val = row
        .try_get_by_index::<i32>(idx)
        .map_err(|err| DomainEventError::store("decode_u32", err))?;
    Ok(u32::try_from(val).unwrap_or_default())
}

pub(crate) fn col_opt_i64(row: &QueryResult, idx: usize) -> Result<Option<i64>, DomainEventError> {
    row.try_get_by_index::<Option<i64>>(idx)
        .map_err(|err| DomainEventError::store("decode_opt_i64", err))
}

pub(crate) fn col_text(row: &QueryResult, idx: usize) -> Result<String, DomainEventError> {
    row.try_get_by_index::<String>(idx)
        .map_err(|err| DomainEventError::store("decode_text", err))
}

fn col_opt_text(row: &QueryResult, idx: usize) -> Result<Option<String>, DomainEventError> {
    row.try_get_by_index::<Option<String>>(idx)
        .map_err(|err| DomainEventError::store("decode_opt_text", err))
}
