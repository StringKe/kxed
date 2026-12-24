use super::sql::{failed, int, now_ms, statement, text};
use super::tables::SearchSyncTables;
use crate::outbox::sql::SqlLeaseTable;
use crate::seaorm::sea_orm::{ConnectionTrait, Value};
use crate::search::SearchError;

pub const MAX_INDEX_BYTES: usize = 128;
pub const MAX_KEY_BYTES: usize = 255;
const INSERT_CHUNK: usize = 200;

fn lease_table(table: &str) -> SqlLeaseTable<'_> {
    SqlLeaseTable {
        table,
        lease_until_col: "lease_until",
        lease_until_nullable: false,
        next_attempt_col: None,
        next_attempt_from: None,
        pending_status: None,
        extra_due_predicate: None,
        increment_attempts_on_claim: true,
        order_by: "id",
    }
}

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

/// 统一的租约领取：先按同键互斥筛出候选，再复用 `outbox::sql::SqlLeaseTable` 执行条件 UPDATE 抢占与读回。
pub(crate) async fn claim<C: ConnectionTrait>(
    db: &C,
    tables: &SearchSyncTables,
    token: &str,
    now: i64,
    lease_until: i64,
    limit: u32,
) -> Result<Vec<ClaimedChange>, SearchError> {
    if limit == 0 {
        return Ok(Vec::new());
    }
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
    let ids: Vec<Value> = rows
        .iter()
        .map(|row| int(row, 0).map(Value::from))
        .collect::<Result<_, _>>()?;
    let rows = lease_table(outbox)
        .claim_selected_ids(
            db,
            "id, index_name, item_key, attempts",
            token,
            now,
            lease_until,
            ids,
        )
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
    lease_table(&tables.outbox)
        .delete_owned_i64(db, token, ids)
        .await
        .map_err(failed("search outbox delete"))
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
    lease_table(&tables.outbox)
        .release_owned_i64(db, token, ids, retry_at, error, refund)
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
    lease_table(&tables.outbox)
        .surrender_leases_except_i64(db, tokens, kept, Value::from(now), true)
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
