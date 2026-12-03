use crate::sync::atomic::{AtomicU64, Ordering};

/// 全进程在途请求体预算，单位 `HTTP_BODY_BUDGET_UNIT`。取用只有 try 语义、从不排队，用一个原子计数而不是 Semaphore：归还不经等待队列锁，独占缓存行避免与相邻字段伪共享。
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
        let mut used = self.used.load(Ordering::Acquire);
        while let Some(total) = used
            .checked_add(units)
            .filter(|&total| total <= self.capacity)
        {
            match self
                .used
                .compare_exchange_weak(used, total, Ordering::AcqRel, Ordering::Acquire)
            {
                Ok(_) => return true,
                Err(observed) => used = observed,
            }
        }
        false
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

#[cfg(all(test, not(kxed_loom)))]
mod tests {
    use super::BodyBudget;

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
}

#[cfg(all(test, kxed_loom))]
mod loom_model {
    use super::BodyBudget;
    use loom::sync::Arc;
    use loom::thread;

    /// 三方并发取用与归还：已记入的单位从不超过容量，至少一方拿到额度，全部归还后回到 0。
    #[test]
    fn concurrent_reservations_stay_within_capacity_and_drain_to_zero() {
        loom::model(|| {
            let budget = Arc::new(BodyBudget::new(3));
            let workers = [2_u64, 2, 1].map(|units| {
                let budget = budget.clone();
                thread::spawn(move || {
                    if !budget.try_reserve(units) {
                        return false;
                    }
                    assert!(budget.in_use() <= 3);
                    budget.release(units);
                    true
                })
            });
            let granted = workers.map(|worker| worker.join().unwrap());
            assert!(granted.iter().any(|granted| *granted));
            assert_eq!(budget.in_use(), 0);
        });
    }
}
