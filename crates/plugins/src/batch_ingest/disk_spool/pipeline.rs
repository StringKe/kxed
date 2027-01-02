use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::time::{Duration, Instant};

use kxed_core::AppCtx;
use tokio::sync::{Notify, RwLock};
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

use crate::batch_ingest::flush_engine::FlushEngine;
use crate::batch_ingest::metrics::{BatchIngestMetricsSnapshot, PipelineCounters};
use crate::batch_ingest::{
    BatchIngestConfig, BatchIngestError, BatchPipelineSpec, BatchRecordCodec,
};

#[cfg(feature = "seaorm-sqlite")]
use super::SqliteDiskSpool;
use super::consumer::{ConsumerArgs, SpoolAppendError, SpoolBackend, run_consumer};
use super::{
    BatchDeliveryMode, DiskSpoolMetricsSnapshot, DiskSpoolMode, DiskSpoolOptions, JsonlDiskSpool,
};

/// 基于本地磁盘 Spool 的持久化攒批管道，支持 Live/Backfill 双速切换与按条销账。
pub struct DiskSpoolPipeline<T: Clone + Send + 'static> {
    name: String,
    config: BatchIngestConfig,
    options: DiskSpoolOptions,
    backend: SpoolBackend,
    codec: Arc<dyn BatchRecordCodec<T>>,
    counters: Arc<PipelineCounters>,
    draining: Arc<AtomicBool>,
    mode: Arc<AtomicU8>,
    wake: Arc<Notify>,
    flush_notify: Arc<Notify>,
    worker: RwLock<Option<JoinHandle<()>>>,
}

impl<T: Clone + Send + 'static> DiskSpoolPipeline<T> {
    pub async fn spawn(
        config: BatchIngestConfig,
        options: DiskSpoolOptions,
        spec: &BatchPipelineSpec<T>,
        app_ctx: AppCtx,
    ) -> Result<Self, BatchIngestError> {
        Box::pin(Self::spawn_inner(config, options, spec, app_ctx)).await
    }

    async fn spawn_inner(
        config: BatchIngestConfig,
        options: DiskSpoolOptions,
        spec: &BatchPipelineSpec<T>,
        app_ctx: AppCtx,
    ) -> Result<Self, BatchIngestError> {
        let name = spec.name.clone();
        let codec = spec
            .codec
            .clone()
            .ok_or_else(|| BatchIngestError::Serialization {
                pipeline: name.clone(),
                message: "disk_spool backend requires a BatchRecordCodec".to_owned(),
            })?;
        let backend = match options.mode {
            DiskSpoolMode::Jsonl => {
                let (spool, _report) = JsonlDiskSpool::open(&options).await.map_err(|message| {
                    BatchIngestError::BackendUnavailable {
                        pipeline: name.clone(),
                        message,
                    }
                })?;
                SpoolBackend::Jsonl(spool)
            }
            #[cfg(feature = "seaorm-sqlite")]
            DiskSpoolMode::Sqlite => {
                let file_name = format!("{name}.sqlite");
                let spool = SqliteDiskSpool::open(&options.dir, &file_name)
                    .await
                    .map_err(|message| BatchIngestError::BackendUnavailable {
                        pipeline: name.clone(),
                        message,
                    })?;
                SpoolBackend::Sqlite(spool)
            }
            #[cfg(not(feature = "seaorm-sqlite"))]
            DiskSpoolMode::Sqlite => {
                return Err(BatchIngestError::BackendUnavailable {
                    pipeline: name,
                    message: "DiskSpoolMode::Sqlite requires feature `seaorm-sqlite`".to_owned(),
                });
            }
        };

        let counters = Arc::new(PipelineCounters::new(name.clone()));
        let draining = Arc::new(AtomicBool::new(false));
        let mode = Arc::new(AtomicU8::new(0));
        let wake = Arc::new(Notify::new());
        let flush_notify = Arc::new(Notify::new());
        let engine = Arc::new(FlushEngine::new(
            name.clone(),
            Arc::clone(&spec.sink),
            spec.dead_letter.clone(),
            Arc::clone(&counters),
            config.clone(),
            app_ctx,
        ));

        let worker_handle = tokio::spawn(run_consumer(ConsumerArgs {
            name: name.clone(),
            options: options.clone(),
            backend: backend.clone(),
            codec: Arc::clone(&codec),
            engine,
            counters: Arc::clone(&counters),
            draining: Arc::clone(&draining),
            mode: Arc::clone(&mode),
            wake: Arc::clone(&wake),
            flush_notify: Arc::clone(&flush_notify),
        }));

        Ok(Self {
            name,
            config,
            options,
            backend,
            codec,
            counters,
            draining,
            mode,
            wake,
            flush_notify,
            worker: RwLock::new(Some(worker_handle)),
        })
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn drain_timeout(&self) -> Duration {
        self.config.drain_timeout
    }

    pub fn is_draining(&self) -> bool {
        self.draining.load(Ordering::Acquire)
    }

    pub fn delivery_mode(&self) -> BatchDeliveryMode {
        if self.mode.load(Ordering::Relaxed) == 1 {
            BatchDeliveryMode::Backfill
        } else {
            BatchDeliveryMode::Live
        }
    }

    pub fn snapshot(&self) -> BatchIngestMetricsSnapshot {
        self.counters.snapshot()
    }

    pub async fn spool_metrics(&self) -> DiskSpoolMetricsSnapshot {
        let (pending_items, pending_bytes) = self.backend.pending_stats().await.unwrap_or((0, 0));
        DiskSpoolMetricsSnapshot {
            pending_items,
            pending_bytes,
            corrupted_lines: self.backend.corrupted_lines(),
            mode: self.delivery_mode(),
        }
    }

    pub async fn enqueue_batch(
        &self,
        items: Vec<T>,
        _deadline: Option<Instant>,
        _cancellation: Option<CancellationToken>,
    ) -> Result<(), BatchIngestError> {
        if self.is_draining() {
            return Err(BatchIngestError::Draining {
                pipeline: self.name.clone(),
            });
        }
        if items.is_empty() {
            return Ok(());
        }
        let mut payloads = Vec::with_capacity(items.len());
        for item in &items {
            let encoded =
                self.codec
                    .encode(item)
                    .map_err(|message| BatchIngestError::Serialization {
                        pipeline: self.name.clone(),
                        message,
                    })?;
            payloads.push(encoded);
        }

        let count = payloads.len() as u64;
        self.backend
            .append_batch(payloads)
            .await
            .map_err(|error| match error {
                SpoolAppendError::RolledBack(message) => BatchIngestError::BackendUnavailable {
                    pipeline: self.name.clone(),
                    message,
                },
                SpoolAppendError::Indeterminate(message) => {
                    BatchIngestError::BackendIndeterminate {
                        pipeline: self.name.clone(),
                        message,
                    }
                }
            })?;
        self.counters.record_enqueue("accepted", count);
        match self.backend.pending_stats().await {
            Ok((pending_items, pending_bytes)) => {
                self.counters
                    .set_buffered(pending_items as usize, pending_bytes as usize);
                self.update_mode(pending_items);
            }
            Err(error) => {
                tracing::warn!(pipeline = %self.name, error = %error, "disk spool pending stats failed after enqueue");
            }
        }
        self.wake.notify_one();
        Ok(())
    }

    pub async fn flush(&self) -> Result<(), BatchIngestError> {
        self.wake.notify_one();
        let deadline = Instant::now() + self.config.drain_timeout;
        loop {
            let (pending_items, _) = self.backend.pending_stats().await.map_err(|message| {
                BatchIngestError::BackendUnavailable {
                    pipeline: self.name.clone(),
                    message,
                }
            })?;
            if pending_items == 0 {
                return Ok(());
            }
            let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
                return Err(BatchIngestError::UndeliveredDeadlineExceeded {
                    pipeline: self.name.clone(),
                    undelivered_items: pending_items as usize,
                });
            };
            self.wake.notify_one();
            let _ = tokio::time::timeout(
                remaining.min(Duration::from_millis(50)),
                self.flush_notify.notified(),
            )
            .await;
        }
    }

    pub fn begin_drain(&self) {
        self.draining.store(true, Ordering::Release);
        self.wake.notify_one();
    }

    pub async fn drain_by(&self, deadline: Instant) -> Result<(), BatchIngestError> {
        self.begin_drain();
        let handle = self.worker.write().await.take();
        let mut timed_out = false;
        if let Some(mut handle) = handle {
            let remaining = deadline
                .checked_duration_since(Instant::now())
                .unwrap_or(Duration::ZERO);
            if tokio::time::timeout(remaining, &mut handle).await.is_err() {
                handle.abort();
                let _ = handle.await;
                timed_out = true;
            }
        }
        if let Err(error) = self.backend.compact_settled().await {
            tracing::warn!(pipeline = %self.name, error = %error, "disk spool compact during drain failed");
        }
        if timed_out {
            let pending_items = self
                .backend
                .pending_stats()
                .await
                .map_or(0, |(items, _)| items as usize);
            if pending_items > 0 {
                return Err(BatchIngestError::UndeliveredDeadlineExceeded {
                    pipeline: self.name.clone(),
                    undelivered_items: pending_items,
                });
            }
            return Err(BatchIngestError::DeadlineExceeded {
                pipeline: self.name.clone(),
            });
        }
        Ok(())
    }

    fn update_mode(&self, pending_items: u64) {
        let mode = self.options.delivery_mode_for(pending_items);
        self.mode.store(
            u8::from(mode == BatchDeliveryMode::Backfill),
            Ordering::Relaxed,
        );
    }
}
