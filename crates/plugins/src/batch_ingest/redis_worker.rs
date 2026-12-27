//! Redis Streams 消费组后台协程：负责 `XGROUP CREATE`、`XAUTOCLAIM` 崩溃接管、`XREADGROUP` 攒批落库与 `XACK` 确认。

use crate::batch_ingest::flush_engine::FlushEngine;
use crate::batch_ingest::redis_buffer::RedisPipelineInner;
use crate::batch_ingest::redis_protocol::RedisStreamEntry;
pub(crate) use crate::batch_ingest::redis_worker_flush::fail_flush_waiters;
use crate::batch_ingest::redis_worker_flush::{
    PendingRecord, flush_pending_records, ingest_stream_entries, resolve_flush_waiters,
};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Instant;
use tokio_util::sync::CancellationToken;

fn is_paused<T: Clone + Send + 'static>(inner: &RedisPipelineInner<T>) -> bool {
    inner.draining.load(Ordering::Acquire) || inner.is_background_draining()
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

        let paused = is_paused(&inner);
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

            // 等待建组返回期间可能已进入停领/停机，跨等待点必须复查，避免退出后仍发起 XAUTOCLAIM。
            if !is_paused(&inner) {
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
            }

            let still_active = !is_paused(&inner);
            let block = if !still_active || flush_requested || !pending.is_empty() {
                None
            } else {
                Some(inner.config.redis_poll_interval)
            };
            if still_active && pending.len() < inner.config.max_batch_items {
                let to_read = inner.config.max_batch_items - pending.len();
                let cancel = CancellationToken::new();
                let watcher = spawn_pause_cancel_watcher(Arc::clone(&inner), cancel.clone());
                let result = inner
                    .transport
                    .xreadgroup_cancellable(
                        &inner.stream_key,
                        &inner.group,
                        &inner.consumer,
                        to_read,
                        block,
                        cancel.clone(),
                    )
                    .await;
                cancel.cancel();
                watcher.abort();
                match result {
                    Ok(entries) => {
                        // 停领时还挂着的读取拿到的消息不处理、不 ACK，推进 PEL 空闲时间以便其他实例尽快接手。
                        if is_paused(&inner) {
                            release_unprocessed_entries(&inner, &entries).await;
                        } else {
                            ingest_stream_entries(
                                &inner,
                                entries,
                                &mut pending,
                                &mut pending_bytes,
                            )
                            .await;
                        }
                    }
                    Err(error) => {
                        tracing::warn!(pipeline = %inner.pipeline, error = %error, "redis XREADGROUP failed");
                        if inner.draining.load(Ordering::Acquire) {
                            break;
                        }
                        if !is_paused(&inner) {
                            wait_poll_or_drain(&inner, inner.config.redis_poll_interval).await;
                        }
                    }
                }
            }
        }

        let paused = is_paused(&inner);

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
    if is_paused(inner) {
        release_unprocessed_entries(inner, &claimed.entries).await;
        return;
    }
    if !claimed.deleted_ids.is_empty() {
        let _ = inner
            .transport
            .xack(&inner.stream_key, &inner.group, &claimed.deleted_ids)
            .await;
    }
    ingest_stream_entries(inner, claimed.entries, pending, pending_bytes).await;
}

fn spawn_pause_cancel_watcher<T: Clone + Send + 'static>(
    inner: Arc<RedisPipelineInner<T>>,
    cancel: CancellationToken,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        if is_paused(&inner) {
            cancel.cancel();
            return;
        }
        let wake_paused = async {
            loop {
                inner.wake.notified().await;
                if is_paused(&inner) {
                    break;
                }
            }
        };
        if let Some(bg) = &inner.background_drain {
            tokio::select! {
                biased;
                () = cancel.cancelled() => {}
                () = bg.draining() => cancel.cancel(),
                () = wake_paused => cancel.cancel(),
            }
        } else {
            tokio::select! {
                biased;
                () = cancel.cancelled() => {}
                () = wake_paused => cancel.cancel(),
            }
        }
    })
}

async fn release_unprocessed_entries<T: Clone + Send + 'static>(
    inner: &RedisPipelineInner<T>,
    entries: &[RedisStreamEntry],
) {
    if entries.is_empty() {
        return;
    }
    let ids: Vec<String> = entries.iter().map(|entry| entry.id.clone()).collect();
    if let Err(error) = inner
        .transport
        .release_pending(
            &inner.stream_key,
            &inner.group,
            &inner.consumer,
            &ids,
            inner.config.redis_claim_idle_timeout,
        )
        .await
    {
        tracing::warn!(
            pipeline = %inner.pipeline,
            count = ids.len(),
            error = %error,
            "failed to advance PEL idle time for unprocessed entries during drain"
        );
    }
}
