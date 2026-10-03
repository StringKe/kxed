use super::import::{self, ImportOptions};
use super::outbox;
use super::progress::{self, ImportState, PREPARING, SWITCHING};
use super::sql::now_ms;
use super::{detached, SyncRelay};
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
    /// 切换前别名指向的物理索引，首次重建时是原来与别名同名的索引；重试沿用首次切换前的记录。
    /// 互换内容的引擎（ClickHouse、Meilisearch）是 `physical`，此时它持有旧数据。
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
        let db = self.search.database().clone();
        let (physical, resume) = match progress::running_rebuild(&*db, M::INDEX).await? {
            Some(progress) => (progress.target, Some(progress.started_seq)),
            None => (format!("{}__{}", M::INDEX, now_ms()), None),
        };
        let import = ImportOptions {
            target: Some(physical.clone()),
            page_size: options.page_size,
            max_pages: None,
        };
        let imported = import::run::<E, M>(&self.search, import, false, resume).await?;
        let horizon = progress::allocate_seq(&db).await?;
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
        if !progress::transition(&*db, &physical, running, SWITCHING).await? {
            let stage = progress::stage(&*db, &physical).await?;
            if stage.as_deref() == Some(done) {
                report.previous = progress::previous(&*db, &physical)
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
        // 切换、写 done 与删旧索引在同一个独立 task 里：调用方在切换中被丢弃时进度仍落到 done，
        // Typesense 也不会停在删掉同名 collection 之后的缺口期。
        let (search, keep_previous) = (self.search.clone(), options.keep_previous);
        report.previous = detached(async move {
            let db = search.database().clone();
            let engine = search.engine();
            let swapped = match engine.swap_alias(M::INDEX, &physical).await {
                Ok(swapped) => swapped,
                Err(error) => {
                    if matches!(error, SearchError::Unsupported(_)) {
                        let failed = ImportState::Failed.as_str();
                        let transition = progress::transition(&*db, &physical, SWITCHING, failed);
                        let abandoned = match transition.await {
                            Ok(_) => true,
                            Err(write) => {
                                tracing::warn!(error = %write, "search reindex could not mark the unsupported rebuild failed");
                                let stage = progress::stage(&*db, &physical).await;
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
            // 改指向的引擎以切换前记录的指向为准，别名此后服务 `physical`；互换内容的引擎由 `swap_alias`
            // 给出持有旧数据的名字，别名名本身继续服务。
            let (previous, live) = match recorded {
                Some(recorded) => (recorded.filter(|name| *name != physical), physical.as_str()),
                None => (swapped, M::INDEX),
            };
            // 与别名同名的旧索引已在切换时移除。
            let stale = previous.clone().filter(|old| {
                !keep_previous && old.as_str() != M::INDEX && old.as_str() != live
            });
            // 并发的另一次调用已写 done 时由它收尾，这里不再重复删除旧索引。写 done 的回执丢失时以重读的进度为准，
            // 已是 done 即本调用完成了切换。
            let switched = match progress::transition(&*db, &physical, SWITCHING, done).await {
                Ok(switched) => switched,
                Err(error) => match progress::stage(&*db, &physical).await {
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
            if let Some(old) = stale {
                if let Err(error) = engine.drop_index(&old).await {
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
        let db = self.search.database().clone();
        let Some(rebuild) = progress::running_rebuild(&*db, index).await? else {
            return Ok(None);
        };
        let engine = self.search.engine();
        match engine.alias_target(index).await {
            Ok(Some(live)) if live == rebuild.target => {
                return Err(SearchError::invalid(format!(
                    "index {index} already serves {}; run reindex again to finish the rebuild",
                    rebuild.target
                )))
            }
            // 别名与同名索引都不存在时（Typesense 删除同名 collection 后切换失败）目标是唯一跟上变更的副本。
            Ok(None) => {
                return Err(SearchError::invalid(format!(
                    "index {index} serves nothing and {} holds the only copy; run reindex again to finish the rebuild",
                    rebuild.target
                )))
            }
            Ok(Some(_)) | Err(SearchError::Unsupported(_)) => {}
            Err(error) => return Err(error),
        }
        let failed = ImportState::Failed.as_str();
        if !progress::abandon(&*db, &rebuild.target).await?
            && !progress::transition(&*db, &rebuild.target, PREPARING, failed).await?
        {
            if progress::stage(&*db, &rebuild.target).await?.as_deref() == Some(SWITCHING) {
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
        let db = self.search.database().clone();
        if let Some(recorded) = progress::previous(&*db, physical).await? {
            return Ok(Some(recorded));
        }
        let target = match self.search.engine().alias_target(alias).await {
            Ok(target) => target,
            Err(SearchError::Unsupported(_)) => return Ok(None),
            Err(error) => return Err(error),
        };
        progress::record_previous(&*db, physical, target.as_deref()).await?;
        Ok(progress::previous(&*db, physical).await?.or(Some(target)))
    }

    /// 等到序号不超过 `horizon` 的变更全部处理完。本 relay 参与处理，其他进程的 relay 同时推进。
    /// 计数与轮次的暂时失败（慢盘超时、引擎不可达）退避后继续，到 `timeout` 仍按未追平切换。
    async fn catch_up(
        &self,
        index: &str,
        horizon: i64,
        timeout: Duration,
    ) -> Result<bool, SearchError> {
        let db = self.search.database().clone();
        let deadline = Instant::now() + timeout;
        let mut failures = 0_u32;
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            let count = outbox::pending_upto(&*db, index, horizon);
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
