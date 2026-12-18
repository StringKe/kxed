//! 64 位抢占围栏令牌（fence）生成与跨节点高水位同步。

use crate::resident::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

/// 高 32 位存放激活时刻的 unix 秒，低 32 位存放同一秒内的单调递增序号。
pub(super) const SECOND_SHIFT: u32 = 32;

/// 前任 fence 秒基数允许领先本机墙钟的上限（24 小时），防止异常极大值经握手污染全集群高水位。
pub(super) const MAX_FENCE_LEAD_SECS: u64 = 24 * 60 * 60;

/// 进程级围栏令牌发放源：以每次激活时刻的墙钟秒与已观测高水位取较大值推进，确保跨节点接管与本地重激活均严格递增。
pub(crate) struct FenceSource {
    high_water: AtomicU64,
    /// 本机墙钟落后于已知 fence 秒基数的累计次数与最大秒级偏斜，用于监控集群时钟偏斜前提。
    skew_total: AtomicU64,
    skew_max_secs: AtomicU64,
    runaway_reported: AtomicBool,
}

/// fence 与墙钟的偏斜快照，单位秒。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct FenceSkew {
    pub(crate) total: u64,
    pub(crate) max_secs: u64,
}

impl FenceSource {
    pub(crate) fn new() -> Self {
        Self {
            high_water: AtomicU64::new(0),
            skew_total: AtomicU64::new(0),
            skew_max_secs: AtomicU64::new(0),
            runaway_reported: AtomicBool::new(false),
        }
    }

    /// 发放下一个 fence，严格大于本进程已发放的任何值与经 [`Self::observe`] 吸收的前任高水位；墙钟回拨仅令秒内低位继续递增，不会使 fence 变小。
    /// 时间无法编码或高水位已耗尽时返回 `None`，不再发放令牌。
    pub(crate) fn next(&self) -> Option<u64> {
        self.next_at(unix_secs())
    }

    pub(super) fn next_at(&self, now: u64) -> Option<u64> {
        let base = now.checked_mul(1 << SECOND_SHIFT)?;
        let mut observed = self.high_water.load(Ordering::Acquire);
        loop {
            let candidate = base.max(observed.checked_add(1)?);
            match self.high_water.compare_exchange_weak(
                observed,
                candidate,
                Ordering::AcqRel,
                Ordering::Acquire,
            ) {
                Ok(_) => {
                    self.record_skew(candidate, now);
                    return Some(candidate);
                }
                Err(current) => observed = current,
            }
        }
    }

    /// 吸收前任释放应答携带的 fence 高水位以维持同秒内接管单调性；秒基数领先本机墙钟超过 [`MAX_FENCE_LEAD_SECS`] 时拒收并返回 `false`。
    pub(crate) fn observe(&self, fence: u64) -> bool {
        self.observe_at(fence, unix_secs())
    }

    pub(super) fn observe_at(&self, fence: u64, now: u64) -> bool {
        self.record_skew(fence, now);
        // 校验后继值 `fence + 1` 不溢出且仍在领先上限内，避免接受边界值后本机下次发放立即自触发 runaway。
        if now > u64::from(u32::MAX) {
            return false;
        }
        let Some(next) = fence.checked_add(1) else {
            tracing::warn!("rejected a predecessor resident fence at u64::MAX");
            return false;
        };
        let lead = (next >> SECOND_SHIFT).saturating_sub(now);
        if lead > MAX_FENCE_LEAD_SECS {
            tracing::warn!(
                lead_secs = lead,
                "rejected a predecessor resident fence far ahead of the local wall clock"
            );
            return false;
        }
        self.high_water.fetch_max(fence, Ordering::AcqRel);
        true
    }

    pub(crate) fn skew(&self) -> FenceSkew {
        FenceSkew {
            total: self.skew_total.load(Ordering::Relaxed),
            max_secs: self.skew_max_secs.load(Ordering::Relaxed),
        }
    }

    /// 比较已知 fence 秒基数与本机墙钟，记录落后次数与最大秒级偏斜而不改变接管放行逻辑。
    fn record_skew(&self, fence: u64, now: u64) {
        let behind = (fence >> SECOND_SHIFT).saturating_sub(now);
        if behind == 0 {
            return;
        }
        self.skew_total.fetch_add(1, Ordering::Relaxed);
        if behind > self.skew_max_secs.fetch_max(behind, Ordering::AcqRel) {
            tracing::warn!(
                behind_secs = behind,
                "local wall clock trails a known resident fence; fence monotonicity now depends on the observed high water alone"
            );
        }
    }

    /// 回给接管方的高水位只增不减；领先墙钟越过 [`MAX_FENCE_LEAD_SECS`] 时对端拒收。
    /// 重启只清除内存，不能降低外部存储中已写入的 fence，也不能保证后继 fence 更大。
    /// 安全恢复需要可信时间追上已发放值，或协调持久化 fencing 恢复，不能重置高水位。
    pub(crate) fn high_water(&self) -> u64 {
        let high = self.high_water.load(Ordering::Acquire);
        let lead = (high >> SECOND_SHIFT).saturating_sub(unix_secs());
        if lead > MAX_FENCE_LEAD_SECS && !self.runaway_reported.swap(true, Ordering::Relaxed) {
            tracing::error!(
                lead_secs = lead,
                high_water = high,
                "resident fence high water is more than 24h ahead of the local wall clock; peers reject release replies and affected handshakes remain unavailable; restarting or resetting the in-memory high water is not a safe recovery for fences already persisted externally; keep the high water and restore trusted time beyond issued fences or coordinate durable fencing recovery"
            );
        }
        high
    }
}

fn unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

#[cfg(all(test, kxed_loom))]
mod loom_model {
    use super::{FenceSource, SECOND_SHIFT};
    use loom::sync::Arc;
    use loom::thread;

    const NOW: u64 = 1_700_000_000;

    /// 并发发放与吸收前任高水位：发放值互不相同，各自都大于被吸收的高水位。
    #[test]
    fn concurrent_issues_are_unique_and_exceed_the_observed_high_water() {
        loom::model(|| {
            let source = Arc::new(FenceSource::new());
            let issuer = |source: Arc<FenceSource>| {
                thread::spawn(move || [source.next_at(NOW), source.next_at(NOW)])
            };
            let first = issuer(source.clone());
            let second = issuer(source.clone());
            let absorbed = NOW << SECOND_SHIFT;
            let observer = {
                let source = source.clone();
                thread::spawn(move || {
                    assert!(source.observe_at(absorbed, NOW));
                    source.next_at(NOW)
                })
            };
            let first = first.join().unwrap();
            let second = second.join().unwrap();
            let after_observe = observer.join().unwrap();
            let mut issued: Vec<u64> = first.into_iter().chain(second).collect();
            issued.push(after_observe);
            let mut sorted = issued.clone();
            sorted.sort_unstable();
            sorted
                .windows(2)
                .for_each(|pair| assert!(pair[0] < pair[1], "{issued:?}"));
            assert!(
                after_observe > absorbed,
                "{after_observe} 必须大于被吸收的高水位"
            );
            assert!(issued.iter().all(|fence| fence >> SECOND_SHIFT >= NOW));
            assert!(source.high_water() >= absorbed);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn successive_fences_are_strictly_increasing_within_one_second() {
        let source = FenceSource::new();
        let mut previous = source.next().unwrap();
        assert_ne!(previous >> SECOND_SHIFT, 0, "高位必须是激活时刻的 unix 秒");
        for _ in 0..1_000 {
            let next = source.next().unwrap();
            assert!(next > previous);
            previous = next;
        }
        assert_eq!(source.high_water(), previous);
    }

    #[test]
    fn a_larger_predecessor_fence_still_yields_a_larger_local_fence() {
        let source = FenceSource::new();
        let issued = source.next().unwrap();
        // 前任启动更早或在同一秒内高频发放时其 fence 大于本机当前值，接管方仍须产出更大的值。
        let predecessor = issued + 4_000_000_000;
        source.observe(predecessor);
        let taken_over = source.next().unwrap();
        assert!(taken_over > predecessor);
        assert!(taken_over > issued);
    }

    /// 时钟偏斜属于外部运行前提（要求偏斜小于一个接管窗口），本机墙钟落后于已知 fence 时必须记录偏斜指标与告警。
    #[test]
    fn a_predecessor_fence_from_the_future_is_reported_as_clock_skew() {
        let source = FenceSource::new();
        source.next().unwrap();
        assert_eq!(source.skew(), FenceSkew::default());

        let ahead = (unix_secs() + 3_600) << SECOND_SHIFT;
        source.observe(ahead);
        let skew = source.skew();
        assert_eq!(skew.total, 1);
        assert!(skew.max_secs >= 3_599, "{skew:?}");

        // 吸收之后本机发放的 fence 仍带着对方的秒基数，偏斜继续被计入。
        assert!(source.next().unwrap() > ahead);
        assert_eq!(source.skew().total, 2);
    }

    #[test]
    fn a_predecessor_fence_beyond_the_lead_bound_is_not_absorbed() {
        let source = FenceSource::new();
        let issued = source.next().unwrap();
        assert!(!source.observe(u64::MAX));
        assert!(!source.observe((unix_secs() + MAX_FENCE_LEAD_SECS + 60) << SECOND_SHIFT));
        assert_eq!(source.high_water(), issued);
        assert_eq!(source.skew().total, 2, "拒收的值仍按时钟偏斜计数");
        let next = source.next().unwrap();
        assert!(next > issued);
        assert!(source.next().unwrap() > next);
    }

    /// 墙钟前跳期间发放的高水位在时钟修复后不回落：对端每次握手都拒收它。
    #[test]
    fn a_runaway_high_water_keeps_being_rejected_after_the_clock_is_fixed() {
        let runaway = FenceSource::new();
        runaway.high_water.store(
            (unix_secs() + MAX_FENCE_LEAD_SECS + 3_600) << SECOND_SHIFT,
            Ordering::Release,
        );
        let persisted = runaway.next().unwrap();
        let peer = FenceSource::new();
        let issued = peer.next().unwrap();
        for _ in 0..3 {
            assert!(!peer.observe(runaway.high_water()));
            assert_eq!(
                runaway.high_water(),
                persisted,
                "拒收不能降低已发放的高水位"
            );
        }
        assert!(runaway.runaway_reported.load(Ordering::Relaxed));
        assert_eq!(peer.high_water(), issued);
        assert!(runaway.next().unwrap() > persisted);
    }

    #[test]
    fn restarting_cannot_recover_a_fence_already_persisted_externally() {
        let runaway = FenceSource::new();
        runaway.high_water.store(
            (unix_secs() + MAX_FENCE_LEAD_SECS + 3_600) << SECOND_SHIFT,
            Ordering::Release,
        );
        let persisted = runaway.next().unwrap();

        let restarted = FenceSource::new();
        assert_eq!(restarted.high_water(), 0);
        let replacement = restarted.next().unwrap();
        assert!(
            replacement < persisted,
            "重启只清除内存，不恢复外部 fence 单调性"
        );
        assert!(!restarted.observe(persisted), "重启后仍拒收外部已知高水位");
        assert_eq!(restarted.high_water(), replacement);
        assert!(
            restarted.next().unwrap() < persisted,
            "外部存储的 fence <= 新 fence 条件仍不满足"
        );
    }

    #[test]
    fn a_predecessor_fence_from_the_past_is_not_skew() {
        let source = FenceSource::new();
        let issued = source.next().unwrap();
        source.observe(issued.saturating_sub(1 << SECOND_SHIFT));
        assert_eq!(source.skew(), FenceSkew::default());
    }

    #[test]
    fn observing_a_smaller_predecessor_fence_never_moves_the_high_water_back() {
        let source = FenceSource::new();
        let issued = source.next().unwrap();
        source.observe(0);
        source.observe(issued - 1);
        assert_eq!(source.high_water(), issued);
        assert!(source.next().unwrap() > issued);
    }

    /// INV-03a 回归保护：恰好处于 MAX_FENCE_LEAD_SECS 边界且低 32 位全 1 的前任 fence 被拒收，防止本机下次发放自触发 runaway。
    #[test]
    fn boundary_observe_with_carry_into_next_second_is_rejected() {
        let now: u64 = 1_796_000_000;
        let boundary_fence = ((now + MAX_FENCE_LEAD_SECS) << SECOND_SHIFT) | 0xFFFF_FFFF;
        let source = FenceSource::new();
        assert!(!source.observe_at(boundary_fence, now));

        let safe_boundary = boundary_fence - 1;
        assert!(source.observe_at(safe_boundary, now));
        let next = source.next_at(now).unwrap();
        assert_eq!(next, boundary_fence);
        assert!(next > safe_boundary);
    }

    /// INV-03b 回归保护：observe_at 拒绝 u64::MAX，防止高水位饱和破坏严格递增不变量。
    #[test]
    fn u64_max_observe_is_rejected_preserving_strict_monotonicity() {
        let now = u64::from(u32::MAX);
        let source = FenceSource::new();
        assert!(!source.observe_at(u64::MAX, now));
        let first = source.next_at(now).unwrap();
        let second = source.next_at(now).unwrap();
        assert!(second > first);
    }
}
