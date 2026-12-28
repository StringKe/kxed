use crate::domain_events::error::DomainEventError;
use crate::domain_events::store::sql_query::{col_i64, col_text, col_u32};
use crate::domain_events::store::{InboxCommit, InboxTxBusinessWrite, is_stale_version};
use crate::domain_events::types::{
    DomainEventEnvelope, InboxOutcome, VersionedKey, WatermarkRecord,
};
use crate::seaorm::sql::{begin_cancel_safe, statement};
use sea_orm::{ConnectionTrait, DatabaseConnection, DatabaseTransaction, DbBackend, Value};

pub(crate) async fn has_inbox_sql(
    db: &DatabaseConnection,
    inbox_table: &str,
    consumer_group: &str,
    source_service: &str,
    event_id: &str,
) -> Result<bool, DomainEventError> {
    let sql = format!(
        "SELECT 1 FROM {inbox_table} \
         WHERE consumer_group = ? AND source_service = ? AND event_id = ? LIMIT 1"
    );
    let row = db
        .query_one_raw(statement(
            db.get_database_backend(),
            &sql,
            vec![
                Value::from(consumer_group),
                Value::from(source_service),
                Value::from(event_id),
            ],
        ))
        .await
        .map_err(|err| DomainEventError::store("has_inbox_event", err))?;
    Ok(row.is_some())
}

pub(crate) async fn get_watermark_sql(
    db: &impl ConnectionTrait,
    watermark_table: &str,
    consumer_group: &str,
    entity_key: &str,
) -> Result<Option<WatermarkRecord>, DomainEventError> {
    let sql = format!(
        "SELECT consumer_group, entity_key, schema_version, source_updated_at_ms, updated_at_ms \
         FROM {watermark_table} WHERE consumer_group = ? AND entity_key = ?"
    );
    let row = db
        .query_one_raw(statement(
            db.get_database_backend(),
            &sql,
            vec![Value::from(consumer_group), Value::from(entity_key)],
        ))
        .await
        .map_err(|err| DomainEventError::store("get_watermark", err))?;
    match row {
        None => Ok(None),
        Some(row) => Ok(Some(WatermarkRecord {
            consumer_group: col_text(&row, 0)?,
            entity_key: col_text(&row, 1)?,
            schema_version: col_u32(&row, 2)?,
            source_updated_at_ms: col_i64(&row, 3)?,
            updated_at_ms: col_i64(&row, 4)?,
        })),
    }
}

struct InboxInsert<'a> {
    consumer_group: &'a str,
    source_service: &'a str,
    event_id: &'a str,
    event_name: &'a str,
    outcome: InboxOutcome,
    processed_at_ms: i64,
}

async fn insert_inbox_in_tx(
    conn: &impl ConnectionTrait,
    inbox_table: &str,
    row: InboxInsert<'_>,
) -> Result<bool, DomainEventError> {
    let backend = conn.get_database_backend();
    let id = kxed_utils::id::next_id_i64();
    let insert_sql = match backend {
        DbBackend::MySql => format!(
            "INSERT IGNORE INTO {inbox_table} \
             (id, consumer_group, source_service, event_id, event_name, status, processed_at_ms) \
             VALUES (?, ?, ?, ?, ?, ?, ?)"
        ),
        _ => format!(
            "INSERT INTO {inbox_table} \
             (id, consumer_group, source_service, event_id, event_name, status, processed_at_ms) \
             VALUES (?, ?, ?, ?, ?, ?, ?) \
             ON CONFLICT (consumer_group, source_service, event_id) DO NOTHING"
        ),
    };
    let res = conn
        .execute_raw(statement(
            backend,
            &insert_sql,
            vec![
                Value::from(id),
                Value::from(row.consumer_group),
                Value::from(row.source_service),
                Value::from(row.event_id),
                Value::from(row.event_name),
                Value::from(row.outcome.as_str()),
                Value::from(row.processed_at_ms),
            ],
        ))
        .await
        .map_err(|err| DomainEventError::store("commit_inbox_insert", err))?;
    Ok(res.rows_affected() > 0)
}

async fn claim_watermark_in_tx(
    tx: &DatabaseTransaction,
    watermark_table: &str,
    consumer_group: &str,
    vk: &VersionedKey,
    processed_at_ms: i64,
) -> Result<bool, DomainEventError> {
    let backend = tx.get_database_backend();
    let version = i32::try_from(vk.schema_version).unwrap_or(i32::MAX);
    let insert_sql = match backend {
        DbBackend::MySql => format!(
            "INSERT IGNORE INTO {watermark_table} \
             (consumer_group, entity_key, schema_version, source_updated_at_ms, updated_at_ms) \
             VALUES (?, ?, ?, ?, ?)"
        ),
        _ => format!(
            "INSERT INTO {watermark_table} \
             (consumer_group, entity_key, schema_version, source_updated_at_ms, updated_at_ms) \
             VALUES (?, ?, ?, ?, ?) \
             ON CONFLICT (consumer_group, entity_key) DO NOTHING"
        ),
    };
    let inserted = tx
        .execute_raw(statement(
            backend,
            &insert_sql,
            vec![
                Value::from(consumer_group),
                Value::from(vk.entity_key.as_str()),
                Value::from(version),
                Value::from(vk.source_updated_at_ms),
                Value::from(processed_at_ms),
            ],
        ))
        .await
        .map_err(|err| DomainEventError::store("watermark_insert", err))?;
    if inserted.rows_affected() > 0 {
        return Ok(true);
    }

    if vk.force_override {
        let sql = format!(
            "UPDATE {watermark_table} \
             SET schema_version = ?, source_updated_at_ms = ?, updated_at_ms = ? \
             WHERE consumer_group = ? AND entity_key = ?"
        );
        tx.execute_raw(statement(
            backend,
            &sql,
            vec![
                Value::from(version),
                Value::from(vk.source_updated_at_ms),
                Value::from(processed_at_ms),
                Value::from(consumer_group),
                Value::from(vk.entity_key.as_str()),
            ],
        ))
        .await
        .map_err(|err| DomainEventError::store("watermark_update", err))?;
        return Ok(true);
    }

    let sql = format!(
        "UPDATE {watermark_table} \
         SET schema_version = ?, source_updated_at_ms = ?, updated_at_ms = ? \
         WHERE consumer_group = ? AND entity_key = ? \
         AND (schema_version < ? OR (schema_version = ? AND source_updated_at_ms <= ?))"
    );
    let updated = tx
        .execute_raw(statement(
            backend,
            &sql,
            vec![
                Value::from(version),
                Value::from(vk.source_updated_at_ms),
                Value::from(processed_at_ms),
                Value::from(consumer_group),
                Value::from(vk.entity_key.as_str()),
                Value::from(version),
                Value::from(version),
                Value::from(vk.source_updated_at_ms),
            ],
        ))
        .await
        .map_err(|err| DomainEventError::store("watermark_update", err))?;
    if updated.rows_affected() > 0 {
        return Ok(true);
    }
    let existing = get_watermark_sql(tx, watermark_table, consumer_group, &vk.entity_key).await?;
    Ok(!existing
        .as_ref()
        .is_some_and(|wm| is_stale_version(vk.schema_version, vk.source_updated_at_ms, wm)))
}

pub(crate) async fn commit_inbox_sql(
    db: &DatabaseConnection,
    inbox_table: &str,
    watermark_table: &str,
    commit: InboxCommit,
) -> Result<bool, DomainEventError> {
    let needs_watermark =
        commit.outcome == InboxOutcome::Processed && commit.versioned_key.is_some();
    if !needs_watermark {
        return insert_inbox_in_tx(
            db,
            inbox_table,
            InboxInsert {
                consumer_group: &commit.consumer_group,
                source_service: &commit.source_service,
                event_id: &commit.event_id,
                event_name: &commit.event_name,
                outcome: commit.outcome,
                processed_at_ms: commit.processed_at_ms,
            },
        )
        .await;
    }

    let tx = begin_cancel_safe(
        db,
        |err| DomainEventError::store("commit_inbox_begin", err),
        || DomainEventError::Unavailable,
    )
    .await?;
    let inserted = insert_inbox_in_tx(
        &tx,
        inbox_table,
        InboxInsert {
            consumer_group: &commit.consumer_group,
            source_service: &commit.source_service,
            event_id: &commit.event_id,
            event_name: &commit.event_name,
            outcome: commit.outcome,
            processed_at_ms: commit.processed_at_ms,
        },
    )
    .await?;
    if !inserted {
        tx.commit()
            .await
            .map_err(|err| DomainEventError::store("commit_inbox_commit", err))?;
        return Ok(false);
    }

    if commit.outcome == InboxOutcome::Processed
        && let Some(ref vk) = commit.versioned_key
    {
        let _ = claim_watermark_in_tx(
            &tx,
            watermark_table,
            &commit.consumer_group,
            vk,
            commit.processed_at_ms,
        )
        .await?;
    }

    tx.commit()
        .await
        .map_err(|err| DomainEventError::store("commit_inbox_commit", err))?;
    Ok(true)
}

pub(crate) async fn execute_inbox_tx_sql(
    db: &DatabaseConnection,
    inbox_table: &str,
    watermark_table: &str,
    consumer_group: &str,
    envelope: &DomainEventEnvelope,
    versioned_key: Option<VersionedKey>,
    business_write: InboxTxBusinessWrite<'_>,
) -> Result<InboxOutcome, DomainEventError> {
    let now_ms = kxed_utils::time::now_unix_ms_i64();
    let tx = begin_cancel_safe(
        db,
        |err| DomainEventError::store("inbox_tx_begin", err),
        || DomainEventError::Unavailable,
    )
    .await?;
    let inserted = insert_inbox_in_tx(
        &tx,
        inbox_table,
        InboxInsert {
            consumer_group,
            source_service: &envelope.source_service,
            event_id: &envelope.event_id,
            event_name: &envelope.event_name,
            outcome: InboxOutcome::Processed,
            processed_at_ms: now_ms,
        },
    )
    .await?;
    if !inserted {
        let _ = tx.rollback().await;
        return Ok(InboxOutcome::DuplicateSkipped);
    }

    if let Some(ref vk) = versioned_key {
        let fresh = claim_watermark_in_tx(&tx, watermark_table, consumer_group, vk, now_ms).await?;
        if !fresh {
            let sql = format!(
                "UPDATE {inbox_table} SET status = ? \
                 WHERE consumer_group = ? AND source_service = ? AND event_id = ?"
            );
            tx.execute_raw(statement(
                tx.get_database_backend(),
                &sql,
                vec![
                    Value::from(InboxOutcome::StaleIgnored.as_str()),
                    Value::from(consumer_group),
                    Value::from(envelope.source_service.as_str()),
                    Value::from(envelope.event_id.as_str()),
                ],
            ))
            .await
            .map_err(|err| DomainEventError::store("inbox_tx_mark_stale", err))?;
            tx.commit()
                .await
                .map_err(|err| DomainEventError::store("inbox_tx_commit", err))?;
            return Ok(InboxOutcome::StaleIgnored);
        }
    }

    if let Err(err) = business_write(&tx).await {
        let _ = tx.rollback().await;
        return Err(err);
    }

    tx.commit()
        .await
        .map_err(|err| DomainEventError::store("inbox_tx_commit", err))?;
    Ok(InboxOutcome::Processed)
}
