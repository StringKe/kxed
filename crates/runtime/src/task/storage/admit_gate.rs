use crate::task::sync::atomic::{AtomicU8, Ordering};
use crate::task::sync::Arc as SyncArc;

const QUEUED: u8 = 0;
const STARTED: u8 = 1;
const CANCELLED: u8 = 2;

/// 接纳写入的出队三态：drain 抢占开始与调用方取消只有一个能成功。
pub(crate) struct AdmitGate(AtomicU8);

impl AdmitGate {
    pub(crate) fn new() -> SyncArc<Self> {
        SyncArc::new(Self(AtomicU8::new(QUEUED)))
    }

    /// drain 侧拿到事务后决定是否执行；已被调用方取消的写入返回 false。
    pub(crate) fn begin(&self) -> bool {
        self.0
            .compare_exchange(QUEUED, STARTED, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
    }

    /// 等待期间被丢弃或到期时标记取消；已开始的写入返回 false。
    pub(crate) fn cancel(&self) -> bool {
        self.0
            .compare_exchange(QUEUED, CANCELLED, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
    }
}

#[cfg(all(test, kxed_loom))]
mod loom_model {
    use super::AdmitGate;
    use loom::thread;

    /// 开始与取消并发时只有一个成功：开始的写入不会按「未写入」返回，取消的写入不执行。
    #[test]
    fn begin_and_cancel_cannot_both_win() {
        loom::model(|| {
            let gate = AdmitGate::new();
            let begin = {
                let gate = gate.clone();
                thread::spawn(move || gate.begin())
            };
            let cancel = {
                let gate = gate.clone();
                thread::spawn(move || gate.cancel())
            };
            assert!(begin.join().unwrap() ^ cancel.join().unwrap());
        });
    }
}

#[cfg(test)]
mod tests {
    use super::AdmitGate;

    /// 已取消的写入不会再被 drain 执行，也不会被重复取消。
    #[test]
    fn a_cancelled_write_is_never_started() {
        let gate = AdmitGate::new();
        assert!(gate.cancel());
        assert!(!gate.begin());
        assert!(!gate.cancel());
    }
}
