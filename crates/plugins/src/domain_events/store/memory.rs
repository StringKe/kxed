use crate::domain_events::error::DomainEventError;
use crate::domain_events::store::{is_stale_version, DomainEventStore, InboxCommit};
use crate::domain_events::types::{
    InboxOutcome, NewOutboxRecord, OutboxRecord, OutboxStatus, WatermarkRecord,
};
use futures_util::future::BoxFuture;
use parking_lot::Mutex;
use std::collections::{BTreeMap, HashMap};

#[derive(Default)]
struct MemoryState {
    next_id: i64,
    outbox: BTreeMap<i64, OutboxRecord>,
    event_id_index: HashMap<String, i64>,
    inbox: HashMap<(String, String, String), InboxOutcome>,
    watermarks: HashMap<(String, String), WatermarkRecord>,
}

/// 纯内存领域事件存储，供无数据库场景与确定性单元测试使用。
#[derive(Default)]
pub struct MemoryDomainEventStore {
    state: Mutex<MemoryState>,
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
    fn insert_outbox(
        &self,
        record: NewOutboxRecord,
    ) -> BoxFuture<'_, Result<OutboxRecord, DomainEventError>> {
        Box::pin(async move {
            let mut state = self.state.lock();
            if state.event_id_index.contains_key(&record.event_id) {
                return Err(DomainEventError::store(
                    "insert_outbox",
                    format!("duplicate event_id `{}`", record.event_id),
                ));
            }
            state.next_id += 1;
            let id = state.next_id;
            let row = OutboxRecord {
                id,
                event_id: record.event_id.clone(),
                source_service: record.source_service,
                event_name: record.event_name,
                schema_version: record.schema_version,
                idempotency_key: record.idempotency_key,
                partition_key: record.partition_key,
                entity_key: record.entity_key,
                payload_json: record.payload_json,
                occurred_at_ms: record.occurred_at_ms,
                source_updated_at_ms: record.source_updated_at_ms,
                status: OutboxStatus::Pending,
                attempts: 0,
                max_attempts: record.max_attempts,
                next_attempt_at_ms: record.created_at_ms,
                lease_owner: None,
                lease_until_ms: 0,
                last_error: None,
                created_at_ms: record.created_at_ms,
                sent_at_ms: None,
                request_id: record.request_id,
                traceparent: record.traceparent,
            };
            state.event_id_index.insert(record.event_id, id);
            state.outbox.insert(id, row.clone());
            Ok(row)
        })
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
            let mut claimed = Vec::new();
            for row in state
                .outbox
                .values_mut()
                .filter(|r| r.status == OutboxStatus::Pending && r.lease_until_ms <= now_ms)
            {
                if row.attempts >= row.max_attempts {
                    row.status = OutboxStatus::DeadLetter;
                    (row.lease_owner, row.lease_until_ms) = (None, 0);
                    row.last_error.get_or_insert_with(|| {
                        "max delivery attempts exhausted after lease expiry".to_owned()
                    });
                } else if claimed.len() < limit as usize && row.next_attempt_at_ms <= now_ms {
                    (row.lease_owner, row.lease_until_ms) = (Some(owner.clone()), lease_until_ms);
                    row.attempts = row.attempts.saturating_add(1);
                    claimed.push(row.clone());
                }
            }
            Ok(claimed)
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
            let mut state = self.state.lock();
            let Some(row) = state
                .event_id_index
                .get(&event_id)
                .copied()
                .and_then(|id| state.outbox.get_mut(&id))
                .filter(|row| row.status == OutboxStatus::DeadLetter)
            else {
                return Ok(false);
            };
            reset_dead_letter_row(row, now_ms);
            Ok(true)
        })
    }

    fn retry_all_dead_letters(&self, now_ms: i64) -> BoxFuture<'_, Result<u64, DomainEventError>> {
        Box::pin(async move {
            let mut state = self.state.lock();
            let dead = state
                .outbox
                .values_mut()
                .filter(|row| row.status == OutboxStatus::DeadLetter);
            let mut count = 0_u64;
            for row in dead {
                reset_dead_letter_row(row, now_ms);
                count += 1;
            }
            Ok(count)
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
        Box::pin(async move {
            let mut state = self.state.lock();
            let inbox_key = (
                commit.consumer_group.clone(),
                commit.source_service,
                commit.event_id,
            );
            if state.inbox.contains_key(&inbox_key) {
                return Ok(false);
            }
            state.inbox.insert(inbox_key, commit.outcome);
            if commit.outcome == InboxOutcome::Processed {
                if let Some(vk) = commit.versioned_key {
                    let wm_key = (commit.consumer_group.clone(), vk.entity_key.clone());
                    let should_update = match state.watermarks.get(&wm_key) {
                        None => true,
                        Some(_) if vk.force_override => true,
                        Some(existing) => {
                            !is_stale_version(vk.schema_version, vk.source_updated_at_ms, existing)
                        }
                    };
                    if should_update {
                        state.watermarks.insert(
                            wm_key,
                            WatermarkRecord {
                                consumer_group: commit.consumer_group,
                                entity_key: vk.entity_key,
                                schema_version: vk.schema_version,
                                source_updated_at_ms: vk.source_updated_at_ms,
                                updated_at_ms: commit.processed_at_ms,
                            },
                        );
                    }
                }
            }
            Ok(true)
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

fn reset_dead_letter_row(row: &mut OutboxRecord, now_ms: i64) {
    (row.status, row.attempts, row.next_attempt_at_ms) = (OutboxStatus::Pending, 0, now_ms);
    (row.lease_owner, row.lease_until_ms, row.last_error) = (None, 0, None);
}
