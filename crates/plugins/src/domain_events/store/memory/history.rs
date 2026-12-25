use super::MemoryState;
use crate::domain_events::history::{
    NormalizedHistoryQuery, OutboxHistoryPage, build_history_page,
};
use crate::domain_events::store::{InboxCommit, is_stale_version};
use crate::domain_events::types::{InboxOutcome, OutboxRecord, WatermarkRecord};

pub(super) fn commit_memory_inbox(state: &mut MemoryState, commit: InboxCommit) -> bool {
    let inbox_key = (
        commit.consumer_group.clone(),
        commit.source_service,
        commit.event_id,
    );
    if state.inbox.contains_key(&inbox_key) {
        return false;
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
