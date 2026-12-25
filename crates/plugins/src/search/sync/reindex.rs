use super::import::{self, ImportOptions};
use super::progress::{ImportState, PREPARING, SWITCHING};
use super::sql::now_ms;
use super::{SyncRelay, detached};
use crate::search::{IndexWriter, SearchError, Searchable};
use std::time::{Duration, Instant};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReindexOptions {
    pub page_size: Option<u32>,
    /// 切换后保留替换下的物理索引以备回滚；默认自动删除。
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
    /// 切换前别名服务的物理索引（首次切换前若为同名具体索引则为该名称，重试沿用首次切换前持久化的记录）；内容互换引擎返回承载换下数据的 `physical`。
    pub previous: Option<String>,
    pub rows: u64,
    pub failed: u64,
    pub caught_up: bool,
}

impl<E: IndexWriter> SyncRelay<E> {
    /// 零停机重建：导入新物理索引，期间 relay 对它双写，追平后原子切换别名。
    /// 中途失败时进度保持 running 或 switching，再次调用从断点继续同一个物理索引。
    pub async fn reindex<M: Searchable + 'static>(
        &self,
        options: ReindexOptions,
    ) -> Result<ReindexReport, SearchError> {
        let (physical, resume) = match self.store.running_rebuild(M::INDEX).await? {
            Some(progress) => (progress.target, Some(progress.started_seq)),
            None => (format!("{}__{}", M::INDEX, now_ms()), None),
        };
        let import = ImportOptions {
            target: Some(physical.clone()),
            page_size: options.page_size,
            max_pages: None,
        };
        let imported =
            import::run::<E, M>(&self.search, &self.store, import, false, resume).await?;
        let horizon = self.store.allocate_seq().await?;
        let caught_up = self
            .catch_up(M::INDEX, horizon, options.catch_up_timeout)
            .await?;
        let mut report = ReindexReport {
            alias: M::INDEX.to_owned(),
            physical: physical.clone(),
            previous: None,
            rows: imported.rows,
            failed: imported.failed,
            caught_up,
        };
        let (running, done) = (ImportState::Running.as_str(), ImportState::Done.as_str());
        if !self
            .store
            .transition_progress(&physical, running, SWITCHING)
            .await?
        {
            let stage = self.store.progress_stage(&physical).await?;
            if stage.as_deref() == Some(done) {
                report.previous = self
                    .store
                    .previous_index(&physical)
                    .await?
                    .flatten()
                    .filter(|name| *name != physical);
                return Ok(report);
            }
            if stage.as_deref() != Some(SWITCHING) {
                if stage.as_deref() == Some(ImportState::Failed.as_str()) {
                    let (search, unused) = (self.search.clone(), physical.clone());
                    detached(async move {
                        if let Err(error) = search.engine().drop_index(&unused).await {
                            tracing::warn!(error = %error, "search reindex could not drop the abandoned index");
                        }
                    })
                    .await?;
                }
                return Err(SearchError::Engine(format!(
                    "rebuild {physical} was abandoned before the alias switch; run reindex again"
                )));
            }
        }
        let recorded = self.served_before(M::INDEX, &physical).await?;
        // 别名切换、标记 done 与回收被替换索引置于同一独立任务内，确保调用方中途取消时切换流程仍完整收口。
        let (search, store, keep_previous) = (
            self.search.clone(),
            self.store.clone(),
            options.keep_previous,
        );
        report.previous = detached(async move {
            let engine = search.engine();
            let swapped = match engine.swap_alias(M::INDEX, &physical).await {
                Ok(swapped) => swapped,
                Err(error) => {
                    if matches!(error, SearchError::Unsupported(_)) {
                        let failed = ImportState::Failed.as_str();
                        let transition = store.transition_progress(&physical, SWITCHING, failed);
                        let abandoned = match transition.await {
                            Ok(_) => true,
                            Err(write) => {
                                tracing::warn!(error = %write, "search reindex could not mark the unsupported rebuild failed");
                                let stage = store.progress_stage(&physical).await;
                                matches!(stage, Ok(Some(stage)) if stage == failed)
                            }
                        };
                        if abandoned {
                            if let Err(cleanup) = engine.drop_index(&physical).await {
                                tracing::warn!(error = %cleanup, "search reindex could not drop the unused index");
                            }
                        }
                    }
                    return Err(error);
                }
            };
            // 指针切换引擎以切换前持久化的前任索引为准；内容互换引擎由 `swap_alias` 返回承载换下数据的表名。
            let (previous, live) = match recorded {
                Some(recorded) => (recorded.filter(|name| *name != physical), physical.as_str()),
                None => (swapped, M::INDEX),
            };
            let retired = previous.clone().filter(|prior| {
                !keep_previous && prior.as_str() != M::INDEX && prior.as_str() != live
            });
            // 并发调用已率先写入 done 时直接返回；写入回执丢失时通过重读状态确认当次切换已完成。
            let switched = match store.transition_progress(&physical, SWITCHING, done).await {
                Ok(switched) => switched,
                Err(error) => match store.progress_stage(&physical).await {
                    Ok(Some(stage)) if stage == done => true,
                    _ => return Err(error),
                },
            };
            if !switched {
                return Ok(previous);
            }
            if let Err(error) = engine.flush(M::INDEX).await {
                tracing::warn!(error = %error, "search reindex could not flush the switched index");
            }
            if let Some(prior) = retired {
                if let Err(error) = engine.drop_index(&prior).await {
                    tracing::warn!(error = %error, "search reindex could not drop the previous index");
                }
            }
            Ok(previous)
        })
        .await??;
        Ok(report)
    }

    /// 放弃 `index` 进行中的重建：进度改为 failed，relay 停止双写，未切换的物理索引被删除。
    /// 返回被放弃的物理索引；没有进行中的重建时返回 `None`。别名已服务该索引、或别名名下什么都没有时拒绝，再次 `reindex` 即可完成它。
    pub async fn abandon_rebuild(&self, index: &str) -> Result<Option<String>, SearchError> {
        let Some(rebuild) = self.store.running_rebuild(index).await? else {
            return Ok(None);
        };
        let engine = self.search.engine();
        match engine.alias_target(index).await {
            Ok(Some(live)) if live == rebuild.target => {
                return Err(SearchError::invalid(format!(
                    "index {index} already serves {}; run reindex again to finish the rebuild",
                    rebuild.target
                )));
            }
            // 别名与同名索引都不存在时（Typesense 删除同名 collection 后切换失败）目标是唯一跟上变更的副本。
            Ok(None) => {
                return Err(SearchError::invalid(format!(
                    "index {index} serves nothing and {} holds the only copy; run reindex again to finish the rebuild",
                    rebuild.target
                )));
            }
            Ok(Some(_)) | Err(SearchError::Unsupported(_)) => {}
            Err(error) => return Err(error),
        }
        let failed = ImportState::Failed.as_str();
        if !self.store.abandon_rebuild(&rebuild.target).await?
            && !self
                .store
                .transition_progress(&rebuild.target, PREPARING, failed)
                .await?
        {
            if self.store.progress_stage(&rebuild.target).await?.as_deref() == Some(SWITCHING) {
                return Err(SearchError::invalid(format!(
                    "index {index} is switching to {}; run reindex again to finish the rebuild",
                    rebuild.target
                )));
            }
            return Ok(None);
        }
        let (search, unused) = (self.search.clone(), rebuild.target.clone());
        detached(async move {
            if let Err(error) = search.engine().drop_index(&unused).await {
                tracing::warn!(error = %error, "search rebuild abandon could not drop the unused index");
            }
        })
        .await?;
        Ok(Some(rebuild.target))
    }

    /// 首次切换前把别名指向写进进度行，重试沿用该记录：切换已生效而回包丢失时，引擎此刻看到的指向已是新索引。
    /// 返回 `None` 表示引擎按互换内容切换，没有可记录的指向。
    async fn served_before(
        &self,
        alias: &str,
        physical: &str,
    ) -> Result<Option<Option<String>>, SearchError> {
        if let Some(recorded) = self.store.previous_index(physical).await? {
            return Ok(Some(recorded));
        }
        let target = match self.search.engine().alias_target(alias).await {
            Ok(target) => target,
            Err(SearchError::Unsupported(_)) => return Ok(None),
            Err(error) => return Err(error),
        };
        self.store
            .record_previous_index(physical, target.as_deref())
            .await?;
        Ok(self.store.previous_index(physical).await?.or(Some(target)))
    }

    /// 等到序号不超过 `horizon` 的变更全部处理完。本 relay 参与处理，其他进程的 relay 同时推进。
    /// 计数与轮次的暂时失败（慢盘超时、引擎不可达）退避后继续，到 `timeout` 仍按未追平切换。
    async fn catch_up(
        &self,
        index: &str,
        horizon: i64,
        timeout: Duration,
    ) -> Result<bool, SearchError> {
        let deadline = Instant::now() + timeout;
        let mut failures = 0_u32;
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            let count = self.store.pending_upto(index, horizon);
            match tokio::time::timeout(remaining, count).await {
                Ok(Ok(0)) => return Ok(true),
                Ok(Ok(_) | Err(SearchError::Unavailable)) | Err(_) => {}
                Ok(Err(error)) => return Err(error),
            }
            if self.stopping() {
                return Err(SearchError::Unavailable);
            }
            if Instant::now() >= deadline {
                return Ok(false);
            }
            let pause = match self.run_once().await {
                Ok(report) if report.stalled() => {
                    failures = failures.saturating_add(1);
                    self.settings().backoff(failures)
                }
                Ok(report) if report.claimed > 0 => {
                    failures = 0;
                    continue;
                }
                Ok(_) => self.settings().poll_interval,
                Err(SearchError::Unavailable) => {
                    failures = failures.saturating_add(1);
                    self.settings().backoff(failures)
                }
                Err(error) => return Err(error),
            };
            let remaining = deadline.saturating_duration_since(Instant::now());
            tokio::time::sleep(pause.min(remaining)).await;
        }
    }
}
