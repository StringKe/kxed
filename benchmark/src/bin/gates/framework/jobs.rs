use futures_util::{stream, StreamExt, TryStreamExt};
use kxed::prelude::*;
use kxed::{task, CancelOutcome, TaskSettings, TaskSpec, TaskSubmitError};
use kxed::{InstanceTrigger, TaskHandle, TaskService};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

const IMMEDIATE_TASKS: u64 = 8_192;
const DELAYED_TASKS: u64 = 512;
const DUE_TOKEN: u64 = 0x6b78_6564;
const MEMORY_IMMEDIATE_FLOOR: f64 = 20_000.0;
const DURABLE_IMMEDIATE_FLOOR: f64 = 1_000.0;
const DELAYED_FLOOR: f64 = 1_000.0;
const DUE_LIMIT_US: f64 = 250_000.0;

static IMMEDIATE_COMPLETED: AtomicU64 = AtomicU64::new(0);
static IMMEDIATE_SUM: AtomicU64 = AtomicU64::new(0);
static DELAYED_COMPLETED: AtomicU64 = AtomicU64::new(0);
static DELAYED_SUM: AtomicU64 = AtomicU64::new(0);

#[task(
    mode = "normal",
    output = (),
    error = String,
    max_input = 64,
    max_result = 64
)]
pub(super) struct ImmediateBench {
    sequence: u64,
}

impl NormalTask for ImmediateBench {
    async fn run(self, _: &TaskCtx) -> std::result::Result<(), String> {
        IMMEDIATE_SUM.fetch_add(self.sequence, Ordering::Relaxed);
        IMMEDIATE_COMPLETED.fetch_add(1, Ordering::Release);
        Ok(())
    }
}

#[task(
    mode = "normal",
    output = (),
    error = String,
    max_input = 64,
    max_result = 64
)]
pub(super) struct DelayedBench {
    token: u64,
}

impl NormalTask for DelayedBench {
    async fn run(self, _: &TaskCtx) -> std::result::Result<(), String> {
        DELAYED_SUM.fetch_add(self.token, Ordering::Relaxed);
        DELAYED_COMPLETED.fetch_add(1, Ordering::Release);
        Ok(())
    }
}

pub(super) struct JobMeasurement {
    pub immediate_per_second: f64,
    pub delayed_admit_per_second: f64,
    pub delayed_cancel_per_second: f64,
    pub due_latency_us: f64,
}

pub(super) async fn run(service: &TaskService) -> Result<JobMeasurement, String> {
    DELAYED_COMPLETED.store(0, Ordering::Release);
    DELAYED_SUM.store(0, Ordering::Release);
    let immediate_per_second = immediate(service).await?;
    let options = TaskOptions::new(64).map_err(|error| error.to_string())?;
    let schedule_started = Instant::now();
    let mut scheduled = Vec::with_capacity(DELAYED_TASKS as usize);
    for token in 0..DELAYED_TASKS {
        scheduled.push(
            service
                .submit_after(
                    DelayedBench { token },
                    Duration::from_secs(60),
                    options.clone(),
                )
                .await
                .map_err(|error| format!("delayed Task admission: {error}"))?,
        );
    }
    let schedule_elapsed = schedule_started.elapsed();

    let cancel_started = Instant::now();
    for handle in &scheduled {
        if handle.cancel().await.map_err(|error| error.to_string())? != CancelOutcome::Cancelled {
            return Err("future delayed Task was already too late to cancel".into());
        }
    }
    let cancel_elapsed = cancel_started.elapsed();
    if scheduled[0]
        .cancel()
        .await
        .map_err(|error| error.to_string())?
        != CancelOutcome::Cancelled
    {
        return Err("delayed Task cancel result was not stable".into());
    }

    let due_started = Instant::now();
    let due = service
        .submit_after(
            DelayedBench { token: DUE_TOKEN },
            Duration::from_millis(10),
            options,
        )
        .await
        .map_err(|error| format!("due Task admission: {error}"))?;
    assert_succeeded(&due).await?;
    wait_for(&DELAYED_COMPLETED, 1, Duration::from_secs(2)).await?;
    if DELAYED_SUM.load(Ordering::Acquire) != DUE_TOKEN {
        return Err("cancelled delayed Task executed".into());
    }
    Ok(JobMeasurement {
        immediate_per_second,
        delayed_admit_per_second: rate(DELAYED_TASKS, schedule_elapsed),
        delayed_cancel_per_second: rate(DELAYED_TASKS, cancel_elapsed),
        due_latency_us: due_started.elapsed().as_secs_f64() * 1e6,
    })
}

pub(super) async fn run_memory() -> Result<f64, String> {
    let mut settings = TaskSettings::default();
    settings.running_concurrency = 16;
    settings.graph_per_root_in_flight = 8;
    settings.result_items = 16_384;
    let service = TaskService::new(settings).map_err(|error| error.to_string())?;
    let measured = tokio::time::timeout(Duration::from_secs(120), immediate(&service))
        .await
        .unwrap_or_else(|_| Err("memory Task measurement exceeded 120s".into()));
    let shutdown = service
        .shutdown()
        .await
        .map_err(|error| format!("memory Task shutdown: {error}"));
    match (measured, shutdown) {
        (Ok(measurement), Ok(())) => Ok(measurement),
        (Err(measurement), Err(shutdown)) => Err(format!("{measurement}; {shutdown}")),
        (Err(error), Ok(())) | (Ok(_), Err(error)) => Err(error),
    }
}

async fn immediate(service: &TaskService) -> Result<f64, String> {
    IMMEDIATE_COMPLETED.store(0, Ordering::Release);
    IMMEDIATE_SUM.store(0, Ordering::Release);
    let options = TaskOptions::new(64).map_err(|error| error.to_string())?;
    let started = Instant::now();
    stream::iter(0..IMMEDIATE_TASKS)
        .map(|sequence| submit_immediate(service, ImmediateBench { sequence }, options.clone()))
        .buffer_unordered(32)
        .try_collect::<Vec<_>>()
        .await?;
    let elapsed = started.elapsed();
    let expected_sum = IMMEDIATE_TASKS * (IMMEDIATE_TASKS - 1) / 2;
    if IMMEDIATE_COMPLETED.load(Ordering::Acquire) != IMMEDIATE_TASKS
        || IMMEDIATE_SUM.load(Ordering::Acquire) != expected_sum
    {
        return Err("immediate Task completion count or checksum differed".into());
    }
    Ok(rate(IMMEDIATE_TASKS, elapsed))
}

async fn submit_immediate(
    service: &TaskService,
    task: ImmediateBench,
    options: TaskOptions,
) -> Result<(), String> {
    match service.submit(task, InstanceTrigger::Now, options).await {
        Ok(handle) => {
            assert_succeeded(&handle).await?;
            Ok(())
        }
        Err(TaskSubmitError::AdmissionTimeout | TaskSubmitError::ResultsFull) => {
            tokio::task::yield_now().await;
            Err("immediate Task admission was rejected at capacity".into())
        }
        Err(error) => Err(format!("immediate Task submit: {error}")),
    }
}

async fn assert_succeeded<T: TaskSpec<Output = (), Error = String>>(
    handle: &TaskHandle<T>,
) -> Result<(), String> {
    let outcome = handle
        .result()
        .await
        .map_err(|error| format!("Task result: {error}"))?;
    match outcome.as_ref() {
        TaskOutcome::Succeeded(()) => Ok(()),
        other => Err(format!("Task result was not successful: {other:?}")),
    }
}

async fn wait_for(counter: &AtomicU64, expected: u64, timeout: Duration) -> Result<(), String> {
    tokio::time::timeout(timeout, async {
        while counter.load(Ordering::Acquire) < expected {
            tokio::task::yield_now().await;
        }
    })
    .await
    .map_err(|_| format!("Task counter stayed below {expected}"))
}

fn rate(count: u64, elapsed: Duration) -> f64 {
    count as f64 / elapsed.as_secs_f64()
}

pub(super) fn print(measurement: &JobMeasurement, memory_per_second: f64) {
    println!("F1 storage=memory immediate_tasks={IMMEDIATE_TASKS} rate={memory_per_second:.3e}/s");
    println!(
        "F1d storage=sqlite-file synchronous=FULL immediate_tasks={} rate={:.3e}/s",
        IMMEDIATE_TASKS, measurement.immediate_per_second
    );
    println!(
        "F2 delayed_tasks={} admit={:.3e}/s cancel={:.3e}/s due_latency={:.1}us",
        DELAYED_TASKS,
        measurement.delayed_admit_per_second,
        measurement.delayed_cancel_per_second,
        measurement.due_latency_us,
    );
}

pub(super) fn failures(measurement: &JobMeasurement, memory_per_second: f64) -> Vec<String> {
    let mut failures = Vec::new();
    if !memory_per_second.is_finite() || memory_per_second < MEMORY_IMMEDIATE_FLOOR {
        failures.push(format!(
            "memory immediate Task {memory_per_second:.0}/s < {MEMORY_IMMEDIATE_FLOOR}"
        ));
    }
    if !measurement.immediate_per_second.is_finite()
        || measurement.immediate_per_second < DURABLE_IMMEDIATE_FLOOR
    {
        failures.push(format!(
            "durable immediate Task {:.0}/s < {DURABLE_IMMEDIATE_FLOOR}",
            measurement.immediate_per_second
        ));
    }
    if measurement.delayed_admit_per_second < DELAYED_FLOOR {
        failures.push(format!(
            "delayed Task admit {:.0}/s < {DELAYED_FLOOR}",
            measurement.delayed_admit_per_second
        ));
    }
    if measurement.delayed_cancel_per_second < DELAYED_FLOOR {
        failures.push(format!(
            "delayed Task cancel {:.0}/s < {DELAYED_FLOOR}",
            measurement.delayed_cancel_per_second
        ));
    }
    if measurement.due_latency_us > DUE_LIMIT_US {
        failures.push(format!(
            "due Task latency {:.0}us > {DUE_LIMIT_US}",
            measurement.due_latency_us
        ));
    }
    failures
}

#[cfg(test)]
mod tests {
    #[tokio::test]
    async fn memory_profile_completes_the_shared_workload() {
        let rate = super::run_memory().await.unwrap();
        assert!(rate.is_finite() && rate > 0.0);
    }
}
