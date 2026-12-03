use crate::fabric::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

/// 计数型额度：字节预算、peer 槽位份额与在途扇出共用同一取用与归还协议。
#[derive(Clone)]
pub(crate) struct LeaseBudget {
    state: Arc<LeaseState>,
}

struct LeaseState {
    used: AtomicUsize,
    limit: usize,
}

pub(crate) struct LeasePermit {
    state: Arc<LeaseState>,
    units: usize,
}

pub(crate) struct Budgeted<T> {
    item: T,
    permit: LeasePermit,
}

impl LeaseBudget {
    pub(crate) fn new(limit: usize) -> Self {
        Self {
            state: Arc::new(LeaseState {
                used: AtomicUsize::new(0),
                limit,
            }),
        }
    }

    /// 余量足够时一次记入 `units`；不足时不改动计数，不会因并发的瞬时超额误拒别的请求。
    pub(crate) fn try_acquire(&self, units: usize) -> Option<LeasePermit> {
        let mut used = self.state.used.load(Ordering::Acquire);
        while let Some(total) = used
            .checked_add(units)
            .filter(|&total| total <= self.state.limit)
        {
            match self.state.used.compare_exchange_weak(
                used,
                total,
                Ordering::AcqRel,
                Ordering::Acquire,
            ) {
                Ok(_) => {
                    return Some(LeasePermit {
                        state: self.state.clone(),
                        units,
                    });
                }
                Err(observed) => used = observed,
            }
        }
        None
    }

    pub(crate) fn used(&self) -> usize {
        self.state.used.load(Ordering::Relaxed)
    }
}

impl Drop for LeasePermit {
    fn drop(&mut self) {
        self.state.used.fetch_sub(self.units, Ordering::AcqRel);
    }
}

impl<T> Budgeted<T> {
    pub(crate) fn new(item: T, permit: LeasePermit) -> Self {
        Self { item, permit }
    }

    pub(crate) fn release(self) -> T {
        let Self { item, permit } = self;
        drop(permit);
        item
    }

    pub(crate) fn into_parts(self) -> (T, LeasePermit) {
        let Self { item, permit } = self;
        (item, permit)
    }

    pub(crate) fn item(&self) -> &T {
        &self.item
    }
}

#[cfg(all(test, kxed_loom))]
mod loom_model {
    use super::LeaseBudget;
    use crate::fabric::sync::atomic::{AtomicUsize, Ordering};
    use loom::sync::Arc;
    use loom::thread;

    /// 三方并发取用：同时在手的额度总量不超过上限，全部归还后回到 0。
    /// `held` 只在实际持有的区间内计数，且不早于取用、不晚于归还，因此不会高估。
    #[test]
    fn concurrent_leases_never_exceed_the_limit_and_drain_to_zero() {
        loom::model(|| {
            let budget = Arc::new(LeaseBudget::new(3));
            let held = Arc::new(AtomicUsize::new(0));
            let workers = [2_usize, 2, 1].map(|units| {
                let (budget, held) = (budget.clone(), held.clone());
                thread::spawn(move || {
                    let Some(permit) = budget.try_acquire(units) else {
                        return;
                    };
                    let live = held.fetch_add(units, Ordering::SeqCst) + units;
                    assert!(live <= 3);
                    assert!(budget.used() <= 3);
                    thread::yield_now();
                    held.fetch_sub(units, Ordering::SeqCst);
                    drop(permit);
                })
            });
            for worker in workers {
                worker.join().unwrap();
            }
            assert_eq!(held.load(Ordering::SeqCst), 0);
            assert_eq!(budget.used(), 0);
        });
    }
}
