use crate::web_ssr::bridge::SsrRequestBridge;
use crate::web_ssr::bytecode::{CompiledBundle, compile_bundle};
use crate::web_ssr::context::{KxedSsrRequest, KxedSsrResult};
use crate::web_ssr::error::WebSsrError;
use crate::web_ssr::runtime_worker::{
    Worker, create_configured_runtime, drain_idle, execute_in_worker,
};
use crate::web_ssr::stack_exec::LargeStackExecutor;
use futures_util::future::BoxFuture;
use parking_lot::{Mutex as SyncMutex, RwLock};
use std::future::Future;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use tracing::Instrument;

pub(crate) async fn run_on_blocking<F, T>(fut: F) -> Result<T, WebSsrError>
where
    F: Future<Output = T> + Send + 'static,
    T: Send + 'static,
{
    let handle = tokio::runtime::Handle::current();
    let dispatch = tracing::dispatcher::get_default(Clone::clone);
    let span = tracing::Span::current();
    tokio::task::spawn_blocking(move || {
        tracing::dispatcher::with_default(&dispatch, || handle.block_on(fut.instrument(span)))
    })
    .await
    .map_err(|err| WebSsrError::Runtime(format!("SSR blocking task failed: {err}")))
}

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

pub(crate) struct WorkerLease {
    idle_workers: Arc<SyncMutex<Vec<Worker>>>,
    pub(crate) worker: Option<Worker>,
    _permit: OwnedSemaphorePermit,
}

impl Drop for WorkerLease {
    fn drop(&mut self) {
        if let Some(worker) = self.worker.take()
            && !worker.poisoned
        {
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

/// 预热后的 QuickJS-NG (`rquickjs`) Worker 池：空闲队列无队头阻塞调度，强制内存/栈上限及
/// `interrupt_handler` 硬中断。`WebSsrPlugin` 与 `SsrRenderer` 共用。
pub(crate) struct WorkerPool {
    pool_size: usize,
    max_memory_bytes: usize,
    max_stack_bytes: usize,
    idle_workers: Arc<SyncMutex<Vec<Worker>>>,
    permits: Arc<Semaphore>,
    stack_exec: Option<LargeStackExecutor>,
}

impl WorkerPool {
    pub(crate) fn new(
        workers: Vec<Worker>,
        max_memory_bytes: usize,
        max_stack_bytes: usize,
        stack_exec: Option<LargeStackExecutor>,
    ) -> Self {
        let count = workers.len().max(1);
        Self {
            pool_size: count,
            max_memory_bytes,
            max_stack_bytes,
            idle_workers: Arc::new(SyncMutex::new(workers)),
            permits: Arc::new(Semaphore::new(count)),
            stack_exec,
        }
    }

    pub(crate) async fn run_on_executor<F, T>(&self, fut: F) -> Result<T, WebSsrError>
    where
        F: Future<Output = T> + Send + 'static,
        T: Send + 'static,
    {
        match &self.stack_exec {
            Some(exec) => exec.run(fut).await,
            None => run_on_blocking(fut).await,
        }
    }

    pub(crate) async fn acquire_worker(&self) -> Result<WorkerLease, WebSsrError> {
        let permit = Arc::clone(&self.permits)
            .acquire_owned()
            .await
            .map_err(|_| WebSsrError::Runtime("SSR worker pool closed".to_owned()))?;
        let popped = self.idle_workers.lock().pop();
        let worker = match popped {
            Some(worker) => worker,
            None => {
                let memory = self.max_memory_bytes;
                let stack = self.max_stack_bytes;
                let rt = self
                    .run_on_executor(async move { create_configured_runtime(memory, stack).await })
                    .await??;
                Worker::new(rt, memory, stack)
            }
        };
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

    pub(crate) async fn total_memory_bytes(&self) -> usize {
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
    }

    pub(crate) async fn shutdown(&self) {
        let Ok(all_lease) = self.acquire_all_workers().await else {
            return;
        };
        let _ = self
            .run_on_executor(async move {
                for w in &all_lease.workers {
                    let _ = drain_idle(&w.runtime, "shutdown").await;
                    w.runtime.run_gc().await;
                }
            })
            .await;
    }
}

/// 预热后的 QuickJS-NG (`rquickjs`) Worker 池：启动预编译字节码、每请求隔离 `AsyncContext`
/// 与空闲队列无队头阻塞调度，强制内存/栈上限及 `interrupt_handler` 硬中断。
pub(crate) struct QuickJsSsrPool {
    workers: WorkerPool,
    bundle: RwLock<CompiledBundle>,
    #[cfg(test)]
    compile_thread: std::thread::ThreadId,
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
            #[cfg(test)]
            let compile_thread = std::thread::current().id();
            let bundle = compile_bundle(&first_rt, &source).await?;
            workers.push(Worker::new(first_rt, max_memory_bytes, max_stack_bytes));
            for _ in 1..count {
                let rt = create_configured_runtime(max_memory_bytes, max_stack_bytes).await?;
                workers.push(Worker::new(rt, max_memory_bytes, max_stack_bytes));
            }
            #[cfg(test)]
            let out = (workers, bundle, compile_thread);
            #[cfg(not(test))]
            let out = (workers, bundle);
            Ok::<_, WebSsrError>(out)
        };
        let init_out = match &stack_exec {
            Some(exec) => exec.run(init).await??,
            None => run_on_blocking(init).await??,
        };
        #[cfg(test)]
        let (workers, bundle, compile_thread) = init_out;
        #[cfg(not(test))]
        let (workers, bundle) = init_out;
        Ok(Self {
            workers: WorkerPool::new(workers, max_memory_bytes, max_stack_bytes, stack_exec),
            bundle: RwLock::new(bundle),
            #[cfg(test)]
            compile_thread,
        })
    }

    #[cfg(test)]
    pub(crate) fn compile_thread_id(&self) -> std::thread::ThreadId {
        self.compile_thread
    }

    async fn run_on_executor<F, T>(&self, fut: F) -> Result<T, WebSsrError>
    where
        F: Future<Output = T> + Send + 'static,
        T: Send + 'static,
    {
        self.workers.run_on_executor(fut).await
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
            let mut lease = self.workers.acquire_worker().await?;
            self.workers
                .run_on_executor(async move {
                    let worker = lease.worker.as_mut().ok_or_else(|| {
                        WebSsrError::Runtime("missing leased SSR worker".to_owned())
                    })?;
                    execute_in_worker(worker, &bundle, req, bridge, budget).await
                })
                .await?
        })
    }

    fn reload(&self, source: String) -> BoxFuture<'_, Result<(), WebSsrError>> {
        Box::pin(async move {
            let lease = self.workers.acquire_worker().await?;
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
        Box::pin(async move { self.workers.total_memory_bytes().await })
    }

    fn shutdown(&self) -> BoxFuture<'_, ()> {
        Box::pin(async move { self.workers.shutdown().await })
    }
}
