use std::sync::atomic::{AtomicU64, Ordering};

/// 全进程在途请求体预算，单位 `HTTP_BODY_BUDGET_UNIT`。取用只有 try 语义、从不排队，
/// 用一个原子计数而不是 Semaphore：归还不经等待队列锁，独占缓存行避免与相邻字段伪共享。
#[repr(align(128))]
pub(crate) struct BodyBudget {
    used: AtomicU64,
    capacity: u64,
}

impl BodyBudget {
    pub(crate) fn new(capacity: u64) -> Self {
        Self {
            used: AtomicU64::new(0),
            capacity,
        }
    }

    /// 余量足够时一次记入 `units`；不足时不改动计数，不会因并发的瞬时超额误拒别的请求。
    pub(crate) fn try_reserve(&self, units: u64) -> bool {
        self.used
            .fetch_update(Ordering::AcqRel, Ordering::Acquire, |used| {
                used.checked_add(units)
                    .filter(|&total| total <= self.capacity)
            })
            .is_ok()
    }

    pub(crate) fn release(&self, units: u64) {
        let previous = self.used.fetch_sub(units, Ordering::AcqRel);
        debug_assert!(previous >= units, "released more body budget than reserved");
    }

    #[cfg(test)]
    pub(crate) fn in_use(&self) -> u64 {
        self.used.load(Ordering::Acquire)
    }
}

#[cfg(test)]
mod tests {
    use super::BodyBudget;
    use std::sync::Arc;

    #[test]
    fn a_refused_reservation_leaves_the_budget_untouched() {
        let budget = BodyBudget::new(4);
        assert!(budget.try_reserve(3));
        assert!(!budget.try_reserve(2));
        assert_eq!(budget.in_use(), 3);
        assert!(budget.try_reserve(1));
        assert!(!budget.try_reserve(1));
        budget.release(4);
        assert_eq!(budget.in_use(), 0);
        assert!(!budget.try_reserve(u64::MAX));
        assert_eq!(budget.in_use(), 0);
    }

    /// 多线程同时取用与归还：任何时刻已记入的单位都不超过容量，全部归还后余量回到容量。
    #[test]
    fn concurrent_reservations_never_exceed_the_capacity() {
        const CAPACITY: u64 = 64;
        let budget = Arc::new(BodyBudget::new(CAPACITY));
        let workers = (0..8)
            .map(|worker| {
                let budget = budget.clone();
                std::thread::spawn(move || {
                    let mut granted = 0_u64;
                    for round in 0..20_000_u64 {
                        let units = 1 + (worker + round) % 7;
                        if budget.try_reserve(units) {
                            let in_use = budget.in_use();
                            assert!(in_use <= CAPACITY, "{in_use} units in use");
                            granted += 1;
                            budget.release(units);
                        }
                    }
                    granted
                })
            })
            .collect::<Vec<_>>();
        let granted: u64 = workers
            .into_iter()
            .map(|worker| worker.join().unwrap())
            .sum();
        assert!(granted > 0);
        assert_eq!(budget.in_use(), 0);
    }
}
