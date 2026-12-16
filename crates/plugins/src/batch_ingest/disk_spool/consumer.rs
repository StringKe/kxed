use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::Arc;

use tokio::sync::Notify;

use crate::batch_ingest::flush_engine::{FlushEngine, TrackedItem};
use crate::batch_ingest::metrics::PipelineCounters;
use crate::batch_ingest::BatchRecordCodec;

#[cfg(feature = "seaorm-sqlite")]
use super::SqliteDiskSpool;
use super::{BatchDeliveryMode, DiskSpoolOptions, DiskSpoolRecord, JsonlDiskSpool};

#[derive(Clone)]
pub(super) enum SpoolBackend {
    Jsonl(JsonlDiskSpool),
    #[cfg(feature = "seaorm-sqlite")]
    Sqlite(SqliteDiskSpool),
}

impl SpoolBackend {
    pub(super) async fn append_batch(&self, payloads: Vec<String>) -> Result<Vec<u64>, String> {
        match self {
            Self::Jsonl(spool) => spool.append_batch(payloads).await,
            #[cfg(feature = "seaorm-sqlite")]
            Self::Sqlite(spool) => spool.append_batch(payloads).await,
        }
    }

    pub(super) async fn peek_batch(
        &self,
        max_items: usize,
        max_bytes: usize,
    ) -> Result<Vec<DiskSpoolRecord>, String> {
        match self {
            Self::Jsonl(spool) => Ok(spool.peek_batch(max_items, max_bytes)),
            #[cfg(feature = "seaorm-sqlite")]
            Self::Sqlite(spool) => spool.peek_batch(max_items, max_bytes).await,
        }
    }

    pub(super) async fn settle(&self, seqs: &[u64]) -> Result<(), String> {
        match self {
            Self::Jsonl(spool) => spool.settle(seqs).await,
            #[cfg(feature = "seaorm-sqlite")]
            Self::Sqlite(spool) => spool.settle(seqs).await,
        }
    }

    pub(super) async fn pending_stats(&self) -> (u64, u64) {
        match self {
            Self::Jsonl(spool) => (spool.pending_items(), spool.pending_bytes()),
            #[cfg(feature = "seaorm-sqlite")]
            Self::Sqlite(spool) => spool.pending_stats().await.unwrap_or((0, 0)),
        }
    }

    pub(super) fn corrupted_lines(&self) -> u64 {
        match self {
            Self::Jsonl(spool) => spool.corrupted_lines(),
            #[cfg(feature = "seaorm-sqlite")]
            Self::Sqlite(_) => 0,
        }
    }
}

pub(super) struct ConsumerArgs<T: Clone + Send + 'static> {
    pub(super) name: String,
    pub(super) options: DiskSpoolOptions,
    pub(super) backend: SpoolBackend,
    pub(super) codec: Arc<dyn BatchRecordCodec<T>>,
    pub(super) engine: Arc<FlushEngine<T>>,
    pub(super) counters: Arc<PipelineCounters>,
    pub(super) draining: Arc<AtomicBool>,
    pub(super) mode: Arc<AtomicU8>,
    pub(super) wake: Arc<Notify>,
    pub(super) flush_notify: Arc<Notify>,
}

pub(super) async fn run_consumer<T: Clone + Send + 'static>(args: ConsumerArgs<T>) {
    loop {
        let (pending_items, pending_bytes) = args.backend.pending_stats().await;
        args.counters
            .set_buffered(pending_items as usize, pending_bytes as usize);
        let mode = args.options.delivery_mode_for(pending_items);
        args.mode.store(
            u8::from(mode == BatchDeliveryMode::Backfill),
            Ordering::Relaxed,
        );
        let (max_items, max_bytes, interval) = args.options.batch_limits(mode);

        let records = match args.backend.peek_batch(max_items, max_bytes).await {
            Ok(records) => records,
            Err(error) => {
                tracing::warn!(pipeline = %args.name, error = %error, "disk spool peek failed");
                tokio::time::sleep(interval).await;
                continue;
            }
        };

        if records.is_empty() {
            args.flush_notify.notify_waiters();
            if args.draining.load(Ordering::Acquire) {
                break;
            }
            let _ = tokio::time::timeout(interval, args.wake.notified()).await;
            continue;
        }

        let mut tracked = Vec::with_capacity(records.len());
        let mut corrupt_seqs = Vec::new();
        for (index, record) in records.iter().enumerate() {
            match args.codec.decode(&record.payload) {
                Ok(item) => tracked.push(TrackedItem {
                    index,
                    record_id: Some(record.seq.to_string()),
                    item,
                }),
                Err(error) => {
                    tracing::error!(pipeline = %args.name, seq = record.seq, error = %error, "disk spool record decode failed, skipping");
                    corrupt_seqs.push(record.seq);
                }
            }
        }

        let outcome = args.engine.flush_tracked(tracked, None).await;
        let mut acked: Vec<u64> = outcome
            .ackable_ids
            .iter()
            .filter_map(|id| id.parse::<u64>().ok())
            .collect();
        acked.extend(corrupt_seqs);

        if !acked.is_empty() {
            if let Err(error) = args.backend.settle(&acked).await {
                tracing::warn!(pipeline = %args.name, error = %error, "disk spool settle failed");
            }
        }

        let (after_items, after_bytes) = args.backend.pending_stats().await;
        args.counters
            .set_buffered(after_items as usize, after_bytes as usize);
        if after_items == 0 {
            args.flush_notify.notify_waiters();
        }
        if records.len() < max_items && after_items == 0 && !args.draining.load(Ordering::Acquire) {
            let _ = tokio::time::timeout(interval, args.wake.notified()).await;
        }
    }
}
