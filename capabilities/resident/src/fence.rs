//! fence token 的发放规则。fence 是业务对外部存储做
//! `UPDATE ... WHERE fence <= $fence` 的唯一防脑裂依据，跨节点单调性本身就是
//! 合同，所以发放逻辑独立成 module 而不是散在 `route()` 里。

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

/// 高 32 位放激活时刻的 unix 秒，低 32 位放同一秒内的自增序列。
const SECOND_SHIFT: u32 = 32;

/// 前任 fence 的秒基数允许领先本机墙钟的上界。高水位只增不减，吸收一个无上界的
/// 远端值（如 u64::MAX）会让此后每次发放都饱和成同一个值，并经握手扩散到全集群。
const MAX_FENCE_LEAD_SECS: u64 = 24 * 60 * 60;

/// 一个进程的 fence 高水位。基数取**激活时刻**而不是进程启动时刻：接管方的
/// 激活必然晚于前任的激活，而它的启动时刻可能反而更早，用启动时刻会让「启动
/// 更早的节点接管」直接产生比前任更小的 fence。
pub(crate) struct FenceSource {
    high_water: AtomicU64,
    /// 墙钟落在已知 fence 秒基数之后的累计次数与最大偏斜秒数。fence 的跨节点
    /// 单调性依赖「集群时钟偏斜小于一个 takeover window」这条外部前提，代码无
    /// 法修正它，但偏斜必须可观测：它一旦发生，业务的乐观锁会持续拒绝新 owner。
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

    /// 发放下一个 fence，严格大于本进程此前发放过的任何 fence，也严格大于
    /// 经 [`Self::observe`] 学到的前任高水位；墙钟回拨只会让低位继续递增，
    /// 不会让 fence 变小。
    pub(crate) fn next(&self) -> u64 {
        let base = unix_secs() << SECOND_SHIFT;
        let mut observed = self.high_water.load(Ordering::Acquire);
        loop {
            let candidate = base.max(observed.saturating_add(1));
            match self.high_water.compare_exchange_weak(
                observed,
                candidate,
                Ordering::AcqRel,
                Ordering::Acquire,
            ) {
                Ok(_) => {
                    self.record_skew(candidate);
                    return candidate;
                }
                Err(current) => observed = current,
            }
        }
    }

    /// 前任 release 应答里的 fence 高水位，是同一秒内接管仍单调的唯一保证。
    /// 秒基数领先本机墙钟超过 [`MAX_FENCE_LEAD_SECS`] 的值不吸收并返回 `false`，
    /// 调用方据此判握手未清除。
    pub(crate) fn observe(&self, fence: u64) -> bool {
        self.record_skew(fence);
        let lead = (fence >> SECOND_SHIFT).saturating_sub(unix_secs());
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

    /// 判据只用本机拿得到的两个量：一个已知 fence 的秒基数与本机当前墙钟。
    /// 判定逻辑一律不变——接管仍按 takeover window 放行，这里只上报。
    fn record_skew(&self, fence: u64) {
        let behind = (fence >> SECOND_SHIFT).saturating_sub(unix_secs());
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

    /// 回给接管方的高水位：本进程已经发放过的最大 fence。高水位只增不减，墙钟前跳期间
    /// 发放的值在时钟修复后仍领先，越过 [`MAX_FENCE_LEAD_SECS`] 时对端一律拒收，只能重启本进程。
    pub(crate) fn high_water(&self) -> u64 {
        let high = self.high_water.load(Ordering::Acquire);
        let lead = (high >> SECOND_SHIFT).saturating_sub(unix_secs());
        if lead > MAX_FENCE_LEAD_SECS && !self.runaway_reported.swap(true, Ordering::Relaxed) {
            tracing::error!(
                lead_secs = lead,
                "this process issued resident fences more than 24h ahead of its wall clock; peers reject its release replies and every handshake-based activation in the cluster returns Unavailable until this process restarts or real time catches up"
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn successive_fences_are_strictly_increasing_within_one_second() {
        let source = FenceSource::new();
        let mut previous = source.next();
        assert_ne!(previous >> SECOND_SHIFT, 0, "高位必须是激活时刻的 unix 秒");
        for _ in 0..1_000 {
            let next = source.next();
            assert!(next > previous);
            previous = next;
        }
        assert_eq!(source.high_water(), previous);
    }

    #[test]
    fn a_larger_predecessor_fence_still_yields_a_larger_local_fence() {
        let source = FenceSource::new();
        let issued = source.next();
        // 前任启动更早、或在同一秒里已经发放过很多次：它的 fence 比本机刚发
        // 放的还大，接管方仍然必须产出更大的值。
        let predecessor = issued + 4_000_000_000;
        source.observe(predecessor);
        let taken_over = source.next();
        assert!(taken_over > predecessor);
        assert!(taken_over > issued);
    }

    /// 时钟偏斜无法在代码里修正（fence 合同把「偏斜小于一个 takeover window」
    /// 列为外部前提），但本机墙钟落后于一个已知 fence 时必须留下证据。
    #[test]
    fn a_predecessor_fence_from_the_future_is_reported_as_clock_skew() {
        let source = FenceSource::new();
        source.next();
        assert_eq!(source.skew(), FenceSkew::default());

        let ahead = (unix_secs() + 3_600) << SECOND_SHIFT;
        source.observe(ahead);
        let skew = source.skew();
        assert_eq!(skew.total, 1);
        assert!(skew.max_secs >= 3_599, "{skew:?}");

        // 吸收之后本机发放的 fence 仍带着对方的秒基数，偏斜继续被计入。
        assert!(source.next() > ahead);
        assert_eq!(source.skew().total, 2);
    }

    #[test]
    fn a_predecessor_fence_beyond_the_lead_bound_is_not_absorbed() {
        let source = FenceSource::new();
        let issued = source.next();
        assert!(!source.observe(u64::MAX));
        assert!(!source.observe((unix_secs() + MAX_FENCE_LEAD_SECS + 60) << SECOND_SHIFT));
        assert_eq!(source.high_water(), issued);
        assert_eq!(source.skew().total, 2, "拒收的值仍按时钟偏斜计数");
        let next = source.next();
        assert!(next > issued);
        assert!(source.next() > next);
    }

    /// 墙钟前跳期间发放的高水位在时钟修复后不回落：对端每次握手都拒收它。
    #[test]
    fn a_runaway_high_water_keeps_being_rejected_after_the_clock_is_fixed() {
        let runaway = FenceSource::new();
        runaway.high_water.store(
            (unix_secs() + MAX_FENCE_LEAD_SECS + 3_600) << SECOND_SHIFT,
            Ordering::Release,
        );
        runaway.next();
        let peer = FenceSource::new();
        let issued = peer.next();
        for _ in 0..3 {
            assert!(!peer.observe(runaway.high_water()));
        }
        assert_eq!(peer.high_water(), issued);
    }

    #[test]
    fn a_predecessor_fence_from_the_past_is_not_skew() {
        let source = FenceSource::new();
        let issued = source.next();
        source.observe(issued.saturating_sub(1 << SECOND_SHIFT));
        assert_eq!(source.skew(), FenceSkew::default());
    }

    #[test]
    fn observing_a_smaller_predecessor_fence_never_moves_the_high_water_back() {
        let source = FenceSource::new();
        let issued = source.next();
        source.observe(0);
        source.observe(issued - 1);
        assert_eq!(source.high_water(), issued);
        assert!(source.next() > issued);
    }
}
