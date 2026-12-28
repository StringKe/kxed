mod claim;
mod cleanup;
mod history;

use crate::domain_events::error::DomainEventError;
use crate::domain_events::history::{
    MAX_HISTORY_QUERY_LIMIT, OutboxHistoryPage, OutboxHistoryQuery,
};
use crate::domain_events::store::{CleanupLease, DomainEventStore, InboxCommit};
use crate::domain_events::types::{
    InboxOutcome, NewOutboxRecord, OutboxRecord, OutboxStatus, WatermarkRecord,
};
use futures_util::future::BoxFuture;
use parking_lot::Mutex;
use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

#[derive(Default)]
struct MemoryState {
    pub(super) next_id: i64,
    pub(super) outbox: BTreeMap<i64, OutboxRecord>,
    pub(super) event_id_index: HashMap<String, i64>,
    pub(super) inbox: HashMap<(String, String, String), (InboxOutcome, i64)>,
    pub(super) watermarks: HashMap<(String, String), WatermarkRecord>,
    pub(super) cleanup_lease: Option<(String, i64)>,
}

/// 纯内存领域事件存储，供无数据库场景与确定性单元测试使用。
#[derive(Default)]
pub struct MemoryDomainEventStore {
    state: Arc<Mutex<MemoryState>>,
}

impl MemoryDomainEventStore {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn outbox_snapshot(&self) -> Vec<OutboxRecord> {
        self.state.lock().outbox.values().cloned().collect()
    }
}

impl DomainEventStore for MemoryDomainEventStore {
    fn is_process_local(&self) -> bool {
        true
    }

    fn insert_outbox(
        &self,
        record: NewOutboxRecord,
    ) -> BoxFuture<'_, Result<OutboxRecord, DomainEventError>> {
        Box::pin(async move { history::insert_memory_outbox(&mut self.state.lock(), record) })
    }

    fn claim_outbox(
        &self,
        owner: &str,
        now_ms: i64,
        lease_until_ms: i64,
        limit: u32,
    ) -> BoxFuture<'_, Result<Vec<OutboxRecord>, DomainEventError>> {
        let owner = owner.to_owned();
        Box::pin(async move {
            let mut state = self.state.lock();
            Ok(claim::claim_memory_outbox(
                &mut state,
                &owner,
                now_ms,
                lease_until_ms,
                limit,
            ))
        })
    }

    fn mark_sent(
        &self,
        owner: &str,
        id: i64,
        sent_at_ms: i64,
    ) -> BoxFuture<'_, Result<bool, DomainEventError>> {
        let owner = owner.to_owned();
        Box::pin(async move {
            let mut state = self.state.lock();
            Ok(update_leased(&mut state, id, &owner, |row| {
                row.status = OutboxStatus::Sent;
                row.last_error = None;
                row.sent_at_ms = Some(sent_at_ms);
            }))
        })
    }

    fn reschedule(
        &self,
        owner: &str,
        id: i64,
        next_attempt_at_ms: i64,
        error: &str,
    ) -> BoxFuture<'_, Result<bool, DomainEventError>> {
        let (owner, error) = (owner.to_owned(), error.to_owned());
        Box::pin(async move {
            let mut state = self.state.lock();
            Ok(update_leased(&mut state, id, &owner, |row| {
                row.next_attempt_at_ms = next_attempt_at_ms;
                row.last_error = Some(error);
            }))
        })
    }

    fn mark_dead_letter(
        &self,
        owner: &str,
        id: i64,
        error: &str,
    ) -> BoxFuture<'_, Result<bool, DomainEventError>> {
        let (owner, error) = (owner.to_owned(), error.to_owned());
        Box::pin(async move {
            let mut state = self.state.lock();
            Ok(update_leased(&mut state, id, &owner, |row| {
                row.status = OutboxStatus::DeadLetter;
                row.last_error = Some(error);
            }))
        })
    }

    fn surrender_leases(
        &self,
        owner: &str,
        _now_ms: i64,
    ) -> BoxFuture<'_, Result<u64, DomainEventError>> {
        let owner = owner.to_owned();
        Box::pin(async move {
            let mut state = self.state.lock();
            let mut count = 0_u64;
            for row in state.outbox.values_mut().filter(|r| {
                r.status == OutboxStatus::Pending && r.lease_owner.as_deref() == Some(&owner)
            }) {
                (row.lease_owner, row.lease_until_ms) = (None, 0);
                row.attempts = row.attempts.saturating_sub(1);
                count += 1;
            }
            Ok(count)
        })
    }

    fn release_claimed_leases(
        &self,
        owner: &str,
        ids: &[i64],
    ) -> BoxFuture<'_, Result<u64, DomainEventError>> {
        let owner = owner.to_owned();
        let ids = ids.to_vec();
        Box::pin(async move {
            let mut state = self.state.lock();
            Ok(claim::release_memory_leases(&mut state, &owner, &ids))
        })
    }

    fn list_dead_letters(
        &self,
        limit: u32,
    ) -> BoxFuture<'_, Result<Vec<OutboxRecord>, DomainEventError>> {
        Box::pin(async move {
            let state = self.state.lock();
            let items = state
                .outbox
                .values()
                .filter(|row| row.status == OutboxStatus::DeadLetter)
                .take(limit as usize)
                .cloned()
                .collect();
            Ok(items)
        })
    }

    fn retry_dead_letter(
        &self,
        event_id: &str,
        now_ms: i64,
    ) -> BoxFuture<'_, Result<bool, DomainEventError>> {
        let event_id = event_id.to_owned();
        Box::pin(async move {
            Ok(history::retry_memory_dead_letter(
                &mut self.state.lock(),
                &event_id,
                now_ms,
            ))
        })
    }

    fn retry_all_dead_letters(&self, now_ms: i64) -> BoxFuture<'_, Result<u64, DomainEventError>> {
        Box::pin(async move {
            Ok(history::retry_all_memory_dead_letters(
                &mut self.state.lock(),
                now_ms,
            ))
        })
    }

    fn list_sent_for_replay(
        &self,
        event_name: &str,
        from_occurred_at_ms: Option<i64>,
        to_occurred_at_ms: Option<i64>,
        limit: u32,
    ) -> BoxFuture<'_, Result<Vec<OutboxRecord>, DomainEventError>> {
        let event_name = event_name.to_owned();
        Box::pin(async move {
            let state = self.state.lock();
            let rows = state
                .outbox
                .values()
                .filter(|row| {
                    row.status == OutboxStatus::Sent
                        && row.event_name == event_name
                        && from_occurred_at_ms.is_none_or(|from| row.occurred_at_ms >= from)
                        && to_occurred_at_ms.is_none_or(|to| row.occurred_at_ms <= to)
                })
                .take(limit as usize)
                .cloned()
                .collect();
            Ok(rows)
        })
    }

    fn query_outbox_history(
        &self,
        query: OutboxHistoryQuery,
    ) -> BoxFuture<'_, Result<OutboxHistoryPage, DomainEventError>> {
        Box::pin(async move {
            let normalized = query.normalize(MAX_HISTORY_QUERY_LIMIT)?;
            Ok(history::query_memory_history(
                &self.state.lock(),
                &normalized,
            ))
        })
    }

    fn has_inbox_event(
        &self,
        consumer_group: &str,
        source_service: &str,
        event_id: &str,
    ) -> BoxFuture<'_, Result<bool, DomainEventError>> {
        let key = (
            consumer_group.to_owned(),
            source_service.to_owned(),
            event_id.to_owned(),
        );
        Box::pin(async move { Ok(self.state.lock().inbox.contains_key(&key)) })
    }

    fn get_watermark(
        &self,
        consumer_group: &str,
        entity_key: &str,
    ) -> BoxFuture<'_, Result<Option<WatermarkRecord>, DomainEventError>> {
        let key = (consumer_group.to_owned(), entity_key.to_owned());
        Box::pin(async move { Ok(self.state.lock().watermarks.get(&key).cloned()) })
    }

    fn commit_inbox(&self, commit: InboxCommit) -> BoxFuture<'_, Result<bool, DomainEventError>> {
        Box::pin(async move { Ok(history::commit_memory_inbox(&mut self.state.lock(), commit)) })
    }

    fn acquire_cleanup_lease(
        &self,
        owner: &str,
        now_ms: i64,
        lease_until_ms: i64,
    ) -> BoxFuture<'_, Result<Option<CleanupLease>, DomainEventError>> {
        let owner = owner.to_owned();
        let shared = Arc::clone(&self.state);
        Box::pin(async move {
            Ok(cleanup::acquire_memory_cleanup_lease(
                &shared,
                owner,
                now_ms,
                lease_until_ms,
            ))
        })
    }

    fn delete_expired_outbox_batch(
        &self,
        cutoff_ms: i64,
        limit: u32,
    ) -> BoxFuture<'_, Result<u64, DomainEventError>> {
        Box::pin(async move {
            Ok(cleanup::delete_expired_memory_outbox(
                &mut self.state.lock(),
                cutoff_ms,
                limit,
            ))
        })
    }

    fn delete_expired_inbox_batch(
        &self,
        cutoff_ms: i64,
        limit: u32,
    ) -> BoxFuture<'_, Result<u64, DomainEventError>> {
        Box::pin(async move {
            Ok(cleanup::delete_expired_memory_inbox(
                &mut self.state.lock(),
                cutoff_ms,
                limit,
            ))
        })
    }

    fn delete_expired_watermark_batch(
        &self,
        cutoff_ms: i64,
        limit: u32,
    ) -> BoxFuture<'_, Result<u64, DomainEventError>> {
        Box::pin(async move {
            Ok(cleanup::delete_expired_memory_watermark(
                &mut self.state.lock(),
                cutoff_ms,
                limit,
            ))
        })
    }
}

fn update_leased(
    state: &mut MemoryState,
    id: i64,
    owner: &str,
    apply: impl FnOnce(&mut OutboxRecord),
) -> bool {
    let Some(row) = state
        .outbox
        .get_mut(&id)
        .filter(|row| row.lease_owner.as_deref() == Some(owner))
    else {
        return false;
    };
    row.lease_owner = None;
    row.lease_until_ms = 0;
    apply(row);
    true
}
