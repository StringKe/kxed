use crate::{TaskMode, TaskOrigin, TaskStatus, TaskSubmitError};
use std::sync::atomic::{AtomicU64, Ordering};

mod render;

#[derive(Default)]
pub(crate) struct TaskMetrics {
    started: [AtomicU64; 12],
    terminal: [AtomicU64; 15],
    reject: [AtomicU64; 10],
    attempt: [AtomicU64; 6],
    ignored: [AtomicU64; 3],
    route: [AtomicU64; 2],
    cancel: [AtomicU64; 2],
    read: [AtomicU64; 4],
    occurrence: [AtomicU64; 3],
    remote: [AtomicU64; 4],
    migration: AtomicU64,
    placement_unavailable: AtomicU64,
    seen_transfer: [AtomicU64; 4],
    duration_nanos: AtomicU64,
}

/// cron occurrence 的三种真实结局，与 render.rs 的 `OCCURRENCES` 顺序一一对应。
#[derive(Clone, Copy)]
pub(crate) enum CronOccurrenceOutcome {
    Accepted,
    Skipped,
    Cancelled,
}

/// 一次远端执行 attempt 在 coordinator 侧的结局，与 render.rs 的 `REMOTE_OUTCOMES`
/// 顺序一一对应。`fallback` 覆盖全部「远端确定没有跑过 handler」的原因，
/// 包含 schema 不匹配、远端 admission 拒绝与请求从未离开本机。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RemoteExecuteOutcome {
    Executed,
    Fallback,
    Indeterminate,
    Panic,
}

/// seen window handoff 的四种真实结局，发送侧按 ask 结果记、接收侧按自己
/// 计算出的应答记；与 render.rs 的 `SEEN_TRANSFERS` 顺序一一对应。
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
    pub fn record_started(&self, mode: TaskMode, origin: &TaskOrigin) {
        self.started[render::started_index(mode, origin)].fetch_add(1, Ordering::Relaxed);
    }

    pub fn record_terminal(&self, mode: TaskMode, status: TaskStatus) {
        if let Some(index) = render::terminal_index(mode, status) {
            self.terminal[index].fetch_add(1, Ordering::Relaxed);
        }
    }

    pub fn record_reject(&self, error: &TaskSubmitError) {
        self.reject[render::reject_index(error)].fetch_add(1, Ordering::Relaxed);
    }

    pub fn record_ignored(&self, reason: usize) {
        if let Some(slot) = self.ignored.get(reason) {
            slot.fetch_add(1, Ordering::Relaxed);
        }
    }

    pub fn record_cancel(&self, too_late: bool) {
        self.cancel[usize::from(too_late)].fetch_add(1, Ordering::Relaxed);
    }

    pub fn record_occurrence(&self, outcome: CronOccurrenceOutcome) {
        self.occurrence[render::occurrence_index(outcome)].fetch_add(1, Ordering::Relaxed);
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
        self.remote[render::remote_execute_index(outcome)].fetch_add(1, Ordering::Relaxed);
    }

    pub fn record_seen_transfer(&self, outcome: SeenTransferOutcome) {
        self.seen_transfer[render::seen_transfer_index(outcome)].fetch_add(1, Ordering::Relaxed);
    }
}
