use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;
use tokio::time::Instant;

/// 进程级放置租约：冻结的进程收不到撤销信号，但租约会在 `lease_ttl` 后自然
/// 过期，`admit()` 无条件拒绝——这是「恢复后到重新验证视图之间零服务」承诺
/// 的唯一来源。相对固定参考点存成 `AtomicU64`，校验是一次无锁原子读。
pub(super) struct PlacementLease {
    reference: Instant,
    deadline_nanos: AtomicU64,
}

impl PlacementLease {
    pub(super) fn new(now: Instant) -> Self {
        Self {
            reference: now,
            deadline_nanos: AtomicU64::new(0),
        }
    }

    pub(super) fn refresh(&self, now: Instant, ttl: Duration) {
        let elapsed = now.saturating_duration_since(self.reference).as_nanos();
        let deadline = elapsed
            .saturating_add(ttl.as_nanos())
            .min(u128::from(u64::MAX));
        self.deadline_nanos
            .store(deadline as u64, Ordering::Release);
    }

    pub(super) fn valid(&self, now: Instant) -> bool {
        let elapsed = now.saturating_duration_since(self.reference).as_nanos();
        elapsed < u128::from(self.deadline_nanos.load(Ordering::Acquire))
    }

    pub(super) fn deadline(&self) -> Instant {
        self.reference + Duration::from_nanos(self.deadline_nanos.load(Ordering::Acquire))
    }

    #[cfg(test)]
    pub(super) fn expire(&self) {
        self.deadline_nanos.store(0, Ordering::Release);
    }
}
