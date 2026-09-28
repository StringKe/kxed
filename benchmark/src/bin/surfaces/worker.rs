use crate::load::{drive, Client, Tally};
use crate::targets;
use kxed::serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::time::Duration;

pub(crate) const JOB_ENV: &str = "KXED_SURFACE_JOB";
const RECOVERY_WINDOW: Duration = Duration::from_secs(1);
const RECOVERY_PAUSE: Duration = Duration::from_millis(500);

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(crate = "kxed::serde")]
pub(crate) struct Job {
    pub surface: String,
    pub mode: String,
    pub clients: usize,
    pub rate: Option<f64>,
    pub warmup_ms: u64,
    pub window_ms: u64,
    pub start_ms: u64,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(crate = "kxed::serde")]
pub(crate) struct Sample {
    pub pid: u32,
    pub accepted: u64,
    pub rejected: u64,
    pub errors: u64,
    pub missed: u64,
    pub first_error: Option<String>,
    pub elapsed_seconds: f64,
    pub cpu_seconds: f64,
    pub peak_rss_bytes: u64,
    pub memory_before_bytes: u64,
    pub memory_after_bytes: u64,
    pub histogram: Vec<u64>,
    /// 开环过载后撤回到闭环 1s 的完成数与错误数；闭环测量时为 `None`。
    pub recovery: Option<(u64, u64)>,
    pub extras: BTreeMap<String, f64>,
}

pub(crate) async fn run(job: Job) -> Result<Sample, String> {
    let surface =
        targets::find(&job.surface).ok_or_else(|| format!("unknown surface {}", job.surface))?;
    if !surface.modes.contains(&job.mode.as_str()) {
        return Err(format!("{} has no mode {}", surface.id, job.mode));
    }
    let target = (surface.setup)(job.mode.clone()).await?;
    let mut clients: Vec<Box<dyn Client>> = Vec::with_capacity(job.clients);
    for _ in 0..job.clients {
        clients.push((target.open)().await?);
    }
    kxed_bench::wait_until_epoch(job.start_ms).await;
    let (clients, warmup) = drive(clients, None, Duration::from_millis(job.warmup_ms)).await;
    if warmup.errors > 0 {
        return Err(format!(
            "warmup failed: {}",
            warmup.first_error.unwrap_or_default()
        ));
    }
    let before = kxed_bench::process::usage()?;
    let cpu_before = kxed_bench::resources::capture()?.cpu_micros;
    let window = Duration::from_millis(job.window_ms);
    let started = std::time::Instant::now();
    let (clients, tally) = drive(clients, job.rate, window).await;
    let elapsed = started.elapsed();
    let resources = kxed_bench::resources::capture()?;
    let recovery = match job.rate {
        Some(_) => {
            tokio::time::sleep(RECOVERY_PAUSE).await;
            let (_, recovered) = drive(clients, None, RECOVERY_WINDOW).await;
            Some((recovered.accepted, recovered.errors))
        }
        None => None,
    };
    let after = kxed_bench::process::usage()?;
    let extras = (target.extras)();
    target.stop.await?;
    let Tally {
        accepted,
        rejected,
        errors,
        missed,
        first_error,
        histogram,
    } = tally;
    Ok(Sample {
        pid: resources.pid,
        accepted,
        rejected,
        errors,
        missed,
        first_error,
        elapsed_seconds: elapsed.as_secs_f64(),
        cpu_seconds: resources.cpu_micros.saturating_sub(cpu_before) as f64 / 1e6,
        peak_rss_bytes: resources.peak_rss_bytes,
        memory_before_bytes: before.memory_bytes,
        memory_after_bytes: after.memory_bytes,
        histogram: histogram.counts(),
        recovery,
        extras,
    })
}
