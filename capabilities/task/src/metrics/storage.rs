use std::fmt::Write;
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
}

#[derive(Default)]
pub(super) struct StorageMetrics([AtomicU64; 10]);

impl StorageMetrics {
    pub fn record(&self, operation: StorageOperation) {
        self.0[operation as usize].fetch_add(1, Ordering::Relaxed);
    }

    pub fn render(&self, output: &mut String) {
        for (operation, count) in [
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
        ]
        .iter()
        .zip(&self.0)
        {
            let _ = writeln!(
                output,
                "kxed_task_storage_errors_total{{operation=\"{operation}\"}} {}",
                count.load(Ordering::Relaxed)
            );
        }
    }
}
