//! 活节点数高水位：分区只会让视图变小，高水位必须保持；优雅离开按次降一格。

use crate::fabric::sync::atomic::{AtomicU64, Ordering};

pub(in crate::fabric::handle) struct PeakLiveNodes {
    peak: AtomicU64,
}

impl PeakLiveNodes {
    pub(in crate::fabric::handle) fn new() -> Self {
        Self {
            peak: AtomicU64::new(1),
        }
    }

    /// 记录一次观测并返回此后高水位：并发观测之间取较大值，较小的一次不会盖掉较大的一次。
    pub(in crate::fabric::handle) fn observe(&self, nodes: u64) -> u64 {
        self.peak.fetch_max(nodes, Ordering::AcqRel).max(nodes)
    }

    /// 一次优雅离开降一格，不低于 1。
    pub(in crate::fabric::handle) fn lower(&self) -> u64 {
        let mut peak = self.peak.load(Ordering::Acquire);
        loop {
            let next = peak.saturating_sub(1).max(1);
            match self
                .peak
                .compare_exchange_weak(peak, next, Ordering::AcqRel, Ordering::Acquire)
            {
                Ok(_) => return next,
                Err(observed) => peak = observed,
            }
        }
    }

    pub(in crate::fabric::handle) fn reset(&self, nodes: u64) {
        self.peak.store(nodes, Ordering::Release);
    }

    #[cfg(all(test, kxed_loom))]
    pub(in crate::fabric::handle) fn load(&self) -> u64 {
        self.peak.load(Ordering::Acquire)
    }
}

#[cfg(all(test, kxed_loom))]
mod loom_model {
    use super::PeakLiveNodes;
    use loom::sync::Arc;
    use loom::thread;

    /// 两路观测并发：高水位取两次观测的较大值，不会丢掉更高的那次。
    #[test]
    fn concurrent_observations_keep_the_highest() {
        loom::model(|| {
            let peak = Arc::new(PeakLiveNodes::new());
            let low = {
                let peak = peak.clone();
                thread::spawn(move || peak.observe(2))
            };
            let high = {
                let peak = peak.clone();
                thread::spawn(move || peak.observe(7))
            };
            low.join().unwrap();
            high.join().unwrap();
            assert_eq!(peak.load(), 7);
        });
    }

    /// 观测与优雅离开并发：一次离开最多减去一格，不能把更大的观测值一起抹掉。
    /// 离开排在观测之前时降到 4、终值被观测抬到 6；排在之后时降到 5、终值 5。
    /// 离开若不真正减一，终值会停在 6 而 `lower` 仍报 4，这条配对断言随之失败。
    #[test]
    fn a_departure_lowers_at_most_one_step() {
        loom::model(|| {
            let peak = Arc::new(PeakLiveNodes::new());
            peak.observe(5);
            let observer = {
                let peak = peak.clone();
                thread::spawn(move || peak.observe(6))
            };
            let departing = {
                let peak = peak.clone();
                thread::spawn(move || peak.lower())
            };
            observer.join().unwrap();
            let lowered = departing.join().unwrap();
            let final_peak = peak.load();
            assert!(
                matches!((lowered, final_peak), (4, 6) | (5, 5)),
                "lowered={lowered} peak={final_peak}"
            );
        });
    }
}
