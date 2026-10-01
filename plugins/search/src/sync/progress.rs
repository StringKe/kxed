use super::sql::{begin, failed, int, now_ms, optional_text, statement, text, OUTBOX, PROGRESS};
use crate::SearchError;
use kxed_plugin_seaorm::sea_orm::{
    ConnectionTrait, DatabaseConnection, DbBackend, QueryResult, Value,
};
use std::collections::HashMap;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImportState {
    Running,
    Done,
    Failed,
}

/// 以下两个进度值对外都报告为 `Running`，`abandon` 都不接受。`PREPARING` 是目标索引还没建好，relay 不对它双写；
/// `SWITCHING` 是重建正在切换别名，relay 继续双写。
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

/// relay 每轮读取的导入状态：`seq` 是该索引导入版本的最大值，不超过它的变更要换发新序号；
/// `targets` 是已建好索引、进行中的重建目标，relay 对它们双写。
#[derive(Default)]
pub(crate) struct Fence {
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
    filter: &str,
    values: Vec<Value>,
) -> Result<Vec<ImportProgress>, SearchError> {
    let sql = format!("SELECT {COLUMNS} FROM {PROGRESS} {filter}");
    let rows = db
        .query_all_raw(statement(db.get_database_backend(), &sql, values))
        .await
        .map_err(failed("search import progress read"))?;
    rows.iter().map(decode).collect()
}

pub(crate) async fn fences<C: ConnectionTrait>(
    db: &C,
) -> Result<HashMap<String, Fence>, SearchError> {
    let sql = format!("SELECT index_name, target_index, started_seq, state FROM {PROGRESS}");
    let rows = db
        .query_all_raw(statement(db.get_database_backend(), &sql, Vec::new()))
        .await
        .map_err(failed("search import progress read"))?;
    let mut fences: HashMap<String, Fence> = HashMap::new();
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
    target: &str,
) -> Result<Option<ImportProgress>, SearchError> {
    let rows = select(db, "WHERE target_index = ?", vec![target.into()]).await?;
    Ok(rows.into_iter().next())
}

/// 进行中的导入优先，其次是最近更新的一条。
pub(crate) async fn latest<C: ConnectionTrait>(
    db: &C,
    index: &str,
) -> Result<Option<ImportProgress>, SearchError> {
    let mut rows = select(db, "WHERE index_name = ?", vec![index.into()]).await?;
    rows.sort_by_key(|progress| (progress.state == ImportState::Running, progress.updated_at));
    Ok(rows.pop())
}

pub(crate) async fn running_rebuild<C: ConnectionTrait>(
    db: &C,
    index: &str,
) -> Result<Option<ImportProgress>, SearchError> {
    let rows = select(
        db,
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

pub(crate) async fn advance<C: ConnectionTrait>(
    db: &C,
    target: &str,
    last_key: &str,
    rows: u64,
) -> Result<(), SearchError> {
    let sql = format!(
        "UPDATE {PROGRESS} SET last_key = ?, rows_done = ?, updated_at = ? WHERE target_index = ?"
    );
    let values = vec![
        last_key.into(),
        i64::try_from(rows).unwrap_or(i64::MAX).into(),
        now_ms().into(),
        target.into(),
    ];
    db.execute_raw(statement(db.get_database_backend(), &sql, values))
        .await
        .map_err(failed("search import progress write"))?;
    Ok(())
}

/// 重建切换前记下的别名指向。外层 `None` 表示尚未记录；空串列值表示记录时别名没有指向。
pub(crate) async fn previous<C: ConnectionTrait>(
    db: &C,
    target: &str,
) -> Result<Option<Option<String>>, SearchError> {
    let sql = format!("SELECT previous_index FROM {PROGRESS} WHERE target_index = ?");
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

/// 只写入尚未记录的行：已记录的值来自首次切换之前，重试时别名可能已经指向新索引。
pub(crate) async fn record_previous<C: ConnectionTrait>(
    db: &C,
    target: &str,
    previous: Option<&str>,
) -> Result<(), SearchError> {
    let sql = format!(
        "UPDATE {PROGRESS} SET previous_index = ?, updated_at = ? \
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

/// 只改仍在进行的重建，返回是否改动；已完成或已放弃的记录保持原状。
pub(crate) async fn abandon<C: ConnectionTrait>(db: &C, target: &str) -> Result<bool, SearchError> {
    let sql = format!(
        "UPDATE {PROGRESS} SET state = ?, updated_at = ? \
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

/// 只在进度仍为 `from` 时改为 `to`，返回是否改动；`from` 与 `to` 不同，MySQL 的影响行数也可靠。
pub(crate) async fn transition<C: ConnectionTrait>(
    db: &C,
    target: &str,
    from: &str,
    to: &str,
) -> Result<bool, SearchError> {
    let sql = format!(
        "UPDATE {PROGRESS} SET state = ?, updated_at = ? WHERE target_index = ? AND state = ?"
    );
    let values = vec![to.into(), now_ms().into(), target.into(), from.into()];
    let result = db
        .execute_raw(statement(db.get_database_backend(), &sql, values))
        .await
        .map_err(failed("search import progress write"))?;
    Ok(result.rows_affected() > 0)
}

/// 进度行的原始状态值，区分对外同为 `Running` 的 `preparing`、`running` 与 `switching`。
pub(crate) async fn stage<C: ConnectionTrait>(
    db: &C,
    target: &str,
) -> Result<Option<String>, SearchError> {
    let sql = format!("SELECT state FROM {PROGRESS} WHERE target_index = ?");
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
