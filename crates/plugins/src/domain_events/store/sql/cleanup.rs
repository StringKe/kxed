use crate::domain_events::error::DomainEventError;
use crate::seaorm::sql::{placeholders, statement};
use sea_orm::{ConnectionTrait, DatabaseConnection, DbErr, Value};

const DELETE_ID_CHUNK: usize = 500;
const DELETE_WATERMARK_PAIR_CHUNK: usize = 100;
const MARK_SENT_BATCH_CHUNK: usize = 500;

pub(super) async fn mark_sent_batch_sql(
    db: &DatabaseConnection,
    outbox_table: &str,
    owner: &str,
    ids: &[i64],
    sent_at_ms: i64,
) -> Result<u64, DomainEventError> {
    if ids.is_empty() {
        return Ok(0);
    }
    let backend = db.get_database_backend();
    let mut total = 0_u64;
    for chunk in ids.chunks(MARK_SENT_BATCH_CHUNK) {
        let sql = format!(
            "UPDATE {outbox_table} \
             SET status = 'sent', lease_owner = NULL, lease_until_ms = 0, \
             last_error = NULL, sent_at_ms = ? \
             WHERE lease_owner = ? AND id IN ({})",
            placeholders(chunk.len())
        );
        let mut vals = Vec::with_capacity(2 + chunk.len());
        vals.push(Value::from(sent_at_ms));
        vals.push(Value::from(owner.to_owned()));
        vals.extend(chunk.iter().copied().map(Value::from));
        let res = db
            .execute_raw(statement(backend, &sql, vals))
            .await
            .map_err(|err| DomainEventError::store("mark_sent_batch", err))?;
        total += res.rows_affected();
    }
    Ok(total)
}

pub(super) async fn delete_expired_outbox_batch_sql(
    db: &DatabaseConnection,
    outbox_table: &str,
    cutoff_ms: i64,
    limit: u32,
) -> Result<u64, DomainEventError> {
    if limit == 0 {
        return Ok(0);
    }
    let backend = db.get_database_backend();
    let select_sql = format!(
        "SELECT id FROM {outbox_table} \
         WHERE status = 'sent' AND COALESCE(sent_at_ms, created_at_ms) < ? \
         ORDER BY id LIMIT ?"
    );
    let rows = db
        .query_all_raw(statement(
            backend,
            &select_sql,
            vec![Value::from(cutoff_ms), Value::from(i64::from(limit))],
        ))
        .await
        .map_err(|err| DomainEventError::store("delete_expired_outbox_batch", err))?;
    if rows.is_empty() {
        return Ok(0);
    }
    let ids: Vec<i64> = rows
        .iter()
        .map(|row| row.try_get_by_index::<i64>(0))
        .collect::<Result<_, _>>()
        .map_err(|err| DomainEventError::store("delete_expired_outbox_batch", err))?;

    let mut deleted = 0_u64;
    for chunk in ids.chunks(DELETE_ID_CHUNK) {
        let delete_sql = format!(
            "DELETE FROM {outbox_table} WHERE status = 'sent' AND id IN ({})",
            placeholders(chunk.len())
        );
        let vals: Vec<Value> = chunk.iter().copied().map(Value::from).collect();
        let res = db
            .execute_raw(statement(backend, &delete_sql, vals))
            .await
            .map_err(|err| DomainEventError::store("delete_expired_outbox_batch", err))?;
        deleted += res.rows_affected();
    }
    Ok(deleted)
}

pub(super) async fn delete_expired_inbox_batch_sql(
    db: &DatabaseConnection,
    inbox_table: &str,
    cutoff_ms: i64,
    limit: u32,
) -> Result<u64, DomainEventError> {
    if limit == 0 {
        return Ok(0);
    }
    let backend = db.get_database_backend();
    let select_sql =
        format!("SELECT id FROM {inbox_table} WHERE processed_at_ms < ? ORDER BY id LIMIT ?");
    let rows = db
        .query_all_raw(statement(
            backend,
            &select_sql,
            vec![Value::from(cutoff_ms), Value::from(i64::from(limit))],
        ))
        .await
        .map_err(|err| DomainEventError::store("delete_expired_inbox_batch", err))?;
    if rows.is_empty() {
        return Ok(0);
    }
    let ids: Vec<i64> = rows
        .iter()
        .map(|row| row.try_get_by_index::<i64>(0))
        .collect::<Result<_, _>>()
        .map_err(|err| DomainEventError::store("delete_expired_inbox_batch", err))?;

    let mut deleted = 0_u64;
    for chunk in ids.chunks(DELETE_ID_CHUNK) {
        let delete_sql = format!(
            "DELETE FROM {inbox_table} WHERE processed_at_ms < ? AND id IN ({})",
            placeholders(chunk.len())
        );
        let mut vals = Vec::with_capacity(1 + chunk.len());
        vals.push(Value::from(cutoff_ms));
        vals.extend(chunk.iter().copied().map(Value::from));
        let res = db
            .execute_raw(statement(backend, &delete_sql, vals))
            .await
            .map_err(|err| DomainEventError::store("delete_expired_inbox_batch", err))?;
        deleted += res.rows_affected();
    }
    Ok(deleted)
}

pub(super) async fn delete_expired_watermark_batch_sql(
    db: &DatabaseConnection,
    watermark_table: &str,
    cutoff_ms: i64,
    limit: u32,
) -> Result<u64, DomainEventError> {
    if limit == 0 {
        return Ok(0);
    }
    let backend = db.get_database_backend();
    let select_sql = format!(
        "SELECT consumer_group, entity_key FROM {watermark_table} \
         WHERE updated_at_ms < ? LIMIT ?"
    );
    let rows = db
        .query_all_raw(statement(
            backend,
            &select_sql,
            vec![Value::from(cutoff_ms), Value::from(i64::from(limit))],
        ))
        .await
        .map_err(|err| DomainEventError::store("delete_expired_watermark_batch", err))?;
    if rows.is_empty() {
        return Ok(0);
    }
    let pairs: Vec<(String, String)> = rows
        .iter()
        .map(|row| {
            let cg = row.try_get_by_index::<String>(0)?;
            let ek = row.try_get_by_index::<String>(1)?;
            Ok((cg, ek))
        })
        .collect::<Result<_, DbErr>>()
        .map_err(|err| DomainEventError::store("delete_expired_watermark_batch", err))?;

    let mut deleted = 0_u64;
    for chunk in pairs.chunks(DELETE_WATERMARK_PAIR_CHUNK) {
        let predicates =
            std::iter::repeat_n("(consumer_group = ? AND entity_key = ?)", chunk.len())
                .collect::<Vec<_>>()
                .join(" OR ");
        let delete_sql =
            format!("DELETE FROM {watermark_table} WHERE updated_at_ms < ? AND ({predicates})");
        let mut vals = Vec::with_capacity(1 + chunk.len() * 2);
        vals.push(Value::from(cutoff_ms));
        for (cg, ek) in chunk {
            vals.push(Value::from(cg.clone()));
            vals.push(Value::from(ek.clone()));
        }
        let res = db
            .execute_raw(statement(backend, &delete_sql, vals))
            .await
            .map_err(|err| DomainEventError::store("delete_expired_watermark_batch", err))?;
        deleted += res.rows_affected();
    }
    Ok(deleted)
}
