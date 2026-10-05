use super::{aggregate, job, median, quantile_us, trial, Settings};
use crate::targets::Surface;
use kxed::serde_json::json;
use kxed_bench::launch::Launcher;

/// 过载后 goodput 不得塌到容量的一半以下，撤负载后 1s 闭环吞吐须回到容量的 80%。
const OVERLOAD_GOODPUT_FLOOR: f64 = 0.5;
const RECOVERY_FLOOR: f64 = 0.8;

/// 容量是同一面多轮的中位数，过载也跑同样轮数取中位数：单轮 3s 窗口与容量轮次相隔数十秒，
/// 共享主机上这段时间的 CPU 余量变化就能让单轮 goodput 跌破一半。
pub(super) async fn overload(
    launcher: &Launcher,
    surface: &Surface,
    settings: &Settings,
    capacity: f64,
) -> Result<Vec<String>, String> {
    let job = job(
        surface,
        "kxed",
        surface.clients * 2,
        Some(capacity * 2.0),
        settings,
    );
    let mut failures = Vec::new();
    let (mut goodputs, mut recoveries) = (Vec::new(), Vec::new());
    for repetition in 1..=settings.repetitions {
        let samples = trial(launcher, 1, &job).await?;
        let aggregate = aggregate(&samples);
        let sample = &samples[0];
        let (recovered, recovery_errors) = sample.recovery.unwrap_or((0, 0));
        println!(
            "SURFACE_OVERLOAD {}",
            json!({
                "surface": surface.id, "repetition": repetition, "offered_ops_per_second": capacity * 2.0, "capacity_ops_per_second": capacity,
                "clients": job.clients, "goodput_ops_per_second": aggregate.ops_per_second, "rejected": aggregate.rejected,
                "errors": aggregate.errors, "missed": sample.missed, "first_error": aggregate.first_error,
                "p50_us": quantile_us(&aggregate.histogram, 0.5), "p99_us": quantile_us(&aggregate.histogram, 0.99),
                "p999_us": quantile_us(&aggregate.histogram, 0.999), "memory_before_bytes": sample.memory_before_bytes,
                "memory_after_bytes": sample.memory_after_bytes, "recovery_ops_per_second": recovered as f64,
                "recovery_errors": recovery_errors,
            })
        );
        if aggregate.errors > 0 || recovery_errors > 0 {
            failures.push(format!("{} overload rep={repetition}: {} errors, {recovery_errors} after recovery, first_error={:?}", surface.id, aggregate.errors, aggregate.first_error));
        }
        goodputs.push(aggregate.ops_per_second);
        recoveries.push(recovered as f64);
    }
    let (goodput, recovery) = (median(&mut goodputs), median(&mut recoveries));
    if goodput < capacity * OVERLOAD_GOODPUT_FLOOR {
        failures.push(format!("{} overload: median goodput {goodput:.0}/s fell below half of capacity {capacity:.0}/s", surface.id));
    }
    if recovery < capacity * RECOVERY_FLOOR {
        failures.push(format!("{} overload: median recovery {recovery:.0}/s stayed below 80% of capacity {capacity:.0}/s", surface.id));
    }
    Ok(failures)
}
