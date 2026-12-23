//! 单次 poll 超过阈值说明 handler 在 async 上下文里做了阻塞 I/O 或长计算，会卡住同一 worker 上的其他连接。
//! 计数进 `kxed_handler_slow_polls_total{surface}`，日志带出 handler 的名字，同一个 handler 每 60s 至多一条。

use kxed_utils::log_gate::KeyedLogWindow;
use std::borrow::Cow;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::LazyLock;
use std::time::{Duration, Instant};

pub const SLOW_POLL_METRIC: &str = "kxed_handler_slow_polls_total";
pub const DEFAULT_SLOW_POLL_THRESHOLD: Duration = Duration::from_millis(100);
const WARN_WINDOW: Duration = Duration::from_secs(60);

static THRESHOLD_NANOS: AtomicU64 = AtomicU64::new(DEFAULT_SLOW_POLL_THRESHOLD.as_nanos() as u64);
static WARNINGS: LazyLock<KeyedLogWindow<HandlerSite>> =
    LazyLock::new(|| KeyedLogWindow::new(WARN_WINDOW));

/// 一段 handler 代码的归属：`surface` 是指标标签（`http`、`task`、`plugin` 等），`name` 是路由模板、任务名或 `plugin/task`，只进日志。
/// 名字必须来自有限集合，日志限频按它分桶；拿不到名字时直接传 surface。
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct HandlerSite {
    pub(super) surface: &'static str,
    name: Cow<'static, str>,
}

impl From<&'static str> for HandlerSite {
    fn from(surface: &'static str) -> Self {
        Self {
            surface,
            name: Cow::Borrowed(""),
        }
    }
}

impl<N: Into<Cow<'static, str>>> From<(&'static str, N)> for HandlerSite {
    fn from((surface, name): (&'static str, N)) -> Self {
        Self {
            surface,
            name: name.into(),
        }
    }
}

/// 进程级阈值，由 facade 按 `server.slow_poll_threshold` 在启动时写入；零表示关闭检测。
#[doc(hidden)]
pub fn set_slow_poll_threshold(threshold: Duration) {
    let nanos = u64::try_from(threshold.as_nanos()).unwrap_or(u64::MAX);
    THRESHOLD_NANOS.store(nanos, Ordering::Relaxed);
}

pub fn slow_poll_threshold() -> Duration {
    Duration::from_nanos(THRESHOLD_NANOS.load(Ordering::Relaxed))
}

/// 执行一次 poll 并在超过阈值时记录。
#[inline]
pub fn timed<R>(site: &HandlerSite, poll: impl FnOnce() -> R) -> R {
    let threshold = THRESHOLD_NANOS.load(Ordering::Relaxed);
    if threshold == 0 {
        return poll();
    }
    let started = Instant::now();
    let result = poll();
    let elapsed = started.elapsed();
    if elapsed.as_nanos() > u128::from(threshold) {
        record(site.clone(), elapsed, Duration::from_nanos(threshold));
    }
    result
}

/// 调用方自己读了 poll 前后的时刻并要复用结束时刻时用它，判定与 [`timed`] 相同。
#[inline]
pub fn observe(surface: &'static str, name: &str, elapsed: Duration) {
    let threshold = THRESHOLD_NANOS.load(Ordering::Relaxed);
    if threshold != 0 && elapsed.as_nanos() > u128::from(threshold) {
        let site = HandlerSite::from((surface, String::from(name)));
        record(site, elapsed, Duration::from_nanos(threshold));
    }
}

#[cold]
#[inline(never)]
fn record(site: HandlerSite, elapsed: Duration, threshold: Duration) {
    metrics::counter!(SLOW_POLL_METRIC, "surface" => site.surface).increment(1);
    if let Some(suppressed) = WARNINGS.admit(site.clone(), Instant::now()) {
        tracing::warn!(
            surface = site.surface,
            handler = (!site.name.is_empty()).then_some(&*site.name),
            elapsed_ms = elapsed.as_millis() as u64,
            threshold_ms = threshold.as_millis() as u64,
            suppressed,
            "handler poll exceeded the slow poll threshold; move blocking work to spawn_blocking"
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_zero_threshold_disables_detection_and_each_slow_handler_is_logged_once_per_window() {
        let first = HandlerSite::from(("test_surface", "first"));
        let second = HandlerSite::from(("test_surface", "second"));
        set_slow_poll_threshold(Duration::from_millis(1));
        assert_eq!(slow_poll_threshold(), Duration::from_millis(1));
        timed(&first, || std::thread::sleep(Duration::from_millis(3)));
        assert!(WARNINGS.admit(first.clone(), Instant::now()).is_none());
        assert_eq!(WARNINGS.admit(second, Instant::now()), Some(0));
        set_slow_poll_threshold(Duration::ZERO);
        assert_eq!(timed(&first, || 7), 7);
        set_slow_poll_threshold(DEFAULT_SLOW_POLL_THRESHOLD);
    }
}
