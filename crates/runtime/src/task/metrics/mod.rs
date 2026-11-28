use crate::task::{TaskMode, TaskOrigin, TaskStatus, TaskSubmitError};
use std::sync::atomic::{AtomicU64, Ordering};

mod control;
mod cron;
mod duration;
mod graph;
mod histogram;
mod labels;
mod panics;
mod queue_wait;
mod render;
mod storage;
#[cfg(test)]
mod tests;
pub(crate) use control::ControlRejection;
pub(crate) use cron::{CronCancelResult, CronControlMetrics, CronFenceOutcome};
pub(crate) use graph::{GraphPhase, GraphPhaseTimer};
pub(crate) use panics::PanicStage;
pub(crate) use storage::{StorageOperation, StorageTimer};

#[derive(Default)]
pub(crate) struct TaskMetrics {
    start: [AtomicU64; 12],
    terminal: [AtomicU64; labels::MODES.len() * labels::TERMINALS.len()],
    reject: [AtomicU64; 14],
    attempt: [AtomicU64; 8],
    settlement_ignore: [AtomicU64; 3],
    route: [AtomicU64; 2],
    cancel: [AtomicU64; 2],
    read: [AtomicU64; 4],
    lookup: [AtomicU64; 4],
    group: std::sync::OnceLock<std::sync::Arc<crate::task::storage::GroupCommitMetrics>>,
    occurrence: [AtomicU64; 4],
    remote: [AtomicU64; 6],
    handoff: [AtomicU64; 2],
    migration: AtomicU64,
    placement_unavailable: AtomicU64,
    seen_transfer: [AtomicU64; 4],
    cron_control: CronControlMetrics,
    graph: graph::GraphMetrics,
    duration: duration::DurationHistogram,
    queue_wait: queue_wait::QueueWaitHistogram,
    storage: storage::StorageMetrics,
    panics: panics::PanicMetrics,
    control: control::ControlMetrics,
}

/// Cron 触发尝试的四类结局，与 `labels::OCCURRENCES` 顺序对应：容量不足保留游标计 `Deferred`，跳过且推进游标计 `Skipped`。
#[derive(Clone, Copy)]
pub(crate) enum CronOccurrenceOutcome {
    Accepted,
    Skipped,
    Cancelled,
    Deferred,
}

/// 一次 attempt 的执行结局，与 labels.rs 的 `ATTEMPTS` 顺序一一对应。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AttemptOutcome {
    Success,
    Business,
    Panic,
    Codec,
    Timeout,
    Lost,
    NotExecuted,
    Indeterminate,
}

/// 一次结果读取的结局，与 labels.rs 的 `READS` 顺序一一对应。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ResultReadOutcome {
    Ok,
    Expired,
    Mismatch,
    NotFound,
}

/// 远端执行尝试在协调端的结局，与 `labels::REMOTE_OUTCOMES` 顺序对应；`Fallback` 汇总全部远端未运行而回落本机的情形。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RemoteExecuteOutcome {
    Executed,
    Fallback,
    Indeterminate,
    Panic,
    NoExecutor,
    /// 亲和目标不可达或拒收，保持亲和约束不改投其他节点，交由 `RetryPolicy` 重试。
    AffinityUnavailable,
}

/// 已触发窗口交接的结局，与 `labels::SEEN_TRANSFERS` 顺序对应。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SeenTransferOutcome {
    Applied,
    Stale,
    Unknown,
    Failed,
}

#[derive(Default)]
pub(crate) struct TaskGaugeSnapshot {
    pub ready_items: usize,
    pub ready_bytes: usize,
    pub scheduled_items: usize,
    pub scheduled_bytes: usize,
    pub running: usize,
    pub roots: usize,
    pub children: usize,
    pub results_items: usize,
    pub results_bytes: usize,
    pub result_reserved_bytes: usize,
    pub cron_schedules: usize,
    pub cron_occurrences: usize,
}

impl TaskMetrics {
    pub fn graph_phase(&self, phase: GraphPhase) -> GraphPhaseTimer<'_> {
        self.graph.time(phase)
    }

    pub fn record_storage_error(&self, operation: StorageOperation) {
        self.storage.record(operation);
    }

    pub fn time_storage(&self, operation: StorageOperation) -> StorageTimer<'_> {
        self.storage.time(operation)
    }

    pub fn record_start(&self, mode: TaskMode, origin: &TaskOrigin) {
        self.start[labels::start_index(mode, origin)].fetch_add(1, Ordering::Relaxed);
    }

    /// 终态次数与耗时直方图同时更新。持久任务只在存储 finish 胜出时调用，存储直接提交的取消只进 `kxed_task_cancel_total`。
    pub fn record_terminal(
        &self,
        name: &'static str,
        mode: TaskMode,
        status: TaskStatus,
        elapsed: std::time::Duration,
    ) {
        if let Some(index) = labels::terminal_index(mode, status) {
            self.terminal[index].fetch_add(1, Ordering::Relaxed);
            self.duration.record(index, name, elapsed);
        }
    }

    /// 三种模式合计的 `status` 终态次数。
    #[cfg(feature = "testing")]
    pub fn terminal_total(&self, status: TaskStatus) -> u64 {
        [TaskMode::Normal, TaskMode::Map, TaskMode::MapReduce]
            .into_iter()
            .filter_map(|mode| labels::terminal_index(mode, status))
            .map(|index| self.terminal[index].load(Ordering::Relaxed))
            .sum()
    }

    /// 每次 attempt 开始执行时记一次，等待从记录可执行的时刻算起：立即提交是接纳时刻，延迟提交与重试是到期时刻。
    pub fn record_queue_wait(
        &self,
        queue: &'static str,
        name: &'static str,
        wait: std::time::Duration,
    ) {
        self.queue_wait.record(queue, name, wait);
    }

    pub fn record_reject(&self, error: &TaskSubmitError) {
        self.reject[labels::reject_index(error)].fetch_add(1, Ordering::Relaxed);
    }

    pub fn record_settlement_ignore(&self, reason: usize) {
        if let Some(slot) = self.settlement_ignore.get(reason) {
            slot.fetch_add(1, Ordering::Relaxed);
        }
    }

    pub fn record_cancel(&self, too_late: bool) {
        self.cancel[usize::from(too_late)].fetch_add(1, Ordering::Relaxed);
    }

    pub fn record_occurrence(&self, outcome: CronOccurrenceOutcome) {
        self.occurrence[labels::occurrence_index(outcome)].fetch_add(1, Ordering::Relaxed);
    }

    /// `placement.ownership()` 返回 `Unavailable` 时递增，与推进游标的 `Foreign` 区分。
    pub fn record_placement_unavailable(&self) {
        self.placement_unavailable.fetch_add(1, Ordering::Relaxed);
    }

    /// 每次观测到 `Owned <-> Foreign` 归属切换时递增。
    pub fn record_migration(&self) {
        self.migration.fetch_add(1, Ordering::Relaxed);
    }

    pub fn record_remote_execute(&self, outcome: RemoteExecuteOutcome) {
        self.remote[labels::remote_execute_index(outcome)].fetch_add(1, Ordering::Relaxed);
    }

    /// 持久任务因目标停机或不可达交还同一 attempt 时计 `released`；连续交还到上限、改按未执行或结果未知交给重试策略时计 `exhausted`。
    pub fn record_handoff(&self, released: bool) {
        self.handoff[usize::from(!released)].fetch_add(1, Ordering::Relaxed);
    }

    pub fn record_attempt(&self, outcome: AttemptOutcome) {
        self.attempt[labels::attempt_index(outcome)].fetch_add(1, Ordering::Relaxed);
    }

    pub fn record_route(&self, remote: bool) {
        self.route[usize::from(remote)].fetch_add(1, Ordering::Relaxed);
    }

    pub fn record_read(&self, outcome: ResultReadOutcome) {
        self.read[labels::read_index(outcome)].fetch_add(1, Ordering::Relaxed);
    }

    /// `lookup_task` 与按 id 读取在拿到 handle 之前就可能 404，这一段不经结果读取，单独计数才能和 `record_read` 对账。
    pub fn record_lookup(&self, outcome: ResultReadOutcome) {
        self.lookup[labels::read_index(outcome)].fetch_add(1, Ordering::Relaxed);
    }

    /// 存储带 group commit 时登记它的逐批计时，渲染时一并输出；同一进程重启 runtime 只认第一份。
    pub fn attach_group_commit(
        &self,
        group: std::sync::Arc<crate::task::storage::GroupCommitMetrics>,
    ) {
        let _ = self.group.set(group);
    }

    pub fn record_seen_transfer(&self, outcome: SeenTransferOutcome) {
        self.seen_transfer[labels::seen_transfer_index(outcome)].fetch_add(1, Ordering::Relaxed);
    }

    pub fn record_cron_cancel(&self, result: CronCancelResult) {
        self.cron_control.record_cancel(result);
    }

    pub fn record_cron_fence(&self, outcome: CronFenceOutcome) {
        self.cron_control.record_fence(outcome);
    }

    pub fn record_tombstone_evict(&self, pending: bool) {
        self.cron_control.record_tombstone_evict(pending);
    }

    pub fn record_cron_corrupt(&self) {
        self.cron_control.record_corrupt();
    }

    pub fn record_cron_reconcile_retire(&self) {
        self.cron_control.record_reconcile_retire();
    }

    pub fn record_cron_reconcile_failure(&self) {
        self.cron_control.record_reconcile_failure();
    }
}
