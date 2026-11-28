use super::{Entry, ResultState};
use crate::task::capacity::CapacityLease;
use bytes::Bytes;
use std::any::Any;
use std::sync::Arc;
use tokio::sync::OnceCell;
use tokio::time::Instant;

#[derive(Clone)]
pub(crate) enum ResultSnapshot {
    Pending,
    Stored {
        wire: Bytes,
        decoded: Arc<OnceCell<Arc<dyn Any + Send + Sync>>>,
    },
    Expired,
}

impl Entry {
    pub fn result_snapshot(&self) -> ResultSnapshot {
        let state = self.lock();
        match &state.result {
            ResultState::Pending => ResultSnapshot::Pending,
            ResultState::Stored {
                wire,
                expires,
                decoded,
                ..
            } if Instant::now() < *expires => ResultSnapshot::Stored {
                wire: wire.clone(),
                decoded: decoded.clone(),
            },
            ResultState::Stored { .. } | ResultState::Expired => ResultSnapshot::Expired,
        }
    }

    pub fn result_capacity(&self) -> Option<usize> {
        self.lock().result_lease.as_ref().map(CapacityLease::bytes)
    }

    pub fn expire(&self, generation: u64) -> bool {
        let mut state = self.lock();
        let ResultState::Stored {
            generation: current,
            ..
        } = &state.result
        else {
            return false;
        };
        if *current != generation {
            return false;
        }
        state.result = ResultState::Expired;
        self.changed.notify_waiters();
        true
    }
}
