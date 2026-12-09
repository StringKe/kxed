use super::{ImportProgress, ImportState, PREPARING};
use crate::seaorm::sea_orm::{ConnectionTrait, DatabaseConnection};
use crate::search::sync::sql::{begin, failed, now_ms, statement};
use crate::search::sync::tables::SearchSyncTables;
use crate::search::SearchError;
use std::time::{Duration, UNIX_EPOCH};

/// 取一个高于此前全部 outbox 行的雪花序号，不再依赖自增列或占位写删。
async fn allocate<C: ConnectionTrait>(_db: &C) -> Result<i64, SearchError> {
    Ok(kxed_utils::id::next_id_i64())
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
    tables: &SearchSyncTables,
    index: &str,
    target: &str,
) -> Result<ImportProgress, SearchError> {
    let progress = &tables.progress;
    let transaction = begin(db).await?;
    let seq = allocate(&transaction).await?;
    let backend = transaction.get_database_backend();
    let now = now_ms();
    let remove = format!("DELETE FROM {progress} WHERE target_index = ?");
    transaction
        .execute_raw(statement(backend, &remove, vec![target.into()]))
        .await
        .map_err(failed("search import progress write"))?;
    let insert = format!(
        "INSERT INTO {progress} (target_index, index_name, last_key, started_seq, rows_done, state, updated_at) \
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
