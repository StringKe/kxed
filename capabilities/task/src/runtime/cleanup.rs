use super::RuntimeShared;
use crate::entry::{Entry, StoredOutcome};
use crate::TaskStatus;
use std::sync::Arc;

impl RuntimeShared {
    pub(crate) fn retire_stored(&self, entry: &Arc<Entry>) {
        if !entry.status().is_terminal() {
            return;
        }
        self.ledger
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .forget(entry);
        let mut entries = self
            .entries
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        if entries
            .get(&entry.id)
            .is_some_and(|current| current.ptr_eq(&Arc::downgrade(entry)))
        {
            entries.remove(&entry.id);
        }
    }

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

    /// drain 期间只结算到期时刻超出本次退出窗口的定时项与重试项：它们在这个进程上不会再执行，
    /// 持久任务据此交还租约并保留已写入的检查点。窗口内到期的照常提升执行。
    pub(super) fn cancel_waiting_beyond_drain(&self) {
        let deadline = self
            .drain_deadline()
            .unwrap_or_else(tokio::time::Instant::now);
        let mut entries = self
            .scheduled
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .drain_beyond(deadline);
        entries.extend(
            self.retry
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .drain_beyond(deadline),
        );
        for entry in entries {
            self.cancel(&entry);
        }
    }

    pub(super) fn cancel_all(&self) {
        // `take_promoting` 覆盖已经离开 scheduled、还没进 ready 的那一个。
        let mut entries = Vec::from_iter(self.take_promoting());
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

    /// owner 故障退出后的就地结算：队列与 running 里的 Entry 不会再被推进，
    /// 落成 `Lost` 才能让 `result()` 拿到稳定终态，并把 result permit、
    /// 幂等 retention 与 cron occurrence 槽位交给 TTL 回收。
    pub(super) fn lose_all(&self) {
        let mut entries = Vec::from_iter(self.take_promoting());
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
            self.finish(entry, TaskStatus::Lost, StoredOutcome::Lost);
        }
        self.clear_graphs();
    }

    pub(super) fn expire_all(&self) {
        let mut ledger = self
            .ledger
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let ids = ledger.expire_all();
        let stale = ledger.take_stale_generations();
        drop(ledger);
        self.record_stale_generations(stale);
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
            if entries
                .get(&result.id)
                .is_some_and(|entry| entry.ptr_eq(&Arc::downgrade(&result.entry)))
            {
                entries.remove(&result.id);
            }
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

    fn record_stale_generations(&self, count: usize) {
        for _ in 0..count {
            self.metrics.record_settlement_ignore(2);
        }
    }

    pub(super) fn expire_results(&self, now: tokio::time::Instant) {
        let mut ledger = self
            .ledger
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let expired = ledger.expire_due(now);
        let stale = ledger.take_stale_generations();
        drop(ledger);
        self.record_stale_generations(stale);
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
            if entries
                .get(&result.id)
                .is_some_and(|entry| entry.ptr_eq(&Arc::downgrade(&result.entry)))
            {
                entries.remove(&result.id);
            }
        }
    }
}
