use super::progress::{self, ImportProgress};
use super::sql::{failed, int, now_ms, statement, text, OUTBOX};
use super::{dead_letter, SyncRegistry};
use crate::SearchError;
use kxed_plugin_seaorm::sea_orm::{ConnectionTrait, QueryResult};
use std::collections::HashMap;
use std::time::Duration;

/// 一个索引的同步状态。`oldest_pending` 与 `kxed_search_sync_lag_seconds{index}` 同源。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SyncStatus {
    pub pending: u64,
    pub oldest_pending: Option<Duration>,
    pub dead_letters: u64,
    pub import: Option<ImportProgress>,
}

struct Backlog {
    pending: u64,
    oldest: Option<Duration>,
}

fn backlog(row: &QueryResult, now: i64, offset: usize) -> Result<Backlog, SearchError> {
    let pending = u64::try_from(int(row, offset)?).unwrap_or_default();
    let oldest = row
        .try_get_by_index::<Option<i64>>(offset + 1)
        .map_err(|error| SearchError::database("search sync status", &error))?
        .map(|created_at| {
            Duration::from_millis(u64::try_from(now - created_at).unwrap_or_default())
        });
    Ok(Backlog { pending, oldest })
}

pub(crate) async fn status<C: ConnectionTrait>(
    db: &C,
    index: &str,
) -> Result<SyncStatus, SearchError> {
    let sql = format!("SELECT COUNT(*), MIN(created_at) FROM {OUTBOX} WHERE index_name = ?");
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
        None => Backlog {
            pending: 0,
            oldest: None,
        },
    };
    Ok(SyncStatus {
        pending: backlog.pending,
        oldest_pending: backlog.oldest,
        dead_letters: dead_letter::count(db, index).await?,
        import: progress::latest(db, index).await?,
    })
}

/// 每轮 relay 结束后刷新积压指标；已注册但没有积压的索引置零，避免指标停在旧值。
pub(crate) async fn publish<C: ConnectionTrait>(
    db: &C,
    registry: &SyncRegistry,
) -> Result<(), SearchError> {
    let sql = format!(
        "SELECT index_name, COUNT(*), MIN(created_at) FROM {OUTBOX} WHERE index_name <> '' GROUP BY index_name"
    );
    let rows = db
        .query_all_raw(statement(db.get_database_backend(), &sql, Vec::new()))
        .await
        .map_err(failed("search sync status"))?;
    let now = now_ms();
    let mut seen: HashMap<String, Backlog> = HashMap::with_capacity(rows.len());
    for row in &rows {
        seen.insert(text(row, 0)?, backlog(row, now, 1)?);
    }
    for index in registry.indexes() {
        seen.entry(index.to_owned()).or_insert(Backlog {
            pending: 0,
            oldest: None,
        });
    }
    for (index, backlog) in seen {
        let lag = backlog.oldest.map_or(0.0, |age| age.as_secs_f64());
        metrics::gauge!("kxed_search_sync_lag_seconds", "index" => index.clone()).set(lag);
        metrics::gauge!("kxed_search_sync_pending_rows", "index" => index)
            .set(backlog.pending as f64);
    }
    Ok(())
}
