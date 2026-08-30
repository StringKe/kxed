use super::*;

struct CreditState {
    pending: AtomicU32,
    since: Mutex<Option<Instant>>,
    wake: Notify,
}

#[derive(Clone)]
pub(super) struct CreditReturn {
    state: Arc<CreditState>,
}

pub(super) struct CreditLease {
    state: Arc<CreditState>,
}

impl CreditState {
    fn release(&self, count: u32) {
        let mut since = self.since.lock();
        if self.pending.fetch_add(count, Ordering::AcqRel) == 0 {
            *since = Some(Instant::now());
        }
        drop(since);
        self.wake.notify_one();
    }
}

impl CreditReturn {
    pub(super) fn new() -> Self {
        Self {
            state: Arc::new(CreditState {
                pending: AtomicU32::new(0),
                since: Mutex::new(None),
                wake: Notify::new(),
            }),
        }
    }

    pub(super) fn lease(&self) -> CreditLease {
        CreditLease {
            state: self.state.clone(),
        }
    }

    pub(super) fn release(&self, count: u32) {
        self.state.release(count);
    }

    pub(super) fn pending(&self) -> u32 {
        self.state.pending.load(Ordering::Acquire)
    }

    pub(super) fn take_due(&self) -> Option<u32> {
        let mut since = self.state.since.lock();
        let pending = self.pending();
        if pending == 0 {
            *since = None;
            return None;
        }
        let due = pending >= CREDIT_BATCH
            || since
                .as_ref()
                .is_none_or(|started| started.elapsed() >= CREDIT_FLUSH);
        if !due {
            return None;
        }
        let count = self.state.pending.swap(0, Ordering::AcqRel);
        if count > 0 {
            *since = (self.pending() > 0).then(Instant::now);
            Some(count)
        } else {
            None
        }
    }

    pub(super) fn wait(&self) -> Option<Duration> {
        if self.pending() == 0 {
            return None;
        }
        let elapsed = self
            .state
            .since
            .lock()
            .as_ref()
            .map(std::time::Instant::elapsed)?;
        Some(CREDIT_FLUSH.saturating_sub(elapsed))
    }

    pub(super) fn wake(&self) -> &Notify {
        &self.state.wake
    }
}

impl Session {
    pub(super) fn add_credit(&self, count: u32) -> bool {
        let mut current = self.outbound_credit.load(Ordering::Acquire);
        loop {
            let Some(next) = current.checked_add(count) else {
                return false;
            };
            if next > INITIAL_CREDIT {
                return false;
            }
            match self.outbound_credit.compare_exchange_weak(
                current,
                next,
                Ordering::AcqRel,
                Ordering::Acquire,
            ) {
                Ok(_) => return true,
                Err(observed) => current = observed,
            }
        }
    }
}

impl Drop for CreditLease {
    fn drop(&mut self) {
        self.state.release(1);
    }
}
