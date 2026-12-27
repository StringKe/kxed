//! 内存模拟共享 Redis Streams 传输层与测试用订单 Sink / 死信收集器。

use async_trait::async_trait;
use kxed_core::AppCtx;
use kxed_plugins::batch_ingest::{
    BatchDeadLetterSink, BatchFlushError, BatchSink, DeadLetterKind, DeadLetterReason,
    RedisAutoClaimReply, RedisBatchAddOutcome, RedisStreamEntry, RedisStreamTransport,
};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, VecDeque};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct OrderEvent {
    pub(crate) id: u64,
    pub(crate) poisoned: bool,
}

#[derive(Clone)]
struct StoredEntry {
    id: String,
    fields: BTreeMap<String, String>,
}

struct PendingEntry {
    entry: StoredEntry,
    owner: String,
    delivered_at: Instant,
}

#[derive(Default)]
struct StreamState {
    next_seq: u64,
    group_created: bool,
    entries: VecDeque<StoredEntry>,
    next_deliver_idx: usize,
    pel: BTreeMap<String, PendingEntry>,
    acked_ids: Vec<String>,
    last_max_len: Option<usize>,
    batch_add_calls: usize,
    single_add_calls: usize,
    delete_on_ack: bool,
}

#[derive(Clone, Default)]
pub(crate) struct SimulatedRedisStream {
    state: Arc<Mutex<StreamState>>,
    pub(crate) append_gate: Option<Arc<tokio::sync::Barrier>>,
}

impl SimulatedRedisStream {
    async fn synchronize_writers(&self) {
        if let Some(gate) = &self.append_gate {
            gate.wait().await;
        }
    }

    pub(crate) fn with_delete_on_ack() -> Self {
        let stream = Self::default();
        stream.state.lock().delete_on_ack = true;
        stream
    }
    pub(crate) fn inject_raw(&self, fields: BTreeMap<String, String>) -> String {
        let mut state = self.state.lock();
        state.next_seq += 1;
        let id = format!("{}-0", state.next_seq);
        state.entries.push_back(StoredEntry {
            id: id.clone(),
            fields,
        });
        id
    }

    pub(crate) fn simulate_crashed_consumer_read(
        &self,
        consumer: &str,
        count: usize,
    ) -> Vec<String> {
        let mut state = self.state.lock();
        let mut claimed = Vec::new();
        let now = Instant::now();
        while claimed.len() < count && state.next_deliver_idx < state.entries.len() {
            let entry = state.entries[state.next_deliver_idx].clone();
            state.next_deliver_idx += 1;
            claimed.push(entry.id.clone());
            state.pel.insert(
                entry.id.clone(),
                PendingEntry {
                    entry,
                    owner: consumer.to_owned(),
                    delivered_at: now,
                },
            );
        }
        claimed
    }

    pub(crate) fn age_pending_entries(&self, by: Duration) {
        let mut state = self.state.lock();
        for pending in state.pel.values_mut() {
            pending.delivered_at = Instant::now().checked_sub(by).unwrap_or_else(Instant::now);
        }
    }

    pub(crate) fn pending_len(&self) -> usize {
        self.state.lock().pel.len()
    }

    pub(crate) fn pending_owner(&self, id: &str) -> Option<String> {
        self.state
            .lock()
            .pel
            .get(id)
            .map(|entry| entry.owner.clone())
    }

    pub(crate) fn acked_count(&self) -> usize {
        self.state.lock().acked_ids.len()
    }

    pub(crate) fn last_max_len(&self) -> Option<usize> {
        self.state.lock().last_max_len
    }

    pub(crate) fn is_group_created(&self) -> bool {
        self.state.lock().group_created
    }

    pub(crate) fn batch_add_calls(&self) -> usize {
        self.state.lock().batch_add_calls
    }

    pub(crate) fn single_add_calls(&self) -> usize {
        self.state.lock().single_add_calls
    }

    pub(crate) fn stream_len(&self) -> usize {
        self.state.lock().entries.len()
    }
}

#[async_trait]
impl RedisStreamTransport for SimulatedRedisStream {
    async fn xadd_capped(
        &self,
        _stream_key: &str,
        max_len: usize,
        fields: Vec<(String, String)>,
    ) -> Result<String, String> {
        self.synchronize_writers().await;
        let mut state = self.state.lock();
        state.single_add_calls += 1;
        state.last_max_len = Some(max_len);
        state.next_seq += 1;
        let id = format!("{}-0", state.next_seq);
        state.entries.push_back(StoredEntry {
            id: id.clone(),
            fields: fields.into_iter().collect(),
        });
        while state.entries.len() > max_len {
            state.entries.pop_front();
            state.next_deliver_idx = state.next_deliver_idx.saturating_sub(1);
        }
        Ok(id)
    }

    async fn xadd_batch_if_capacity(
        &self,
        _stream_key: &str,
        max_len: usize,
        entries: &[Vec<(String, String)>],
    ) -> Result<RedisBatchAddOutcome, String> {
        self.synchronize_writers().await;
        let mut state = self.state.lock();
        state.last_max_len = Some(max_len);
        state.batch_add_calls += 1;
        let current_len = state.entries.len();
        if current_len.saturating_add(entries.len()) > max_len {
            return Ok(RedisBatchAddOutcome::Full { current_len });
        }
        let mut ids = Vec::with_capacity(entries.len());
        for fields in entries {
            state.next_seq += 1;
            let id = format!("{}-0", state.next_seq);
            state.entries.push_back(StoredEntry {
                id: id.clone(),
                fields: fields.iter().cloned().collect(),
            });
            ids.push(id);
        }
        Ok(RedisBatchAddOutcome::Added(ids))
    }

    async fn xgroup_create_mkstream(&self, _stream_key: &str, _group: &str) -> Result<(), String> {
        self.state.lock().group_created = true;
        Ok(())
    }

    async fn xreadgroup(
        &self,
        _stream_key: &str,
        _group: &str,
        consumer: &str,
        count: usize,
        block: Option<Duration>,
    ) -> Result<Vec<RedisStreamEntry>, String> {
        let take_now = || {
            let mut state = self.state.lock();
            let mut out = Vec::new();
            let now = Instant::now();
            while out.len() < count && state.next_deliver_idx < state.entries.len() {
                let entry = state.entries[state.next_deliver_idx].clone();
                state.next_deliver_idx += 1;
                state.pel.insert(
                    entry.id.clone(),
                    PendingEntry {
                        entry: entry.clone(),
                        owner: consumer.to_owned(),
                        delivered_at: now,
                    },
                );
                out.push(RedisStreamEntry {
                    id: entry.id,
                    fields: entry.fields,
                });
            }
            out
        };
        let first = take_now();
        if !first.is_empty() || block.is_none() {
            return Ok(first);
        }
        if let Some(wait) = block {
            tokio::time::sleep(wait.min(Duration::from_millis(15))).await;
        }
        Ok(take_now())
    }

    async fn xautoclaim(
        &self,
        _stream_key: &str,
        _group: &str,
        consumer: &str,
        min_idle: Duration,
        _start_cursor: &str,
        count: usize,
    ) -> Result<RedisAutoClaimReply, String> {
        let mut state = self.state.lock();
        let now = Instant::now();
        let mut entries = Vec::new();
        for pending in state.pel.values_mut() {
            if entries.len() >= count {
                break;
            }
            if now.duration_since(pending.delivered_at) >= min_idle {
                pending.owner = consumer.to_owned();
                pending.delivered_at = now;
                entries.push(RedisStreamEntry {
                    id: pending.entry.id.clone(),
                    fields: pending.entry.fields.clone(),
                });
            }
        }
        Ok(RedisAutoClaimReply {
            next_cursor: "0-0".to_owned(),
            entries,
            deleted_ids: Vec::new(),
        })
    }

    async fn xack(&self, _stream_key: &str, _group: &str, ids: &[String]) -> Result<u64, String> {
        let mut state = self.state.lock();
        let mut removed = 0_u64;
        for id in ids {
            if state.pel.remove(id).is_some() {
                state.acked_ids.push(id.clone());
                removed += 1;
                if state.delete_on_ack {
                    let mut idx = 0;
                    let mut removed_before_cursor = 0;
                    let cursor = state.next_deliver_idx;
                    state.entries.retain(|entry| {
                        let keep = entry.id != *id;
                        if !keep && idx < cursor {
                            removed_before_cursor += 1;
                        }
                        idx += 1;
                        keep
                    });
                    state.next_deliver_idx = cursor.saturating_sub(removed_before_cursor);
                }
            }
        }
        Ok(removed)
    }

    async fn xlen(&self, _stream_key: &str) -> Result<usize, String> {
        Ok(self.state.lock().entries.len())
    }
}

#[derive(Clone, Default)]
pub(crate) struct OrderSink {
    pub(crate) flushed: Arc<Mutex<Vec<u64>>>,
}

#[async_trait]
impl BatchSink<OrderEvent> for OrderSink {
    async fn flush(&self, _ctx: &AppCtx, batch: Vec<OrderEvent>) -> Result<(), BatchFlushError> {
        if batch.iter().any(|item| item.poisoned) {
            return Err(BatchFlushError::poisoned("poison order"));
        }
        self.flushed
            .lock()
            .extend(batch.into_iter().map(|item| item.id));
        Ok(())
    }
}

#[derive(Clone, Default)]
pub(crate) struct OrderDeadLetter {
    pub(crate) items: Arc<Mutex<Vec<(u64, DeadLetterKind)>>>,
    pub(crate) record_ids: Arc<Mutex<Vec<Option<String>>>>,
    fail_writes: Arc<AtomicBool>,
    attempts: Arc<AtomicUsize>,
}

impl OrderDeadLetter {
    pub(crate) fn set_fail_writes(&self, fail: bool) {
        self.fail_writes.store(fail, Ordering::Release);
    }

    pub(crate) fn attempts(&self) -> usize {
        self.attempts.load(Ordering::Acquire)
    }
}

#[async_trait]
impl BatchDeadLetterSink<OrderEvent> for OrderDeadLetter {
    async fn record(
        &self,
        _ctx: &AppCtx,
        item: OrderEvent,
        reason: DeadLetterReason,
    ) -> Result<(), String> {
        self.attempts.fetch_add(1, Ordering::AcqRel);
        if self.fail_writes.load(Ordering::Acquire) {
            return Err("dead letter store unavailable".to_owned());
        }
        self.items.lock().push((item.id, reason.kind));
        self.record_ids.lock().push(reason.record_id);
        Ok(())
    }
}
