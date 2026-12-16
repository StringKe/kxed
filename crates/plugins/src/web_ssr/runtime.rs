use crate::web_ssr::bridge::SsrRequestBridge;
use crate::web_ssr::bytecode::{compile_bundle, CompiledBundle};
use crate::web_ssr::context::{KxedSsrRequest, KxedSsrResult};
use crate::web_ssr::error::WebSsrError;
use crate::web_ssr::runtime_worker::{create_configured_runtime, execute_in_worker, Worker};
use crate::web_ssr::stack_exec::LargeStackExecutor;
use futures_util::future::BoxFuture;
use parking_lot::{Mutex as SyncMutex, RwLock};
use std::future::Future;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

/// 框架无关嵌入式 JS SSR 运行时内部 trait（严禁在公开签名暴露 `rquickjs` / `llrt_*` 类型）。
pub(crate) trait SsrRuntime: Send + Sync + 'static {
    fn render<'a>(
        &'a self,
        req: KxedSsrRequest,
        bridge: SsrRequestBridge,
        budget: Duration,
    ) -> BoxFuture<'a, Result<KxedSsrResult, WebSsrError>>;

    fn reload(&self, source: String) -> BoxFuture<'_, Result<(), WebSsrError>>;

    #[cfg_attr(not(test), allow(dead_code))]
    fn total_memory_bytes(&self) -> BoxFuture<'_, usize>;

    fn shutdown(&self) -> BoxFuture<'_, ()>;
}

struct WorkerLease {
    idle_workers: Arc<SyncMutex<Vec<Worker>>>,
    worker: Option<Worker>,
    _permit: OwnedSemaphorePermit,
}

impl Drop for WorkerLease {
    fn drop(&mut self) {
        if let Some(worker) = self.worker.take() {
            self.idle_workers.lock().push(worker);
        }
    }
}

struct AllWorkersLease {
    idle_workers: Arc<SyncMutex<Vec<Worker>>>,
    workers: Vec<Worker>,
    _permit: OwnedSemaphorePermit,
}

impl Drop for AllWorkersLease {
    fn drop(&mut self) {
        if !self.workers.is_empty() {
            self.idle_workers.lock().append(&mut self.workers);
        }
    }
}

/// 预热后的 QuickJS-NG (`rquickjs`) Worker 池：启动预编译字节码、每请求隔离 `AsyncContext`
/// 与空闲队列无队头阻塞调度，强制内存/栈上限及 `interrupt_handler` 硬中断。
pub(crate) struct QuickJsSsrPool {
    pool_size: usize,
    idle_workers: Arc<SyncMutex<Vec<Worker>>>,
    permits: Arc<Semaphore>,
    bundle: RwLock<CompiledBundle>,
    stack_exec: Option<LargeStackExecutor>,
}

impl QuickJsSsrPool {
    #[cfg_attr(not(test), allow(dead_code))]
    pub async fn new(
        source: String,
        pool_size: usize,
        max_memory_bytes: usize,
        max_stack_bytes: usize,
    ) -> Result<Self, WebSsrError> {
        Self::new_with_stack_mode(source, pool_size, max_memory_bytes, max_stack_bytes, false).await
    }

    pub async fn new_with_stack_mode(
        source: String,
        pool_size: usize,
        max_memory_bytes: usize,
        max_stack_bytes: usize,
        use_large_stack_thread: bool,
    ) -> Result<Self, WebSsrError> {
        let count = pool_size.max(1);
        let stack_exec = use_large_stack_thread
            .then(LargeStackExecutor::new)
            .transpose()?;
        let init = async move {
            let mut workers = Vec::with_capacity(count);
            let first_rt = create_configured_runtime(max_memory_bytes, max_stack_bytes).await?;
            let bundle = compile_bundle(&first_rt, &source).await?;
            workers.push(Worker::new(first_rt, max_memory_bytes));
            for _ in 1..count {
                let rt = create_configured_runtime(max_memory_bytes, max_stack_bytes).await?;
                workers.push(Worker::new(rt, max_memory_bytes));
            }
            Ok::<_, WebSsrError>((workers, bundle))
        };
        let (workers, bundle) = match &stack_exec {
            Some(exec) => exec.run(init).await??,
            None => init.await?,
        };
        Ok(Self {
            pool_size: count,
            idle_workers: Arc::new(SyncMutex::new(workers)),
            permits: Arc::new(Semaphore::new(count)),
            bundle: RwLock::new(bundle),
            stack_exec,
        })
    }

    async fn run_on_executor<F, T>(&self, fut: F) -> Result<T, WebSsrError>
    where
        F: Future<Output = T> + Send + 'static,
        T: Send + 'static,
    {
        match &self.stack_exec {
            Some(exec) => exec.run(fut).await,
            None => Ok(fut.await),
        }
    }

    async fn acquire_worker(&self) -> Result<WorkerLease, WebSsrError> {
        let permit = Arc::clone(&self.permits)
            .acquire_owned()
            .await
            .map_err(|_| WebSsrError::Runtime("SSR worker pool closed".to_owned()))?;
        let worker = self
            .idle_workers
            .lock()
            .pop()
            .ok_or_else(|| WebSsrError::Runtime("SSR worker pool exhausted".to_owned()))?;
        Ok(WorkerLease {
            idle_workers: Arc::clone(&self.idle_workers),
            worker: Some(worker),
            _permit: permit,
        })
    }

    async fn acquire_all_workers(&self) -> Result<AllWorkersLease, WebSsrError> {
        let permit = Arc::clone(&self.permits)
            .acquire_many_owned(self.pool_size as u32)
            .await
            .map_err(|_| WebSsrError::Runtime("SSR worker pool closed".to_owned()))?;
        let workers = std::mem::take(&mut *self.idle_workers.lock());
        Ok(AllWorkersLease {
            idle_workers: Arc::clone(&self.idle_workers),
            workers,
            _permit: permit,
        })
    }
}

impl SsrRuntime for QuickJsSsrPool {
    fn render<'a>(
        &'a self,
        req: KxedSsrRequest,
        bridge: SsrRequestBridge,
        budget: Duration,
    ) -> BoxFuture<'a, Result<KxedSsrResult, WebSsrError>> {
        Box::pin(async move {
            let bundle = self.bundle.read().clone();
            let lease = self.acquire_worker().await?;
            self.run_on_executor(async move {
                let worker = lease
                    .worker
                    .as_ref()
                    .ok_or_else(|| WebSsrError::Runtime("missing leased SSR worker".to_owned()))?;
                execute_in_worker(worker, &bundle, req, bridge, budget).await
            })
            .await?
        })
    }

    fn reload(&self, source: String) -> BoxFuture<'_, Result<(), WebSsrError>> {
        Box::pin(async move {
            let lease = self.acquire_worker().await?;
            let candidate = self
                .run_on_executor(async move {
                    let worker = lease.worker.as_ref().ok_or_else(|| {
                        WebSsrError::Runtime("missing leased SSR worker".to_owned())
                    })?;
                    compile_bundle(&worker.runtime, &source).await
                })
                .await??;
            *self.bundle.write() = candidate;
            Ok(())
        })
    }

    fn total_memory_bytes(&self) -> BoxFuture<'_, usize> {
        Box::pin(async move {
            let Ok(all_lease) = self.acquire_all_workers().await else {
                return 0;
            };
            self.run_on_executor(async move {
                let mut total = 0usize;
                for w in &all_lease.workers {
                    let usage = w.runtime.memory_usage().await;
                    total = total.saturating_add(usage.malloc_size.max(0) as usize);
                }
                total
            })
            .await
            .unwrap_or(0)
        })
    }

    fn shutdown(&self) -> BoxFuture<'_, ()> {
        Box::pin(async move {
            let Ok(all_lease) = self.acquire_all_workers().await else {
                return;
            };
            let _ = self
                .run_on_executor(async move {
                    for w in &all_lease.workers {
                        w.runtime.idle().await;
                        w.runtime.run_gc().await;
                    }
                })
                .await;
        })
    }
}
