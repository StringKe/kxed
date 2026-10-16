use std::sync::atomic::AtomicUsize;
use std::sync::Arc;
use tokio::sync::{Notify, OwnedSemaphorePermit};

/// 远端执行在接收侧持有的额度：与本机 admission 同源，随 handler 的
/// 真实寿命释放，而不是随 ask future 释放。`_in_flight` 让入站远端执行进入
/// `drain_for` 的记账，否则 drain 会在 handler 仍在跑时立刻返回 Ok。
pub(crate) struct RemoteAdmission {
    pub _payload: crate::capacity::CapacityLease,
    pub _result: crate::capacity::CapacityLease,
    pub _running: OwnedSemaphorePermit,
    pub _queue: super::queue_slots::QueueSlot,
    pub _in_flight: InflightGuard,
}

/// `Entry` 之外的 inflight 记账：远端执行不创建 `Entry`，靠这个 guard
/// 与 `Entry::new` / `Drop` 用同一个计数器和 idle 通知。
pub(crate) struct InflightGuard {
    inflight: Arc<AtomicUsize>,
    idle: Arc<Notify>,
}

impl InflightGuard {
    pub fn new(inflight: Arc<AtomicUsize>, idle: Arc<Notify>) -> Self {
        inflight.fetch_add(1, std::sync::atomic::Ordering::AcqRel);
        Self { inflight, idle }
    }
}

impl Drop for InflightGuard {
    fn drop(&mut self) {
        self.inflight
            .fetch_sub(1, std::sync::atomic::Ordering::AcqRel);
        self.idle.notify_waiters();
    }
}
