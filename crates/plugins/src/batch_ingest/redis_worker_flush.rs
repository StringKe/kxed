//! Redis Streams 消费组批次解码、冲刷落库与结束 `flush_waiters` 等待的辅助函数。

use crate::batch_ingest::flush_engine::{FlushEngine, TrackedItem};
use crate::batch_ingest::redis_buffer::RedisPipelineInner;
use crate::batch_ingest::redis_protocol::{RedisStreamEntry, RedisStreamEnvelope};
use crate::batch_ingest::{BatchIngestError, DeadLetterKind, DeadLetterPolicy};
use std::time::Instant;

pub(super) struct PendingRecord<T> {
    pub(super) id: String,
    pub(super) item: T,
    pub(super) seen_at: Instant,
}

pub(super) async fn ingest_stream_entries<T: Clone + Send + 'static>(
    inner: &RedisPipelineInner<T>,
    entries: Vec<RedisStreamEntry>,
    pending: &mut Vec<PendingRecord<T>>,
    pending_bytes: &mut usize,
) {
    let mut bad_ids = Vec::new();
    let now = Instant::now();
    for entry in entries {
        match RedisStreamEnvelope::from_fields(&entry.fields)
            .and_then(|env| Ok((inner.codec.decode(&env.payload)?, env.estimated_bytes)))
        {
            Ok((item, bytes)) => {
                *pending_bytes = pending_bytes.saturating_add(bytes);
                pending.push(PendingRecord {
                    id: entry.id,
                    item,
                    seen_at: now,
                });
            }
            Err(error) => match inner.config.dead_letter_policy {
                DeadLetterPolicy::LogAndDrop => {
                    inner.counters.record_dead_letter(1);
                    tracing::error!(
                        pipeline = %inner.pipeline,
                        stream_key = %inner.stream_key,
                        stream_id = %entry.id,
                        kind = ?DeadLetterKind::Corrupted,
                        error = %error,
                        "corrupted redis stream record skipped and acknowledged"
                    );
                    bad_ids.push(entry.id);
                }
                DeadLetterPolicy::RequireSink => {
                    tracing::error!(
                        pipeline = %inner.pipeline,
                        stream_key = %inner.stream_key,
                        stream_id = %entry.id,
                        kind = ?DeadLetterKind::Corrupted,
                        error = %error,
                        "corrupted redis stream record left unacknowledged (dead_letter_policy = require_sink)"
                    );
                }
            },
        }
    }
    if !bad_ids.is_empty() {
        let _ = inner
            .transport
            .xack(&inner.stream_key, &inner.group, &bad_ids)
            .await;
    }
}

pub(super) async fn flush_pending_records<T: Clone + Send + 'static>(
    inner: &RedisPipelineInner<T>,
    engine: &FlushEngine<T>,
    pending: &mut Vec<PendingRecord<T>>,
    pending_bytes: &mut usize,
    drain_deadline: Option<Instant>,
) {
    let _batch = inner
        .background_drain
        .as_ref()
        .map(kxed_core::plugin::BackgroundDrain::enter_batch);
    let batch = std::mem::take(pending);
    let total_count = batch.len();
    let tracked = batch
        .into_iter()
        .enumerate()
        .map(|(index, record)| TrackedItem {
            index,
            record_id: Some(record.id),
            item: record.item,
        })
        .collect();
    let outcome = engine.flush_tracked(tracked, drain_deadline).await;
    *pending_bytes = 0;
    inner.counters.set_buffered(0, 0);
    if outcome.unacked_dead_letter_items > 0 {
        tracing::warn!(
            pipeline = %inner.pipeline,
            stream_key = %inner.stream_key,
            total_count,
            acked_count = outcome.ackable_ids.len(),
            unacked_count = outcome.unacked_dead_letter_items,
            "leaving redis stream records unacknowledged in PEL after dead letter failure or policy refusal"
        );
    }
    if outcome.ackable_ids.is_empty() {
        return;
    }
    if let Err(error) = inner
        .transport
        .xack(&inner.stream_key, &inner.group, &outcome.ackable_ids)
        .await
    {
        tracing::warn!(
            pipeline = %inner.pipeline,
            count = outcome.ackable_ids.len(),
            error = %error,
            "redis XACK after batch flush failed"
        );
    }
}

pub(crate) fn resolve_flush_waiters<T: Clone + Send + 'static>(inner: &RedisPipelineInner<T>) {
    for waiter in inner.flush_waiters.lock().drain(..) {
        let _ = waiter.send(Ok(()));
    }
}

pub(crate) fn fail_flush_waiters<T: Clone + Send + 'static>(inner: &RedisPipelineInner<T>) {
    for waiter in inner.flush_waiters.lock().drain(..) {
        let _ = waiter.send(Err(BatchIngestError::Closed {
            pipeline: inner.pipeline.clone(),
        }));
    }
}
