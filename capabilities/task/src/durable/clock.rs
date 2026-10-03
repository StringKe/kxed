use crate::metrics::{StorageOperation, TaskMetrics};
use crate::storage::TaskStore;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::time::{Instant, MissedTickBehavior};
use tokio_util::sync::CancellationToken;

/// 两次采样之间存储时钟的走动与本机单调时钟相差超过它（再加两次往返）才算跳变。
const JUMP_TOLERANCE: Duration = Duration::from_secs(1);

#[derive(Clone, Copy)]
struct Sample {
    store_millis: i64,
    at: Instant,
    round_trip: Duration,
}

/// 租约与到期都按存储时钟判断：它被回拨会让旧租约复活，前跳会让在租的记录提前被接管。
/// 采样失败只计 `health` 存储错误，不影响领取。
pub(super) async fn watch(
    store: Arc<dyn TaskStore>,
    metrics: Arc<TaskMetrics>,
    period: Duration,
    deadline: Duration,
    stop: CancellationToken,
) {
    let mut ticks = tokio::time::interval(period.max(Duration::from_millis(1)));
    ticks.set_missed_tick_behavior(MissedTickBehavior::Delay);
    let mut previous: Option<Sample> = None;
    loop {
        tokio::select! {
            biased;
            () = stop.cancelled() => return,
            _ = ticks.tick() => {}
        }
        let sent = Instant::now();
        let sampled = tokio::time::timeout(deadline, store.clock()).await;
        let Ok(Ok(store_millis)) = sampled else {
            metrics.record_storage_error(StorageOperation::Health);
            continue;
        };
        let sample = Sample {
            store_millis,
            at: Instant::now(),
            round_trip: sent.elapsed(),
        };
        metrics.set_clock_offset(store_millis.saturating_sub(wall_millis()));
        if let Some(previous) = previous {
            observe(&metrics, previous, sample);
        }
        previous = Some(sample);
    }
}

fn observe(metrics: &TaskMetrics, previous: Sample, current: Sample) {
    let elapsed = millis(current.at.saturating_duration_since(previous.at));
    let drift = current
        .store_millis
        .saturating_sub(previous.store_millis.saturating_add(elapsed));
    let tolerance = millis(JUMP_TOLERANCE + previous.round_trip + current.round_trip);
    if drift.abs() <= tolerance {
        return;
    }
    let forward = drift > 0;
    metrics.record_clock_jump(forward);
    tracing::warn!(
        drift_millis = drift,
        direction = if forward { "forward" } else { "backward" },
        "Task storage clock jumped against the local monotonic clock; leases and due times follow the storage clock"
    );
}

fn millis(duration: Duration) -> i64 {
    i64::try_from(duration.as_millis()).unwrap_or(i64::MAX)
}

fn wall_millis() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, millis)
}
