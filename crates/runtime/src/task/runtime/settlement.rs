use super::RuntimeShared;
use crate::task::entry::{Entry, StoredOutcome};
use crate::task::result_store::ResultLedger;
use crate::task::{CancelOutcome, TaskStatus};
use std::sync::Arc;
use tokio::time::Instant;

impl RuntimeShared {
    pub fn cancel(&self, entry: &Arc<Entry>) -> CancelOutcome {
        self.clear_promoting(entry.id);
        let Some((_, wire)) =
            ResultLedger::prepare(entry, TaskStatus::Cancelled, StoredOutcome::Cancelled)
        else {
            let status = entry.status();
            if status == TaskStatus::Cancelled {
                return CancelOutcome::Cancelled;
            }
            return CancelOutcome::TooLate { status };
        };
        let (outcome, retention) = self
            .ledger
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .cancel(entry.clone(), wire.clone(), self.settings.result_ttl);
        if let Some(retention) = retention {
            self.idempotency
                .mark_terminal(entry.id, retention.generation, retention.expires);
            if entry.durable.is_none() {
                self.record_terminal(entry, TaskStatus::Cancelled, &wire);
            }
        }
        self.remove_waiting(entry.id);
        self.notify.notify_one();
        outcome
    }

    pub fn finish(&self, entry: Arc<Entry>, status: TaskStatus, outcome: StoredOutcome) -> bool {
        self.clear_promoting(entry.id);
        let panicked = matches!(outcome, StoredOutcome::FailedPanic);
        let Some((status, wire)) = ResultLedger::prepare(&entry, status, outcome) else {
            self.metrics.record_settlement_ignore(0);
            return false;
        };
        // 持久结果在存储提交确认前暂驻本机容量池，存储保留期自落库提交时起算。
        let ttl = if entry.durable.is_some() {
            self.settings.storage_lease_duration + self.settings.control_timeout()
        } else {
            self.settings.result_ttl
        };
        let retention = self
            .ledger
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .finish(entry.clone(), status, wire.clone(), ttl);
        let Some(retention) = retention else {
            self.metrics.record_settlement_ignore(1);
            return false;
        };
        if panicked {
            entry.mark_panicked();
        }
        if let Some(lease) = &entry.durable {
            lease.offer(status, wire.clone());
        }
        self.idempotency
            .mark_terminal(entry.id, retention.generation, retention.expires);
        // 持久任务的本机结算仅作为候选值，待存储端 finish 提交胜出后再记录终态指标。
        if entry.durable.is_none() {
            self.record_terminal(&entry, status, &wire);
        }
        if entry.durable.as_ref().is_some_and(|lease| !lease.is_live()) {
            self.retire_stored(&entry);
        }
        true
    }

    pub fn record_terminal(&self, entry: &Entry, status: TaskStatus, wire: &[u8]) {
        let elapsed = Instant::now().saturating_duration_since(entry.admitted_at);
        self.metrics
            .record_terminal(entry.name, entry.mode, status, elapsed);
        if status == TaskStatus::Succeeded
            && !entry.is_heartbeat_suppressed()
            && let crate::task::TaskOrigin::Cron(occurrence) = entry.origin
            && let Some(slug) = self.cron_heartbeat(occurrence.schedule_id())
        {
            let service = kxed_core::plugin::resolve_heartbeat_service(&self.app);
            tracing::info!(
                target: "kxed::cron::heartbeat",
                service = %service,
                heartbeat = %slug,
                task = entry.name,
                task_id = %entry.id,
                status = "info",
                "heartbeat"
            );
        }
        crate::task::durable::SettledTask {
            id: entry.id,
            name: entry.name,
            status,
            panicked: entry.has_panicked(),
            runner: &*entry.runner,
            wire,
        }
        .report();
    }
}
