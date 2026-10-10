use super::render::{write_counter, write_single_labeled};
use std::sync::atomic::{AtomicU64, Ordering};

const CANCELS: [&str; 4] = [
    "settled",
    "unavailable",
    "retry_settled",
    "retry_unavailable",
];
const FENCES: [&str; 4] = ["confirmed", "cancelled", "adopted", "unresolved"];
const TOMBSTONES: [&str; 2] = ["pending", "passive"];

/// 一次跨进程取消的结局。`settled` 表示这一轮里每个成员都确认了这个代次不会
/// 再触发；`unavailable` 表示轮次没收齐，tombstone 留在 pending 等重试。带
/// `retry_` 前缀的是后台重试轮次，它是 L1/L3 唯一的收敛路径，必须单独可见。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CronCancelResult {
    Settled,
    Unavailable,
    RetrySettled,
    RetryUnavailable,
}

/// 一次 resume fence 重新确认的结局，与 `FENCES` 顺序一一对应。`Unresolved`
/// 表示这一轮没问出结论（有成员失联、拒绝或应答解不开），record 保持 suspect 等下一拍。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CronFenceOutcome {
    Confirmed,
    Cancelled,
    Adopted,
    Unresolved,
}

#[derive(Default)]
pub(crate) struct CronControlMetrics {
    cancel: [AtomicU64; 4],
    fence: [AtomicU64; 4],
    tombstone: [AtomicU64; 2],
    corrupt: AtomicU64,
    reconcile_retired: AtomicU64,
    reconcile_failure: AtomicU64,
}

impl CronControlMetrics {
    pub fn record_cancel(&self, result: CronCancelResult) {
        let index = match result {
            CronCancelResult::Settled => 0,
            CronCancelResult::Unavailable => 1,
            CronCancelResult::RetrySettled => 2,
            CronCancelResult::RetryUnavailable => 3,
        };
        self.cancel[index].fetch_add(1, Ordering::Relaxed);
    }

    pub fn record_fence(&self, outcome: CronFenceOutcome) {
        let index = match outcome {
            CronFenceOutcome::Confirmed => 0,
            CronFenceOutcome::Cancelled => 1,
            CronFenceOutcome::Adopted => 2,
            CronFenceOutcome::Unresolved => 3,
        };
        self.fence[index].fetch_add(1, Ordering::Relaxed);
    }

    pub fn record_tombstone_evicted(&self, pending: bool) {
        self.tombstone[usize::from(!pending)].fetch_add(1, Ordering::Relaxed);
    }

    pub fn record_corrupt(&self) {
        self.corrupt.fetch_add(1, Ordering::Relaxed);
    }

    pub fn record_reconcile_retired(&self) {
        self.reconcile_retired.fetch_add(1, Ordering::Relaxed);
    }

    pub fn record_reconcile_failure(&self) {
        self.reconcile_failure.fetch_add(1, Ordering::Relaxed);
    }

    pub fn render(&self, output: &mut String) {
        write_counter(
            output,
            "kxed_task_cron_corrupt_total",
            "Cron records that could not be decoded.",
            self.corrupt.load(Ordering::Relaxed),
        );
        write_counter(
            output,
            "kxed_task_cron_reconcile_retired_total",
            "App::cron schedules cancelled at start because this process no longer declares them.",
            self.reconcile_retired.load(Ordering::Relaxed),
        );
        write_counter(
            output,
            "kxed_task_cron_reconcile_failure_total",
            "App::cron reconciliation rounds that failed after their bounded retries.",
            self.reconcile_failure.load(Ordering::Relaxed),
        );
        write_single_labeled(
            output,
            "kxed_task_cron_cancel_total",
            "Cron schedule cancellations, by outcome.",
            "outcome",
            &CANCELS,
            &self.cancel,
        );
        write_single_labeled(
            output,
            "kxed_task_cron_fence_total",
            "Cron admission fence checks, by outcome.",
            "outcome",
            &FENCES,
            &self.fence,
        );
        write_single_labeled(
            output,
            "kxed_task_cron_tombstone_evicted_total",
            "Cron cancellation tombstones evicted, by state.",
            "state",
            &TOMBSTONES,
            &self.tombstone,
        );
    }
}
