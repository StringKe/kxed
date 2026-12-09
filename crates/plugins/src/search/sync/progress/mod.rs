mod seq;

use super::sql::{failed, int, now_ms, optional_text, statement, text};
use super::tables::SearchSyncTables;
use crate::seaorm::sea_orm::{ConnectionTrait, QueryResult, Value};
use crate::search::SearchError;
use std::collections::HashMap;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub(crate) use seq::{allocate_seq, start};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImportState {
    Running,
    Done,
    Failed,
}

/// 以下两个进度值对外都报告为 `Running`，`abandon` 都不接受。`PREPARING` 是目标索引还没建好，relay 不对它双写；`SWITCHING` 是重建正在切换别名，relay 继续双写。
pub(crate) const PREPARING: &str = "preparing";
pub(crate) const SWITCHING: &str = "switching";

impl ImportState {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Running => "running",
            Self::Done => "done",
            Self::Failed => "failed",
        }
    }

    fn parse(value: &str) -> Self {
        match value {
            "running" | PREPARING | SWITCHING => Self::Running,
            "done" => Self::Done,
            _ => Self::Failed,
        }
    }
}

/// 一次导入的断点。`started_seq` 是导入写入引擎时使用的版本号。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImportProgress {
    pub index: String,
    pub target: String,
    pub last_key: Option<String>,
    pub started_seq: u64,
    pub rows: u64,
    pub state: ImportState,
    pub updated_at: SystemTime,
}

/// relay 每轮读取的导入状态：`seq` 是该索引导入版本的最大值，不超过它的变更要换发新序号；`targets` 是已建好索引、进行中的重建目标，relay 对它们双写。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SyncFence {
    pub seq: i64,
    pub targets: Vec<String>,
}

const COLUMNS: &str =
    "index_name, target_index, last_key, started_seq, rows_done, state, updated_at";

fn decode(row: &QueryResult) -> Result<ImportProgress, SearchError> {
    let updated_at = u64::try_from(int(row, 6)?).unwrap_or_default();
    Ok(ImportProgress {
        index: text(row, 0)?,
        target: text(row, 1)?,
        last_key: optional_text(row, 2)?,
        started_seq: u64::try_from(int(row, 3)?).unwrap_or_default(),
        rows: u64::try_from(int(row, 4)?).unwrap_or_default(),
        state: ImportState::parse(&text(row, 5)?),
        updated_at: UNIX_EPOCH + Duration::from_millis(updated_at),
    })
}

async fn select<C: ConnectionTrait>(
    db: &C,
    tables: &SearchSyncTables,
    filter: &str,
    values: Vec<Value>,
) -> Result<Vec<ImportProgress>, SearchError> {
    let progress = &tables.progress;
    let sql = format!("SELECT {COLUMNS} FROM {progress} {filter}");
    let rows = db
        .query_all_raw(statement(db.get_database_backend(), &sql, values))
        .await
        .map_err(failed("search import progress read"))?;
    rows.iter().map(decode).collect()
}

pub(crate) async fn fences<C: ConnectionTrait>(
    db: &C,
    tables: &SearchSyncTables,
) -> Result<HashMap<String, SyncFence>, SearchError> {
    let progress = &tables.progress;
    let sql = format!("SELECT index_name, target_index, started_seq, state FROM {progress}");
    let rows = db
        .query_all_raw(statement(db.get_database_backend(), &sql, Vec::new()))
        .await
        .map_err(failed("search import progress read"))?;
    let mut fences: HashMap<String, SyncFence> = HashMap::new();
    for row in &rows {
        let (index, target, state) = (text(row, 0)?, text(row, 1)?, text(row, 3)?);
        let fence = fences.entry(index.clone()).or_default();
        fence.seq = fence.seq.max(int(row, 2)?);
        let mirrored = state == ImportState::Running.as_str() || state == SWITCHING;
        if mirrored && target != index {
            fence.targets.push(target);
        }
    }
    Ok(fences)
}

pub(crate) async fn load<C: ConnectionTrait>(
    db: &C,
    tables: &SearchSyncTables,
    target: &str,
) -> Result<Option<ImportProgress>, SearchError> {
    let rows = select(db, tables, "WHERE target_index = ?", vec![target.into()]).await?;
    Ok(rows.into_iter().next())
}

/// 进行中的导入优先，其次是最近更新的一条。
pub(crate) async fn latest<C: ConnectionTrait>(
    db: &C,
    tables: &SearchSyncTables,
    index: &str,
) -> Result<Option<ImportProgress>, SearchError> {
    let mut rows = select(db, tables, "WHERE index_name = ?", vec![index.into()]).await?;
    rows.sort_by_key(|progress| (progress.state == ImportState::Running, progress.updated_at));
    Ok(rows.pop())
}

pub(crate) async fn running_rebuild<C: ConnectionTrait>(
    db: &C,
    tables: &SearchSyncTables,
    index: &str,
) -> Result<Option<ImportProgress>, SearchError> {
    let rows = select(
        db,
        tables,
        "WHERE index_name = ? AND state IN (?, ?, ?) AND target_index <> index_name",
        vec![
            index.into(),
            ImportState::Running.as_str().into(),
            PREPARING.into(),
            SWITCHING.into(),
        ],
    )
    .await?;
    Ok(rows.into_iter().next())
}

pub(crate) async fn advance<C: ConnectionTrait>(
    db: &C,
    tables: &SearchSyncTables,
    target: &str,
    started_seq: u64,
    last_key: &str,
    from: u64,
    rows: u64,
) -> Result<bool, SearchError> {
    let progress = &tables.progress;
    let sql = format!(
        "UPDATE {progress} SET last_key = ?, rows_done = ?, updated_at = ? \
         WHERE target_index = ? AND started_seq = ? AND rows_done = ?"
    );
    let column = |value: u64| i64::try_from(value).unwrap_or(i64::MAX);
    let values = vec![
        last_key.into(),
        column(rows).into(),
        now_ms().into(),
        target.into(),
        column(started_seq).into(),
        column(from).into(),
    ];
    let result = db
        .execute_raw(statement(db.get_database_backend(), &sql, values))
        .await
        .map_err(failed("search import progress write"))?;
    Ok(result.rows_affected() > 0)
}

pub(crate) async fn previous<C: ConnectionTrait>(
    db: &C,
    tables: &SearchSyncTables,
    target: &str,
) -> Result<Option<Option<String>>, SearchError> {
    let progress = &tables.progress;
    let sql = format!("SELECT previous_index FROM {progress} WHERE target_index = ?");
    let row = db
        .query_one_raw(statement(
            db.get_database_backend(),
            &sql,
            vec![target.into()],
        ))
        .await
        .map_err(failed("search import progress read"))?;
    let Some(row) = row else {
        return Ok(None);
    };
    Ok(optional_text(&row, 0)?.map(|name| Some(name).filter(|name| !name.is_empty())))
}

pub(crate) async fn record_previous<C: ConnectionTrait>(
    db: &C,
    tables: &SearchSyncTables,
    target: &str,
    previous: Option<&str>,
) -> Result<(), SearchError> {
    let progress = &tables.progress;
    let sql = format!(
        "UPDATE {progress} SET previous_index = ?, updated_at = ? \
         WHERE target_index = ? AND previous_index IS NULL"
    );
    let values = vec![
        previous.unwrap_or_default().into(),
        now_ms().into(),
        target.into(),
    ];
    db.execute_raw(statement(db.get_database_backend(), &sql, values))
        .await
        .map_err(failed("search import progress write"))?;
    Ok(())
}

pub(crate) async fn abandon<C: ConnectionTrait>(
    db: &C,
    tables: &SearchSyncTables,
    target: &str,
) -> Result<bool, SearchError> {
    let progress = &tables.progress;
    let sql = format!(
        "UPDATE {progress} SET state = ?, updated_at = ? \
         WHERE target_index = ? AND state = ? AND target_index <> index_name"
    );
    let values = vec![
        ImportState::Failed.as_str().into(),
        now_ms().into(),
        target.into(),
        ImportState::Running.as_str().into(),
    ];
    let result = db
        .execute_raw(statement(db.get_database_backend(), &sql, values))
        .await
        .map_err(failed("search import progress write"))?;
    Ok(result.rows_affected() > 0)
}

pub(crate) async fn transition<C: ConnectionTrait>(
    db: &C,
    tables: &SearchSyncTables,
    target: &str,
    from: &str,
    to: &str,
) -> Result<bool, SearchError> {
    let progress = &tables.progress;
    let sql = format!(
        "UPDATE {progress} SET state = ?, updated_at = ? WHERE target_index = ? AND state = ?"
    );
    let values = vec![to.into(), now_ms().into(), target.into(), from.into()];
    let result = db
        .execute_raw(statement(db.get_database_backend(), &sql, values))
        .await
        .map_err(failed("search import progress write"))?;
    Ok(result.rows_affected() > 0)
}

pub(crate) async fn stage<C: ConnectionTrait>(
    db: &C,
    tables: &SearchSyncTables,
    target: &str,
) -> Result<Option<String>, SearchError> {
    let progress = &tables.progress;
    let sql = format!("SELECT state FROM {progress} WHERE target_index = ?");
    let row = db
        .query_one_raw(statement(
            db.get_database_backend(),
            &sql,
            vec![target.into()],
        ))
        .await
        .map_err(failed("search import progress read"))?;
    row.as_ref().map(|row| text(row, 0)).transpose()
}
