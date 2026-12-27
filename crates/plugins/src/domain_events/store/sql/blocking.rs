use super::PARTITION_KEY_MAX_CHARS;
use super::claim::RawCandidate;
use crate::domain_events::store::effective_ordering_key;
use crate::seaorm::sql::{placeholders, statement};
use sea_orm::{ConnectionTrait, DatabaseConnection, DbErr, Value};
use std::collections::{HashMap, HashSet};

pub(super) async fn compute_safe_min_id_when_idle(
    db: &DatabaseConnection,
    outbox_table: &str,
) -> Result<Option<i64>, DbErr> {
    let backend = db.get_database_backend();
    // 走 claim 索引探测是否仍有任何 pending 记录（如持租或退避中的旧行）；有则不推进 min_id。
    let pending_sql = format!(
        "SELECT id FROM {outbox_table} \
         WHERE status = 'pending' AND next_attempt_at_ms >= ? \
         LIMIT 1"
    );
    let has_pending = db
        .query_one_raw(statement(
            backend,
            &pending_sql,
            vec![Value::from(i64::MIN)],
        ))
        .await?
        .is_some();
    if has_pending {
        return Ok(None);
    }
    let max_sql = format!("SELECT MAX(id) FROM {outbox_table}");
    let max_id = db
        .query_one_raw(statement(backend, &max_sql, vec![]))
        .await?
        .and_then(|row| row.try_get_by_index::<Option<i64>>(0).ok().flatten());
    Ok(max_id.map(|id| id.saturating_add(1)))
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn populate_blocking_ids(
    db: &DatabaseConnection,
    outbox_table: &str,
    from_ms: Option<i64>,
    min_id_bound: Option<i64>,
    now_ms: i64,
    batch_max_id: i64,
    page: &[RawCandidate],
    min_blocking_by_key: &mut HashMap<String, i64>,
) -> Result<(), DbErr> {
    let backend = db.get_database_backend();
    let mut distinct_pks: Vec<&str> = Vec::new();
    let mut seen_pks: HashSet<&str> = HashSet::new();
    for row in page {
        let key = row.effective_key.as_str();
        if key.chars().count() <= PARTITION_KEY_MAX_CHARS && seen_pks.insert(key) {
            distinct_pks.push(key);
        }
    }

    let id_lower = min_id_bound.map_or("", |_| " AND id >= ?");
    let due_behind = from_ms.map_or("", |_| " OR next_attempt_at_ms < ?");

    // 1. 按去重后的有效键批量查询 partition 索引中最早阻塞行，热点键无论本轮取多少条只查一次。
    if !distinct_pks.is_empty() {
        let sql = format!(
            "SELECT partition_key, MIN(id) FROM {outbox_table} \
             WHERE status = 'pending' AND partition_key IN ({}){} AND id < ? \
               AND (lease_until_ms > ? OR next_attempt_at_ms > ? OR attempts >= max_attempts{due_behind}) \
             GROUP BY partition_key",
            placeholders(distinct_pks.len()),
            id_lower,
        );
        let mut vals = Vec::with_capacity(distinct_pks.len() + 5);
        vals.extend(distinct_pks.iter().copied().map(Value::from));
        if let Some(min_id) = min_id_bound {
            vals.push(Value::from(min_id));
        }
        vals.push(Value::from(batch_max_id));
        vals.push(Value::from(now_ms));
        vals.push(Value::from(now_ms));
        if let Some(from) = from_ms {
            vals.push(Value::from(from));
        }
        let rows = db.query_all_raw(statement(backend, &sql, vals)).await?;
        for row in rows {
            let pk = row.try_get_by_index::<String>(0)?;
            if let Some(id) = row.try_get_by_index::<Option<i64>>(1)? {
                record_min_blocking(min_blocking_by_key, pk, id);
            }
        }
    }

    // 2. 兼容存量/滚动期空 partition_key 行及超 128 字符 entity_key 行：按回退规则参与同键阻塞判断。
    let empty_sql = format!(
        "SELECT id, entity_key, event_id FROM {outbox_table} \
         WHERE status = 'pending' AND partition_key = ''{id_lower} AND id < ? \
           AND (lease_until_ms > ? OR next_attempt_at_ms > ? OR attempts >= max_attempts{due_behind})"
    );
    let mut empty_vals = Vec::with_capacity(5);
    if let Some(min_id) = min_id_bound {
        empty_vals.push(Value::from(min_id));
    }
    empty_vals.push(Value::from(batch_max_id));
    empty_vals.push(Value::from(now_ms));
    empty_vals.push(Value::from(now_ms));
    if let Some(from) = from_ms {
        empty_vals.push(Value::from(from));
    }
    let empty_rows = db
        .query_all_raw(statement(backend, &empty_sql, empty_vals))
        .await?;
    for row in empty_rows {
        let id = row.try_get_by_index::<i64>(0)?;
        let entity_key = row.try_get_by_index::<Option<String>>(1)?;
        let event_id = row.try_get_by_index::<String>(2)?;
        let eff = effective_ordering_key("", entity_key.as_deref(), &event_id).to_owned();
        record_min_blocking(min_blocking_by_key, eff, id);
    }

    // 3. 启用 min_id 下界跳过旧墓碑时，兜底检查窗口内（如死信重投/退避重试）但 id < min_id 的阻塞行。
    if let (Some(from), Some(min_id)) = (from_ms, min_id_bound) {
        let revived_sql = format!(
            "SELECT id, partition_key, entity_key, event_id FROM {outbox_table} \
             WHERE status = 'pending' AND next_attempt_at_ms >= ? AND id < ? \
               AND (lease_until_ms > ? OR next_attempt_at_ms > ? OR attempts >= max_attempts)"
        );
        let revived_vals = vec![
            Value::from(from),
            Value::from(min_id),
            Value::from(now_ms),
            Value::from(now_ms),
        ];
        let revived_rows = db
            .query_all_raw(statement(backend, &revived_sql, revived_vals))
            .await?;
        for row in revived_rows {
            let id = row.try_get_by_index::<i64>(0)?;
            let pk = row.try_get_by_index::<String>(1)?;
            let ek = row.try_get_by_index::<Option<String>>(2)?;
            let eid = row.try_get_by_index::<String>(3)?;
            let eff = effective_ordering_key(&pk, ek.as_deref(), &eid).to_owned();
            record_min_blocking(min_blocking_by_key, eff, id);
        }
    }

    Ok(())
}

fn record_min_blocking(map: &mut HashMap<String, i64>, key: String, id: i64) {
    map.entry(key)
        .and_modify(|existing| {
            if id < *existing {
                *existing = id;
            }
        })
        .or_insert(id);
}
