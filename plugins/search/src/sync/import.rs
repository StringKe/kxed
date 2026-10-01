use super::config::MAX_IMPORT_PAGE_SIZE;
use super::dead_letter::{self, Entry};
use super::progress::{self, ImportState, PREPARING};
use super::snapshot::Rows;
use super::sql::{begin, failed};
use super::{batch, outbox};
use crate::hydrate::key_value;
use crate::{
    EngineCaps, IndexOp, IndexSchema, IndexWriter, OpOutcome, Search, SearchError, Searchable,
};
use kxed_plugin_seaorm::sea_orm::{ColumnTrait, QueryFilter, QueryOrder, QuerySelect};

const MAX_TARGET_BYTES: usize = 160;
const UNSERIALIZABLE: &str = "document is not serializable";

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ImportOptions {
    /// 写入的物理索引；为空时写入 `M::INDEX`。
    pub target: Option<String>,
    /// 为空时使用 `SyncSettings::import_page_size`。
    pub page_size: Option<u32>,
    /// 本次调用最多处理的页数，达到后返回并保留断点，下一次调用从断点继续。
    pub max_pages: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImportReport {
    pub index: String,
    pub target: String,
    /// 本次导入写入引擎的版本号，高于导入开始前分配的全部 outbox 序号。
    pub started_seq: u64,
    /// 累计扫描的业务行，包含此前中断的调用。
    pub rows: u64,
    /// 本次调用移入 dead letter 的 key。
    pub failed: u64,
    pub completed: bool,
}

/// `finish` 为 false 时扫描完成也保持 running：重建在切换别名前仍需要 relay 双写。
pub(crate) async fn run<E: IndexWriter, M: Searchable + 'static>(
    search: &Search<E>,
    options: ImportOptions,
    finish: bool,
) -> Result<ImportReport, SearchError> {
    let db = search.database().clone();
    let settings = *search.sync_settings();
    let unversioned = !search.engine().caps().external_versions;
    let target = options
        .target
        .clone()
        .unwrap_or_else(|| M::INDEX.to_owned());
    if target.is_empty() || target.len() > MAX_TARGET_BYTES {
        return Err(SearchError::invalid(format!(
            "import target must be 1 to {MAX_TARGET_BYTES} bytes"
        )));
    }
    let column = super::registry::single_key::<M>("import")?;
    let schema = if target == M::INDEX {
        M::schema()
    } else {
        M::schema().with_index(target.clone())
    };
    // 先登记进度再建索引，中断时留下的物理索引总有进度行可续传或放弃。写过页后不再 ensure：
    // ClickHouse 重建在互换表名后崩溃时这个名字已持有旧表，不能再按新 schema 校验。
    let progress = match progress::load(&*db, &target).await? {
        Some(progress) if progress.state == ImportState::Running && progress.index == M::INDEX => {
            let stage = progress::stage(&*db, &target).await?;
            if stage.as_deref() == Some(PREPARING) {
                prepare::<E, M>(search, &schema, &target).await?;
            } else if progress.last_key.is_none()
                && stage.as_deref() == Some(ImportState::Running.as_str())
            {
                search.engine().ensure_index(&schema).await?;
            }
            progress
        }
        _ => {
            let progress = progress::start(&db, M::INDEX, &target).await?;
            prepare::<E, M>(search, &schema, &target).await?;
            progress
        }
    };
    let version = progress.started_seq;
    let rows = Rows::<M>::new(column, version);
    let page_size = options
        .page_size
        .unwrap_or(settings.import_page_size)
        .clamp(1, MAX_IMPORT_PAGE_SIZE);
    let mut report = ImportReport {
        index: M::INDEX.to_owned(),
        target: target.clone(),
        started_seq: version,
        rows: progress.rows,
        failed: 0,
        completed: false,
    };
    let mut last_key = progress.last_key;
    let mut pages = 0_u64;
    loop {
        if options.max_pages.is_some_and(|max| pages >= max) {
            return Ok(report);
        }
        let mut select = M::find()
            .order_by_asc(rows.column)
            .limit(u64::from(page_size));
        if let Some(last) = &last_key {
            let Some(value) = key_value(&rows.column_type, last)? else {
                return Err(SearchError::invalid(
                    "stored import position does not match the primary key type",
                ));
            };
            select = select.filter(rows.column.gt(value));
        }
        let models = select
            .all(&*db)
            .await
            .map_err(|error| SearchError::database("search import page", &error))?;
        let Some(last) = models.last() else {
            if finish {
                let running = ImportState::Running.as_str();
                progress::transition(&*db, &target, running, ImportState::Done.as_str()).await?;
            }
            report.completed = true;
            return Ok(report);
        };
        let next_key = M::key(last);
        let mut ops = Vec::with_capacity(models.len());
        let mut dead = Vec::new();
        for model in &models {
            match rows.op(model) {
                Ok(op) => ops.push(op),
                Err(key) => dead.push(entry::<M>(key, version, UNSERIALIZABLE, 1)),
            }
        }
        let written = write_page::<E, M>(search, &target, &rows, ops, &mut dead).await?;
        let changed = if unversioned {
            rows.stale(&db, &written).await?
        } else {
            Vec::new()
        };
        let scanned = report.rows + models.len() as u64;
        // 断点与本页的 dead letter、重新入队的变更同一事务提交：断连后续传重做这一页时不会重复写 dead letter。
        let transaction = begin(&db).await?;
        dead_letter::insert(&transaction, &dead).await?;
        outbox::record(&transaction, &changed).await?;
        progress::advance(&transaction, &target, &next_key, scanned).await?;
        transaction
            .commit()
            .await
            .map_err(failed("search import progress write"))?;
        dead_letter::counted(&dead);
        report.failed += dead.len() as u64;
        report.rows = scanned;
        metrics::counter!("kxed_search_import_rows_total", "index" => M::INDEX)
            .increment(models.len() as u64);
        last_key = Some(next_key);
        pages += 1;
    }
}

/// 建好索引才把进度改为 running，relay 从此对目标双写。此前只写主索引的变更都提交在改进度之前（relay 领取之后才读进度），
/// 导入之后扫描到的已是它们的结果。进度已被放弃时删除刚建的目标。
async fn prepare<E: IndexWriter, M: Searchable>(
    search: &Search<E>,
    schema: &IndexSchema,
    target: &str,
) -> Result<(), SearchError> {
    search.engine().ensure_index(schema).await?;
    let db = search.database().clone();
    if progress::transition(&*db, target, PREPARING, ImportState::Running.as_str()).await? {
        return Ok(());
    }
    match progress::stage(&*db, target).await? {
        Some(stage) if stage == ImportState::Failed.as_str() => {
            if target != M::INDEX {
                if let Err(error) = search.engine().drop_index(target).await {
                    tracing::warn!(error = %error, "search import could not drop the abandoned index");
                }
            }
            Err(SearchError::Engine(format!(
                "import into {target} was abandoned before its index was ready; run it again"
            )))
        }
        Some(_) => Ok(()),
        None => Err(SearchError::Engine(format!(
            "import progress for {target} disappeared before its index was ready"
        ))),
    }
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
    let settings = *search.sync_settings();
    let caps = search.engine().caps();
    let mut written = Vec::with_capacity(ops.len());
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
    Ok(written)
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

fn entry<M: Searchable>(key: String, version: u64, reason: &str, attempts: u32) -> Entry {
    Entry {
        index: M::INDEX.to_owned(),
        key,
        seq: i64::try_from(version).unwrap_or(i64::MAX),
        reason: format!("import: {reason}"),
        attempts: i64::from(attempts),
    }
}
