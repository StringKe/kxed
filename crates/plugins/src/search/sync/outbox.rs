use super::sql::{failed, int, now_ms, placeholders, statement, text};
use super::tables::SearchSyncTables;
use crate::outbox::sql::bounded_error;
use crate::seaorm::sea_orm::{ConnectionTrait, Value};
use crate::search::SearchError;

pub const MAX_INDEX_BYTES: usize = 128;
pub const MAX_KEY_BYTES: usize = 255;
const INSERT_CHUNK: usize = 200;

/// 被一次领取租走的 outbox 行。`attempts` 已含本次领取。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClaimedChange {
    pub id: i64,
    pub index: String,
    pub key: String,
    pub attempts: i64,
}

pub(crate) fn validate(index: &str, key: &str) -> Result<(), SearchError> {
    if index.is_empty() || index.len() > MAX_INDEX_BYTES {
        return Err(SearchError::invalid(format!(
            "sync index name must be 1 to {MAX_INDEX_BYTES} bytes"
        )));
    }
    if key.is_empty() || key.len() > MAX_KEY_BYTES {
        return Err(SearchError::invalid(format!(
            "sync key must be 1 to {MAX_KEY_BYTES} bytes"
        )));
    }
    Ok(())
}

/// 在调用方的连接或事务里追加变更行；事务回滚时这些行一起消失。
pub(crate) async fn record<C: ConnectionTrait>(
    db: &C,
    tables: &SearchSyncTables,
    changes: &[(String, String)],
) -> Result<(), SearchError> {
    for (index, key) in changes {
        validate(index, key)?;
    }
    let outbox = &tables.outbox;
    let backend = db.get_database_backend();
    let created_at = now_ms();
    for chunk in changes.chunks(INSERT_CHUNK) {
        let rows = vec!["(?, ?, ?, ?)"; chunk.len()].join(", ");
        let sql =
            format!("INSERT INTO {outbox} (id, index_name, item_key, created_at) VALUES {rows}");
        let mut values = Vec::with_capacity(chunk.len() * 4);
        for (index, key) in chunk {
            values.push(Value::from(kxed_utils::id::next_id_i64()));
            values.push(Value::from(index.clone()));
            values.push(Value::from(key.clone()));
            values.push(Value::from(created_at));
        }
        db.execute_raw(statement(backend, &sql, values))
            .await
            .map_err(failed("search outbox write"))?;
    }
    Ok(())
}

/// 统一的租约领取：先挑候选，再用带 `lease_until <= now` 的条件 UPDATE 抢占，最后按令牌读回。
/// 条件 UPDATE 在各方言都逐行原子，不依赖 SKIP LOCKED；同 key 已被他人租住的行不作候选。
pub(crate) async fn claim<C: ConnectionTrait>(
    db: &C,
    tables: &SearchSyncTables,
    token: &str,
    now: i64,
    lease_until: i64,
    limit: u32,
) -> Result<Vec<ClaimedChange>, SearchError> {
    let outbox = &tables.outbox;
    let backend = db.get_database_backend();
    let candidates = format!(
        "SELECT o.id FROM {outbox} o WHERE o.lease_until <= ? AND NOT EXISTS (\
         SELECT 1 FROM {outbox} h WHERE h.index_name = o.index_name AND h.item_key = o.item_key \
         AND h.lease_owner IS NOT NULL AND h.lease_until > ?) ORDER BY o.id LIMIT ?"
    );
    let values = vec![now.into(), now.into(), i64::from(limit).into()];
    let rows = db
        .query_all_raw(statement(backend, &candidates, values))
        .await
        .map_err(failed("search outbox claim"))?;
    let ids = rows
        .iter()
        .map(|row| int(row, 0))
        .collect::<Result<Vec<_>, _>>()?;
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let update = format!(
        "UPDATE {outbox} SET lease_owner = ?, lease_until = ?, attempts = attempts + 1 \
         WHERE lease_until <= ? AND id IN ({})",
        placeholders(ids.len())
    );
    let mut values = vec![token.into(), lease_until.into(), now.into()];
    values.extend(ids.into_iter().map(Value::from));
    db.execute_raw(statement(backend, &update, values))
        .await
        .map_err(failed("search outbox claim"))?;
    let read = format!(
        "SELECT id, index_name, item_key, attempts FROM {outbox} WHERE lease_owner = ? ORDER BY id"
    );
    let rows = db
        .query_all_raw(statement(backend, &read, vec![token.into()]))
        .await
        .map_err(failed("search outbox claim"))?;
    rows.iter()
        .map(|row| {
            Ok(ClaimedChange {
                id: int(row, 0)?,
                index: text(row, 1)?,
                key: text(row, 2)?,
                attempts: row
                    .try_get_by_index::<i32>(3)
                    .map(i64::from)
                    .map_err(|error| SearchError::database("search outbox claim", &error))?,
            })
        })
        .collect()
}

/// 只删除仍由本令牌持有的行：租约过期后被他人接手的行交给接手者处理。
pub(crate) async fn delete<C: ConnectionTrait>(
    db: &C,
    tables: &SearchSyncTables,
    token: &str,
    ids: &[i64],
) -> Result<u64, SearchError> {
    if ids.is_empty() {
        return Ok(0);
    }
    let outbox = &tables.outbox;
    let backend = db.get_database_backend();
    let sql = format!(
        "DELETE FROM {outbox} WHERE lease_owner = ? AND id IN ({})",
        placeholders(ids.len())
    );
    let mut values = Vec::with_capacity(1 + ids.len());
    values.push(Value::from(token));
    values.extend(ids.iter().copied().map(Value::from));
    let result = db
        .execute_raw(statement(backend, &sql, values))
        .await
        .map_err(failed("search outbox delete"))?;
    Ok(result.rows_affected())
}

/// 释放租约并把下次可领取时间推到 `retry_at`。`refund` 为 true 时本次领取不计入尝试次数，用于引擎整体不可达：长时间故障不应把正常变更推进 dead letter。
pub(crate) async fn release<C: ConnectionTrait>(
    db: &C,
    tables: &SearchSyncTables,
    token: &str,
    ids: &[i64],
    retry_at: i64,
    error: &str,
    refund: bool,
) -> Result<(), SearchError> {
    if ids.is_empty() {
        return Ok(());
    }
    let outbox = &tables.outbox;
    let backend = db.get_database_backend();
    let sql = format!(
        "UPDATE {outbox} SET lease_owner = NULL, lease_until = ?, last_error = ?, \
         attempts = attempts - ? WHERE lease_owner = ? AND id IN ({})",
        placeholders(ids.len())
    );
    let mut values = vec![
        Value::from(retry_at),
        Value::from(bounded_error(error)),
        Value::from(i32::from(refund)),
        Value::from(token),
    ];
    values.extend(ids.iter().copied().map(Value::from));
    db.execute_raw(statement(backend, &sql, values))
        .await
        .map_err(failed("search outbox release"))?;
    Ok(())
}

/// relay 停止或轮次出错时交还这些令牌仍持有的行：立即可领，并退还本次领取计入的尝试次数。
/// `kept` 是请求已发出但超时的行，保持租约到期；`last_error` 保持原值，交还不是这些变更的失败原因。
pub(crate) async fn surrender<C: ConnectionTrait>(
    db: &C,
    tables: &SearchSyncTables,
    tokens: &[String],
    kept: &[i64],
    now: i64,
) -> Result<(), SearchError> {
    if tokens.is_empty() {
        return Ok(());
    }
    let outbox = &tables.outbox;
    let backend = db.get_database_backend();
    let mut sql = format!(
        "UPDATE {outbox} SET lease_owner = NULL, lease_until = ?, attempts = attempts - 1 \
         WHERE lease_owner IN ({})",
        placeholders(tokens.len())
    );
    if !kept.is_empty() {
        sql.push_str(&format!(" AND id NOT IN ({})", placeholders(kept.len())));
    }
    let mut values = vec![Value::from(now)];
    values.extend(tokens.iter().map(|token| Value::from(token.as_str())));
    values.extend(kept.iter().copied().map(Value::from));
    db.execute_raw(statement(backend, &sql, values))
        .await
        .map_err(failed("search outbox release"))?;
    Ok(())
}

/// 为不高于导入栅栏的变更换发递增序号：先追加新记录再删除当前记录，确保中途故障至少投递一次。
pub(crate) async fn reissue<C: ConnectionTrait>(
    db: &C,
    tables: &SearchSyncTables,
    token: &str,
    index: &str,
    keys: &[String],
    ids: &[i64],
) -> Result<(), SearchError> {
    let changes: Vec<(String, String)> = keys
        .iter()
        .map(|key| (index.to_owned(), key.clone()))
        .collect();
    record(db, tables, &changes).await?;
    delete(db, tables, token, ids).await.map(|_| ())
}

/// `index` 上序号不超过 `seq` 的未完成变更数，包含正在被租用与退避中的行。
pub(crate) async fn pending_upto<C: ConnectionTrait>(
    db: &C,
    tables: &SearchSyncTables,
    index: &str,
    seq: i64,
) -> Result<u64, SearchError> {
    let outbox = &tables.outbox;
    let backend = db.get_database_backend();
    let sql = format!("SELECT COUNT(*) FROM {outbox} WHERE index_name = ? AND id <= ?");
    let row = db
        .query_one_raw(statement(backend, &sql, vec![index.into(), seq.into()]))
        .await
        .map_err(failed("search outbox count"))?;
    let count = match row {
        Some(row) => int(&row, 0)?,
        None => 0,
    };
    Ok(u64::try_from(count).unwrap_or_default())
}
