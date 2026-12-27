//! Redis Streams 消费组后台协程：负责 `XGROUP CREATE`、`XAUTOCLAIM` 崩溃接管、`XREADGROUP` 攒批落库与 `XACK` 确认。

use crate::batch_ingest::flush_engine::{FlushEngine, TrackedItem};
use crate::batch_ingest::redis_buffer::RedisPipelineInner;
use crate::batch_ingest::redis_protocol::{RedisStreamEntry, RedisStreamEnvelope};
use crate::batch_ingest::{BatchIngestError, DeadLetterKind, DeadLetterPolicy};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Instant;

struct PendingRecord<T> {
    id: String,
    item: T,
    seen_at: Instant,
}

pub(crate) async fn run_redis_consumer<T: Clone + Send + 'static>(
    inner: Arc<RedisPipelineInner<T>>,
    engine: FlushEngine<T>,
) {
    let mut group_ready = false;
    let mut pending: Vec<PendingRecord<T>> = Vec::new();
    let mut pending_bytes = 0_usize;
    let mut claim_cursor = "0-0".to_owned();

    loop {
        if inner.closed.load(Ordering::Acquire) {
            fail_flush_waiters(&inner);
            return;
        }

        let draining = inner.draining.load(Ordering::Acquire);
        let paused = draining || inner.is_background_draining();
        let flush_requested = !inner.flush_waiters.lock().is_empty();

        // 排空或预排空暂停期间禁止创建消费组、XAUTOCLAIM 接管或 XREADGROUP 领取新消息，仅结清本机已取批次。
        if !paused {
            if !group_ready {
                group_ready = ensure_consumer_group(&inner).await;
                if !group_ready {
                    wait_poll_or_drain(&inner, inner.config.redis_poll_interval).await;
                    continue;
                }
            }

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

            let still_active =
                !inner.draining.load(Ordering::Acquire) && !inner.is_background_draining();
            let block = if !still_active || flush_requested || !pending.is_empty() {
                None
            } else {
                Some(inner.config.redis_poll_interval)
            };
            if still_active && pending.len() < inner.config.max_batch_items {
                let to_read = inner.config.max_batch_items - pending.len();
                let read = inner.transport.xreadgroup(
                    &inner.stream_key,
                    &inner.group,
                    &inner.consumer,
                    to_read,
                    block,
                );
                let result = if let Some(bg) = &inner.background_drain {
                    tokio::select! {
                        biased;
                        () = bg.draining() => None,
                        res = read => Some(res),
                    }
                } else {
                    Some(read.await)
                };
                match result {
                    Some(Ok(entries)) => {
                        ingest_stream_entries(&inner, entries, &mut pending, &mut pending_bytes)
                            .await;
                    }
                    Some(Err(error)) => {
                        tracing::warn!(pipeline = %inner.pipeline, error = %error, "redis XREADGROUP failed");
                        if inner.draining.load(Ordering::Acquire) {
                            break;
                        }
                        wait_poll_or_drain(&inner, inner.config.redis_poll_interval).await;
                    }
                    None => {}
                }
            }
        }

        let draining = inner.draining.load(Ordering::Acquire);
        let paused = draining || inner.is_background_draining();

        inner.counters.set_buffered(pending.len(), pending_bytes);
        let timed_out = pending
            .first()
            .is_some_and(|first| first.seen_at.elapsed() >= inner.config.flush_interval);
        let should_flush = !pending.is_empty()
            && (paused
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
            if inner.draining.load(Ordering::Acquire) {
                inner.closed.store(true, Ordering::Release);
                return;
            }
            if let Some(bg) = inner
                .background_drain
                .as_ref()
                .filter(|bg| bg.is_draining())
            {
                tokio::select! {
                    () = bg.wait_resumed() => {}
                    () = inner.wake.notified() => {}
                }
            }
        } else if !should_flush {
            let wait = pending
                .first()
                .map_or(inner.config.redis_poll_interval, |first| {
                    (first.seen_at + inner.config.flush_interval)
                        .saturating_duration_since(Instant::now())
                })
                .min(inner.config.redis_poll_interval);
            wait_poll_or_drain(&inner, wait).await;
        }
    }
    resolve_flush_waiters(&inner);
    inner.closed.store(true, Ordering::Release);
}

async fn wait_poll_or_drain<T: Clone + Send + 'static>(
    inner: &RedisPipelineInner<T>,
    wait: std::time::Duration,
) {
    if let Some(bg) = &inner.background_drain {
        tokio::select! {
            () = inner.wake.notified() => {}
            () = bg.draining() => {}
            () = tokio::time::sleep(wait) => {}
        }
    } else {
        tokio::select! {
            () = inner.wake.notified() => {}
            () = tokio::time::sleep(wait) => {}
        }
    }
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
                    // 防丢策略下禁止静默确认无法解码的损坏记录，保留在 PEL 供人工排查。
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

async fn flush_pending_records<T: Clone + Send + 'static>(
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
