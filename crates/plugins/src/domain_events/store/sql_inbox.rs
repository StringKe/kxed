use crate::domain_events::error::DomainEventError;
use crate::domain_events::store::sql_query::{col_i64, col_text, col_u32};
use crate::domain_events::store::{is_stale_version, InboxCommit};
use crate::domain_events::types::{InboxOutcome, WatermarkRecord};
use crate::seaorm::sql::{begin_cancel_safe, statement};
use sea_orm::{ConnectionTrait, DatabaseConnection, DbBackend, Value};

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

pub(crate) async fn commit_inbox_sql(
    db: &DatabaseConnection,
    inbox_table: &str,
    watermark_table: &str,
    commit: InboxCommit,
) -> Result<bool, DomainEventError> {
    let tx = begin_cancel_safe(
        db,
        |err| DomainEventError::store("commit_inbox_begin", err),
        || DomainEventError::Unavailable,
    )
    .await?;
    let backend = tx.get_database_backend();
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
    let res = tx
        .execute_raw(statement(
            backend,
            &insert_sql,
            vec![
                Value::from(id),
                Value::from(commit.consumer_group.clone()),
                Value::from(commit.source_service),
                Value::from(commit.event_id),
                Value::from(commit.event_name),
                Value::from(commit.outcome.as_str()),
                Value::from(commit.processed_at_ms),
            ],
        ))
        .await
        .map_err(|err| DomainEventError::store("commit_inbox_insert", err))?;
    if res.rows_affected() == 0 {
        tx.commit()
            .await
            .map_err(|err| DomainEventError::store("commit_inbox_commit", err))?;
        return Ok(false);
    }

    if commit.outcome == InboxOutcome::Processed {
        if let Some(vk) = commit.versioned_key {
            let existing =
                get_watermark_sql(&tx, watermark_table, &commit.consumer_group, &vk.entity_key)
                    .await?;
            match existing {
                None => {
                    let sql = format!(
                        "INSERT INTO {watermark_table} \
                         (consumer_group, entity_key, schema_version, source_updated_at_ms, updated_at_ms) \
                         VALUES (?, ?, ?, ?, ?)"
                    );
                    tx.execute_raw(statement(
                        backend,
                        &sql,
                        vec![
                            Value::from(commit.consumer_group),
                            Value::from(vk.entity_key),
                            Value::from(i32::try_from(vk.schema_version).unwrap_or(i32::MAX)),
                            Value::from(vk.source_updated_at_ms),
                            Value::from(commit.processed_at_ms),
                        ],
                    ))
                    .await
                    .map_err(|err| DomainEventError::store("watermark_insert", err))?;
                }
                Some(ref wm)
                    if vk.force_override
                        || !is_stale_version(vk.schema_version, vk.source_updated_at_ms, wm) =>
                {
                    let sql = format!(
                        "UPDATE {watermark_table} \
                         SET schema_version = ?, source_updated_at_ms = ?, updated_at_ms = ? \
                         WHERE consumer_group = ? AND entity_key = ?"
                    );
                    tx.execute_raw(statement(
                        backend,
                        &sql,
                        vec![
                            Value::from(i32::try_from(vk.schema_version).unwrap_or(i32::MAX)),
                            Value::from(vk.source_updated_at_ms),
                            Value::from(commit.processed_at_ms),
                            Value::from(commit.consumer_group),
                            Value::from(vk.entity_key),
                        ],
                    ))
                    .await
                    .map_err(|err| DomainEventError::store("watermark_update", err))?;
                }
                Some(_) => {}
            }
        }
    }

    tx.commit()
        .await
        .map_err(|err| DomainEventError::store("commit_inbox_commit", err))?;
    Ok(true)
}
