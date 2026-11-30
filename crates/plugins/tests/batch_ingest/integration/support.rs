//! 集成测试共享夹具：内存采集 Sink、可阻塞/注入故障的 Sink、死信采集器与异步等待工具。

use async_trait::async_trait;
use kxed_core::testing::EVENT_LIMIT;
use kxed_core::AppCtx;
use kxed_plugins::batch_ingest::{
    BatchDeadLetterSink, BatchFlushError, BatchSink, DeadLetterReason,
};
use parking_lot::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::Notify;

pub(crate) const POLL_STEP: Duration = Duration::from_millis(10);

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct TrackEvent {
    pub(crate) id: u64,
    pub(crate) payload: String,
    pub(crate) poisoned: bool,
}

impl TrackEvent {
    pub(crate) fn good(id: u64, payload: impl Into<String>) -> Self {
        Self {
            id,
            payload: payload.into(),
            poisoned: false,
        }
    }

    pub(crate) fn bad(id: u64) -> Self {
        Self {
            id,
            payload: format!("poison-{id}"),
            poisoned: true,
        }
    }
}

#[derive(Clone, Default)]
pub(crate) struct RecordingSink {
    batches: Arc<Mutex<Vec<Vec<TrackEvent>>>>,
    notify: Arc<Notify>,
}

impl RecordingSink {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    pub(crate) fn batches(&self) -> Vec<Vec<TrackEvent>> {
        self.batches.lock().clone()
    }

    pub(crate) fn all_items(&self) -> Vec<TrackEvent> {
        self.batches
            .lock()
            .iter()
            .flat_map(|batch| batch.iter().cloned())
            .collect()
    }

    pub(crate) async fn wait_for_items(&self, expected: usize) {
        let deadline = Instant::now() + EVENT_LIMIT;
        while self.all_items().len() < expected {
            assert!(
                Instant::now() < deadline,
                "timed out waiting for {expected} flushed items, got {}",
                self.all_items().len()
            );
            tokio::select! {
                () = self.notify.notified() => {}
                () = tokio::time::sleep(POLL_STEP) => {}
            }
        }
    }
}

#[async_trait]
impl BatchSink<TrackEvent> for RecordingSink {
    async fn flush(&self, _ctx: &AppCtx, batch: Vec<TrackEvent>) -> Result<(), BatchFlushError> {
        self.batches.lock().push(batch);
        self.notify.notify_waiters();
        Ok(())
    }

    fn estimate_bytes(&self, item: &TrackEvent) -> usize {
        item.payload.len().max(1)
    }
}

#[derive(Clone)]
pub(crate) struct GatedSink {
    started: Arc<Notify>,
    release: Arc<Notify>,
    released: Arc<std::sync::atomic::AtomicBool>,
    flushed: Arc<Mutex<Vec<TrackEvent>>>,
}

impl GatedSink {
    pub(crate) fn new() -> Self {
        Self {
            started: Arc::new(Notify::new()),
            release: Arc::new(Notify::new()),
            released: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            flushed: Arc::new(Mutex::new(Vec::new())),
        }
    }

    pub(crate) async fn wait_flush_entered(&self) {
        tokio::time::timeout(EVENT_LIMIT, self.started.notified())
            .await
            .expect("sink flush did not start in time");
    }

    pub(crate) fn release(&self) {
        self.released.store(true, Ordering::Release);
        self.release.notify_waiters();
    }

    pub(crate) fn flushed_count(&self) -> usize {
        self.flushed.lock().len()
    }
}

#[async_trait]
impl BatchSink<TrackEvent> for GatedSink {
    async fn flush(&self, _ctx: &AppCtx, batch: Vec<TrackEvent>) -> Result<(), BatchFlushError> {
        self.started.notify_waiters();
        while !self.released.load(Ordering::Acquire) {
            self.release.notified().await;
        }
        self.flushed.lock().extend(batch);
        Ok(())
    }

    fn estimate_bytes(&self, item: &TrackEvent) -> usize {
        item.payload.len().max(1)
    }
}

#[derive(Clone, Default)]
pub(crate) struct RecordingDeadLetter {
    records: Arc<Mutex<Vec<(TrackEvent, DeadLetterReason)>>>,
}

impl RecordingDeadLetter {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    pub(crate) fn records(&self) -> Vec<(TrackEvent, DeadLetterReason)> {
        self.records.lock().clone()
    }
}

#[async_trait]
impl BatchDeadLetterSink<TrackEvent> for RecordingDeadLetter {
    async fn record(
        &self,
        _ctx: &AppCtx,
        item: TrackEvent,
        reason: DeadLetterReason,
    ) -> Result<(), String> {
        self.records.lock().push((item, reason));
        Ok(())
    }
}

#[derive(Clone)]
pub(crate) struct FlakySink {
    fail_times: usize,
    attempts: Arc<AtomicUsize>,
    flushed: Arc<Mutex<Vec<TrackEvent>>>,
    retry_after: Option<Duration>,
}

impl FlakySink {
    pub(crate) fn new(fail_times: usize, retry_after: Option<Duration>) -> Self {
        Self {
            fail_times,
            attempts: Arc::new(AtomicUsize::new(0)),
            flushed: Arc::new(Mutex::new(Vec::new())),
            retry_after,
        }
    }

    pub(crate) fn attempts(&self) -> usize {
        self.attempts.load(Ordering::Acquire)
    }

    pub(crate) fn flushed_ids(&self) -> Vec<u64> {
        self.flushed.lock().iter().map(|item| item.id).collect()
    }
}

#[async_trait]
impl BatchSink<TrackEvent> for FlakySink {
    async fn flush(&self, _ctx: &AppCtx, batch: Vec<TrackEvent>) -> Result<(), BatchFlushError> {
        let current = self.attempts.fetch_add(1, Ordering::AcqRel);
        if current < self.fail_times {
            return Err(match self.retry_after {
                Some(delay) => BatchFlushError::retryable_after("transient lock wait", delay),
                None => BatchFlushError::retryable("transient lock wait"),
            });
        }
        self.flushed.lock().extend(batch);
        Ok(())
    }
}
