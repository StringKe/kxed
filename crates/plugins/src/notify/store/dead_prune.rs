//! 死信的删除：运维按 id 清除，relay 按 `notify.dead_letter_retention` 分批删除到期的行。
//! 先按索引选出 id 再按 id 删除：`DELETE .. LIMIT` 在 PostgreSQL 上不可用，MySQL 也不允许 `IN` 子查询带 `LIMIT`。

use super::sql::{failed, int, millis, placeholders, statement};
use super::DEAD_LETTER_TABLE;
use crate::notify::NotifyError;
use crate::seaorm::sea_orm::{ConnectionTrait, Value};
use std::time::{SystemTime, UNIX_EPOCH};

/// 一次按 id 清除的上限，与 `notify dead list` 一页的上限相同。
pub const MAX_PURGE_IDS: usize = 256;

/// 删除这些 id 的死信，返回实际删除的条数；不存在的 id 不报错。超过 [`MAX_PURGE_IDS`] 个时只处理前面的部分。
pub(crate) async fn purge<C: ConnectionTrait>(db: &C, ids: &[u64]) -> Result<u64, NotifyError> {
    let ids: Vec<Value> = ids
        .iter()
        .take(MAX_PURGE_IDS)
        .map(|id| Value::from(i64::try_from(*id).unwrap_or(i64::MAX)))
        .collect();
    if ids.is_empty() {
        return Ok(0);
    }
    let sql = format!(
        "DELETE FROM {DEAD_LETTER_TABLE} WHERE id IN ({})",
        placeholders(ids.len())
    );
    let result = db
        .execute_raw(statement(db.get_database_backend(), &sql, ids))
        .await
        .map_err(failed("notify dead letter purge"))?;
    Ok(result.rows_affected())
}

/// 删除移入死信早于 `before` 的行，至多 `limit` 条，返回删除的条数。
pub(crate) async fn prune<C: ConnectionTrait>(
    db: &C,
    before: SystemTime,
    limit: usize,
) -> Result<u64, NotifyError> {
    let cutoff = before.duration_since(UNIX_EPOCH).map_or(0, millis);
    let limit = limit.min(MAX_PURGE_IDS);
    let sql = format!("SELECT id FROM {DEAD_LETTER_TABLE} WHERE failed_at < ? LIMIT ?");
    let values = vec![Value::from(cutoff), Value::from(limit as i64)];
    let rows = db
        .query_all_raw(statement(db.get_database_backend(), &sql, values))
        .await
        .map_err(failed("notify dead letter prune"))?;
    let ids = rows
        .iter()
        .map(|row| int(row, 0).map(|id| u64::try_from(id).unwrap_or_default()))
        .collect::<Result<Vec<u64>, NotifyError>>()?;
    purge(db, &ids).await
}
