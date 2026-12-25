mod page;

use super::config::MAX_IMPORT_PAGE_SIZE;
use super::dead_letter::DeadLetterEntry;
use super::detached;
use super::progress::{ImportState, PREPARING};
use super::snapshot::Rows;
use super::store::SearchSyncStore;
use crate::seaorm::sea_orm::{ColumnTrait, QueryFilter, QueryOrder, QuerySelect};
use crate::search::hydrate::key_value;
use crate::search::{IndexSchema, IndexWriter, Search, SearchError, Searchable};
use page::{Page, commit_page};
use std::sync::Arc;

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
/// `resume` 是调用方读到的进行中导入的 `started_seq`，只续传这一次导入，不重新登记进度。
pub(crate) async fn run<E: IndexWriter, M: Searchable + 'static>(
    search: &Arc<Search<E>>,
    store: &Arc<dyn SearchSyncStore>,
    options: ImportOptions,
    finish: bool,
    resume: Option<u64>,
) -> Result<ImportReport, SearchError> {
    let db = search.database().clone();
    let settings = *search.sync_settings();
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
    // 先登记进度再创建索引，确保中断残留的物理索引可续传或清理；已有写入页后跳过 ensure，避免表名互换后对被替换表重复校验。
    let loaded = store.load_progress(&target).await?;
    if let Some(seq) = resume {
        let current = loaded
            .as_ref()
            .filter(|current| current.started_seq == seq && current.index == M::INDEX);
        match current {
            Some(current) if current.state == ImportState::Running => {}
            Some(current) if current.state == ImportState::Done => {
                return Ok(ImportReport {
                    index: M::INDEX.to_owned(),
                    target,
                    started_seq: seq,
                    rows: current.rows,
                    failed: 0,
                    completed: true,
                });
            }
            _ => {
                return Err(SearchError::Engine(format!(
                    "rebuild {target} was abandoned or restarted before its import resumed; run reindex again"
                )));
            }
        }
    }
    let progress = match loaded {
        Some(progress) if progress.state == ImportState::Running && progress.index == M::INDEX => {
            let stage = store.progress_stage(&target).await?;
            if stage.as_deref() == Some(PREPARING) {
                prepare::<E, M>(search, store, &schema, &target).await?;
            } else if progress.last_key.is_none()
                && stage.as_deref() == Some(ImportState::Running.as_str())
            {
                search.engine().ensure_index(&schema).await?;
                search.mark_prepared(schema.index());
            }
            progress
        }
        _ => {
            let progress = store.start_import(M::INDEX, &target).await?;
            prepare::<E, M>(search, store, &schema, &target).await?;
            progress
        }
    };
    let version = progress.started_seq;
    let rows = Arc::new(Rows::<M>::new(column, version));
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
                store
                    .transition_progress(&target, running, ImportState::Done.as_str())
                    .await?;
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
        let read = models.len() as u64;
        let scanned = report.rows + read;
        let page = Page {
            target: target.clone(),
            ops,
            dead,
            next_key: next_key.clone(),
            read,
            scanned,
        };
        match detached(commit_page(
            search.clone(),
            store.clone(),
            rows.clone(),
            page,
        ))
        .await??
        {
            Some(failed) => {
                report.failed += failed;
                report.rows = scanned;
                last_key = Some(next_key);
            }
            None => {
                let current = store.load_progress(&target).await?;
                let Some(current) = current.filter(|current| current.started_seq == version) else {
                    return Err(SearchError::Engine(format!(
                        "import into {target} was restarted by another call"
                    )));
                };
                report.rows = current.rows;
                last_key = current.last_key;
            }
        }
        pages += 1;
    }
}

/// 建好索引才把进度改为 running，relay 从此对目标双写。此前只写主索引的变更都提交在改进度之前（relay 领取之后才读进度），导入之后扫描到的已是它们的结果。进度已被放弃时删除刚建的目标；整段在独立 task 里，调用方被丢弃时建好的目标也不残留。
async fn prepare<E: IndexWriter, M: Searchable + 'static>(
    search: &Arc<Search<E>>,
    store: &Arc<dyn SearchSyncStore>,
    schema: &IndexSchema,
    target: &str,
) -> Result<(), SearchError> {
    let (search, store, schema, target) = (
        search.clone(),
        store.clone(),
        schema.clone(),
        target.to_owned(),
    );
    detached(async move {
        search.engine().ensure_index(&schema).await?;
        search.mark_prepared(schema.index());
        let running = ImportState::Running.as_str();
        if store.transition_progress(&target, PREPARING, running).await? {
            return Ok(());
        }
        match store.progress_stage(&target).await? {
            Some(stage) if stage == ImportState::Failed.as_str() => {
                if target != M::INDEX {
                    if let Err(error) = search.engine().drop_index(&target).await {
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
    })
    .await?
}

fn entry<M: Searchable>(key: String, version: u64, reason: &str, attempts: u32) -> DeadLetterEntry {
    DeadLetterEntry {
        index: M::INDEX.to_owned(),
        key,
        seq: i64::try_from(version).unwrap_or(i64::MAX),
        reason: format!("import: {reason}"),
        attempts: i64::from(attempts),
    }
}
