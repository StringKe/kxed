use kxed_bench::baseline::Metric;
use std::time::{Duration, Instant};
use tokio::sync::{mpsc, oneshot};

const SAMPLE_TIME: Duration = Duration::from_millis(400);
const WARMUP_ROUND_TRIPS: u64 = 2_048;

pub(super) struct HostBaseline {
    pub round_trips_per_second: f64,
}

/// B2 依赖跨任务唤醒，B0 提供相同串行往返形状的宿主参照。
/// F1d 还包含 SQL 提交，不能用这个参照解释全部耗时。
pub(super) async fn measure() -> HostBaseline {
    let (tx, mut rx) = mpsc::channel::<oneshot::Sender<()>>(64);
    let echo = tokio::spawn(async move {
        while let Some(reply) = rx.recv().await {
            let _ = reply.send(());
        }
    });
    let mut rate = f64::NAN;
    if round_trips(&tx, WARMUP_ROUND_TRIPS, None).await == WARMUP_ROUND_TRIPS {
        let started = Instant::now();
        let completed = round_trips(&tx, u64::MAX, Some(started)).await;
        rate = completed as f64 / started.elapsed().as_secs_f64();
    }
    drop(tx);
    let _ = echo.await;
    HostBaseline {
        round_trips_per_second: rate,
    }
}

async fn round_trips(
    tx: &mpsc::Sender<oneshot::Sender<()>>,
    limit: u64,
    deadline_from: Option<Instant>,
) -> u64 {
    let mut completed = 0u64;
    while completed < limit {
        if deadline_from.is_some_and(|started| started.elapsed() >= SAMPLE_TIME) {
            break;
        }
        let (reply, wait) = oneshot::channel();
        if tx.send(reply).await.is_err() || wait.await.is_err() {
            break;
        }
        completed += 1;
    }
    completed
}

/// 宿主参照随机器负载波动，只记录不判定。
pub(super) fn metric(baseline: &HostBaseline) -> Metric {
    Metric::info(
        "B0 round_trips",
        "round_trips/s",
        baseline.round_trips_per_second,
    )
}

pub(super) fn print(baseline: &HostBaseline) {
    println!(
        "B0 host_round_trip={:.3e}/s latency={:.1}us INFO-only bare-tokio-baseline",
        baseline.round_trips_per_second,
        1e6 / baseline.round_trips_per_second,
    );
}

#[cfg(test)]
mod tests {
    use super::measure;

    /// 非有限值无法作为其他往返测试的宿主参照。
    #[test]
    fn baseline_reports_a_finite_positive_round_trip_rate() {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .expect("baseline runtime");
        let baseline = runtime.block_on(measure());
        assert!(
            baseline.round_trips_per_second.is_finite() && baseline.round_trips_per_second > 0.0,
            "host baseline reported {}/s",
            baseline.round_trips_per_second
        );
    }
}
