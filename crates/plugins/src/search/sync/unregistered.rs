//! 改索引名或删掉实体后，旧名字下的 outbox 行没有进程会写入，一直计入积压；运维命令据此列出并清除它们。

use super::sql::{failed, int, now_ms, placeholders, statement, text};
use super::tables::SearchSyncTables;
use crate::seaorm::sea_orm::{ConnectionTrait, Value};
use crate::search::SearchError;
use std::collections::BTreeMap;
use std::time::Duration;

/// 每批删除的行数：大积压分批删，单条语句不长时间持锁。
const PURGE_BATCH: u64 = 1_000;

/// outbox 或 dead letter 表里出现过的一个索引名。
pub(crate) struct NamedBacklog {
    pub pending: u64,
    pub oldest_pending: Option<Duration>,
    pub dead_letters: u64,
}

/// 默认表里出现过的全部索引名，按名字排序。
pub(crate) async fn backlogs<C: ConnectionTrait>(
    db: &C,
) -> Result<BTreeMap<String, NamedBacklog>, SearchError> {
    backlogs_within(db, &SearchSyncTables::default()).await
}

pub(crate) async fn backlogs_within<C: ConnectionTrait>(
    db: &C,
    tables: &SearchSyncTables,
) -> Result<BTreeMap<String, NamedBacklog>, SearchError> {
    let backend = db.get_database_backend();
    let outbox_table = &tables.outbox;
    let dead_letter_table = &tables.dead_letter;
    let outbox = format!(
        "SELECT index_name, COUNT(*), MIN(created_at) FROM {outbox_table} WHERE index_name <> '' GROUP BY index_name"
    );
    let rows = db
        .query_all_raw(statement(backend, &outbox, Vec::new()))
        .await
        .map_err(failed("search outbox backlog"))?;
    let now = now_ms();
    let mut named = BTreeMap::new();
    for row in &rows {
        let oldest = row
            .try_get_by_index::<Option<i64>>(2)
            .map_err(|error| SearchError::database("search outbox backlog", &error))?;
        named.insert(
            text(row, 0)?,
            NamedBacklog {
                pending: u64::try_from(int(row, 1)?).unwrap_or_default(),
                oldest_pending: oldest.map(|created_at| {
                    Duration::from_millis(u64::try_from(now - created_at).unwrap_or_default())
                }),
                dead_letters: 0,
            },
        );
    }
    let dead = format!("SELECT index_name, COUNT(*) FROM {dead_letter_table} GROUP BY index_name");
    let rows = db
        .query_all_raw(statement(backend, &dead, Vec::new()))
        .await
        .map_err(failed("search dead letter backlog"))?;
    for row in &rows {
        let entry = named.entry(text(row, 0)?).or_insert(NamedBacklog {
            pending: 0,
            oldest_pending: None,
            dead_letters: 0,
        });
        entry.dead_letters = u64::try_from(int(row, 1)?).unwrap_or_default();
    }
    Ok(named)
}

/// 已删除的行数；`interrupted` 是中途的存储错误，此前各批已经提交。
#[derive(Default)]
pub(crate) struct Purged {
    pub outbox: u64,
    pub dead_letters: u64,
    pub interrupted: Option<SearchError>,
}

/// 删除默认表中一个索引名下的全部 outbox 行与 dead letter，每批一条语句；同样的参数重跑会接着删。
pub(crate) async fn purge<C: ConnectionTrait>(db: &C, index: &str) -> Purged {
    purge_within(db, &SearchSyncTables::default(), index).await
}

pub(crate) async fn purge_within<C: ConnectionTrait>(
    db: &C,
    tables: &SearchSyncTables,
    index: &str,
) -> Purged {
    let mut purged = Purged::default();
    for (table, deleted) in [
        (tables.outbox.as_str(), &mut purged.outbox),
        (tables.dead_letter.as_str(), &mut purged.dead_letters),
    ] {
        if let Err(error) = purge_table(db, table, index, deleted).await {
            purged.interrupted = Some(error);
            break;
        }
    }
    purged
}

async fn purge_table<C: ConnectionTrait>(
    db: &C,
    table: &str,
    index: &str,
    deleted: &mut u64,
) -> Result<(), SearchError> {
    let backend = db.get_database_backend();
    let select = format!("SELECT id FROM {table} WHERE index_name = ? LIMIT {PURGE_BATCH}");
    loop {
        let rows = db
            .query_all_raw(statement(backend, &select, vec![index.into()]))
            .await
            .map_err(failed("search unregistered rows"))?;
        if rows.is_empty() {
            return Ok(());
        }
        let ids = rows
            .iter()
            .map(|row| int(row, 0))
            .collect::<Result<Vec<_>, _>>()?;
        let delete = format!(
            "DELETE FROM {table} WHERE index_name = ? AND id IN ({})",
            placeholders(ids.len())
        );
        let mut values = vec![Value::from(index)];
        values.extend(ids.into_iter().map(Value::from));
        let result = db
            .execute_raw(statement(backend, &delete, values))
            .await
            .map_err(failed("search unregistered purge"))?;
        *deleted += result.rows_affected();
    }
}
