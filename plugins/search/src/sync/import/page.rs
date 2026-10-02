use super::{entry, UNSERIALIZABLE};
use crate::log_gate::LogGate;
use crate::sync::dead_letter::{self, Entry};
use crate::sync::progress;
use crate::sync::snapshot::Rows;
use crate::sync::sql::{begin, failed};
use crate::sync::{batch, outbox};
use crate::{EngineCaps, IndexOp, IndexWriter, OpOutcome, Search, SearchError, Searchable};
use kxed_plugin_seaorm::sea_orm::DatabaseConnection;
use std::sync::Arc;

pub(super) struct Page {
    pub target: String,
    pub ops: Vec<IndexOp>,
    pub dead: Vec<Entry>,
    pub next_key: String,
    /// 本页扫描的业务行数。
    pub read: u64,
    pub scanned: u64,
}

/// 写入、写后重读与断点在独立 task 里做完：调用方丢弃 future 时，已写进引擎的旧快照仍会把变化的 key 交给 relay，
/// 扫描行数照常计数，失败照常记日志。
pub(super) async fn commit_page<E: IndexWriter, M: Searchable>(
    search: Arc<Search<E>>,
    rows: Arc<Rows<M>>,
    page: Page,
) -> Result<Option<u64>, SearchError> {
    let target = page.target.clone();
    let committed = commit::<E, M>(search, rows, page).await;
    if let Err(error) = &committed {
        static GATE: LogGate = LogGate::new();
        if let Some(suppressed) = GATE.admit() {
            tracing::warn!(index = M::INDEX, target = %target, error = %error, suppressed, "search import page failed");
        }
    }
    committed
}

/// 断点与本页的 dead letter、重新入队的变更同一事务提交。断点已被同一导入的另一次提交推过本页时整页回滚、返回 `None`，
/// 只把写后重读发现变化的 key 单独交给 relay：本页的旧快照已经写进引擎。
async fn commit<E: IndexWriter, M: Searchable>(
    search: Arc<Search<E>>,
    rows: Arc<Rows<M>>,
    page: Page,
) -> Result<Option<u64>, SearchError> {
    let Page {
        target,
        ops,
        mut dead,
        next_key,
        read,
        scanned,
    } = page;
    let db = search.database().clone();
    let written = write_page::<E, M>(&search, &target, &rows, ops, &mut dead).await?;
    let changed = if search.engine().caps().external_versions {
        Vec::new()
    } else {
        rows.stale(&db, &written).await?
    };
    let transaction = begin(&db).await?;
    dead_letter::insert(&transaction, &dead).await?;
    outbox::record(&transaction, &changed).await?;
    let from = scanned - read;
    if !progress::advance(
        &transaction,
        &target,
        rows.version,
        &next_key,
        from,
        scanned,
    )
    .await?
    {
        transaction
            .rollback()
            .await
            .map_err(failed("search import progress rollback"))?;
        requeue(&db, &changed).await?;
        return Ok(None);
    }
    transaction
        .commit()
        .await
        .map_err(failed("search import progress write"))?;
    dead_letter::counted(&dead);
    metrics::counter!("kxed_search_import_rows_total", "index" => M::INDEX).increment(read);
    Ok(Some(dead.len() as u64))
}

/// 重试一页里的可重试项直到 `max_attempts`，返回写入成功的 op；整批或条目不可达用尽次数时返回错误、不写 dead letter，断点停在上一页。
/// 引擎不按版本拒绝旧写入时，每次重试前按 key 重读业务行，不把读页时的旧快照再写一遍。
async fn write_page<E: IndexWriter, M: Searchable>(
    search: &Search<E>,
    target: &str,
    rows: &Rows<M>,
    ops: Vec<IndexOp>,
    dead: &mut Vec<Entry>,
) -> Result<Vec<IndexOp>, SearchError> {
    let mut written = Vec::with_capacity(ops.len());
    match retry_page(search, target, rows, ops, dead, &mut written).await {
        Ok(()) => Ok(written),
        Err(error) => {
            if !search.engine().caps().external_versions && !written.is_empty() {
                if let Err(requeue) = requeue_stale(search, rows, &written).await {
                    tracing::warn!(error = %requeue, "search import could not requeue rows changed during a failed page");
                }
            }
            Err(error)
        }
    }
}

/// 失败的一页不推进断点，但已写入的 chunk 可能用旧快照覆盖了 relay 的新值：变化的 key 以新序号交给 relay。
async fn requeue_stale<E: IndexWriter, M: Searchable>(
    search: &Search<E>,
    rows: &Rows<M>,
    written: &[IndexOp],
) -> Result<(), SearchError> {
    let db = search.database();
    let changed = rows.stale(db, written).await?;
    requeue(db, &changed).await
}

async fn requeue(db: &DatabaseConnection, changed: &[(String, String)]) -> Result<(), SearchError> {
    if changed.is_empty() {
        return Ok(());
    }
    let transaction = begin(db).await?;
    outbox::record(&transaction, changed).await?;
    transaction
        .commit()
        .await
        .map_err(failed("search import requeue write"))
}

async fn retry_page<E: IndexWriter, M: Searchable>(
    search: &Search<E>,
    target: &str,
    rows: &Rows<M>,
    ops: Vec<IndexOp>,
    dead: &mut Vec<Entry>,
    written: &mut Vec<IndexOp>,
) -> Result<(), SearchError> {
    let settings = *search.sync_settings();
    let caps = search.engine().caps();
    let mut work = chunks::<M>(ops, caps, rows.version, 0, dead);
    while let Some((pending, attempt)) = work.pop() {
        let attempt = attempt + 1;
        let expected = pending.len();
        let retry = match search.engine().upsert_batch(target, pending.clone()).await {
            Ok(outcomes) if outcomes.len() == expected => {
                let mut retry = Vec::new();
                for (op, outcome) in pending.into_iter().zip(outcomes) {
                    match outcome {
                        OpOutcome::Applied | OpOutcome::Ignored => written.push(op),
                        OpOutcome::Unavailable if attempt >= settings.max_attempts => {
                            return Err(SearchError::Unavailable)
                        }
                        OpOutcome::Unavailable => retry.push(op),
                        OpOutcome::Retryable(_) if attempt < settings.max_attempts => {
                            retry.push(op)
                        }
                        OpOutcome::Retryable(reason) | OpOutcome::Failed(reason) => {
                            let key = batch::key(&op).to_owned();
                            dead.push(entry::<M>(key, rows.version, &reason, attempt));
                        }
                    }
                }
                retry
            }
            Ok(_) => {
                return Err(SearchError::Engine(
                    "engine returned a mismatched batch result".to_owned(),
                ))
            }
            Err(error) if attempt >= settings.max_attempts => return Err(error),
            Err(_) => pending,
        };
        if retry.is_empty() {
            continue;
        }
        tokio::time::sleep(settings.backoff(attempt)).await;
        let retry = if caps.external_versions {
            retry
        } else {
            let keys = retry.iter().map(|op| batch::key(op).to_owned()).collect();
            let mut current = Vec::with_capacity(retry.len());
            for (key, op) in rows.reload(search.database(), keys).await? {
                match op {
                    Some(op) => current.push(op),
                    None => dead.push(entry::<M>(key, rows.version, UNSERIALIZABLE, attempt)),
                }
            }
            current
        };
        work.extend(chunks::<M>(retry, caps, rows.version, attempt, dead));
    }
    Ok(())
}

/// 按引擎单批上限切分，倒序返回供出栈；单个就超过字节上限的进 dead letter。
fn chunks<M: Searchable>(
    ops: Vec<IndexOp>,
    caps: EngineCaps,
    version: u64,
    attempt: u32,
    dead: &mut Vec<Entry>,
) -> Vec<(Vec<IndexOp>, u32)> {
    let mut items = Vec::with_capacity(ops.len());
    for op in ops {
        let size = batch::size(&op);
        if size > caps.max_batch_bytes {
            let key = batch::key(&op).to_owned();
            let reason = "document exceeds the engine batch limit";
            dead.push(entry::<M>(key, version, reason, attempt.max(1)));
        } else {
            items.push((op, size));
        }
    }
    let mut split: Vec<_> = batch::split(items, caps)
        .into_iter()
        .map(|chunk| (chunk, attempt))
        .collect();
    split.reverse();
    split
}
