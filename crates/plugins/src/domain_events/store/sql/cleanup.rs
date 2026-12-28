use crate::domain_events::error::DomainEventError;
use crate::seaorm::sql::{placeholders, statement};
use parking_lot::Mutex as SyncMutex;
use sea_orm::{ConnectionTrait, DatabaseConnection, Value};

const DELETE_ID_CHUNK: usize = 500;
const DELETE_WATERMARK_PAIR_CHUNK: usize = 100;
const MARK_SENT_BATCH_CHUNK: usize = 500;
/// 单次 outbox 批次调用中最多跳过的纯未发送/死信页数，避免死信挡路时卡死或扫描过多。
const MAX_OUTBOX_SKIP_PAGES: usize = 16;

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

/// Outbox 主键 `id` 为按时间递增的雪花 ID：从最小 `id`（或上次跳过的游标）按主键顺序扫描至多 `limit` 行，
/// 遇到第一条 `created_at_ms >= cutoff_ms` 的行立即终止并归零游标，避免无过期行时整表扫描。
pub(super) async fn delete_expired_outbox_batch_sql(
    db: &DatabaseConnection,
    outbox_table: &str,
    cursor: &SyncMutex<Option<i64>>,
    cutoff_ms: i64,
    limit: u32,
) -> Result<u64, DomainEventError> {
    if limit == 0 {
        return Ok(0);
    }
    let backend = db.get_database_backend();
    let target = limit as usize;
    let mut after_id = *cursor.lock();
    let mut delete_ids = Vec::with_capacity(target);

    for _ in 0..MAX_OUTBOX_SKIP_PAGES {
        let remaining = target.saturating_sub(delete_ids.len());
        if remaining == 0 {
            break;
        }
        let (select_sql, select_vals) = match after_id {
            Some(last_id) => (
                format!(
                    "SELECT id, status, created_at_ms, sent_at_ms FROM {outbox_table} \
                     WHERE id > ? ORDER BY id LIMIT ?"
                ),
                vec![Value::from(last_id), Value::from(i64::from(limit))],
            ),
            None => (
                format!(
                    "SELECT id, status, created_at_ms, sent_at_ms FROM {outbox_table} \
                     ORDER BY id LIMIT ?"
                ),
                vec![Value::from(i64::from(limit))],
            ),
        };
        let rows = db
            .query_all_raw(statement(backend, &select_sql, select_vals))
            .await
            .map_err(|err| DomainEventError::store("delete_expired_outbox_batch", err))?;
        if rows.is_empty() {
            *cursor.lock() = None;
            break;
        }

        let fetched = rows.len();
        let mut last_id = 0_i64;
        let mut reached_cutoff = false;
        let mut hit_target = false;
        for row in &rows {
            let id = row
                .try_get_by_index::<i64>(0)
                .map_err(|err| DomainEventError::store("delete_expired_outbox_batch", err))?;
            let status = row
                .try_get_by_index::<String>(1)
                .map_err(|err| DomainEventError::store("delete_expired_outbox_batch", err))?;
            let created_at_ms = row
                .try_get_by_index::<i64>(2)
                .map_err(|err| DomainEventError::store("delete_expired_outbox_batch", err))?;
            let sent_at_ms = row
                .try_get_by_index::<Option<i64>>(3)
                .map_err(|err| DomainEventError::store("delete_expired_outbox_batch", err))?;
            last_id = id;
            if created_at_ms >= cutoff_ms {
                reached_cutoff = true;
                break;
            }
            if status == "sent" && sent_at_ms.unwrap_or(created_at_ms) < cutoff_ms {
                delete_ids.push(id);
                if delete_ids.len() >= target {
                    hit_target = true;
                    break;
                }
            }
        }

        let end_of_scan = reached_cutoff || (!hit_target && fetched < limit as usize);
        if end_of_scan {
            *cursor.lock() = None;
            break;
        }
        after_id = Some(last_id);
        *cursor.lock() = after_id;
        if hit_target {
            break;
        }
    }

    if delete_ids.is_empty() {
        return Ok(0);
    }
    let mut deleted = 0_u64;
    for chunk in delete_ids.chunks(DELETE_ID_CHUNK) {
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

/// 利用既有索引 `(consumer_group, processed_at_ms)`：先用 `MIN(consumer_group)` 跳跃扫描枚举消费组，
/// 再按 `consumer_group = ? AND processed_at_ms < ? ORDER BY processed_at_ms LIMIT ?` 走索引范围扫描取过期行。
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
    let mut ids: Vec<i64> = Vec::new();
    let mut after_group: Option<String> = None;

    while ids.len() < limit as usize {
        let Some(group) = next_inbox_group(db, inbox_table, after_group.as_deref()).await? else {
            break;
        };
        let remaining = (limit as usize - ids.len()) as i64;
        let select_sql = format!(
            "SELECT id FROM {inbox_table} \
             WHERE consumer_group = ? AND processed_at_ms < ? \
             ORDER BY processed_at_ms LIMIT ?"
        );
        let rows = db
            .query_all_raw(statement(
                backend,
                &select_sql,
                vec![
                    Value::from(group.clone()),
                    Value::from(cutoff_ms),
                    Value::from(remaining),
                ],
            ))
            .await
            .map_err(|err| DomainEventError::store("delete_expired_inbox_batch", err))?;
        for row in &rows {
            let id = row
                .try_get_by_index::<i64>(0)
                .map_err(|err| DomainEventError::store("delete_expired_inbox_batch", err))?;
            ids.push(id);
        }
        after_group = Some(group);
    }

    if ids.is_empty() {
        return Ok(0);
    }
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

async fn next_inbox_group(
    db: &DatabaseConnection,
    inbox_table: &str,
    after_group: Option<&str>,
) -> Result<Option<String>, DomainEventError> {
    let backend = db.get_database_backend();
    let (sql, vals) = match after_group {
        Some(prev) => (
            format!("SELECT MIN(consumer_group) FROM {inbox_table} WHERE consumer_group > ?"),
            vec![Value::from(prev.to_owned())],
        ),
        None => (
            format!("SELECT MIN(consumer_group) FROM {inbox_table}"),
            vec![],
        ),
    };
    let row = db
        .query_one_raw(statement(backend, &sql, vals))
        .await
        .map_err(|err| DomainEventError::store("delete_expired_inbox_batch", err))?;
    Ok(row.and_then(|r| r.try_get_by_index::<Option<String>>(0).ok().flatten()))
}

/// Watermark 表无时间索引：按主键 `(consumer_group, entity_key)` 游标分段慢扫，每批只读常数行，游标跨轮保留。
pub(super) async fn delete_expired_watermark_batch_sql(
    db: &DatabaseConnection,
    watermark_table: &str,
    cursor: &SyncMutex<Option<(String, String)>>,
    cutoff_ms: i64,
    limit: u32,
) -> Result<u64, DomainEventError> {
    if limit == 0 {
        return Ok(0);
    }
    let backend = db.get_database_backend();
    let current_cursor = cursor.lock().clone();
    let (select_sql, select_vals) = match current_cursor {
        Some((cg, ek)) => (
            format!(
                "SELECT consumer_group, entity_key, updated_at_ms FROM {watermark_table} \
                 WHERE (consumer_group > ?) OR (consumer_group = ? AND entity_key > ?) \
                 ORDER BY consumer_group, entity_key LIMIT ?"
            ),
            vec![
                Value::from(cg.clone()),
                Value::from(cg),
                Value::from(ek),
                Value::from(i64::from(limit)),
            ],
        ),
        None => (
            format!(
                "SELECT consumer_group, entity_key, updated_at_ms FROM {watermark_table} \
                 ORDER BY consumer_group, entity_key LIMIT ?"
            ),
            vec![Value::from(i64::from(limit))],
        ),
    };
    let rows = db
        .query_all_raw(statement(backend, &select_sql, select_vals))
        .await
        .map_err(|err| DomainEventError::store("delete_expired_watermark_batch", err))?;
    if rows.is_empty() {
        *cursor.lock() = None;
        return Ok(0);
    }

    let fetched = rows.len();
    let mut last_pair: Option<(String, String)> = None;
    let mut expired_pairs: Vec<(String, String)> = Vec::new();
    for row in &rows {
        let cg = row
            .try_get_by_index::<String>(0)
            .map_err(|err| DomainEventError::store("delete_expired_watermark_batch", err))?;
        let ek = row
            .try_get_by_index::<String>(1)
            .map_err(|err| DomainEventError::store("delete_expired_watermark_batch", err))?;
        let updated_at_ms = row
            .try_get_by_index::<i64>(2)
            .map_err(|err| DomainEventError::store("delete_expired_watermark_batch", err))?;
        if updated_at_ms < cutoff_ms {
            expired_pairs.push((cg.clone(), ek.clone()));
        }
        last_pair = Some((cg, ek));
    }

    if fetched < limit as usize {
        *cursor.lock() = None;
    } else {
        *cursor.lock() = last_pair;
    }

    if expired_pairs.is_empty() {
        return Ok(0);
    }
    let mut deleted = 0_u64;
    for chunk in expired_pairs.chunks(DELETE_WATERMARK_PAIR_CHUNK) {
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
