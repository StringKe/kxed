use std::fmt::Write as _;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;
use std::time::Instant;
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

#[allow(dead_code)]
pub(crate) const MAX_IN_FLIGHT_LIMIT: usize = 64;
#[allow(dead_code)]
pub(crate) const MAX_OPERATION_LIMIT: usize = 128;
#[allow(dead_code)]
pub(crate) const MAX_PARTITION_CAPACITY_LIMIT: usize = 4096;
/// 同步 MapReduce operation 的公开最长 deadline。
pub const MAX_MAP_REDUCE_DEADLINE_LIMIT: Duration = Duration::from_secs(60);

#[derive(Clone, Copy)]
pub(crate) struct MapReduceSettings {
    pub(crate) max_operations: usize,
    pub(crate) max_in_flight: usize,
    pub(crate) partition_capacity: usize,
    pub(crate) deadline: Duration,
}

impl Default for MapReduceSettings {
    fn default() -> Self {
        Self {
            max_operations: 128,
            max_in_flight: 32,
            partition_capacity: 512,
            deadline: Duration::from_secs(5),
        }
    }
}

#[derive(Clone, Copy)]
pub(super) enum OperationOutcome {
    Success,
    Mapper,
    Transport,
    Reducer,
    Deadline,
    Cancelled,
    Panic,
    Input,
}

pub(crate) struct MapReduceRuntime {
    operation_permits: Arc<Semaphore>,
    partition_permits: Arc<Semaphore>,
    settings: MapReduceSettings,
    operations: AtomicU64,
    partitions: AtomicU64,
    started: AtomicU64,
    operation_outcomes: [AtomicU64; 8],
    operation_rejects: AtomicU64,
    operation_duration_nanos: AtomicU64,
    partition_success: AtomicU64,
    partition_failure: AtomicU64,
    partition_cancelled: AtomicU64,
    partition_local: AtomicU64,
    partition_remote: AtomicU64,
}

impl MapReduceRuntime {
    pub(crate) fn new(settings: MapReduceSettings) -> Arc<Self> {
        Arc::new(Self {
            operation_permits: Arc::new(Semaphore::new(settings.max_operations)),
            partition_permits: Arc::new(Semaphore::new(settings.partition_capacity)),
            settings,
            operations: AtomicU64::new(0),
            partitions: AtomicU64::new(0),
            started: AtomicU64::new(0),
            operation_outcomes: std::array::from_fn(|_| AtomicU64::new(0)),
            operation_rejects: AtomicU64::new(0),
            operation_duration_nanos: AtomicU64::new(0),
            partition_success: AtomicU64::new(0),
            partition_failure: AtomicU64::new(0),
            partition_cancelled: AtomicU64::new(0),
            partition_local: AtomicU64::new(0),
            partition_remote: AtomicU64::new(0),
        })
    }

    pub(super) fn defaults(&self) -> (Duration, usize) {
        (self.settings.deadline, self.settings.max_in_flight)
    }

    pub(super) fn begin(self: &Arc<Self>) -> Option<OperationGuard> {
        let permit = match self.operation_permits.clone().try_acquire_owned() {
            Ok(permit) => permit,
            Err(_) => {
                self.operation_rejects.fetch_add(1, Ordering::Relaxed);
                return None;
            }
        };
        self.operations.fetch_add(1, Ordering::AcqRel);
        self.started.fetch_add(1, Ordering::Relaxed);
        Some(OperationGuard {
            runtime: self.clone(),
            _permit: permit,
            started: Instant::now(),
            finished: false,
        })
    }

    #[allow(dead_code)]
    pub(crate) fn close(&self) {
        self.operation_permits.close();
    }

    pub(super) async fn partition(self: &Arc<Self>, local: bool) -> PartitionGuard {
        let permit = self
            .partition_permits
            .clone()
            .acquire_owned()
            .await
            .expect("MapReduce partition semaphore remains open");
        self.partitions.fetch_add(1, Ordering::AcqRel);
        if local {
            self.partition_local.fetch_add(1, Ordering::Relaxed);
        } else {
            self.partition_remote.fetch_add(1, Ordering::Relaxed);
        }
        PartitionGuard {
            runtime: self.clone(),
            _permit: permit,
            outcome: None,
        }
    }

    pub(crate) fn render(&self, output: &mut String) {
        let _ = writeln!(output, "# TYPE kxed_map_reduce_operations gauge");
        let _ = writeln!(
            output,
            "kxed_map_reduce_operations {}",
            self.operations.load(Ordering::Relaxed)
        );
        let _ = writeln!(output, "# TYPE kxed_map_reduce_partitions_inflight gauge");
        let _ = writeln!(
            output,
            "kxed_map_reduce_partitions_inflight {}",
            self.partitions.load(Ordering::Relaxed)
        );
        let _ = writeln!(output, "# TYPE kxed_map_reduce_started_total counter");
        let _ = writeln!(
            output,
            "kxed_map_reduce_started_total {}",
            self.started.load(Ordering::Relaxed)
        );
        let _ = writeln!(output, "# TYPE kxed_map_reduce_reject_total counter");
        let _ = writeln!(
            output,
            "kxed_map_reduce_reject_total{{reason=\"capacity\"}} {}",
            self.operation_rejects.load(Ordering::Relaxed)
        );
        let _ = writeln!(
            output,
            "# TYPE kxed_map_reduce_operation_duration_seconds_total counter"
        );
        let duration = self.operation_duration_nanos.load(Ordering::Relaxed) as f64 / 1e9;
        let _ = writeln!(
            output,
            "kxed_map_reduce_operation_duration_seconds_total {duration}"
        );
        let _ = writeln!(output, "# TYPE kxed_map_reduce_completed_total counter");
        for (index, outcome) in [
            "success",
            "mapper",
            "transport",
            "reducer",
            "deadline",
            "cancelled",
            "panic",
            "input",
        ]
        .iter()
        .enumerate()
        {
            let value = self.operation_outcomes[index].load(Ordering::Relaxed);
            let _ = writeln!(
                output,
                "kxed_map_reduce_completed_total{{outcome=\"{outcome}\"}} {value}"
            );
        }
        let _ = writeln!(output, "# TYPE kxed_map_reduce_partition_total counter");
        let _ = writeln!(
            output,
            "kxed_map_reduce_partition_total{{outcome=\"success\"}} {}",
            self.partition_success.load(Ordering::Relaxed)
        );
        let _ = writeln!(
            output,
            "kxed_map_reduce_partition_total{{outcome=\"failure\"}} {}",
            self.partition_failure.load(Ordering::Relaxed)
        );
        let _ = writeln!(
            output,
            "kxed_map_reduce_partition_total{{outcome=\"cancelled\"}} {}",
            self.partition_cancelled.load(Ordering::Relaxed)
        );
        let _ = writeln!(
            output,
            "# TYPE kxed_map_reduce_partition_route_total counter"
        );
        let _ = writeln!(
            output,
            "kxed_map_reduce_partition_route_total{{route=\"local\"}} {}",
            self.partition_local.load(Ordering::Relaxed)
        );
        let _ = writeln!(
            output,
            "kxed_map_reduce_partition_route_total{{route=\"remote\"}} {}",
            self.partition_remote.load(Ordering::Relaxed)
        );
    }
}

pub(super) struct OperationGuard {
    runtime: Arc<MapReduceRuntime>,
    _permit: OwnedSemaphorePermit,
    started: Instant,
    finished: bool,
}

impl OperationGuard {
    pub(super) fn finish(&mut self, outcome: OperationOutcome) {
        if self.finished {
            return;
        }
        self.finished = true;
        self.record(outcome);
    }

    fn record(&self, outcome: OperationOutcome) {
        self.runtime.operation_outcomes[outcome as usize].fetch_add(1, Ordering::Relaxed);
        let nanos = self.started.elapsed().as_nanos().min(u128::from(u64::MAX)) as u64;
        self.runtime
            .operation_duration_nanos
            .fetch_add(nanos, Ordering::Relaxed);
    }
}

impl Drop for OperationGuard {
    fn drop(&mut self) {
        self.runtime.operations.fetch_sub(1, Ordering::AcqRel);
        if !self.finished {
            self.record(OperationOutcome::Cancelled);
        }
    }
}

pub(super) struct PartitionGuard {
    runtime: Arc<MapReduceRuntime>,
    _permit: OwnedSemaphorePermit,
    outcome: Option<bool>,
}

impl PartitionGuard {
    pub(super) fn success(&mut self) {
        self.outcome = Some(true);
    }

    pub(super) fn failure(&mut self) {
        self.outcome = Some(false);
    }
}

impl Drop for PartitionGuard {
    fn drop(&mut self) {
        self.runtime.partitions.fetch_sub(1, Ordering::AcqRel);
        match self.outcome {
            Some(true) => self
                .runtime
                .partition_success
                .fetch_add(1, Ordering::Relaxed),
            Some(false) => self
                .runtime
                .partition_failure
                .fetch_add(1, Ordering::Relaxed),
            None => self
                .runtime
                .partition_cancelled
                .fetch_add(1, Ordering::Relaxed),
        };
    }
}
