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
    /// 已发布 terminal outcome 的实际 encoded 字节总和。与 result pool 的
    /// `used_bytes`（按声明上限预留的 ownership）是两个量，pending 期间必然不等。
    published_bytes: usize,
    /// 因 generation 已被更新的结算取代而丢弃的条目数，由调用方取走并计入
    /// `kxed_task_settlement_ignored_total{reason="generation"}`。
    stale_generations: usize,
}

#[derive(Clone, Copy)]
pub(crate) struct Retention {
    pub generation: u64,
    pub expires: Instant,
}

#[derive(Clone)]
pub(crate) struct ExpiredResult {
    pub id: TaskId,
    pub generation: u64,
    pub entry: Arc<Entry>,
}

struct Expiry {
    at: Instant,
    generation: u64,
    bytes: usize,
    entry: Arc<Entry>,
}

impl ResultLedger {
    pub fn new() -> Self {
        Self {
            generation: 0,
            expiry: BinaryHeap::new(),
            published_bytes: 0,
            stale_generations: 0,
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
        let bytes = wire.len();
        if !entry.finish(status, wire, expires, generation) {
            return None;
        }
        self.track(entry, generation, expires, bytes);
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
        let bytes = wire.len();
        let (outcome, stored) = entry.request_cancel(wire, expires, generation);
        if stored {
            self.track(entry, generation, expires, bytes);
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

    pub fn forget(&mut self, entry: &Arc<Entry>) {
        self.expiry.retain(|record| {
            let expiry = &record.0;
            if !Arc::ptr_eq(&expiry.entry, entry) {
                return true;
            }
            self.published_bytes = self.published_bytes.saturating_sub(expiry.bytes);
            expiry.entry.expire(expiry.generation);
            false
        });
    }

    fn next(&mut self, ttl: Duration) -> (u64, Instant) {
        self.generation = self.generation.wrapping_add(1);
        (self.generation, Instant::now() + ttl)
    }

    pub fn published_bytes(&self) -> usize {
        self.published_bytes
    }

    pub fn take_stale_generations(&mut self) -> usize {
        std::mem::take(&mut self.stale_generations)
    }

    fn track(&mut self, entry: Arc<Entry>, generation: u64, at: Instant, bytes: usize) {
        self.published_bytes = self.published_bytes.saturating_add(bytes);
        self.expiry.push(Reverse(Expiry {
            at,
            generation,
            bytes,
            entry,
        }));
    }

    fn expire_one(&mut self) -> Option<ExpiredResult> {
        while let Some(Reverse(expiry)) = self.expiry.pop() {
            // 每次 track 恰好对应一次 pop，无论条目是否已被更新的 generation
            // 取代，都要在这里把它当初计入的字节还回去。
            self.published_bytes = self.published_bytes.saturating_sub(expiry.bytes);
            if expiry.entry.expire(expiry.generation) {
                return Some(ExpiredResult {
                    id: expiry.entry.id,
                    generation: expiry.generation,
                    entry: expiry.entry,
                });
            }
            self.stale_generations += 1;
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
