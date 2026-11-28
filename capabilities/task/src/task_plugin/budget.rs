use std::time::Duration;

/// 自建存储的关闭只拿总窗口的一小段：期限共享给其后所有 plugin 的 shutdown。
#[cfg(any(feature = "storage-sql", feature = "storage-redis"))]
pub(super) const STORE_CLOSE_FRACTION: f32 = 0.1;
#[cfg(any(feature = "storage-sql", feature = "storage-redis"))]
pub(super) const STORE_CLOSE_FLOOR: Duration = Duration::from_millis(250);
pub(super) const RESIDUAL_DRAIN_FRACTION: f32 = 0.25;
pub(super) const RESIDUAL_DRAIN_FLOOR: Duration = Duration::from_secs(1);

pub(super) fn drain_budget(remaining: Duration, residual: Duration, reserve: Duration) -> Duration {
    remaining.saturating_sub(residual.max(reserve))
}

pub(super) fn shutdown_budget(
    remaining: Duration,
    residual: Duration,
    reserve: Duration,
) -> Duration {
    remaining
        .saturating_sub(residual / 2)
        .max(reserve.min(remaining))
}
