use std::fmt::Write;
use std::sync::atomic::{AtomicU64, Ordering};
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
    Record,
}

const OPERATIONS: [&str; 11] = [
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
    "record",
];

/// `record` 表示单条已领取记录无法继续执行，不对应一次存储调用，只有错误计数。
const TIMED: usize = OPERATIONS.len() - 1;

#[derive(Default)]
pub(super) struct StorageMetrics {
    errors: [AtomicU64; 11],
    successes: [AtomicU64; 11],
    nanos: [AtomicU64; 11],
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
        super::render::write_single_labeled(
            output,
            "kxed_task_storage_errors_total",
            "operation",
            &OPERATIONS,
            &self.errors,
        );
        super::render::write_single_labeled(
            output,
            "kxed_task_storage_operations_total",
            "operation",
            &OPERATIONS[..TIMED],
            &self.successes,
        );
        let _ = writeln!(
            output,
            "# TYPE kxed_task_storage_operation_seconds_total counter"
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
