use super::RuntimeShared;
use crate::entry::StoredOutcome;
use crate::TaskStatus;

impl RuntimeShared {
    pub fn rollback_admission(&self, id: crate::TaskId) {
        self.remove_waiting(id);
        self.linked
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .retain(|entry| entry.id != id);
        self.entries
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .remove(&id);
    }

    pub(super) fn cancel_scheduled(&self) {
        let mut entries = self
            .scheduled
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .drain()
            .collect::<Vec<_>>();
        entries.extend(
            self.retry
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .drain(),
        );
        for entry in entries {
            self.cancel(&entry);
        }
    }

    pub(super) fn cancel_all(&self) {
        let mut entries = Vec::new();
        entries.extend(
            self.ready
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .drain(),
        );
        entries.extend(
            self.scheduled
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .drain(),
        );
        entries.extend(
            self.retry
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .drain(),
        );
        entries.extend(
            self.running
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .drain()
                .map(|(_, entry)| entry),
        );
        for entry in entries {
            self.cancel(&entry);
            self.finish(entry, TaskStatus::Cancelled, StoredOutcome::Cancelled);
        }
        self.clear_graphs();
    }

    pub(super) fn expire_all(&self) {
        let ids = self
            .ledger
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .expire_all();
        for result in &ids {
            self.idempotency
                .remove_terminal(result.id, result.generation);
            self.cron.remove_occurrence(result.id);
        }
        let mut entries = self
            .entries
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        for result in ids {
            entries.remove(&result.id);
        }
        drop(entries);
        self.idempotency.clear();
        self.cron.clear();
    }

    pub(crate) fn force_cleanup(&self) {
        self.cancel_all();
        self.expire_all();
        self.done.store(true, std::sync::atomic::Ordering::Release);
        self.done_notify.notify_waiters();
        self.idle.notify_waiters();
    }

    pub(super) fn expire_results(&self, now: tokio::time::Instant) {
        let expired = self
            .ledger
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .expire_due(now);
        for result in &expired {
            self.idempotency
                .remove_terminal(result.id, result.generation);
            self.cron.remove_occurrence(result.id);
        }
        let mut entries = self
            .entries
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        for result in expired {
            entries.remove(&result.id);
        }
    }
}
