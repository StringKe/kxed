use super::import::{self, ImportOptions};
use super::outbox;
use super::progress::{self, ImportState};
use super::sql::now_ms;
use super::SyncRelay;
use crate::{IndexWriter, SearchError, Searchable};
use std::time::{Duration, Instant};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReindexOptions {
    pub page_size: Option<u32>,
    /// 切换后保留旧物理索引，便于回退；默认删除。
    pub keep_previous: bool,
    /// 切换前等待 outbox 追平的上限。超时仍会切换，未追平的变更由 relay 继续写入新索引。
    pub catch_up_timeout: Duration,
}

impl Default for ReindexOptions {
    fn default() -> Self {
        Self {
            page_size: None,
            keep_previous: false,
            catch_up_timeout: Duration::from_secs(60),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReindexReport {
    pub alias: String,
    pub physical: String,
    /// 切换前别名指向的物理索引；首次重建时是原来与别名同名的索引。
    pub previous: Option<String>,
    pub rows: u64,
    pub failed: u64,
    pub caught_up: bool,
}

impl<E: IndexWriter> SyncRelay<E> {
    /// 零停机重建：导入新物理索引，期间 relay 对它双写，追平后原子切换别名。
    /// 中途失败时进度保持 running，再次调用从断点继续同一个物理索引。
    pub async fn reindex<M: Searchable + 'static>(
        &self,
        options: ReindexOptions,
    ) -> Result<ReindexReport, SearchError> {
        let db = self.search.database().clone();
        let physical = match progress::running_rebuild(&*db, M::INDEX).await? {
            Some(progress) => progress.target,
            None => format!("{}__{}", M::INDEX, now_ms()),
        };
        let import = ImportOptions {
            target: Some(physical.clone()),
            page_size: options.page_size,
            max_pages: None,
        };
        let imported = import::run::<E, M>(&self.search, import, false).await?;
        let horizon = progress::allocate_seq(&db).await?;
        let caught_up = self
            .catch_up(M::INDEX, horizon, options.catch_up_timeout)
            .await?;
        let engine = self.search.engine();
        let previous = match engine.swap_alias(M::INDEX, &physical).await {
            Ok(previous) => previous,
            Err(error) => {
                if matches!(error, SearchError::Unsupported(_)) {
                    progress::finish(&*db, &physical, ImportState::Failed).await?;
                    if let Err(cleanup) = engine.drop_index(&physical).await {
                        tracing::warn!(error = %cleanup, "search reindex could not drop the unused index");
                    }
                }
                return Err(error);
            }
        };
        progress::finish(&*db, &physical, ImportState::Done).await?;
        engine.flush(M::INDEX).await?;
        if let Some(old) = previous.as_deref().filter(|_| !options.keep_previous) {
            // 与别名同名的旧索引已在切换时移除；ClickHouse 互换表名后 `physical` 这个名字持有旧数据，照常删除。
            if old != M::INDEX {
                if let Err(error) = engine.drop_index(old).await {
                    tracing::warn!(error = %error, "search reindex could not drop the previous index");
                }
            }
        }
        Ok(ReindexReport {
            alias: M::INDEX.to_owned(),
            physical,
            previous,
            rows: imported.rows,
            failed: imported.failed,
            caught_up,
        })
    }

    /// 等到序号不超过 `horizon` 的变更全部处理完。本 relay 参与处理，其他进程的 relay 同时推进。
    async fn catch_up(
        &self,
        index: &str,
        horizon: i64,
        timeout: Duration,
    ) -> Result<bool, SearchError> {
        let db = self.search.database().clone();
        let started = Instant::now();
        loop {
            if outbox::pending_upto(&*db, index, horizon).await? == 0 {
                return Ok(true);
            }
            if started.elapsed() >= timeout {
                return Ok(false);
            }
            let report = self.run_once().await?;
            if report.claimed == 0 {
                tokio::time::sleep(self.settings().poll_interval).await;
            }
        }
    }
}
