use std::time::Duration;

/// 自建存储的关闭只拿总窗口的一小段：期限共享给其后所有 plugin 的 shutdown。
#[cfg(any(feature = "task-sql", feature = "task-redis"))]
pub(super) const STORE_CLOSE_FRACTION: f32 = 0.1;
#[cfg(any(feature = "task-sql", feature = "task-redis"))]
pub(super) const STORE_CLOSE_FLOOR: Duration = Duration::from_millis(250);
pub(super) const RESIDUAL_DRAIN_FRACTION: f32 = 0.25;
pub(super) const RESIDUAL_DRAIN_FLOOR: Duration = Duration::from_secs(1);
/// 默认单次优雅排空最多等待 3 秒；未能在此窗口内完成的长任务转入 shutdown_for 取消并归还持久租约。
pub(super) const DEFAULT_TASK_DRAIN_CAP: Duration = Duration::from_secs(3);

pub(super) fn drain_budget(
    remaining: Duration,
    residual: Duration,
    reserve: Duration,
    drain_cap: Duration,
) -> Duration {
    remaining
        .saturating_sub(residual.max(reserve))
        .min(drain_cap)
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
