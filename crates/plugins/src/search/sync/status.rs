use super::progress::{self, ImportProgress};
use super::sql::{failed, int, now_ms, statement, text};
use super::tables::SearchSyncTables;
use super::{dead_letter, SyncRegistry};
use crate::seaorm::sea_orm::{ConnectionTrait, QueryResult};
use crate::search::SearchError;
use std::collections::{HashMap, HashSet};
use std::time::Duration;

/// 一个索引的同步状态。`oldest_pending` 与 `kxed_search_sync_lag_seconds{index}` 同源。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SyncStatus {
    pub pending: u64,
    pub oldest_pending: Option<Duration>,
    pub dead_letters: u64,
    pub import: Option<ImportProgress>,
}

/// 单个索引在 outbox 中的积压统计。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct OutboxBacklog {
    pub pending: u64,
    pub oldest_pending: Option<Duration>,
}

fn backlog(row: &QueryResult, now: i64, offset: usize) -> Result<OutboxBacklog, SearchError> {
    let pending = u64::try_from(int(row, offset)?).unwrap_or_default();
    let oldest_pending = row
        .try_get_by_index::<Option<i64>>(offset + 1)
        .map_err(|error| SearchError::database("search sync status", &error))?
        .map(|created_at| {
            Duration::from_millis(u64::try_from(now - created_at).unwrap_or_default())
        });
    Ok(OutboxBacklog {
        pending,
        oldest_pending,
    })
}

pub(crate) async fn status<C: ConnectionTrait>(
    db: &C,
    tables: &SearchSyncTables,
    index: &str,
) -> Result<SyncStatus, SearchError> {
    let outbox = &tables.outbox;
    let sql = format!("SELECT COUNT(*), MIN(created_at) FROM {outbox} WHERE index_name = ?");
    let row = db
        .query_one_raw(statement(
            db.get_database_backend(),
            &sql,
            vec![index.into()],
        ))
        .await
        .map_err(failed("search sync status"))?;
    let backlog = match row {
        Some(row) => backlog(&row, now_ms(), 0)?,
        None => OutboxBacklog::default(),
    };
    Ok(SyncStatus {
        pending: backlog.pending,
        oldest_pending: backlog.oldest_pending,
        dead_letters: dead_letter::count(db, tables, index).await?,
        import: progress::latest(db, tables, index).await?,
    })
}

pub(crate) async fn outbox_backlogs<C: ConnectionTrait>(
    db: &C,
    tables: &SearchSyncTables,
) -> Result<HashMap<String, OutboxBacklog>, SearchError> {
    let outbox = &tables.outbox;
    let sql = format!(
        "SELECT index_name, COUNT(*), MIN(created_at) FROM {outbox} WHERE index_name <> '' GROUP BY index_name"
    );
    let rows = db
        .query_all_raw(statement(db.get_database_backend(), &sql, Vec::new()))
        .await
        .map_err(failed("search sync status"))?;
    let now = now_ms();
    let mut seen: HashMap<String, OutboxBacklog> = HashMap::with_capacity(rows.len());
    for row in &rows {
        seen.insert(text(row, 0)?, backlog(row, now, 1)?);
    }
    Ok(seen)
}

/// 刷新积压指标；已注册但没有积压的索引、以及上次发布过而行已清除的未注册索引都置零。
pub(crate) fn publish_metrics(
    mut seen: HashMap<String, OutboxBacklog>,
    registry: &SyncRegistry,
    previous: HashSet<String>,
) -> HashSet<String> {
    let registered = registry.indexes().map(str::to_owned);
    for index in registered.chain(previous) {
        seen.entry(index).or_default();
    }
    let mut published = HashSet::with_capacity(seen.len());
    for (index, backlog) in seen {
        let lag = backlog.oldest_pending.map_or(0.0, |age| age.as_secs_f64());
        metrics::gauge!("kxed_search_sync_lag_seconds", "index" => index.clone()).set(lag);
        metrics::gauge!("kxed_search_sync_pending_rows", "index" => index.clone())
            .set(backlog.pending as f64);
        if backlog.pending > 0 {
            published.insert(index);
        }
    }
    published
}
