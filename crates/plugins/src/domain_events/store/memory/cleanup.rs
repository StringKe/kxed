use super::MemoryState;
use crate::domain_events::store::CleanupLease;
use crate::domain_events::types::OutboxStatus;
use parking_lot::Mutex;
use std::sync::Arc;

pub(super) fn acquire_memory_cleanup_lease(
    shared: &Arc<Mutex<MemoryState>>,
    owner: String,
    now_ms: i64,
    lease_until_ms: i64,
) -> Option<CleanupLease> {
    let mut state = shared.lock();
    if let Some((_, until)) = &state.cleanup_lease
        && *until > now_ms
    {
        return None;
    }
    state.cleanup_lease = Some((owner.clone(), lease_until_ms));
    drop(state);
    let release_state = Arc::clone(shared);
    Some(CleanupLease::with_drop(move || {
        let mut guard = release_state.lock();
        if guard
            .cleanup_lease
            .as_ref()
            .is_some_and(|(cur, _)| cur == &owner)
        {
            guard.cleanup_lease = None;
        }
    }))
}

pub(super) fn delete_expired_memory_outbox(
    state: &mut MemoryState,
    cutoff_ms: i64,
    limit: u32,
) -> u64 {
    if limit == 0 {
        return 0;
    }
    let ids: Vec<i64> = state
        .outbox
        .values()
        .filter(|row| {
            row.status == OutboxStatus::Sent
                && row.sent_at_ms.unwrap_or(row.created_at_ms) < cutoff_ms
        })
        .take(limit as usize)
        .map(|row| row.id)
        .collect();
    let mut deleted = 0_u64;
    for id in ids {
        if let Some(row) = state.outbox.remove(&id) {
            state.event_id_index.remove(&row.event_id);
            deleted += 1;
        }
    }
    deleted
}

pub(super) fn delete_expired_memory_inbox(
    state: &mut MemoryState,
    cutoff_ms: i64,
    limit: u32,
) -> u64 {
    if limit == 0 {
        return 0;
    }
    let keys: Vec<(String, String, String)> = state
        .inbox
        .iter()
        .filter(|(_, (_, processed_at_ms))| *processed_at_ms < cutoff_ms)
        .take(limit as usize)
        .map(|(k, _)| k.clone())
        .collect();
    let mut deleted = 0_u64;
    for key in keys {
        if state.inbox.remove(&key).is_some() {
            deleted += 1;
        }
    }
    deleted
}

pub(super) fn delete_expired_memory_watermark(
    state: &mut MemoryState,
    cutoff_ms: i64,
    limit: u32,
) -> u64 {
    if limit == 0 {
        return 0;
    }
    let keys: Vec<(String, String)> = state
        .watermarks
        .iter()
        .filter(|(_, wm)| wm.updated_at_ms < cutoff_ms)
        .take(limit as usize)
        .map(|(k, _)| k.clone())
        .collect();
    let mut deleted = 0_u64;
    for key in keys {
        if state.watermarks.remove(&key).is_some() {
            deleted += 1;
        }
    }
    deleted
}
