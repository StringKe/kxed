use std::time::Duration;

/// 等待事件的守护上限，低于 nextest 单用例 60s 的上限；负载下只慢不败。
pub const EVENT_LIMIT: Duration = Duration::from_secs(55);
/// 存储端到期用公开 API 立即触发后，轮询可观测结果的上限；到期按存储时钟判断。
pub const STORAGE_SETTLE: Duration = Duration::from_secs(30);
/// 被测范围之外的租约取大常量，慢库上的提交延迟不会让它到期。
pub const UNTESTED_LEASE: Duration = Duration::from_secs(3600);
/// 被测范围之外的期限取大常量，慢库上的提交延迟不会触发它。
pub const UNTESTED_DEADLINE: Duration = Duration::from_secs(30);

/// 区分两个期限的上界取几何中点，两侧各留同样倍数的余量；相差不到 5 倍时上界区分不了，改断言因果。
#[track_caller]
pub fn geometric_midpoint(fast: Duration, slow: Duration) -> Duration {
    assert!(
        slow >= fast * 5,
        "an upper bound only separates deadlines at least 5x apart: {fast:?} vs {slow:?}"
    );
    Duration::from_secs_f64((fast.as_secs_f64() * slow.as_secs_f64()).sqrt())
}

#[cfg(test)]
mod tests {
    use super::geometric_midpoint;
    use std::time::Duration;

    #[test]
    fn the_midpoint_leaves_equal_ratios_on_both_sides() {
        let midpoint = geometric_midpoint(Duration::from_millis(250), Duration::from_secs(5));
        assert_eq!(midpoint.as_millis(), 1118);
        let closer = std::panic::catch_unwind(|| {
            geometric_midpoint(Duration::from_secs(1), Duration::from_secs(4))
        });
        assert!(closer.is_err());
    }
}
