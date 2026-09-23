use futures_util::{stream, StreamExt, TryStreamExt};
use kxed::prelude::*;
use kxed::serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::time::Instant;

pub const PARTITIONS: u64 = 512;
pub const CPU_ROUNDS: u64 = 4_000_000;
const ROOTS: u64 = 16;
const CHILDREN: u64 = PARTITIONS / ROOTS;
const IN_FLIGHT: usize = 128;

#[derive(Debug, Serialize, Deserialize)]
#[serde(crate = "kxed::serde")]
pub struct Measurement {
    pub elapsed_seconds: f64,
    pub latencies_micros: Vec<u64>,
    pub completed: u64,
    pub checksum: u64,
    pub workers: BTreeMap<u32, u64>,
}

#[task(mode = "normal", output = (u64, u64, u32), error = String, max_input = 64, max_result = 64, kind = 62_010)]
pub struct Compute {
    sequence: u64,
}

impl NormalTask for Compute {
    fn run(self, _: TaskContext) -> TaskFuture<'static, Result<Self::Output, String>> {
        Box::pin(async move {
            let mut value = initial(self.sequence);
            for chunk in 0..64 {
                value = calculate(
                    value,
                    CPU_ROUNDS * chunk / 64,
                    CPU_ROUNDS * (chunk + 1) / 64,
                );
                tokio::task::yield_now().await;
            }
            Ok((self.sequence, value, std::process::id()))
        })
    }
}

fn initial(sequence: u64) -> u64 {
    sequence.wrapping_add(0x9e37_79b9_7f4a_7c15)
}

fn calculate(mut value: u64, start: u64, end: u64) -> u64 {
    for round in start..end {
        value = value.rotate_left(13).wrapping_mul(0xbf58_476d_1ce4_e5b9) ^ round;
    }
    std::hint::black_box(value)
}

pub fn expected_checksum(count: u64) -> u64 {
    (0..count).fold(0_u64, |sum, sequence| {
        sum.wrapping_add(calculate(initial(sequence), 0, CPU_ROUNDS))
    })
}

#[task(mode = "map_reduce", child = Compute, output = (u64, Vec<(u32, u64)>), error = String, max_input = 64, max_result = 4096, kind = 62_011)]
pub struct Fold {
    first: u64,
}

impl MapReduceTask for Fold {
    type Child = Compute;

    fn map<'a>(&'a mut self, context: MapContext<Compute>) -> TaskFuture<'a, Result<(), String>> {
        Box::pin(async move {
            for sequence in self.first..self.first + CHILDREN {
                context
                    .emit(
                        ChildKey::new(sequence.to_string()).map_err(|error| error.to_string())?,
                        Compute { sequence },
                    )
                    .await
                    .map_err(|error| error.to_string())?;
            }
            context.seal().await.map_err(|error| error.to_string())
        })
    }

    fn reduce<'a>(
        &'a mut self,
        mut context: ReduceContext<ChildOutcomeOf<Compute>>,
    ) -> TaskFuture<'a, Result<Self::Output, String>> {
        Box::pin(async move {
            let mut expected = self.first;
            let mut checksum = 0_u64;
            let mut workers = BTreeMap::new();
            while let Some(child) = context.next().await.map_err(|error| error.to_string())? {
                let TaskOutcome::Succeeded((sequence, value, pid)) = child.outcome.as_ref() else {
                    return Err(format!("partition did not succeed: {:?}", child.outcome));
                };
                if *sequence != expected {
                    return Err(format!(
                        "partition order: expected {expected}, got {sequence}"
                    ));
                }
                expected += 1;
                checksum = checksum.wrapping_add(*value);
                *workers.entry(*pid).or_insert(0_u64) += 1;
            }
            if expected != self.first + CHILDREN {
                return Err("reducer did not read every partition".into());
            }
            Ok((checksum, workers.into_iter().collect()))
        })
    }
}

pub async fn normal(service: &TaskService, count: u64) -> Result<Measurement, String> {
    let started = Instant::now();
    let results: Vec<_> = stream::iter(0..count)
        .map(|sequence| async move {
            let started = Instant::now();
            let handle = Compute { sequence }
                .submit(
                    service,
                    TaskOptions::new(64).map_err(|error| error.to_string())?,
                )
                .await
                .map_err(|error| error.to_string())?;
            let result = handle.result().await.map_err(|error| error.to_string())?;
            match result.as_ref() {
                TaskOutcome::Succeeded((actual, checksum, pid)) if *actual == sequence => {
                    Ok((started.elapsed().as_micros() as u64, *checksum, *pid))
                }
                other => Err(format!(
                    "Normal result did not match partition {sequence}: {other:?}"
                )),
            }
        })
        .buffer_unordered(IN_FLIGHT)
        .try_collect()
        .await?;
    let mut measurement = Measurement {
        elapsed_seconds: started.elapsed().as_secs_f64(),
        latencies_micros: Vec::with_capacity(results.len()),
        completed: count,
        checksum: 0,
        workers: BTreeMap::new(),
    };
    for (latency, checksum, pid) in results {
        measurement.latencies_micros.push(latency);
        measurement.checksum = measurement.checksum.wrapping_add(checksum);
        *measurement.workers.entry(pid).or_default() += 1;
    }
    Ok(measurement)
}

pub async fn graph(service: &TaskService) -> Result<Measurement, String> {
    let started = Instant::now();
    let results: Vec<_> = stream::iter(0..ROOTS)
        .map(|root| async move {
            let started = Instant::now();
            let handle = Fold {
                first: root * CHILDREN,
            }
            .submit(
                service,
                TaskOptions::new(4096).map_err(|error| error.to_string())?,
            )
            .await
            .map_err(|error| error.to_string())?;
            let result = handle.result().await.map_err(|error| error.to_string())?;
            match result.as_ref() {
                TaskOutcome::Succeeded((checksum, workers)) => Ok((
                    started.elapsed().as_micros() as u64,
                    *checksum,
                    workers.clone(),
                )),
                other => Err(format!("MapReduce did not succeed: {other:?}")),
            }
        })
        .buffer_unordered(ROOTS as usize)
        .try_collect()
        .await?;
    let mut measurement = Measurement {
        elapsed_seconds: started.elapsed().as_secs_f64(),
        latencies_micros: Vec::with_capacity(results.len()),
        completed: 0,
        checksum: 0,
        workers: BTreeMap::new(),
    };
    for (latency, checksum, workers) in results {
        measurement.latencies_micros.push(latency);
        measurement.checksum = measurement.checksum.wrapping_add(checksum);
        for (pid, count) in workers {
            measurement.completed += count;
            *measurement.workers.entry(pid).or_default() += count;
        }
    }
    Ok(measurement)
}
