use kxed::serde::{Deserialize, Deserializer, Serialize, Serializer};
use kxed::{dispatch, AppErr, MapReduce, MapReduceError};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

const PARTITIONS_PER_OPERATION: usize = 256;
const OPERATION_COUNT: usize = 2;
const MAX_IN_FLIGHT: usize = 8;
const GLOBAL_PARTITION_CAPACITY: usize = 12;
const THROUGHPUT_FLOOR: f64 = 200.0;

static SERIALIZE_CALLS: AtomicU64 = AtomicU64::new(0);
static MAPPERS_ACTIVE: AtomicUsize = AtomicUsize::new(0);
static MAPPERS_MAX: AtomicUsize = AtomicUsize::new(0);

struct MapValue(u64);

impl<'de> Deserialize<'de> for MapValue {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        u64::deserialize(deserializer).map(Self)
    }
}

impl Serialize for MapValue {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        SERIALIZE_CALLS.fetch_add(1, Ordering::Relaxed);
        serializer.serialize_u64(self.0)
    }
}

struct MapperGuard;

impl MapperGuard {
    fn enter() -> Self {
        let active = MAPPERS_ACTIVE.fetch_add(1, Ordering::AcqRel) + 1;
        MAPPERS_MAX.fetch_max(active, Ordering::AcqRel);
        Self
    }
}

impl Drop for MapperGuard {
    fn drop(&mut self) {
        MAPPERS_ACTIVE.fetch_sub(1, Ordering::AcqRel);
    }
}

#[dispatch]
async fn framework_mapper(input: MapValue) -> Result<MapValue, AppErr> {
    let _guard = MapperGuard::enter();
    tokio::time::sleep(Duration::from_millis(10)).await;
    Ok(input)
}

pub(super) struct MapReduceMeasurement {
    pub partitions_per_second: f64,
    pub max_in_flight: usize,
    pub serialize_calls: u64,
    pub cancelled_completed: usize,
}

pub(super) async fn run() -> Result<MapReduceMeasurement, String> {
    SERIALIZE_CALLS.store(0, Ordering::Release);
    MAPPERS_ACTIVE.store(0, Ordering::Release);
    MAPPERS_MAX.store(0, Ordering::Release);
    let started = Instant::now();
    let (left, right) = tokio::join!(successful_operation(), successful_operation());
    let expected = expected_sum();
    if left.map_err(map_error)? != expected || right.map_err(map_error)? != expected {
        return Err("MapReduce ordered reduction checksum differed".into());
    }
    let elapsed = started.elapsed();
    let max_in_flight = MAPPERS_MAX.load(Ordering::Acquire);
    let cancelled_completed = cancelled_operation().await?;
    let serialize_calls = SERIALIZE_CALLS.load(Ordering::Acquire);
    if MAPPERS_ACTIVE.load(Ordering::Acquire) != 0 {
        return Err("MapReduce mapper remained active after completion".into());
    }
    Ok(MapReduceMeasurement {
        partitions_per_second: rate(PARTITIONS_PER_OPERATION * OPERATION_COUNT, elapsed),
        max_in_flight,
        serialize_calls,
        cancelled_completed,
    })
}

async fn successful_operation() -> Result<u64, MapReduceError<AppErr, AppErr>> {
    MapReduce::new(framework_mapper::mapper())
        .max_in_flight(MAX_IN_FLIGHT)
        .deadline(Duration::from_secs(3))
        .run(inputs(PARTITIONS_PER_OPERATION), 0u64, |sum, output| {
            Ok(sum + output.0)
        })
        .await
}

async fn cancelled_operation() -> Result<usize, String> {
    let run = MapReduce::new(framework_mapper::mapper())
        .max_in_flight(MAX_IN_FLIGHT)
        .deadline(Duration::from_secs(3))
        .run(inputs(PARTITIONS_PER_OPERATION), 0u64, |sum, output| {
            Ok::<_, AppErr>(sum + output.0)
        });
    let cancel = run.cancel_handle();
    let task = tokio::spawn(run);
    tokio::time::sleep(Duration::from_millis(20)).await;
    cancel.cancel();
    match task.await.map_err(|error| error.to_string())? {
        Err(MapReduceError::Cancelled { completed }) => Ok(completed),
        Err(error) => Err(format!("MapReduce cancel returned {error}")),
        Ok(_) => Err("MapReduce cancel completed the whole operation".into()),
    }
}

fn inputs(count: usize) -> impl Iterator<Item = MapValue> + Send {
    (0..count).map(|value| MapValue(value as u64))
}

fn expected_sum() -> u64 {
    let count = PARTITIONS_PER_OPERATION as u64;
    count * (count - 1) / 2
}

fn map_error(error: MapReduceError<AppErr, AppErr>) -> String {
    error.to_string()
}

fn rate(count: usize, elapsed: Duration) -> f64 {
    count as f64 / elapsed.as_secs_f64()
}

pub(super) fn print(measurement: &MapReduceMeasurement) {
    println!(
        "F3 map_reduce_partitions={} rate={:.3e}/s max_inflight={} serialize_calls={} cancelled_completed={}",
        PARTITIONS_PER_OPERATION * OPERATION_COUNT,
        measurement.partitions_per_second,
        measurement.max_in_flight,
        measurement.serialize_calls,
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
    if !(MAX_IN_FLIGHT + 1..=GLOBAL_PARTITION_CAPACITY).contains(&measurement.max_in_flight) {
        failures.push(format!(
            "F3 global MapReduce max inflight {} was not in {}..={}",
            measurement.max_in_flight,
            MAX_IN_FLIGHT + 1,
            GLOBAL_PARTITION_CAPACITY
        ));
    }
    if measurement.serialize_calls != 0 {
        failures.push(format!(
            "F3 local MapReduce serialized {} values",
            measurement.serialize_calls
        ));
    }
    failures
}
