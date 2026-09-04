//! fence token 的发放规则。fence 是业务对外部存储做
//! `UPDATE ... WHERE fence < $new` 的唯一防脑裂依据，跨节点单调性本身就是
//! 合同，所以发放逻辑独立成 module 而不是散在 `route()` 里。

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

/// 高 32 位放激活时刻的 unix 秒，低 32 位放同一秒内的自增序列。
const SECOND_SHIFT: u32 = 32;

/// 一个进程的 fence 高水位。基数取**激活时刻**而不是进程启动时刻：接管方的
/// 激活必然晚于前任的激活，而它的启动时刻可能反而更早，用启动时刻会让「启动
/// 更早的节点接管」直接产生比前任更小的 fence。
pub(crate) struct FenceSource {
    high_water: AtomicU64,
}

impl FenceSource {
    pub(crate) fn new() -> Self {
        Self {
            high_water: AtomicU64::new(0),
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
                Ok(_) => return candidate,
                Err(current) => observed = current,
            }
        }
    }

    /// 接管握手从前任 `KIND_RESIDENT_RELEASE` 应答里拿到的 fence 高水位。
    /// 这是「同一秒内接管」仍然单调的唯一保证：两个进程的秒基数相同，只能靠
    /// 前任把自己的低位序列告诉接管方。
    pub(crate) fn observe(&self, fence: u64) {
        self.high_water.fetch_max(fence, Ordering::AcqRel);
    }

    /// 回给接管方的高水位：本进程已经发放过的最大 fence。
    pub(crate) fn high_water(&self) -> u64 {
        self.high_water.load(Ordering::Acquire)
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
