use super::MemoryState;
use crate::domain_events::error::DomainEventError;
use crate::domain_events::history::{
    NormalizedHistoryQuery, OutboxHistoryPage, build_history_page,
};
use crate::domain_events::store::{InboxCommit, effective_ordering_key, is_stale_version};
use crate::domain_events::types::{
    InboxOutcome, NewOutboxRecord, OutboxRecord, OutboxStatus, WatermarkRecord,
};

pub(super) fn insert_memory_outbox(
    state: &mut MemoryState,
    record: NewOutboxRecord,
) -> Result<OutboxRecord, DomainEventError> {
    if state.event_id_index.contains_key(&record.event_id) {
        return Err(DomainEventError::store(
            "insert_outbox",
            format!("duplicate event_id `{}`", record.event_id),
        ));
    }
    state.next_id += 1;
    let id = state.next_id;
    let partition_key = effective_ordering_key(
        &record.partition_key,
        record.entity_key.as_deref(),
        &record.event_id,
    )
    .to_owned();
    let row = OutboxRecord {
        id,
        event_id: record.event_id.clone(),
        source_service: record.source_service,
        event_name: record.event_name,
        schema_version: record.schema_version,
        idempotency_key: record.idempotency_key,
        partition_key,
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
}

pub(super) fn retry_memory_dead_letter(
    state: &mut MemoryState,
    event_id: &str,
    now_ms: i64,
) -> bool {
    let Some(row) = state
        .event_id_index
        .get(event_id)
        .copied()
        .and_then(|id| state.outbox.get_mut(&id))
        .filter(|row| row.status == OutboxStatus::DeadLetter)
    else {
        return false;
    };
    reset_dead_letter_row(row, now_ms);
    true
}

pub(super) fn retry_all_memory_dead_letters(state: &mut MemoryState, now_ms: i64) -> u64 {
    let mut count = 0_u64;
    for row in state
        .outbox
        .values_mut()
        .filter(|row| row.status == OutboxStatus::DeadLetter)
    {
        reset_dead_letter_row(row, now_ms);
        count += 1;
    }
    count
}

fn reset_dead_letter_row(row: &mut OutboxRecord, now_ms: i64) {
    (row.status, row.attempts, row.next_attempt_at_ms) = (OutboxStatus::Pending, 0, now_ms);
    (row.lease_owner, row.lease_until_ms, row.last_error) = (None, 0, None);
}

pub(super) fn commit_memory_inbox(state: &mut MemoryState, commit: InboxCommit) -> bool {
    let inbox_key = (
        commit.consumer_group.clone(),
        commit.source_service,
        commit.event_id,
    );
    if state.inbox.contains_key(&inbox_key) {
        return false;
    }
    state
        .inbox
        .insert(inbox_key, (commit.outcome, commit.processed_at_ms));
    if commit.outcome == InboxOutcome::Processed
        && let Some(vk) = commit.versioned_key
    {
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
    true
}

pub(super) fn query_memory_history(
    state: &MemoryState,
    query: &NormalizedHistoryQuery,
) -> OutboxHistoryPage {
    let mut matched: Vec<OutboxRecord> = state
        .outbox
        .values()
        .filter(|row| {
            row.event_name == query.event_name
                && query.statuses.contains(&row.status)
                && query
                    .from_occurred_at_ms
                    .is_none_or(|from| row.occurred_at_ms >= from)
                && query
                    .to_occurred_at_ms
                    .is_none_or(|to| row.occurred_at_ms < to)
                && query.cursor.is_none_or(|cursor| {
                    (row.occurred_at_ms, row.id) > (cursor.occurred_at_ms, cursor.id)
                })
                && (query.entity_key_prefixes.is_empty()
                    || row.entity_key.as_deref().is_some_and(|key| {
                        query
                            .entity_key_prefixes
                            .iter()
                            .any(|prefix| key.starts_with(prefix))
                    }))
        })
        .cloned()
        .collect();
    matched.sort_by_key(|row| (row.occurred_at_ms, row.id));
    matched.truncate(query.limit as usize + 1);
    build_history_page(matched, query.limit)
}
