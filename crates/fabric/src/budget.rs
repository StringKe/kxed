use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

#[derive(Clone)]
pub(crate) struct ByteBudget {
    state: Arc<ByteBudgetState>,
}

struct ByteBudgetState {
    used: AtomicUsize,
    limit: usize,
}

pub(crate) struct BytePermit {
    state: Arc<ByteBudgetState>,
    bytes: usize,
}

pub(crate) struct Budgeted<T> {
    item: T,
    permit: BytePermit,
}

impl ByteBudget {
    pub(crate) fn new(limit: usize) -> Self {
        Self {
            state: Arc::new(ByteBudgetState {
                used: AtomicUsize::new(0),
                limit,
            }),
        }
    }

    pub(crate) fn try_acquire(&self, bytes: usize) -> Option<BytePermit> {
        let maximum_used = self.state.limit.checked_sub(bytes)?;
        let mut used = self.state.used.load(Ordering::Acquire);
        loop {
            if used > maximum_used {
                return None;
            }
            match self.state.used.compare_exchange_weak(
                used,
                used + bytes,
                Ordering::AcqRel,
                Ordering::Acquire,
            ) {
                Ok(_) => {
                    return Some(BytePermit {
                        state: self.state.clone(),
                        bytes,
                    });
                }
                Err(current) => used = current,
            }
        }
    }

    pub(crate) fn used(&self) -> usize {
        self.state.used.load(Ordering::Relaxed)
    }
}

impl Drop for BytePermit {
    fn drop(&mut self) {
        self.state.used.fetch_sub(self.bytes, Ordering::AcqRel);
    }
}

impl<T> Budgeted<T> {
    pub(crate) fn new(item: T, permit: BytePermit) -> Self {
        Self { item, permit }
    }

    pub(crate) fn release(self) -> T {
        let Self { item, permit } = self;
        drop(permit);
        item
    }

    pub(crate) fn into_parts(self) -> (T, BytePermit) {
        let Self { item, permit } = self;
        (item, permit)
    }

    pub(crate) fn item(&self) -> &T {
        &self.item
    }
}
