use std::sync::atomic::{AtomicU64, Ordering};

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

#[derive(Default)]
pub(super) struct StorageMetrics([AtomicU64; 11]);

impl StorageMetrics {
    pub fn record(&self, operation: StorageOperation) {
        self.0[operation as usize].fetch_add(1, Ordering::Relaxed);
    }

    pub fn render(&self, output: &mut String) {
        super::render::write_single_labeled(
            output,
            "kxed_task_storage_errors_total",
            "operation",
            &OPERATIONS,
            &self.0,
        );
    }
}
