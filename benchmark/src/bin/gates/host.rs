use std::time::{Duration, Instant};
use tokio::sync::{mpsc, oneshot};

const SAMPLE_TIME: Duration = Duration::from_millis(400);
const WARMUP_ROUND_TRIPS: u64 = 2_048;

pub(super) struct HostBaseline {
    pub round_trips_per_second: f64,
}

/// B2 与 F1 都是单条在途的跨任务往返，上界由宿主唤醒一个已 park 的 tokio
/// worker 的速度决定；B1/B3 只 try_send 不 await，宿主降级时反而会升高，
/// 不能用来判断机器是否健康。B0 用不含任何 kxed 代码的同形状往返给出该上界。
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

    /// 基线只有真的跑完往返才有归因价值：报成 NaN 会让降级的宿主看起来
    /// 与健康宿主一样，而宿主降级正是 F1 与 B2 一起掉一个数量级的成因。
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
