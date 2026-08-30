use crate::codec::encode_bounded;
use crate::entry::{Entry, StoredOutcome, StoredResult};
use crate::{CancelOutcome, TaskId, TaskStatus};
use std::cmp::{Ordering, Reverse};
use std::collections::BinaryHeap;
use std::sync::Arc;
use std::time::Duration;
use tokio::time::Instant;

pub(crate) struct ResultLedger {
    generation: u64,
    expiry: BinaryHeap<Reverse<Expiry>>,
}

#[derive(Clone, Copy)]
pub(crate) struct Retention {
    pub generation: u64,
    pub expires: Instant,
}

#[derive(Clone, Copy)]
pub(crate) struct ExpiredResult {
    pub id: TaskId,
    pub generation: u64,
}

struct Expiry {
    at: Instant,
    generation: u64,
    entry: Arc<Entry>,
}

impl ResultLedger {
    pub fn new() -> Self {
        Self {
            generation: 0,
            expiry: BinaryHeap::new(),
        }
    }

    pub fn prepare(
        entry: &Entry,
        status: TaskStatus,
        outcome: StoredOutcome,
    ) -> Option<(TaskStatus, bytes::Bytes)> {
        let limit = entry.result_capacity()?;
        Some(encode_outcome(entry, status, outcome, limit))
    }

    pub fn finish(
        &mut self,
        entry: Arc<Entry>,
        status: TaskStatus,
        wire: bytes::Bytes,
        ttl: Duration,
    ) -> Option<Retention> {
        let (generation, expires) = self.next(ttl);
        if !entry.finish(status, wire, expires, generation) {
            return None;
        }
        self.track(entry, generation, expires);
        Some(Retention {
            generation,
            expires,
        })
    }

    pub fn cancel(
        &mut self,
        entry: Arc<Entry>,
        wire: bytes::Bytes,
        ttl: Duration,
    ) -> (CancelOutcome, Option<Retention>) {
        let (generation, expires) = self.next(ttl);
        let (outcome, stored) = entry.request_cancel(wire, expires, generation);
        if stored {
            self.track(entry, generation, expires);
        }
        let retention = stored.then_some(Retention {
            generation,
            expires,
        });
        (outcome, retention)
    }

    pub fn expire_due(&mut self, now: Instant) -> Vec<ExpiredResult> {
        let mut expired = Vec::new();
        while self.expiry.peek().is_some_and(|record| record.0.at <= now) {
            if let Some(id) = self.expire_one() {
                expired.push(id);
            }
        }
        expired
    }

    pub fn expire_all(&mut self) -> Vec<ExpiredResult> {
        let mut expired = Vec::new();
        while let Some(id) = self.expire_one() {
            expired.push(id);
        }
        expired
    }

    pub fn next_expiry(&self) -> Option<Instant> {
        self.expiry.peek().map(|record| record.0.at)
    }

    fn next(&mut self, ttl: Duration) -> (u64, Instant) {
        self.generation = self.generation.wrapping_add(1);
        (self.generation, Instant::now() + ttl)
    }

    fn track(&mut self, entry: Arc<Entry>, generation: u64, at: Instant) {
        self.expiry.push(Reverse(Expiry {
            at,
            generation,
            entry,
        }));
    }

    fn expire_one(&mut self) -> Option<ExpiredResult> {
        while let Some(Reverse(expiry)) = self.expiry.pop() {
            if expiry.entry.expire(expiry.generation) {
                return Some(ExpiredResult {
                    id: expiry.entry.id,
                    generation: expiry.generation,
                });
            }
        }
        None
    }
}

fn encode_outcome(
    entry: &Entry,
    status: TaskStatus,
    outcome: StoredOutcome,
    limit: usize,
) -> (TaskStatus, bytes::Bytes) {
    let result = StoredResult {
        kind: entry.kind,
        version: entry.version,
        outcome,
    };
    if let Ok(wire) = encode_bounded(&result, limit) {
        return (status, wire);
    }
    let failure = StoredResult {
        kind: entry.kind,
        version: entry.version,
        outcome: StoredOutcome::FailedResultTooLarge { limit },
    };
    if let Ok(wire) = encode_bounded(&failure, limit) {
        return (TaskStatus::Failed, wire);
    }
    let lost = StoredResult {
        kind: entry.kind,
        version: entry.version,
        outcome: StoredOutcome::Lost,
    };
    let wire = encode_bounded(&lost, limit).unwrap_or_default();
    (TaskStatus::Lost, wire)
}

impl PartialEq for Expiry {
    fn eq(&self, other: &Self) -> bool {
        (self.at, self.generation, self.entry.id) == (other.at, other.generation, other.entry.id)
    }
}

impl Eq for Expiry {}

impl PartialOrd for Expiry {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Expiry {
    fn cmp(&self, other: &Self) -> Ordering {
        (self.at, self.generation, self.entry.id).cmp(&(other.at, other.generation, other.entry.id))
    }
}
