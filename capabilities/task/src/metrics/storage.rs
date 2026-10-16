use super::render::{write_header, write_single_labeled};
use std::fmt::Write;
use std::sync::atomic::{AtomicI64, AtomicU64, Ordering};
use std::time::Instant;

#[derive(Clone, Copy)]
pub(crate) enum StorageOperation {
    Claim,
    Renew,
    Checkpoint,
    Finish,
    Inspect,
    Release,
    Prune,
    Cron,
    Graph,
    Cancel,
    Health,
    DeadLetter,
    Record,
}

const OPERATIONS: [&str; 13] = [
    "claim",
    "renew",
    "checkpoint",
    "finish",
    "inspect",
    "release",
    "prune",
    "cron",
    "graph",
    "cancel",
    "health",
    "dead_letter",
    "record",
];

/// `record` 表示单条已领取记录无法继续执行，不对应一次存储调用，只有错误计数。
const TIMED: usize = OPERATIONS.len() - 1;
const UNEXPLAINED: [&str; 3] = ["held", "settled", "foreign_format"];
const DIRECTIONS: [&str; 2] = ["forward", "backward"];

#[derive(Default)]
pub(super) struct StorageMetrics {
    errors: [AtomicU64; OPERATIONS.len()],
    successes: [AtomicU64; OPERATIONS.len()],
    nanos: [AtomicU64; OPERATIONS.len()],
    unexplained: [AtomicU64; 3],
    clock_jumps: [AtomicU64; 2],
    clock_offset_millis: AtomicI64,
}

impl super::TaskMetrics {
    /// `settled` 为真表示达到上限后结算为失败，否则是本次领取保留租约等它到期。
    pub(crate) fn record_unexplained(&self, settled: bool) {
        self.storage.unexplained[usize::from(settled)].fetch_add(1, Ordering::Relaxed);
    }

    /// 记录的信封格式与本 binary 不同：不计无法解释、不结算，留给读得懂它的版本。
    pub(crate) fn record_foreign_format(&self) {
        self.storage.unexplained[2].fetch_add(1, Ordering::Relaxed);
    }

    pub(crate) fn record_clock_jump(&self, forward: bool) {
        self.storage.clock_jumps[usize::from(!forward)].fetch_add(1, Ordering::Relaxed);
    }

    pub(crate) fn set_clock_offset(&self, millis: i64) {
        self.storage
            .clock_offset_millis
            .store(millis, Ordering::Relaxed);
    }
}

/// 在 drop 时累加耗时：调用方超时丢弃的调用也计入，数据库变慢在出错之前就能看到。
pub(crate) struct StorageTimer<'a> {
    metrics: &'a StorageMetrics,
    operation: StorageOperation,
    started: Instant,
}

impl StorageMetrics {
    pub fn record(&self, operation: StorageOperation) {
        self.errors[operation as usize].fetch_add(1, Ordering::Relaxed);
    }

    pub fn time(&self, operation: StorageOperation) -> StorageTimer<'_> {
        StorageTimer {
            metrics: self,
            operation,
            started: Instant::now(),
        }
    }

    pub fn render(&self, output: &mut String) {
        write_single_labeled(
            output,
            "kxed_task_storage_error_total",
            "Task storage calls that failed, by operation.",
            "operation",
            &OPERATIONS,
            &self.errors,
        );
        write_single_labeled(
            output,
            "kxed_task_storage_operation_total",
            "Task storage calls that succeeded, by operation.",
            "operation",
            &OPERATIONS[..TIMED],
            &self.successes,
        );
        write_single_labeled(
            output,
            "kxed_task_unexplained_records_total",
            "Claimed Task records this version could not interpret: held until the lease expires, settled as failed, or left for a binary of their foreign envelope format.",
            "outcome",
            &UNEXPLAINED,
            &self.unexplained,
        );
        write_single_labeled(
            output,
            "kxed_task_storage_clock_jump_total",
            "Jumps of the storage clock against the local monotonic clock, by direction.",
            "direction",
            &DIRECTIONS,
            &self.clock_jumps,
        );
        write_header(
            output,
            "kxed_task_storage_clock_offset_seconds",
            "gauge",
            "Storage clock minus the local wall clock at the last sample.",
        );
        let offset = self.clock_offset_millis.load(Ordering::Relaxed) as f64 / 1e3;
        let _ = writeln!(output, "kxed_task_storage_clock_offset_seconds {offset}");
        write_header(
            output,
            "kxed_task_storage_operation_seconds_total",
            "counter",
            "Seconds spent in Task storage calls, by operation.",
        );
        for (operation, nanos) in OPERATIONS[..TIMED].iter().zip(&self.nanos) {
            let _ = writeln!(
                output,
                "kxed_task_storage_operation_seconds_total{{operation=\"{operation}\"}} {}",
                nanos.load(Ordering::Relaxed) as f64 / 1e9
            );
        }
    }
}

impl StorageTimer<'_> {
    pub fn succeeded(self) {
        self.metrics.successes[self.operation as usize].fetch_add(1, Ordering::Relaxed);
    }
}

impl Drop for StorageTimer<'_> {
    fn drop(&mut self) {
        self.metrics.nanos[self.operation as usize].fetch_add(
            u64::try_from(self.started.elapsed().as_nanos()).unwrap_or(u64::MAX),
            Ordering::Relaxed,
        );
    }
}
