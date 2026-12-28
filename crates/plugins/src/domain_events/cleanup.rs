use crate::domain_events::config::DomainEventsCleanupConfig;
use crate::domain_events::error::DomainEventError;
use crate::domain_events::store::DomainEventStore;
use kxed_core::plugin::{BackgroundDrain, PluginStopToken};
use std::sync::Arc;
use std::time::Duration;

/// 单轮领域事件表清理报告。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DomainEventsCleanupReport {
    /// 本轮是否成功抢占多实例清理租约；`false` 表示另一实例正在清理或无表配置保留期。
    pub acquired_lease: bool,
    /// 本轮删除的已发送 Outbox 行数。
    pub outbox_deleted: u64,
    /// 本轮删除的过期 Inbox 行数。
    pub inbox_deleted: u64,
    /// 本轮删除的过期 Watermark 行数。
    pub watermark_deleted: u64,
    /// 本轮实际执行的删除批次数。
    pub batches_run: u32,
    /// 本轮达到单轮批次上限或被停机中断，表中可能仍有待清理数据。
    pub has_more: bool,
}

/// 领域事件三张表（Outbox / Inbox / Watermark）按保留期分批限速清理执行器。
pub struct DomainEventsCleanup {
    store: Arc<dyn DomainEventStore>,
    config: DomainEventsCleanupConfig,
    instance_id: String,
}

impl DomainEventsCleanup {
    pub fn new(
        store: Arc<dyn DomainEventStore>,
        config: DomainEventsCleanupConfig,
        instance_id: String,
    ) -> Self {
        Self {
            store,
            config,
            instance_id,
        }
    }

    /// 执行一轮按保留期分批清理（可选响应 `stop` 停机中止，多实例互斥，按批限速）。
    pub async fn run_once_at(
        &self,
        now_ms: i64,
        stop: Option<&PluginStopToken>,
    ) -> Result<DomainEventsCleanupReport, DomainEventError> {
        let mut report = DomainEventsCleanupReport::default();
        if !self.config.has_any_retention() || is_cancelled(stop) {
            return Ok(report);
        }
        let lease_until_ms = now_ms.saturating_add(self.config.lease_duration_ms());
        let Some(lease) = self
            .store
            .acquire_cleanup_lease(&self.instance_id, now_ms, lease_until_ms)
            .await?
        else {
            return Ok(report);
        };
        report.acquired_lease = true;

        let res = self.run_batches(now_ms, stop, &mut report).await;
        lease.release().await;
        res?;
        Ok(report)
    }

    async fn run_batches(
        &self,
        now_ms: i64,
        stop: Option<&PluginStopToken>,
        report: &mut DomainEventsCleanupReport,
    ) -> Result<(), DomainEventError> {
        let batch_size = self.config.batch_size.max(1);
        let max_batches = self.config.max_batches_per_round.max(1);
        let batch_interval = self.config.batch_interval;

        if let Some(retention) = self.config.outbox_retention {
            let cutoff_ms = cutoff_at(now_ms, retention);
            self.drain_table(
                batch_size,
                max_batches,
                batch_interval,
                stop,
                report,
                |limit| self.store.delete_expired_outbox_batch(cutoff_ms, limit),
                |r, n| r.outbox_deleted += n,
            )
            .await?;
        }
        if let Some(retention) = self.config.inbox_retention {
            let cutoff_ms = cutoff_at(now_ms, retention);
            self.drain_table(
                batch_size,
                max_batches,
                batch_interval,
                stop,
                report,
                |limit| self.store.delete_expired_inbox_batch(cutoff_ms, limit),
                |r, n| r.inbox_deleted += n,
            )
            .await?;
        }
        if let Some(retention) = self.config.watermark_retention {
            let cutoff_ms = cutoff_at(now_ms, retention);
            self.drain_table(
                batch_size,
                max_batches,
                batch_interval,
                stop,
                report,
                |limit| self.store.delete_expired_watermark_batch(cutoff_ms, limit),
                |r, n| r.watermark_deleted += n,
            )
            .await?;
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    async fn drain_table<'a, F, Fut, A>(
        &'a self,
        batch_size: u32,
        max_batches: u32,
        batch_interval: Duration,
        stop: Option<&PluginStopToken>,
        report: &mut DomainEventsCleanupReport,
        mut delete_batch: F,
        mut add_deleted: A,
    ) -> Result<(), DomainEventError>
    where
        F: FnMut(u32) -> Fut,
        Fut: std::future::Future<Output = Result<u64, DomainEventError>> + 'a,
        A: FnMut(&mut DomainEventsCleanupReport, u64),
    {
        while report.batches_run < max_batches {
            if is_cancelled(stop) {
                report.has_more = true;
                return Ok(());
            }
            let deleted = delete_batch(batch_size).await?;
            report.batches_run += 1;
            add_deleted(report, deleted);
            if deleted < u64::from(batch_size) {
                return Ok(());
            }
            if report.batches_run >= max_batches {
                report.has_more = true;
                return Ok(());
            }
            if !batch_interval.is_zero() {
                match stop {
                    Some(token) => {
                        tokio::select! {
                            biased;
                            () = token.cancelled() => {
                                report.has_more = true;
                                return Ok(());
                            }
                            () = tokio::time::sleep(batch_interval) => {}
                        }
                    }
                    None => tokio::time::sleep(batch_interval).await,
                }
            }
        }
        report.has_more = true;
        Ok(())
    }

    /// 后台按期清理循环：响应停机与 `/drain/tasks` 排空协调。
    pub async fn run_with_drain(self: Arc<Self>, stop: PluginStopToken, drain: BackgroundDrain) {
        let interval = self.config.interval;
        loop {
            if stop.is_cancelled() {
                return;
            }
            let Some(batch) = drain.try_enter_batch() else {
                tokio::select! {
                    biased;
                    () = stop.cancelled() => return,
                    () = drain.wait_resumed() => continue,
                }
            };
            let now_ms = kxed_utils::time::now_unix_ms_i64();
            let has_more = match self.run_once_at(now_ms, Some(&stop)).await {
                Ok(report) => report.has_more,
                Err(err) => {
                    tracing::warn!(error = %err, "domain events cleanup round failed");
                    false
                }
            };
            drop(batch);
            if stop.is_cancelled() {
                return;
            }
            let wait = if has_more {
                self.config.batch_interval.min(interval)
            } else {
                interval
            };
            tokio::select! {
                biased;
                () = stop.cancelled() => return,
                () = drain.draining() => {}
                () = tokio::time::sleep(wait) => {}
            }
        }
    }
}

fn is_cancelled(stop: Option<&PluginStopToken>) -> bool {
    stop.is_some_and(PluginStopToken::is_cancelled)
}

fn cutoff_at(now_ms: i64, retention: Duration) -> i64 {
    let retention_ms = kxed_utils::time::duration_ms_i64(retention).max(1);
    now_ms.saturating_sub(retention_ms)
}
