//! 攒批服务注册表 [`BatchIngestService`]：按具名独立管道分发强类型 [`BatchIngester<T>`] 并统一编排停机排空。

use crate::batch_ingest::metrics::BatchIngestMetricsSnapshot;
use crate::batch_ingest::pipeline::{ErasedPipeline, PipelineRuntime};
use crate::batch_ingest::{BatchIngestError, BatchIngester};
use kxed_core::AppCtx;
use std::any::type_name;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio_util::sync::CancellationToken;

/// 存放于 `AppState` 的多管道攒批运行时服务。
#[derive(Clone)]
pub struct BatchIngestService {
    pipelines: Arc<HashMap<String, Arc<dyn ErasedPipeline>>>,
    draining: Arc<AtomicBool>,
}

impl BatchIngestService {
    pub(crate) fn new(pipelines: HashMap<String, Arc<dyn ErasedPipeline>>) -> Self {
        Self {
            pipelines: Arc::new(pipelines),
            draining: Arc::new(AtomicBool::new(false)),
        }
    }

    /// 按名称获取强类型 [`BatchIngester<T>`]（不绑定具体 HTTP 请求期限）。
    pub fn ingester<T: Clone + Send + 'static>(
        &self,
        name: &str,
    ) -> Result<BatchIngester<T>, BatchIngestError> {
        self.resolve_ingester(name, None, None)
    }

    /// 在给定 [`AppCtx`] 上下文中获取 [`BatchIngester<T>`]，自动继承请求剩余期限与取消信号。
    pub fn ingester_in<T: Clone + Send + 'static>(
        &self,
        ctx: &AppCtx,
        name: &str,
    ) -> Result<BatchIngester<T>, BatchIngestError> {
        let deadline = ctx.deadline();
        let cancellation = ctx
            .request_context()
            .and_then(|request| request.cancellation());
        self.resolve_ingester(name, deadline, cancellation)
    }

    /// 返回全部已注册的管道名称（按字典序排列）。
    pub fn pipeline_names(&self) -> Vec<String> {
        let mut names: Vec<String> = self.pipelines.keys().cloned().collect();
        names.sort();
        names
    }

    /// 读取指定具名管道的实时缓冲水位与计数快照。
    pub fn snapshot(&self, name: &str) -> Option<BatchIngestMetricsSnapshot> {
        self.pipelines.get(name).map(|pipeline| pipeline.snapshot())
    }

    /// 返回服务是否已进入停机排空阶段。
    pub fn is_draining(&self) -> bool {
        self.draining.load(Ordering::Acquire)
    }

    /// 停止全部管道接收新入队并立即触发内存缓冲区冲刷。
    pub fn begin_drain(&self) {
        self.draining.store(true, Ordering::Release);
        for pipeline in self.pipelines.values() {
            pipeline.begin_drain();
        }
    }

    /// 在给定时长上限内等待全部管道完成零丢数排空。
    pub async fn drain_for(&self, timeout: Duration) -> Result<(), BatchIngestError> {
        self.drain_by(Instant::now() + timeout).await
    }

    /// 在给定绝对截止时刻前等待全部管道完成零丢数排空。
    pub async fn drain_by(&self, deadline: Instant) -> Result<(), BatchIngestError> {
        self.begin_drain();
        let mut handles = Vec::with_capacity(self.pipelines.len());
        for pipeline in self.pipelines.values() {
            let pipeline = Arc::clone(pipeline);
            let pipe_deadline = deadline.min(Instant::now() + pipeline.drain_timeout());
            handles.push(tokio::spawn(async move {
                pipeline.drain_by(pipe_deadline).await
            }));
        }
        let mut first_error = None;
        for handle in handles {
            match handle.await {
                Ok(Ok(())) => {}
                Ok(Err(error)) => {
                    if first_error.is_none() {
                        first_error = Some(error);
                    }
                }
                Err(join_error) => {
                    tracing::error!(error = %join_error, "batch ingest drain task panicked");
                    if first_error.is_none() {
                        first_error = Some(BatchIngestError::Closed {
                            pipeline: "*".to_owned(),
                        });
                    }
                }
            }
        }
        match first_error {
            Some(error) => Err(error),
            None => Ok(()),
        }
    }

    pub(crate) fn max_drain_timeout(&self) -> Duration {
        self.pipelines
            .values()
            .map(|pipeline| pipeline.drain_timeout())
            .max()
            .unwrap_or(Duration::from_secs(15))
    }

    fn resolve_ingester<T: Clone + Send + 'static>(
        &self,
        name: &str,
        deadline: Option<Instant>,
        cancellation: Option<CancellationToken>,
    ) -> Result<BatchIngester<T>, BatchIngestError> {
        let entry = self
            .pipelines
            .get(name)
            .ok_or_else(|| BatchIngestError::PipelineNotFound {
                pipeline: name.to_owned(),
            })?;
        let expected = entry.item_type_name();
        let runtime = Arc::clone(entry)
            .as_any_arc()
            .downcast::<PipelineRuntime<T>>()
            .map_err(|_| BatchIngestError::PipelineTypeMismatch {
                pipeline: name.to_owned(),
                expected,
                actual: type_name::<T>(),
            })?;
        Ok(BatchIngester::new(runtime, deadline, cancellation))
    }
}
