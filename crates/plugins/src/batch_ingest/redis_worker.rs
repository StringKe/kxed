//! Redis Streams 消费组后台协程：负责 `XGROUP CREATE`、`XAUTOCLAIM` 崩溃接管、`XREADGROUP` 攒批落库与 `XACK` 确认。

use crate::batch_ingest::flush_engine::FlushEngine;
use crate::batch_ingest::redis_buffer::RedisPipelineInner;
use crate::batch_ingest::redis_protocol::{RedisStreamEntry, RedisStreamEnvelope};
use crate::batch_ingest::{BackpressurePolicy, BatchIngestError};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Instant;
use tokio_util::sync::CancellationToken;

struct PendingRecord<T> {
    id: String,
    item: T,
    seen_at: Instant,
}

pub(crate) async fn run_redis_consumer<T: Clone + Send + 'static>(
    inner: Arc<RedisPipelineInner<T>>,
    engine: FlushEngine<T>,
) {
    let mut group_ready = ensure_consumer_group(&inner).await;
    let mut pending: Vec<PendingRecord<T>> = Vec::new();
    let mut pending_bytes = 0_usize;
    let mut claim_cursor = "0-0".to_owned();

    loop {
        if inner.closed.load(Ordering::Acquire) {
            fail_flush_waiters(&inner);
            return;
        }
        if !group_ready {
            group_ready = ensure_consumer_group(&inner).await;
            if !group_ready {
                if inner.draining.load(Ordering::Acquire) {
                    fail_flush_waiters(&inner);
                    return;
                }
                tokio::time::sleep(inner.config.redis_poll_interval).await;
                continue;
            }
        }

        let draining = inner.draining.load(Ordering::Acquire);
        let flush_requested = !inner.flush_waiters.lock().is_empty();
        let slots = inner
            .config
            .max_batch_items
            .saturating_sub(pending.len())
            .max(1);

        claim_idle_entries(
            &inner,
            &mut claim_cursor,
            slots,
            &mut pending,
            &mut pending_bytes,
        )
        .await;

        let block = if draining || flush_requested || !pending.is_empty() {
            None
        } else {
            Some(inner.config.redis_poll_interval)
        };
        if pending.len() < inner.config.max_batch_items {
            let to_read = inner.config.max_batch_items - pending.len();
            match inner
                .transport
                .xreadgroup(
                    &inner.stream_key,
                    &inner.group,
                    &inner.consumer,
                    to_read,
                    block,
                )
                .await
            {
                Ok(entries) => {
                    ingest_stream_entries(&inner, entries, &mut pending, &mut pending_bytes).await;
                }
                Err(error) => {
                    tracing::warn!(pipeline = %inner.pipeline, error = %error, "redis XREADGROUP failed");
                    if draining {
                        break;
                    }
                    tokio::time::sleep(inner.config.redis_poll_interval).await;
                }
            }
        }

        inner.counters.set_buffered(pending.len(), pending_bytes);
        let timed_out = pending
            .first()
            .is_some_and(|first| first.seen_at.elapsed() >= inner.config.flush_interval);
        let should_flush = !pending.is_empty()
            && (draining
                || flush_requested
                || pending.len() >= inner.config.max_batch_items
                || pending_bytes >= inner.config.max_batch_bytes
                || timed_out);

        if should_flush {
            let drain_deadline = *inner.drain_deadline.lock();
            flush_pending_records(
                &inner,
                &engine,
                &mut pending,
                &mut pending_bytes,
                drain_deadline,
            )
            .await;
        }

        if pending.is_empty() {
            resolve_flush_waiters(&inner);
            if draining {
                inner.closed.store(true, Ordering::Release);
                return;
            }
        } else if !should_flush {
            let wait = pending
                .first()
                .map_or(inner.config.redis_poll_interval, |first| {
                    (first.seen_at + inner.config.flush_interval)
                        .saturating_duration_since(Instant::now())
                })
                .min(inner.config.redis_poll_interval);
            tokio::select! {
                () = inner.wake.notified() => {}
                () = tokio::time::sleep(wait) => {}
            }
        }
    }
    resolve_flush_waiters(&inner);
    inner.closed.store(true, Ordering::Release);
}

async fn ensure_consumer_group<T: Clone + Send + 'static>(inner: &RedisPipelineInner<T>) -> bool {
    match inner
        .transport
        .xgroup_create_mkstream(&inner.stream_key, &inner.group)
        .await
    {
        Ok(()) => true,
        Err(error) => {
            tracing::warn!(pipeline = %inner.pipeline, error = %error, "redis XGROUP CREATE failed");
            false
        }
    }
}

async fn claim_idle_entries<T: Clone + Send + 'static>(
    inner: &RedisPipelineInner<T>,
    cursor: &mut String,
    count: usize,
    pending: &mut Vec<PendingRecord<T>>,
    pending_bytes: &mut usize,
) {
    let Ok(claimed) = inner
        .transport
        .xautoclaim(
            &inner.stream_key,
            &inner.group,
            &inner.consumer,
            inner.config.redis_claim_idle_timeout,
            cursor,
            count,
        )
        .await
    else {
        return;
    };
    *cursor = if claimed.next_cursor.is_empty() {
        "0-0".to_owned()
    } else {
        claimed.next_cursor
    };
    if !claimed.deleted_ids.is_empty() {
        let _ = inner
            .transport
            .xack(&inner.stream_key, &inner.group, &claimed.deleted_ids)
            .await;
    }
    ingest_stream_entries(inner, claimed.entries, pending, pending_bytes).await;
}

async fn ingest_stream_entries<T: Clone + Send + 'static>(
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
            Err(error) => {
                inner.counters.record_dead_letter(1);
                tracing::error!(
                    pipeline = %inner.pipeline,
                    stream_id = %entry.id,
                    error = %error,
                    "corrupted redis stream record skipped and acknowledged"
                );
                bad_ids.push(entry.id);
            }
        }
    }
    if !bad_ids.is_empty() {
        let _ = inner
            .transport
            .xack(&inner.stream_key, &inner.group, &bad_ids)
            .await;
    }
}

async fn flush_pending_records<T: Clone + Send + 'static>(
    inner: &RedisPipelineInner<T>,
    engine: &FlushEngine<T>,
    pending: &mut Vec<PendingRecord<T>>,
    pending_bytes: &mut usize,
    drain_deadline: Option<Instant>,
) {
    let batch = std::mem::take(pending);
    let ids: Vec<String> = batch.iter().map(|record| record.id.clone()).collect();
    let items: Vec<T> = batch.into_iter().map(|record| record.item).collect();
    let _ = engine.flush_batch(items, drain_deadline).await;
    *pending_bytes = 0;
    inner.counters.set_buffered(0, 0);
    if let Err(error) = inner
        .transport
        .xack(&inner.stream_key, &inner.group, &ids)
        .await
    {
        tracing::warn!(pipeline = %inner.pipeline, count = ids.len(), error = %error, "redis XACK after batch flush failed");
    }
}

pub(crate) async fn ensure_stream_capacity<T: Clone + Send + 'static>(
    inner: &RedisPipelineInner<T>,
    add_items: usize,
    limit: Instant,
    cancellation: Option<&CancellationToken>,
) -> Result<(), BatchIngestError> {
    loop {
        if inner.draining.load(Ordering::Acquire) {
            inner.counters.record_enqueue("draining", add_items as u64);
            return Err(BatchIngestError::Draining {
                pipeline: inner.pipeline.clone(),
            });
        }
        let len = inner
            .transport
            .xlen(&inner.stream_key)
            .await
            .map_err(|message| BatchIngestError::BackendUnavailable {
                pipeline: inner.pipeline.clone(),
                message,
            })?;
        if len.saturating_add(add_items) <= inner.config.redis_stream_max_len {
            return Ok(());
        }
        if inner.config.backpressure == BackpressurePolicy::Reject {
            inner
                .counters
                .record_enqueue("overloaded", add_items as u64);
            return Err(BatchIngestError::Overloaded {
                pipeline: inner.pipeline.clone(),
                buffered_items: len,
                buffered_bytes: 0,
            });
        }
        if Instant::now() >= limit {
            inner.counters.record_enqueue("timeout", add_items as u64);
            return Err(BatchIngestError::DeadlineExceeded {
                pipeline: inner.pipeline.clone(),
            });
        }
        let pause = inner
            .config
            .redis_poll_interval
            .min(limit.saturating_duration_since(Instant::now()));
        if let Some(token) = cancellation {
            tokio::select! {
                () = token.cancelled() => {
                    inner.counters.record_enqueue("cancelled", add_items as u64);
                    return Err(BatchIngestError::DeadlineExceeded { pipeline: inner.pipeline.clone() });
                }
                () = tokio::time::sleep(pause) => {}
            }
        } else {
            tokio::time::sleep(pause).await;
        }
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
