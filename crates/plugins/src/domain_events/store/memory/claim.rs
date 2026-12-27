use super::MemoryState;
use crate::domain_events::types::{OutboxRecord, OutboxStatus};
use std::collections::HashSet;

pub(super) fn claim_memory_outbox(
    state: &mut MemoryState,
    owner: &str,
    now_ms: i64,
    lease_until_ms: i64,
    limit: u32,
) -> Vec<OutboxRecord> {
    let mut claimed = Vec::new();
    let mut blocked_keys = HashSet::new();
    for row in state
        .outbox
        .values_mut()
        .filter(|r| r.status == OutboxStatus::Pending)
    {
        if row.lease_until_ms <= now_ms && row.attempts >= row.max_attempts {
            row.status = OutboxStatus::DeadLetter;
            (row.lease_owner, row.lease_until_ms) = (None, 0);
            row.last_error
                .get_or_insert_with(|| "max delivery attempts exhausted after lease expiry".into());
            continue;
        }
        let key = row.ordering_key().to_owned();
        let claimable = row.lease_until_ms <= now_ms
            && row.next_attempt_at_ms <= now_ms
            && row.attempts < row.max_attempts;
        if !claimable {
            blocked_keys.insert(key);
            continue;
        }
        if blocked_keys.contains(&key) {
            continue;
        }
        if claimed.len() < limit as usize {
            (row.lease_owner, row.lease_until_ms) = (Some(owner.to_owned()), lease_until_ms);
            row.attempts = row.attempts.saturating_add(1);
            claimed.push(row.clone());
        } else {
            blocked_keys.insert(key);
        }
    }
    claimed
}

pub(super) fn release_memory_leases(state: &mut MemoryState, owner: &str, ids: &[i64]) -> u64 {
    let mut count = 0_u64;
    for id in ids {
        if let Some(row) = state.outbox.get_mut(id).filter(|r| {
            r.status == OutboxStatus::Pending && r.lease_owner.as_deref() == Some(owner)
        }) {
            (row.lease_owner, row.lease_until_ms) = (None, 0);
            row.attempts = row.attempts.saturating_sub(1);
            count += 1;
        }
    }
    count
}
