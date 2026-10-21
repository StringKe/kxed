use crate::{TaskMode, TaskOrigin, TaskStatus, TaskSubmitError};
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

/// cron occurrence 的四种真实结局，与 labels.rs 的 `OCCURRENCES` 顺序一一对应。
/// `Deferred` 与 `Skipped` 的区别是 cursor 有没有被推进：容量类失败保住 cursor
/// 稍后重试，只有确定不再补跑的 occurrence 才算 `Skipped`。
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

/// 一次远端执行 attempt 在 coordinator 侧的结局，与 labels.rs 的 `REMOTE_OUTCOMES`
/// 顺序一一对应。`fallback` 覆盖全部「远端确定没有跑过 handler」的原因，
/// 包含 schema 不匹配、远端 admission 拒绝与请求从未离开本机。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RemoteExecuteOutcome {
    Executed,
    Fallback,
    Indeterminate,
    Panic,
    NoExecutor,
    /// 亲和目标算得出来但不可达或拒绝执行：adapter 没有改投最闲节点，
    /// 这次 attempt 按确定未执行收尾，由 `RetryPolicy` 重新选路。
    AffinityUnavailable,
}

/// seen window handoff 的四种真实结局，发送侧按 ask 结果记、接收侧按自己
/// 计算出的应答记；与 labels.rs 的 `SEEN_TRANSFERS` 顺序一一对应。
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

    /// `placement.ownership()` 返回 `Unavailable`（候选集为空或暂不可得）时计数；
    /// 这类记录既不触发也不推进 cursor，与 `Foreign` 的「跳过并推进」区分开。
    pub fn record_placement_unavailable(&self) {
        self.placement_unavailable.fetch_add(1, Ordering::Relaxed);
    }

    /// `owner.rs` 每观测到一次 `Owned <-> Foreign` 真实翻转就计一次，
    /// 与判定暂时 `Unavailable` 无关。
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
