use super::Reservation;
use crate::task::entry::Entry;
use crate::task::CancellationToken;
use std::future::pending;
use std::sync::Arc;

impl Reservation {
    pub fn publish_with<F, E>(mut self, entry: Arc<Entry>, commit: F) -> Result<bool, E>
    where
        F: FnOnce() -> Result<(), E>,
    {
        let id = entry.id;
        if !self.ledger.prepare_publish(&self.scope, self.nonce, entry) {
            return Ok(false);
        }
        if let Err(error) = commit() {
            self.ledger.abort_publish(&self.scope, self.nonce, id);
            self.active = false;
            return Err(error);
        }
        let published = self.ledger.finish_publish(&self.scope, self.nonce);
        self.active = !published;
        Ok(published)
    }
}

impl Drop for Reservation {
    fn drop(&mut self) {
        if self.active {
            self.ledger.rollback(&self.scope, self.nonce);
        }
    }
}

pub(super) async fn wait_cancelled(cancellation: Option<CancellationToken>) {
    match cancellation {
        Some(cancellation) => cancellation.cancelled().await,
        None => pending().await,
    }
}
