use kxed::prelude::*;
use kxed::{task, CancelOutcome, TaskSubmitError};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

const IMMEDIATE_TASKS: u64 = 8_192;
const DELAYED_TASKS: u64 = 512;
const DUE_TOKEN: u64 = 0x6b78_6564;
const IMMEDIATE_FLOOR: f64 = 20_000.0;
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
    max_result = 64,
    kind = 61_000
)]
pub(super) struct ImmediateBench {
    sequence: u64,
}

impl NormalTask for ImmediateBench {
    fn run(self, _: TaskContext) -> TaskFuture<'static, std::result::Result<(), String>> {
        Box::pin(async move {
            IMMEDIATE_SUM.fetch_add(self.sequence, Ordering::Relaxed);
            IMMEDIATE_COMPLETED.fetch_add(1, Ordering::Release);
            Ok(())
        })
    }
}

#[task(
    mode = "normal",
    output = (),
    error = String,
    max_input = 64,
    max_result = 64,
    kind = 61_001
)]
pub(super) struct DelayedBench {
    token: u64,
}

impl NormalTask for DelayedBench {
    fn run(self, _: TaskContext) -> TaskFuture<'static, std::result::Result<(), String>> {
        Box::pin(async move {
            DELAYED_SUM.fetch_add(self.token, Ordering::Relaxed);
            DELAYED_COMPLETED.fetch_add(1, Ordering::Release);
            Ok(())
        })
    }
}

pub(super) struct JobMeasurement {
    pub immediate_per_second: f64,
    pub delayed_admit_per_second: f64,
    pub delayed_cancel_per_second: f64,
    pub due_latency_us: f64,
}

pub(super) async fn run(service: &TaskService) -> Result<JobMeasurement, String> {
    reset();
    let options = TaskOptions::new(64).map_err(|error| error.to_string())?;
    let immediate_started = Instant::now();
    for sequence in 0..IMMEDIATE_TASKS {
        submit_immediate(service, ImmediateBench { sequence }, options.clone()).await?;
    }
    wait_for(
        &IMMEDIATE_COMPLETED,
        IMMEDIATE_TASKS,
        Duration::from_secs(3),
    )
    .await?;
    let immediate_elapsed = immediate_started.elapsed();
    let expected_sum = IMMEDIATE_TASKS * (IMMEDIATE_TASKS - 1) / 2;
    if IMMEDIATE_SUM.load(Ordering::Acquire) != expected_sum {
        return Err("immediate Task completion checksum differed".into());
    }

    let schedule_started = Instant::now();
    let mut scheduled = Vec::with_capacity(DELAYED_TASKS as usize);
    for token in 0..DELAYED_TASKS {
        scheduled.push(
            DelayedBench { token }
                .submit_after(service, Duration::from_secs(60), options.clone())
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
    DelayedBench { token: DUE_TOKEN }
        .submit_after(service, Duration::from_millis(10), options)
        .await
        .map_err(|error| format!("due Task admission: {error}"))?;
    wait_for(&DELAYED_COMPLETED, 1, Duration::from_secs(2)).await?;
    if DELAYED_SUM.load(Ordering::Acquire) != DUE_TOKEN {
        return Err("cancelled delayed Task executed".into());
    }
    Ok(JobMeasurement {
        immediate_per_second: rate(IMMEDIATE_TASKS, immediate_elapsed),
        delayed_admit_per_second: rate(DELAYED_TASKS, schedule_elapsed),
        delayed_cancel_per_second: rate(DELAYED_TASKS, cancel_elapsed),
        due_latency_us: due_started.elapsed().as_secs_f64() * 1e6,
    })
}

async fn submit_immediate(
    service: &TaskService,
    task: ImmediateBench,
    options: TaskOptions,
) -> Result<(), String> {
    match task.submit(service, options).await {
        Ok(handle) => {
            handle
                .result()
                .await
                .map_err(|error| format!("immediate Task result: {error}"))?;
            Ok(())
        }
        Err(TaskSubmitError::AdmissionTimeout) => {
            tokio::task::yield_now().await;
            Err("immediate Task admission timed out".into())
        }
        Err(error) => Err(format!("immediate Task submit: {error}")),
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

fn reset() {
    IMMEDIATE_COMPLETED.store(0, Ordering::Release);
    IMMEDIATE_SUM.store(0, Ordering::Release);
    DELAYED_COMPLETED.store(0, Ordering::Release);
    DELAYED_SUM.store(0, Ordering::Release);
}

pub(super) fn print(measurement: &JobMeasurement) {
    println!(
        "F1 immediate_tasks={} rate={:.3e}/s",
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

pub(super) fn failures(measurement: &JobMeasurement) -> Vec<String> {
    let mut failures = Vec::new();
    if measurement.immediate_per_second < IMMEDIATE_FLOOR {
        failures.push(format!(
            "immediate Task {:.0}/s < {IMMEDIATE_FLOOR}",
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
