use futures_util::{stream, StreamExt, TryStreamExt};
use kxed::prelude::*;
use kxed::serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::time::Instant;

pub const PARTITIONS: u64 = 512;
pub use kxed_bench::cpu::{expected_checksum, ROUNDS as CPU_ROUNDS};
pub const ROOTS: u64 = 16;
pub const CHILDREN: u64 = PARTITIONS / ROOTS;
pub const IN_FLIGHT: usize = 128;

#[derive(Debug, Serialize, Deserialize)]
#[serde(crate = "kxed::serde")]
pub struct Measurement {
    pub elapsed_seconds: f64,
    pub latencies_micros: Vec<u64>,
    pub completed: u64,
    pub checksum: u64,
    pub workers: BTreeMap<u32, u64>,
    pub phases: Vec<[u64; 4]>,
}

#[task(mode = "normal", output = (u64, u64, u32, u64, u64), error = String, max_input = 64, max_result = 64, kind = 62_010)]
pub struct Compute {
    sequence: u64,
}

impl NormalTask for Compute {
    fn run(self, _: TaskContext) -> TaskFuture<'static, Result<Self::Output, String>> {
        Box::pin(async move {
            let started = now_micros();
            let value = kxed_bench::cpu::run(self.sequence).await;
            Ok((
                self.sequence,
                value,
                std::process::id(),
                started,
                now_micros(),
            ))
        })
    }
}

#[task(mode = "map_reduce", child = Compute, output = (u64, Vec<(u32, u64)>), error = String, max_input = 64, max_result = 4096, kind = 62_011)]
pub struct Fold {
    first: u64,
}

impl MapReduceTask for Fold {
    type Child = Compute;

    fn map<'a>(&'a mut self, context: MapContext<Compute>) -> TaskFuture<'a, Result<(), String>> {
        Box::pin(async move {
            let children = (self.first..self.first + CHILDREN)
                .map(|sequence| {
                    let key =
                        ChildKey::new(sequence.to_string()).map_err(|error| error.to_string())?;
                    Ok((key, Compute { sequence }))
                })
                .collect::<Result<Vec<_>, String>>()?;
            if crate::worker::emits_each() {
                for (key, child) in children {
                    context
                        .emit(key, child)
                        .await
                        .map_err(|error| error.to_string())?;
                }
            } else {
                context
                    .emit_all(children)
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
                let TaskOutcome::Succeeded((sequence, value, pid, _, _)) = child.outcome.as_ref()
                else {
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
            let submitted = now_micros();
            let handle = Compute { sequence }
                .submit(
                    service,
                    TaskOptions::new(64).map_err(|error| error.to_string())?,
                )
                .await
                .map_err(|error| error.to_string())?;
            let admitted = now_micros();
            let result = handle.result().await.map_err(|error| error.to_string())?;
            let observed = now_micros();
            match result.as_ref() {
                TaskOutcome::Succeeded((actual, checksum, pid, running, completed))
                    if *actual == sequence =>
                {
                    let phases = [
                        admitted.checked_sub(submitted),
                        running.checked_sub(submitted),
                        completed.checked_sub(*running),
                        observed.checked_sub(*completed),
                    ]
                    .map(|value| value.ok_or("Task phase clock moved backward".to_string()));
                    let [admission, queue, handler, visibility] = phases;
                    Ok((
                        started.elapsed().as_micros() as u64,
                        *checksum,
                        *pid,
                        [admission?, queue?, handler?, visibility?],
                    ))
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
        phases: Vec::with_capacity(results.len()),
    };
    for (latency, checksum, pid, phases) in results {
        measurement.latencies_micros.push(latency);
        measurement.checksum = measurement.checksum.wrapping_add(checksum);
        *measurement.workers.entry(pid).or_default() += 1;
        measurement.phases.push(phases);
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
        phases: Vec::new(),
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

/// 稳态模式的单个 Normal 任务，返回结果值与执行进程。
pub async fn sustained_normal(
    service: &TaskService,
    sequence: u64,
) -> Result<(u64, Vec<(u32, u64)>), String> {
    let handle = Compute { sequence }
        .submit(
            service,
            TaskOptions::new(64).map_err(|error| error.to_string())?,
        )
        .await
        .map_err(|error| error.to_string())?;
    let result = handle.result().await.map_err(|error| error.to_string())?;
    match result.as_ref() {
        TaskOutcome::Succeeded((actual, value, pid, _, _)) if *actual == sequence => {
            Ok((*value, vec![(*pid, 1)]))
        }
        other => Err(format!(
            "Normal result did not match partition {sequence}: {other:?}"
        )),
    }
}

/// 稳态模式的单个 MapReduce root，覆盖分区 `root * CHILDREN` 起的连续区间。
pub async fn sustained_root(
    service: &TaskService,
    root: u64,
) -> Result<(u64, Vec<(u32, u64)>), String> {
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
        TaskOutcome::Succeeded((checksum, workers)) => Ok((*checksum, workers.clone())),
        other => Err(format!("MapReduce did not succeed: {other:?}")),
    }
}

fn now_micros() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("host clock after Unix epoch")
        .as_micros() as u64
}
