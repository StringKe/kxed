use super::{ImportProgress, ImportState, PREPARING};
use crate::seaorm::sea_orm::{ConnectionTrait, DatabaseConnection, DbBackend};
use crate::search::sync::sql::{begin, failed, int, now_ms, statement, OUTBOX, PROGRESS};
use crate::search::SearchError;
use std::time::{Duration, UNIX_EPOCH};

/// 取一个高于此前全部 outbox 行的序号：插入再删除一行占位，id 被消耗但不留下行。
/// 用 `MAX(id)` 不行，已处理的行被删除后最大值会回退。
async fn allocate<C: ConnectionTrait>(db: &C) -> Result<i64, SearchError> {
    let backend = db.get_database_backend();
    let insert = format!(
        "INSERT INTO {OUTBOX} (index_name, item_key, created_at, lease_owner, lease_until) \
         VALUES ('', 'fence', ?, 'fence', ?)"
    );
    let values = vec![now_ms().into(), i64::MAX.into()];
    let id = if backend == DbBackend::Postgres {
        let row = db
            .query_one_raw(statement(
                backend,
                &format!("{insert} RETURNING id"),
                values,
            ))
            .await
            .map_err(failed("search sync sequence"))?
            .ok_or_else(|| SearchError::Engine("sequence allocation returned no row".to_owned()))?;
        int(&row, 0)?
    } else {
        let result = db
            .execute_raw(statement(backend, &insert, values))
            .await
            .map_err(failed("search sync sequence"))?;
        i64::try_from(result.last_insert_id()).unwrap_or(i64::MAX)
    };
    let delete = format!("DELETE FROM {OUTBOX} WHERE id = ?");
    db.execute_raw(statement(backend, &delete, vec![id.into()]))
        .await
        .map_err(failed("search sync sequence"))?;
    Ok(id)
}

pub(crate) async fn allocate_seq(db: &DatabaseConnection) -> Result<i64, SearchError> {
    let transaction = begin(db).await?;
    let seq = allocate(&transaction).await?;
    transaction
        .commit()
        .await
        .map_err(failed("search sync sequence"))?;
    Ok(seq)
}

/// 新导入：序号分配与进度行写入同一事务，relay 看到进度行时序号已经确定。进度从 `PREPARING` 开始。
pub(crate) async fn start(
    db: &DatabaseConnection,
    index: &str,
    target: &str,
) -> Result<ImportProgress, SearchError> {
    let transaction = begin(db).await?;
    let seq = allocate(&transaction).await?;
    let backend = transaction.get_database_backend();
    let now = now_ms();
    let remove = format!("DELETE FROM {PROGRESS} WHERE target_index = ?");
    transaction
        .execute_raw(statement(backend, &remove, vec![target.into()]))
        .await
        .map_err(failed("search import progress write"))?;
    let insert = format!(
        "INSERT INTO {PROGRESS} (target_index, index_name, last_key, started_seq, rows_done, state, updated_at) \
         VALUES (?, ?, NULL, ?, 0, ?, ?)"
    );
    let values = vec![
        target.into(),
        index.into(),
        seq.into(),
        PREPARING.into(),
        now.into(),
    ];
    transaction
        .execute_raw(statement(backend, &insert, values))
        .await
        .map_err(failed("search import progress write"))?;
    transaction
        .commit()
        .await
        .map_err(failed("search import progress write"))?;
    Ok(ImportProgress {
        index: index.to_owned(),
        target: target.to_owned(),
        last_key: None,
        started_seq: u64::try_from(seq).unwrap_or_default(),
        rows: 0,
        state: ImportState::Running,
        updated_at: UNIX_EPOCH + Duration::from_millis(u64::try_from(now).unwrap_or_default()),
    })
}
