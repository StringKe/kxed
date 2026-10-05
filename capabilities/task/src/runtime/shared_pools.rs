use super::queues::{ReadyQueue, RetryQueue, ScheduledQueue};
use super::RuntimeShared;
use crate::entry::{Entry, StoredOutcome, WorkItem};
use crate::{TaskId, TaskStatus};
use std::collections::HashMap;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex, PoisonError};
use tokio::time::Instant;

/// `RuntimeShared` 的就绪/延迟/重试队列调度与运行中任务登记：与实体注册、结算方法分开维护，
/// 因为这些方法只围绕队列和定时器状态协作，不触碰幂等台账或结果台账。
impl RuntimeShared {
    pub fn push_ready(&self, entry: Arc<Entry>) {
        self.clear_promoting(entry.id);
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

    pub(super) fn pop_ready(&self) -> Option<(Arc<Entry>, WorkItem, super::QueueSlot)> {
        self.ready
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .pop(|queue| self.queue_slots.try_acquire(queue))
    }

    /// 出队即登记：entry 此后只被 engine 的 promotion future 持有，不在任何
    /// 队列里。ready pool 满时 promotion 会一直等，owner 在这段窗口里故障，
    /// 退出 guard 必须仍能扫到它并结算，否则 `result()` 永远挂着。
    pub(super) fn pop_due(&self, now: Instant) -> Option<(Arc<Entry>, WorkItem)> {
        let popped = self
            .scheduled
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .pop_due(now);
        if let Some((entry, _)) = popped.as_ref() {
            *self
                .promoting
                .lock()
                .unwrap_or_else(|error| error.into_inner()) = Some(entry.clone());
        }
        popped
    }

    pub(super) fn take_promoting(&self) -> Option<Arc<Entry>> {
        self.promoting
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .take()
    }

    /// promotion 落定（入 ready、被取消或就地结算）后放开登记。只有 id 匹配
    /// 才清，晚到的旧 entry 不能顶掉当前在飞的那个。
    pub(super) fn clear_promoting(&self, id: TaskId) {
        let mut promoting = self
            .promoting
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        if promoting.as_ref().is_some_and(|entry| entry.id == id) {
            *promoting = None;
        }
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

    /// `inflight` 减去各队列之和，是持久领取、Cron 推进与关联接纳这类不建 Entry 的在途工作。
    pub(crate) fn log_drain_timeout(&self) {
        tracing::warn!(
            inflight = self.inflight.load(Ordering::Acquire),
            ready = locked_len(&self.ready, ReadyQueue::len),
            scheduled = locked_len(&self.scheduled, ScheduledQueue::len),
            retry = locked_len(&self.retry, RetryQueue::len),
            running = locked_len(&self.running, HashMap::len),
            remote_running = self.remote_running_count(),
            linked = locked_len(&self.linked, Vec::len),
            graphs = locked_len(&self.graphs, HashMap::len),
            "Task drain timed out with work still in flight"
        );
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

fn locked_len<T>(queue: &Mutex<T>, len: impl Fn(&T) -> usize) -> usize {
    len(&*queue.lock().unwrap_or_else(PoisonError::into_inner))
}
