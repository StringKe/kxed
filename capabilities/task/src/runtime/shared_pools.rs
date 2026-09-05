use super::RuntimeShared;
use crate::entry::{Entry, StoredOutcome, WorkItem};
use crate::{TaskId, TaskStatus};
use std::sync::Arc;
use tokio::time::Instant;

/// `RuntimeShared` 的就绪/延迟/重试队列调度与运行中任务登记：与实体注册、结算方法分开维护，
/// 因为这些方法只围绕队列和定时器状态协作，不触碰幂等台账或结果台账。
impl RuntimeShared {
    pub fn push_ready(&self, entry: Arc<Entry>) {
        self.ready
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .push(entry);
        self.notify.notify_one();
    }

    pub fn push_scheduled(&self, due: Instant, entry: Arc<Entry>) {
        self.scheduled
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .push(due, entry);
        self.notify.notify_one();
    }

    pub fn push_retry(&self, due: Instant, entry: Arc<Entry>) {
        self.retry
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .push(due, entry);
        self.notify.notify_one();
    }

    pub(super) fn remove_waiting(&self, id: TaskId) {
        self.ready
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .remove(id);
        self.scheduled
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .remove(id);
        self.retry
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .remove(id);
    }

    pub(super) fn pop_ready(&self) -> Option<(Arc<Entry>, WorkItem)> {
        self.ready
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .pop()
    }

    pub(super) fn pop_due(&self, now: Instant) -> Option<(Arc<Entry>, WorkItem)> {
        self.scheduled
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .pop_due(now)
    }

    pub(super) fn promote_retries(&self, now: Instant) {
        let ready = self
            .retry
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .promote_due(now);
        for entry in ready {
            self.push_ready(entry);
        }
    }

    pub(super) fn expire_ready_deadlines(&self, now: Instant) {
        let entries = self
            .ready
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .expire_due(now);
        for entry in entries {
            self.finish(
                entry,
                TaskStatus::DeadlineExceeded,
                StoredOutcome::DeadlineExceeded,
            );
        }
    }

    /// 对外发布的负载指标：等待执行 + 正在执行。选路只需要一个可比较的
    /// 深度，不含未到期的 scheduled 项——它们还没有进入执行面。
    pub(crate) fn queue_depth(&self) -> usize {
        let ready = self
            .ready
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .len();
        let running = self
            .running
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .len();
        ready
            .saturating_add(running)
            .saturating_add(self.remote_running_count())
    }

    pub(super) fn remote_running_count(&self) -> usize {
        self.settings
            .remote_running_concurrency
            .unwrap_or(self.settings.running_concurrency)
            .saturating_sub(self.remote_running.available_permits())
    }

    pub(super) fn start_running(&self, entry: Arc<Entry>) {
        self.running
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .insert(entry.id, entry);
    }

    pub(super) fn stop_running(&self, id: TaskId) {
        self.running
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .remove(&id);
    }

    pub(super) fn next_timer(
        &self,
        include_scheduled: bool,
        include_cron: bool,
    ) -> Option<Instant> {
        let scheduled = include_scheduled
            .then(|| {
                self.scheduled
                    .lock()
                    .unwrap_or_else(|error| error.into_inner())
                    .next_due()
            })
            .flatten();
        let ready = self
            .ready
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .next_deadline();
        let retry = self
            .retry
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .next_due();
        let result = self
            .ledger
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .next_expiry();
        let graph = self.next_graph_timer();
        let cron = include_cron.then(|| self.cron.next_due()).flatten();
        [scheduled, ready, retry, result, graph, cron]
            .into_iter()
            .flatten()
            .min()
    }
}
