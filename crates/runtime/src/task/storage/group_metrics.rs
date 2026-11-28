use std::fmt::Write as _;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

/// group commit 逐批耗时与通道占用的累积计数器（渲染为 `kxed_task_group_commit_*`），区分排队等待、开启事务、逐项写入与提交 fsync 的耗时分布。
#[doc(hidden)]
#[derive(Default)]
pub struct GroupCommitMetrics {
    batches: AtomicU64,
    writes: AtomicU64,
    open_nanos: AtomicU64,
    apply_nanos: AtomicU64,
    commit_nanos: AtomicU64,
    queue_wait_nanos: AtomicU64,
    lanes: AtomicU64,
    busy: AtomicU64,
}

fn nanos(duration: Duration) -> u64 {
    u64::try_from(duration.as_nanos()).unwrap_or(u64::MAX)
}

impl GroupCommitMetrics {
    pub fn set_lanes(&self, lanes: usize) {
        self.lanes.store(lanes as u64, Ordering::Relaxed);
    }

    pub fn set_busy(&self, busy: usize) {
        self.busy.store(busy as u64, Ordering::Relaxed);
    }

    pub fn dequeued(&self, writes: usize, wait: Duration) {
        self.batches.fetch_add(1, Ordering::Relaxed);
        self.writes.fetch_add(writes as u64, Ordering::Relaxed);
        self.queue_wait_nanos
            .fetch_add(nanos(wait), Ordering::Relaxed);
    }

    pub fn opened(&self, elapsed: Duration) {
        self.open_nanos.fetch_add(nanos(elapsed), Ordering::Relaxed);
    }

    pub fn applied(&self, elapsed: Duration) {
        self.apply_nanos
            .fetch_add(nanos(elapsed), Ordering::Relaxed);
    }

    pub fn committed(&self, elapsed: Duration) {
        self.commit_nanos
            .fetch_add(nanos(elapsed), Ordering::Relaxed);
    }

    pub(crate) fn render(&self, output: &mut String) {
        let counters = [
            (
                "kxed_task_group_commit_batch_total",
                "Group commit batches taken from the queue.",
                self.batches.load(Ordering::Relaxed) as f64,
            ),
            (
                "kxed_task_group_commit_write_total",
                "Writes taken from the group commit queue.",
                self.writes.load(Ordering::Relaxed) as f64,
            ),
            (
                "kxed_task_group_commit_open_seconds_total",
                "Seconds batches spent acquiring a connection and beginning the transaction.",
                self.open_nanos.load(Ordering::Relaxed) as f64 / 1e9,
            ),
            (
                "kxed_task_group_commit_apply_seconds_total",
                "Seconds batches spent applying their writes one after another.",
                self.apply_nanos.load(Ordering::Relaxed) as f64 / 1e9,
            ),
            (
                "kxed_task_group_commit_commit_seconds_total",
                "Seconds batches spent in COMMIT.",
                self.commit_nanos.load(Ordering::Relaxed) as f64 / 1e9,
            ),
            (
                "kxed_task_group_commit_queue_wait_seconds_total",
                "Seconds writes waited in the queue before a batch took them, summed per write.",
                self.queue_wait_nanos.load(Ordering::Relaxed) as f64 / 1e9,
            ),
        ];
        for (name, help, value) in counters {
            let _ = writeln!(
                output,
                "# HELP {name} {help}\n# TYPE {name} counter\n{name} {value}"
            );
        }
        let gauges = [
            (
                "kxed_task_group_commit_lanes",
                "Batches that may run at the same time.",
                self.lanes.load(Ordering::Relaxed),
            ),
            (
                "kxed_task_group_commit_lanes_busy",
                "Batches running now.",
                self.busy.load(Ordering::Relaxed),
            ),
        ];
        for (name, help, value) in gauges {
            let _ = writeln!(
                output,
                "# HELP {name} {help}\n# TYPE {name} gauge\n{name} {value}"
            );
        }
    }
}
