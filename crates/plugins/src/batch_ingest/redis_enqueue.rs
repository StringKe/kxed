//! Redis Streams 批量原子入队与背压等待循环。

use crate::batch_ingest::redis_buffer::RedisPipelineInner;
use crate::batch_ingest::redis_protocol::RedisBatchAddOutcome;
use crate::batch_ingest::{BackpressurePolicy, BatchIngestError};
use std::sync::atomic::Ordering;
use std::time::Instant;
use tokio_util::sync::CancellationToken;

pub(crate) async fn enqueue_entries_with_backpressure<T: Clone + Send + 'static>(
    inner: &RedisPipelineInner<T>,
    entries: &[Vec<(String, String)>],
    limit: Instant,
    cancellation: Option<&CancellationToken>,
) -> Result<Vec<String>, BatchIngestError> {
    let add_items = entries.len();
    loop {
        if inner.draining.load(Ordering::Acquire) {
            inner.counters.record_enqueue("draining", add_items as u64);
            return Err(BatchIngestError::Draining {
                pipeline: inner.pipeline.clone(),
            });
        }
        if inner.closed.load(Ordering::Acquire) {
            inner.counters.record_enqueue("closed", add_items as u64);
            return Err(BatchIngestError::Closed {
                pipeline: inner.pipeline.clone(),
            });
        }
        match inner
            .transport
            .xadd_batch_if_capacity(
                &inner.stream_key,
                inner.config.redis_stream_max_len,
                entries,
            )
            .await
        {
            Ok(RedisBatchAddOutcome::Added(ids)) => return Ok(ids),
            Ok(RedisBatchAddOutcome::Full { current_len }) => {
                if inner.config.backpressure == BackpressurePolicy::Reject {
                    inner
                        .counters
                        .record_enqueue("overloaded", add_items as u64);
                    return Err(BatchIngestError::Overloaded {
                        pipeline: inner.pipeline.clone(),
                        buffered_items: current_len,
                        buffered_bytes: 0,
                    });
                }
                wait_before_retry(inner, add_items as u64, limit, cancellation).await?;
            }
            Err(message) => {
                inner
                    .counters
                    .record_enqueue("unavailable", add_items as u64);
                return Err(BatchIngestError::BackendUnavailable {
                    pipeline: inner.pipeline.clone(),
                    message,
                });
            }
        }
    }
}

async fn wait_before_retry<T: Clone + Send + 'static>(
    inner: &RedisPipelineInner<T>,
    add_items: u64,
    limit: Instant,
    cancellation: Option<&CancellationToken>,
) -> Result<(), BatchIngestError> {
    let now = Instant::now();
    if now >= limit {
        inner.counters.record_enqueue("timeout", add_items);
        return Err(BatchIngestError::DeadlineExceeded {
            pipeline: inner.pipeline.clone(),
        });
    }
    let pause = inner
        .config
        .redis_poll_interval
        .min(limit.saturating_duration_since(now));
    if let Some(token) = cancellation {
        if token.is_cancelled() {
            inner.counters.record_enqueue("cancelled", add_items);
            return Err(BatchIngestError::DeadlineExceeded {
                pipeline: inner.pipeline.clone(),
            });
        }
        tokio::select! {
            biased;
            () = token.cancelled() => {
                inner.counters.record_enqueue("cancelled", add_items);
                Err(BatchIngestError::DeadlineExceeded {
                    pipeline: inner.pipeline.clone(),
                })
            }
            () = tokio::time::sleep(pause) => Ok(()),
        }
    } else {
        tokio::time::sleep(pause).await;
        Ok(())
    }
}
