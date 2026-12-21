//! 统一异步批写审计管线 [`AuditPipeline`]：基于有界通道与可配置 [`AuditLogStore`] 批量落库，供全仓认证、授权、设置与身份审计统一复用。

use crate::seaorm::audit::history::{AuditLogStore, LogLine};
use crate::seaorm::audit::pipeline_types::{AuditPipelineConfig, AuditPipelineError, AuditRecord};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;
use tokio::sync::{mpsc, oneshot};
use tokio::task::JoinHandle;

enum PipelineCommand {
    Record(Box<AuditRecord>),
    Flush(oneshot::Sender<()>),
}

struct PipelineWorker {
    tx: mpsc::Sender<PipelineCommand>,
    handle: JoinHandle<()>,
}

struct AuditPipelineInner {
    store: Arc<dyn AuditLogStore>,
    config: AuditPipelineConfig,
    worker: Mutex<Option<PipelineWorker>>,
    dropped_events: AtomicU64,
    written_events: Arc<AtomicU64>,
    failed_batches: Arc<AtomicU64>,
}

impl Drop for AuditPipelineInner {
    fn drop(&mut self) {
        if let Some(worker) = self
            .worker
            .get_mut()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
        {
            // 关闭发送端让后台任务排空已入队记录后自然退出。
            drop(worker.tx);
            drop(worker.handle);
        }
    }
}

/// 统一异步批写审计管线：通过有界通道合批写入 [`AuditLogStore`]，支持背压丢弃计数、`flush` 与优雅 `shutdown`。
#[derive(Clone)]
pub struct AuditPipeline {
    inner: Arc<AuditPipelineInner>,
}

impl AuditPipeline {
    pub fn new(store: Arc<dyn AuditLogStore>) -> Self {
        Self::with_config(store, AuditPipelineConfig::default())
    }

    pub fn with_config(store: Arc<dyn AuditLogStore>, mut config: AuditPipelineConfig) -> Self {
        config.capacity = config.capacity.max(1);
        config.batch_size = config.batch_size.max(1);
        if config.flush_interval.is_zero() {
            config.flush_interval = Duration::from_millis(1);
        }
        Self {
            inner: Arc::new(AuditPipelineInner {
                store,
                config,
                worker: Mutex::new(None),
                dropped_events: AtomicU64::new(0),
                written_events: Arc::new(AtomicU64::new(0)),
                failed_batches: Arc::new(AtomicU64::new(0)),
            }),
        }
    }

    pub fn store(&self) -> &Arc<dyn AuditLogStore> {
        &self.inner.store
    }

    pub fn dropped_events_total(&self) -> u64 {
        self.inner.dropped_events.load(Ordering::Relaxed)
    }

    pub fn written_events_total(&self) -> u64 {
        self.inner.written_events.load(Ordering::Relaxed)
    }

    pub fn failed_batches_total(&self) -> u64 {
        self.inner.failed_batches.load(Ordering::Relaxed)
    }

    /// 非阻塞入队一条审计记录；队列满或无 Tokio 运行时则计数丢弃并返回对应错误。
    pub fn enqueue(&self, record: AuditRecord) -> Result<(), AuditPipelineError> {
        let Some(tx) = self.ensure_worker() else {
            let dropped = self.inner.dropped_events.fetch_add(1, Ordering::Relaxed) + 1;
            tracing::error!(
                target: "kxed::audit::pipeline",
                kind = %record.kind,
                dropped,
                "AuditPipeline called outside Tokio runtime; dropping audit record"
            );
            return Err(AuditPipelineError::RuntimeUnavailable);
        };
        match tx.try_send(PipelineCommand::Record(Box::new(record))) {
            Ok(()) => Ok(()),
            Err(mpsc::error::TrySendError::Full(cmd)) => {
                let kind = command_kind(&cmd);
                let dropped = self.inner.dropped_events.fetch_add(1, Ordering::Relaxed) + 1;
                tracing::error!(
                    target: "kxed::audit::pipeline",
                    kind,
                    capacity = self.inner.config.capacity,
                    dropped,
                    "audit pipeline bounded queue is full; dropping record"
                );
                Err(AuditPipelineError::QueueFull)
            }
            Err(mpsc::error::TrySendError::Closed(cmd)) => {
                let kind = command_kind(&cmd);
                let dropped = self.inner.dropped_events.fetch_add(1, Ordering::Relaxed) + 1;
                tracing::error!(
                    target: "kxed::audit::pipeline",
                    kind,
                    dropped,
                    "audit pipeline worker channel closed; dropping record"
                );
                Err(AuditPipelineError::WorkerClosed)
            }
        }
    }

    /// 批量非阻塞入队多条审计记录，返回成功入队条数。
    pub fn enqueue_many(&self, records: impl IntoIterator<Item = AuditRecord>) -> usize {
        records
            .into_iter()
            .filter(|record| self.enqueue(record.clone()).is_ok())
            .count()
    }

    /// 等待当前已入队的全部审计批次提交完成。
    pub async fn flush(&self) -> Result<(), AuditPipelineError> {
        let tx = {
            let guard = self
                .inner
                .worker
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            guard.as_ref().map(|w| w.tx.clone())
        };
        let Some(tx) = tx else {
            return Ok(());
        };
        let (done_tx, done_rx) = oneshot::channel();
        if tx.send(PipelineCommand::Flush(done_tx)).await.is_err() {
            return Err(AuditPipelineError::WorkerClosed);
        }
        done_rx.await.map_err(|_| AuditPipelineError::WorkerClosed)
    }

    /// 优雅停机：排空已入队审计记录、关闭通道并等待后台批写任务退出。
    pub async fn shutdown(&self) -> Result<(), AuditPipelineError> {
        let worker = {
            let mut guard = self
                .inner
                .worker
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            guard.take()
        };
        let Some(PipelineWorker { tx, handle }) = worker else {
            return Ok(());
        };
        let (done_tx, done_rx) = oneshot::channel();
        let flush_res = if tx.send(PipelineCommand::Flush(done_tx)).await.is_err() {
            Err(AuditPipelineError::WorkerClosed)
        } else {
            done_rx.await.map_err(|_| AuditPipelineError::WorkerClosed)
        };
        drop(tx);
        if let Err(err) = handle.await {
            tracing::error!(
                target: "kxed::audit::pipeline",
                error = %err,
                "audit pipeline worker task failed during shutdown"
            );
        }
        flush_res
    }

    fn ensure_worker(&self) -> Option<mpsc::Sender<PipelineCommand>> {
        let mut guard = self
            .inner
            .worker
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if let Some(worker) = guard.as_ref() {
            if !worker.tx.is_closed() {
                return Some(worker.tx.clone());
            }
        }
        let runtime = tokio::runtime::Handle::try_current().ok()?;
        let (tx, rx) = mpsc::channel(self.inner.config.capacity);
        let handle = runtime.spawn(run_worker(
            rx,
            Arc::clone(&self.inner.store),
            self.inner.config,
            Arc::clone(&self.inner.written_events),
            Arc::clone(&self.inner.failed_batches),
        ));
        *guard = Some(PipelineWorker {
            tx: tx.clone(),
            handle,
        });
        Some(tx)
    }
}

fn command_kind(cmd: &PipelineCommand) -> &str {
    match cmd {
        PipelineCommand::Record(record) => &record.kind,
        PipelineCommand::Flush(_) => "flush",
    }
}

async fn flush_batch(
    store: &dyn AuditLogStore,
    pending: &mut Vec<AuditRecord>,
    written: &AtomicU64,
    failed: &AtomicU64,
) {
    if pending.is_empty() {
        return;
    }
    let lines: Vec<LogLine<'_>> = pending.iter().map(AuditRecord::as_log_line).collect();
    match store.write_batch(&lines).await {
        Ok(()) => {
            written.fetch_add(pending.len() as u64, Ordering::Relaxed);
        }
        Err(err) => {
            failed.fetch_add(1, Ordering::Relaxed);
            tracing::error!(
                target: "kxed::audit::pipeline",
                count = pending.len(),
                error = %err,
                "failed to persist audit pipeline batch"
            );
        }
    }
    pending.clear();
}

async fn run_worker(
    mut rx: mpsc::Receiver<PipelineCommand>,
    store: Arc<dyn AuditLogStore>,
    config: AuditPipelineConfig,
    written: Arc<AtomicU64>,
    failed: Arc<AtomicU64>,
) {
    let mut pending: Vec<AuditRecord> = Vec::with_capacity(config.batch_size);
    loop {
        if pending.is_empty() {
            let Some(cmd) = rx.recv().await else {
                break;
            };
            match cmd {
                PipelineCommand::Record(record) => {
                    pending.push(*record);
                    if pending.len() >= config.batch_size {
                        flush_batch(&*store, &mut pending, &written, &failed).await;
                    }
                }
                PipelineCommand::Flush(done) => {
                    let _ = done.send(());
                }
            }
            continue;
        }

        let sleep = tokio::time::sleep(config.flush_interval);
        tokio::pin!(sleep);
        loop {
            tokio::select! {
                cmd = rx.recv() => {
                    match cmd {
                        Some(PipelineCommand::Record(record)) => {
                            pending.push(*record);
                            if pending.len() >= config.batch_size {
                                flush_batch(&*store, &mut pending, &written, &failed).await;
                                break;
                            }
                        }
                        Some(PipelineCommand::Flush(done)) => {
                            flush_batch(&*store, &mut pending, &written, &failed).await;
                            let _ = done.send(());
                            break;
                        }
                        None => {
                            flush_batch(&*store, &mut pending, &written, &failed).await;
                            return;
                        }
                    }
                }
                () = &mut sleep => {
                    flush_batch(&*store, &mut pending, &written, &failed).await;
                    break;
                }
            }
        }
    }
}
