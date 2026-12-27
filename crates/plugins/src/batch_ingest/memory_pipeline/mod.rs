//! 进程内有界内存攒批管道：支持条数/字节/时间三触发刷批、Reject/Wait 双背压策略与停机有界排空。

mod state;
#[cfg(test)]
mod state_tests;
mod worker;
#[cfg(test)]
mod worker_tests;

use crate::batch_ingest::flush_engine::FlushEngine;
use crate::batch_ingest::metrics::{BatchIngestMetricsSnapshot, PipelineCounters};
use crate::batch_ingest::{
    BackpressurePolicy, BatchDeadLetterSink, BatchIngestConfig, BatchIngestError, BatchSink,
    DeadLetterPolicy,
};
use kxed_core::AppCtx;
use parking_lot::Mutex;
use state::{BufferState, check_accepting, effective_wait_deadline, measure_items, push_measured};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::{Notify, oneshot};
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

struct MemoryInner<T: Clone + Send + 'static> {
    pipeline: String,
    config: BatchIngestConfig,
    sink: Arc<dyn BatchSink<T>>,
    counters: Arc<PipelineCounters>,
    state: Mutex<BufferState<T>>,
    has_data: Notify,
    has_space: Notify,
}

/// 进程内有界内存攒批运行时。
pub(crate) struct MemoryPipeline<T: Clone + Send + 'static> {
    inner: Arc<MemoryInner<T>>,
    worker: tokio::sync::Mutex<Option<JoinHandle<()>>>,
}

impl<T: Clone + Send + 'static> MemoryPipeline<T> {
    pub(crate) fn spawn(
        pipeline: String,
        config: BatchIngestConfig,
        sink: Arc<dyn BatchSink<T>>,
        dead_letter: Option<Arc<dyn BatchDeadLetterSink<T>>>,
        ctx: AppCtx,
    ) -> Self {
        let counters = Arc::new(PipelineCounters::new(&pipeline));
        let engine = FlushEngine::new(
            pipeline.clone(),
            Arc::clone(&sink),
            dead_letter,
            Arc::clone(&counters),
            config.clone(),
            ctx,
        );
        let inner = Arc::new(MemoryInner {
            pipeline,
            config,
            sink,
            counters,
            state: Mutex::new(BufferState::new()),
            has_data: Notify::new(),
            has_space: Notify::new(),
        });
        let handle = tokio::spawn(worker::run_memory_worker(Arc::clone(&inner), engine));
        Self {
            inner,
            worker: tokio::sync::Mutex::new(Some(handle)),
        }
    }

    pub(crate) fn name(&self) -> &str {
        &self.inner.pipeline
    }

    pub(crate) fn drain_timeout(&self) -> Duration {
        self.inner.config.drain_timeout
    }

    pub(crate) fn is_draining(&self) -> bool {
        self.inner.state.lock().draining
    }

    pub(crate) fn snapshot(&self) -> BatchIngestMetricsSnapshot {
        self.inner.counters.snapshot()
    }

    pub(crate) fn try_enqueue_batch(&self, items: Vec<T>) -> Result<(), BatchIngestError> {
        let measured = measure_items(
            &self.inner.pipeline,
            &self.inner.config,
            self.inner.sink.as_ref(),
            &self.inner.counters,
            items,
        )?;
        if measured.is_empty() {
            return Ok(());
        }
        let total_items = measured.len();
        let total_bytes: usize = measured.iter().map(|(_, bytes)| *bytes).sum();
        let mut state = self.inner.state.lock();
        check_accepting(
            &self.inner.pipeline,
            &self.inner.counters,
            &state,
            total_items as u64,
        )?;
        if !state.has_capacity(total_items, total_bytes, &self.inner.config) {
            let (buffered_items, buffered_bytes) = (state.total_items(), state.total_bytes());
            drop(state);
            self.inner
                .counters
                .record_enqueue("overloaded", total_items as u64);
            return Err(BatchIngestError::Overloaded {
                pipeline: self.inner.pipeline.clone(),
                buffered_items,
                buffered_bytes,
            });
        }
        let notify = push_measured(
            &self.inner.config,
            &self.inner.counters,
            &mut state,
            measured,
        );
        drop(state);
        if notify {
            self.inner.has_data.notify_one();
        }
        Ok(())
    }

    pub(crate) async fn enqueue_batch(
        &self,
        items: Vec<T>,
        deadline: Option<Instant>,
        cancellation: Option<CancellationToken>,
    ) -> Result<(), BatchIngestError> {
        let measured = measure_items(
            &self.inner.pipeline,
            &self.inner.config,
            self.inner.sink.as_ref(),
            &self.inner.counters,
            items,
        )?;
        if measured.is_empty() {
            return Ok(());
        }
        let total_items = measured.len();
        let total_bytes: usize = measured.iter().map(|(_, bytes)| *bytes).sum();
        let wait_deadline = (self.inner.config.backpressure == BackpressurePolicy::Wait)
            .then(|| effective_wait_deadline(deadline, self.inner.config.wait_timeout));

        loop {
            let notified = self.inner.has_space.notified();
            tokio::pin!(notified);
            {
                let mut state = self.inner.state.lock();
                check_accepting(
                    &self.inner.pipeline,
                    &self.inner.counters,
                    &state,
                    total_items as u64,
                )?;
                if state.has_capacity(total_items, total_bytes, &self.inner.config) {
                    let notify = push_measured(
                        &self.inner.config,
                        &self.inner.counters,
                        &mut state,
                        measured,
                    );
                    drop(state);
                    if notify {
                        self.inner.has_data.notify_one();
                    }
                    return Ok(());
                }
                if self.inner.config.backpressure == BackpressurePolicy::Reject {
                    let (buffered_items, buffered_bytes) =
                        (state.total_items(), state.total_bytes());
                    drop(state);
                    self.inner
                        .counters
                        .record_enqueue("overloaded", total_items as u64);
                    return Err(BatchIngestError::Overloaded {
                        pipeline: self.inner.pipeline.clone(),
                        buffered_items,
                        buffered_bytes,
                    });
                }
                notified.as_mut().enable();
            }

            let limit = wait_deadline.unwrap_or_else(Instant::now);
            self.wait_for_space(notified, limit, cancellation.as_ref(), total_items as u64)
                .await?;
        }
    }

    pub(crate) async fn flush(&self) -> Result<(), BatchIngestError> {
        let (target, rx) = {
            let mut state = self.inner.state.lock();
            if state.closed {
                return Err(BatchIngestError::Closed {
                    pipeline: self.inner.pipeline.clone(),
                });
            }
            let target = state.next_seq;
            if state.is_settled_through(target) {
                return Ok(());
            }
            let (tx, rx) = oneshot::channel();
            state.flush_waiters.push((target, tx));
            (target, rx)
        };
        self.inner.has_data.notify_one();

        if self.inner.config.dead_letter_policy == DeadLetterPolicy::RequireSink {
            match tokio::time::timeout(self.inner.config.drain_timeout, rx).await {
                Ok(received) => received.map_err(|_| BatchIngestError::Closed {
                    pipeline: self.inner.pipeline.clone(),
                })?,
                Err(_) => {
                    let undelivered_items = {
                        let mut state = self.inner.state.lock();
                        state.flush_waiters.retain(|(_, tx)| !tx.is_closed());
                        state.undelivered_through(target)
                    };
                    if undelivered_items == 0 {
                        return Ok(());
                    }
                    tracing::error!(
                        pipeline = %self.inner.pipeline,
                        undelivered_items,
                        "memory batch ingest flush timed out with undelivered items (memory buffer is not preserved after process exit)"
                    );
                    Err(BatchIngestError::UndeliveredDeadlineExceeded {
                        pipeline: self.inner.pipeline.clone(),
                        undelivered_items,
                    })
                }
            }
        } else {
            rx.await.map_err(|_| BatchIngestError::Closed {
                pipeline: self.inner.pipeline.clone(),
            })?
        }
    }

    pub(crate) fn begin_drain(&self) {
        self.inner.state.lock().draining = true;
        self.inner.counters.set_draining(true);
        self.inner.has_space.notify_waiters();
        self.inner.has_data.notify_one();
    }

    pub(crate) async fn drain_by(&self, deadline: Instant) -> Result<(), BatchIngestError> {
        self.begin_drain();
        self.inner.state.lock().drain_deadline = Some(deadline);
        self.inner.has_data.notify_one();
        let Some(mut handle) = self.worker.lock().await.take() else {
            return Ok(());
        };
        tokio::select! {
            result = &mut handle => {
                if let Err(error) = result {
                    tracing::error!(pipeline = %self.inner.pipeline, error = %error, "batch ingest worker terminated abnormally during drain");
                }
                Ok(())
            }
            () = tokio::time::sleep_until(tokio::time::Instant::from_std(deadline)) => {
                let (remaining_items, remaining_bytes) = {
                    let mut state = self.inner.state.lock();
                    state.closed = true;
                    state.fail_waiters(&self.inner.pipeline);
                    (state.total_items(), state.total_bytes())
                };
                self.inner.has_space.notify_waiters();
                handle.abort();
                let _ = handle.await;
                tracing::error!(
                    pipeline = %self.inner.pipeline,
                    remaining_items,
                    remaining_bytes,
                    "batch ingest memory pipeline drain timed out before buffer emptied; remaining in-memory items will not be preserved after process exit"
                );
                if self.inner.config.dead_letter_policy == DeadLetterPolicy::RequireSink
                    && remaining_items > 0
                {
                    return Err(BatchIngestError::UndeliveredDeadlineExceeded {
                        pipeline: self.inner.pipeline.clone(),
                        undelivered_items: remaining_items,
                    });
                }
                Err(BatchIngestError::DeadlineExceeded {
                    pipeline: self.inner.pipeline.clone(),
                })
            }
        }
    }

    async fn wait_for_space(
        &self,
        notified: std::pin::Pin<&mut tokio::sync::futures::Notified<'_>>,
        limit: Instant,
        cancellation: Option<&CancellationToken>,
        count: u64,
    ) -> Result<(), BatchIngestError> {
        if Instant::now() >= limit {
            self.inner.counters.record_enqueue("timeout", count);
            return Err(BatchIngestError::DeadlineExceeded {
                pipeline: self.inner.pipeline.clone(),
            });
        }
        let sleep = tokio::time::sleep_until(tokio::time::Instant::from_std(limit));
        if let Some(token) = cancellation {
            if token.is_cancelled() {
                self.inner.counters.record_enqueue("cancelled", count);
                return Err(BatchIngestError::DeadlineExceeded {
                    pipeline: self.inner.pipeline.clone(),
                });
            }
            tokio::select! {
                biased;
                () = token.cancelled() => {
                    self.inner.counters.record_enqueue("cancelled", count);
                    Err(BatchIngestError::DeadlineExceeded { pipeline: self.inner.pipeline.clone() })
                }
                () = sleep => {
                    self.inner.counters.record_enqueue("timeout", count);
                    Err(BatchIngestError::DeadlineExceeded { pipeline: self.inner.pipeline.clone() })
                }
                () = notified => Ok(()),
            }
        } else {
            tokio::select! {
                biased;
                () = sleep => {
                    self.inner.counters.record_enqueue("timeout", count);
                    Err(BatchIngestError::DeadlineExceeded { pipeline: self.inner.pipeline.clone() })
                }
                () = notified => Ok(()),
            }
        }
    }
}
