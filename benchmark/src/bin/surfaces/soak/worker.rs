use crate::load::{drive, Client};
use crate::targets;
use kxed::serde::{Deserialize, Serialize};
use kxed::serde_json::json;
use std::io::Write;
use std::time::Duration;

pub(crate) const SOAK_ENV: &str = "KXED_SURFACE_SOAK";

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(crate = "kxed::serde")]
pub(crate) struct SoakJob {
    pub surface: String,
    pub clients: usize,
    pub rate: f64,
    pub window_ms: u64,
    pub windows: u64,
    pub settle_ms: u64,
    pub start_ms: u64,
}

/// 每个窗口在 stdout 输出一行 `SOAK_WINDOW {...}`，结束时输出 `SOAK_END {...}`，控制端边读边判定。
pub(crate) async fn run(job: SoakJob) -> Result<(), String> {
    let surface =
        targets::find(&job.surface).ok_or_else(|| format!("unknown surface {}", job.surface))?;
    let idle = kxed_bench::process::usage()?;
    let target = (surface.setup)("kxed".into()).await?;
    let mut clients: Vec<Box<dyn Client>> = Vec::with_capacity(job.clients);
    for _ in 0..job.clients {
        clients.push((target.open)().await?);
    }
    kxed_bench::wait_until_epoch(job.start_ms).await;
    let window = Duration::from_millis(job.window_ms);
    for index in 0..job.windows {
        let (returned, tally) = drive(clients, Some(job.rate), window).await;
        clients = returned;
        let now = kxed_bench::process::usage()?;
        emit(
            "SOAK_WINDOW",
            json!({
                "window": index, "accepted": tally.accepted, "rejected": tally.rejected, "errors": tally.errors,
                "missed": tally.missed, "first_error": tally.first_error,
                "p99_us": tally.histogram.quantile(0.99).as_micros() as u64,
                "memory_bytes": now.memory_bytes, "fds": now.fds, "threads": now.threads,
            }),
        );
    }
    let loaded = kxed_bench::process::usage()?;
    drop(clients);
    drop(target.open);
    drop(target.extras);
    target.stop.await?;
    tokio::time::sleep(Duration::from_millis(job.settle_ms)).await;
    let drained = kxed_bench::process::usage()?;
    let snapshot = |usage: kxed_bench::process::Usage| json!({"memory_bytes": usage.memory_bytes, "fds": usage.fds, "threads": usage.threads});
    emit(
        "SOAK_END",
        json!({"idle": snapshot(idle), "loaded": snapshot(loaded), "drained": snapshot(drained)}),
    );
    Ok(())
}

fn emit(tag: &str, value: kxed::serde_json::Value) {
    let mut stdout = std::io::stdout().lock();
    let _ = writeln!(stdout, "{tag} {value}");
    let _ = stdout.flush();
}
