use crate::task::metrics::{StorageOperation, TaskMetrics};
use crate::task::storage::TaskStore;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::time::{Instant, MissedTickBehavior};
use tokio_util::sync::CancellationToken;

/// 两次采样之间存储时钟的走动与本机单调时钟相差超过它（再加两次往返）才算跳变。
const JUMP_TOLERANCE: Duration = Duration::from_secs(1);

#[derive(Clone, Copy)]
struct Sample {
    store_ms: i64,
    at: Instant,
    round_trip: Duration,
}

/// 租约与到期时刻均按存储时钟判定：时钟回拨会导致已到期租约重新生效，前跳会导致在租记录被提前接管；采样失败仅计入 `health` 错误。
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
        let Ok(Ok(store_ms)) = sampled else {
            metrics.record_storage_error(StorageOperation::Health);
            continue;
        };
        let sample = Sample {
            store_ms,
            at: Instant::now(),
            round_trip: sent.elapsed(),
        };
        metrics.set_clock_offset(store_ms.saturating_sub(wall_ms()));
        if let Some(previous) = previous {
            observe(&metrics, previous, sample);
        }
        previous = Some(sample);
    }
}

fn observe(metrics: &TaskMetrics, previous: Sample, current: Sample) {
    let elapsed = millis(current.at.saturating_duration_since(previous.at));
    let drift = current
        .store_ms
        .saturating_sub(previous.store_ms.saturating_add(elapsed));
    let tolerance = millis(JUMP_TOLERANCE + previous.round_trip + current.round_trip);
    if drift.abs() <= tolerance {
        return;
    }
    let forward = drift > 0;
    metrics.record_clock_jump(forward);
    tracing::warn!(
        drift_ms = drift,
        direction = if forward { "forward" } else { "backward" },
        "Task storage clock jumped against the local monotonic clock; leases and due times follow the storage clock"
    );
}

/// 写进记录的「立即」时刻：取应用时钟与系统时钟中较早的，`TestClock` 前移或回拨后立即可领的记录都不会被推迟。
pub(crate) fn due_now() -> SystemTime {
    kxed_core::clock::now().min(SystemTime::now())
}

/// 延后到期的基准：跟随应用时钟，`TestClock` 前移后按应用时间到期；没有测试偏移时与系统时钟相同。
pub(crate) fn due_after(delay: Duration) -> Option<SystemTime> {
    kxed_core::clock::now().checked_add(delay)
}

/// 计算应用时钟相对系统时钟的向上取整毫秒差（`TestClock` 前移为正，回拨或早于系统时钟冻结为负），使恰好按应用时间到期的记录不被亚毫秒截断推迟。
#[cfg(feature = "testing")]
pub(crate) fn app_skew_ms() -> i64 {
    let app = kxed_core::clock::now();
    let real = SystemTime::now();
    let micros = match app.duration_since(real) {
        Ok(ahead) => i128::try_from(ahead.as_micros()).unwrap_or(i128::MAX),
        Err(behind) => -i128::try_from(behind.duration().as_micros()).unwrap_or(i128::MAX),
    };
    i64::try_from(micros.div_euclid(1_000) + i128::from(micros.rem_euclid(1_000) != 0)).unwrap_or(0)
}

fn millis(duration: Duration) -> i64 {
    i64::try_from(duration.as_millis()).unwrap_or(i64::MAX)
}

fn wall_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, millis)
}
