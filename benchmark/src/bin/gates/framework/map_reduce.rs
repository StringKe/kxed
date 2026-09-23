use kxed::prelude::*;
use kxed::{CancelOutcome, TaskStatus};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

const PARTITIONS_PER_OPERATION: usize = 256;
const OPERATION_COUNT: usize = 2;
const MAX_IN_FLIGHT: usize = 8;
const GLOBAL_PARTITION_CAPACITY: usize = 16;
const THROUGHPUT_FLOOR: f64 = 200.0;

static MAPPERS_ACTIVE: AtomicUsize = AtomicUsize::new(0);
static MAPPERS_MAX: AtomicUsize = AtomicUsize::new(0);
static MAPPERS_COMPLETED: AtomicUsize = AtomicUsize::new(0);
static ROOT_ACTIVE: [AtomicUsize; 3] = [const { AtomicUsize::new(0) }; 3];
static ROOT_MAX: [AtomicUsize; 3] = [const { AtomicUsize::new(0) }; 3];

struct MapperGuard(usize);

impl MapperGuard {
    fn enter(root: usize) -> Self {
        let active = MAPPERS_ACTIVE.fetch_add(1, Ordering::AcqRel) + 1;
        MAPPERS_MAX.fetch_max(active, Ordering::AcqRel);
        let active = ROOT_ACTIVE[root].fetch_add(1, Ordering::AcqRel) + 1;
        ROOT_MAX[root].fetch_max(active, Ordering::AcqRel);
        Self(root)
    }
}

impl Drop for MapperGuard {
    fn drop(&mut self) {
        MAPPERS_ACTIVE.fetch_sub(1, Ordering::AcqRel);
        ROOT_ACTIVE[self.0].fetch_sub(1, Ordering::AcqRel);
    }
}

#[task(mode = "normal", output = u64, error = String, max_input = 64, max_result = 64, kind = 61_002)]
struct Partition {
    root: usize,
    value: u64,
}

impl NormalTask for Partition {
    fn run(self, _: TaskContext) -> TaskFuture<'static, Result<u64, String>> {
        Box::pin(async move {
            let _guard = MapperGuard::enter(self.root);
            tokio::time::sleep(Duration::from_millis(10)).await;
            MAPPERS_COMPLETED.fetch_add(1, Ordering::Release);
            Ok(self.value)
        })
    }
}

#[task(mode = "map_reduce", child = Partition, output = u64, error = String, max_input = 64, max_result = 64, kind = 61_003)]
struct Sum {
    root: usize,
}

impl MapReduceTask for Sum {
    type Child = Partition;

    fn map<'a>(&'a mut self, context: MapContext<Partition>) -> TaskFuture<'a, Result<(), String>> {
        Box::pin(async move {
            for value in 0..PARTITIONS_PER_OPERATION as u64 {
                let key = ChildKey::new(value.to_string()).map_err(|error| error.to_string())?;
                context
                    .emit(
                        key,
                        Partition {
                            root: self.root,
                            value,
                        },
                    )
                    .await
                    .map_err(|error| error.to_string())?;
            }
            context.seal().await.map_err(|error| error.to_string())
        })
    }

    fn reduce<'a>(
        &'a mut self,
        mut context: ReduceContext<ChildOutcomeOf<Partition>>,
    ) -> TaskFuture<'a, Result<u64, String>> {
        Box::pin(async move {
            let mut count = 0;
            let mut sum = 0;
            while let Some(child) = context.next().await.map_err(|error| error.to_string())? {
                let TaskOutcome::Succeeded(value) = child.outcome.as_ref() else {
                    return Err(format!("partition failed: {:?}", child.outcome));
                };
                if *value != count {
                    return Err("MapReduce child results lost their admission order".into());
                }
                count += 1;
                sum += value;
            }
            if count != PARTITIONS_PER_OPERATION as u64 {
                return Err(format!("MapReduce returned only {count} partitions"));
            }
            Ok(sum)
        })
    }
}

pub(super) struct MapReduceMeasurement {
    pub partitions_per_second: f64,
    pub max_in_flight: usize,
    pub per_root_max: [usize; 3],
    pub cancelled_completed: usize,
}

pub(super) async fn run(service: &TaskService) -> Result<MapReduceMeasurement, String> {
    MAPPERS_ACTIVE.store(0, Ordering::Release);
    MAPPERS_MAX.store(0, Ordering::Release);
    MAPPERS_COMPLETED.store(0, Ordering::Release);
    for root in ROOT_ACTIVE.iter().chain(&ROOT_MAX) {
        root.store(0, Ordering::Release);
    }
    let started = Instant::now();
    let (left, right) = tokio::join!(
        successful_operation(service, 0),
        successful_operation(service, 1)
    );
    let expected = expected_sum();
    if left? != expected || right? != expected {
        return Err("MapReduce ordered reduction checksum differed".into());
    }
    let elapsed = started.elapsed();
    let max_in_flight = MAPPERS_MAX.load(Ordering::Acquire);
    let cancelled_completed = cancelled_operation(service).await?;
    if MAPPERS_ACTIVE.load(Ordering::Acquire) != 0 {
        return Err("MapReduce mapper remained active after completion".into());
    }
    Ok(MapReduceMeasurement {
        partitions_per_second: rate(PARTITIONS_PER_OPERATION * OPERATION_COUNT, elapsed),
        max_in_flight,
        per_root_max: std::array::from_fn(|root| ROOT_MAX[root].load(Ordering::Acquire)),
        cancelled_completed,
    })
}

async fn successful_operation(service: &TaskService, root: usize) -> Result<u64, String> {
    let handle = Sum { root }
        .submit(
            service,
            TaskOptions::new(64).map_err(|error| error.to_string())?,
        )
        .await
        .map_err(|error| error.to_string())?;
    let outcome = handle.result().await.map_err(|error| error.to_string())?;
    match outcome.as_ref() {
        TaskOutcome::Succeeded(sum) => Ok(*sum),
        other => Err(format!("MapReduce root failed: {other:?}")),
    }
}

async fn cancelled_operation(service: &TaskService) -> Result<usize, String> {
    MAPPERS_COMPLETED.store(0, Ordering::Release);
    let handle = Sum { root: 2 }
        .submit(
            service,
            TaskOptions::new(64).map_err(|error| error.to_string())?,
        )
        .await
        .map_err(|error| error.to_string())?;
    tokio::time::timeout(Duration::from_secs(5), async {
        while MAPPERS_ACTIVE.load(Ordering::Acquire) == 0 {
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
    })
    .await
    .map_err(|_| "cancel probe never started a partition".to_string())?;
    if handle.cancel().await.map_err(|error| error.to_string())? != CancelOutcome::Cancelled {
        return Err("MapReduce root completed before the cancel probe".into());
    }
    let lookup = service
        .lookup::<Sum>(handle.id())
        .await
        .map_err(|error| error.to_string())?;
    let outcome = lookup.result().await.map_err(|error| error.to_string())?;
    if outcome.status() != TaskStatus::Cancelled {
        return Err(format!("cancelled root persisted {outcome:?}"));
    }
    tokio::time::timeout(Duration::from_secs(5), async {
        while MAPPERS_ACTIVE.load(Ordering::Acquire) != 0 {
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
    })
    .await
    .map_err(|_| "cancelled root retained running partitions".to_string())?;
    Ok(MAPPERS_COMPLETED.load(Ordering::Acquire))
}

fn expected_sum() -> u64 {
    let count = PARTITIONS_PER_OPERATION as u64;
    count * (count - 1) / 2
}

fn rate(count: usize, elapsed: Duration) -> f64 {
    count as f64 / elapsed.as_secs_f64()
}

pub(super) fn print(measurement: &MapReduceMeasurement) {
    println!(
        "F3 durable_map_reduce_partitions={} rate={:.3e}/s max_inflight={} per_root_max={:?} cancelled_completed={}",
        PARTITIONS_PER_OPERATION * OPERATION_COUNT,
        measurement.partitions_per_second,
        measurement.max_in_flight,
        measurement.per_root_max,
        measurement.cancelled_completed,
    );
}

pub(super) fn failures(measurement: &MapReduceMeasurement) -> Vec<String> {
    let mut failures = Vec::new();
    if !measurement.partitions_per_second.is_finite()
        || measurement.partitions_per_second < THROUGHPUT_FLOOR
    {
        failures.push(format!(
            "F3 MapReduce {:.3e}/s < {:.3e}/s",
            measurement.partitions_per_second, THROUGHPUT_FLOOR
        ));
    }
    if !(2..=GLOBAL_PARTITION_CAPACITY).contains(&measurement.max_in_flight) {
        failures.push(format!(
            "F3 global MapReduce max inflight {} was not in {}..={}",
            measurement.max_in_flight, 2, GLOBAL_PARTITION_CAPACITY
        ));
    }
    if measurement
        .per_root_max
        .iter()
        .any(|maximum| !(1..=MAX_IN_FLIGHT).contains(maximum))
    {
        failures.push(format!(
            "F3 MapReduce exceeded its per-root {MAX_IN_FLIGHT} limit: {:?}",
            measurement.per_root_max
        ));
    }
    failures
}
