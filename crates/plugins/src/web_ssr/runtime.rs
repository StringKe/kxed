use crate::web_ssr::bridge::SsrRequestBridge;
use crate::web_ssr::bytecode::{
    compile_bundle, dispatch_render, format_caught_error, CompiledBundle,
};
use crate::web_ssr::config::DEFAULT_GC_INTERVAL_REQUESTS;
use crate::web_ssr::context::{KxedSsrRequest, KxedSsrResult};
use crate::web_ssr::error::WebSsrError;
use crate::web_ssr::rejections::RejectionLog;
use crate::web_ssr::sandbox::{install_sandbox_globals, WhitelistLoader, WhitelistResolver};
use crate::web_ssr::timers::TimerGuard;
use futures_util::future::BoxFuture;
use parking_lot::{Mutex as SyncMutex, RwLock};
use rquickjs::{AsyncContext, AsyncRuntime, CatchResultExt};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::{oneshot, Semaphore};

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

struct Worker {
    runtime: AsyncRuntime,
    requests_since_gc: AtomicUsize,
    max_memory_bytes: usize,
}

struct WorkerLease<'a> {
    pool: &'a QuickJsSsrPool,
    worker: Option<Worker>,
    _permit: tokio::sync::SemaphorePermit<'a>,
}

impl Drop for WorkerLease<'_> {
    fn drop(&mut self) {
        if let Some(worker) = self.worker.take() {
            self.pool.idle_workers.lock().push(worker);
        }
    }
}

/// 预热后的 QuickJS-NG (`rquickjs`) Worker 池：启动预编译字节码、每请求隔离 `AsyncContext`
/// 与空闲队列无队头阻塞调度，强制内存/栈上限及 `interrupt_handler` 硬中断。
pub(crate) struct QuickJsSsrPool {
    pool_size: usize,
    idle_workers: SyncMutex<Vec<Worker>>,
    permits: Semaphore,
    bundle: RwLock<CompiledBundle>,
}

impl QuickJsSsrPool {
    pub async fn new(
        source: String,
        pool_size: usize,
        max_memory_bytes: usize,
        max_stack_bytes: usize,
    ) -> Result<Self, WebSsrError> {
        let count = pool_size.max(1);
        let mut workers = Vec::with_capacity(count);
        let first_rt = create_configured_runtime(max_memory_bytes, max_stack_bytes).await?;
        let bundle = compile_bundle(&first_rt, &source).await?;
        workers.push(Worker {
            runtime: first_rt,
            requests_since_gc: AtomicUsize::new(0),
            max_memory_bytes,
        });
        for _ in 1..count {
            let rt = create_configured_runtime(max_memory_bytes, max_stack_bytes).await?;
            workers.push(Worker {
                runtime: rt,
                requests_since_gc: AtomicUsize::new(0),
                max_memory_bytes,
            });
        }
        Ok(Self {
            pool_size: count,
            idle_workers: SyncMutex::new(workers),
            permits: Semaphore::new(count),
            bundle: RwLock::new(bundle),
        })
    }

    async fn acquire_worker(&self) -> Result<WorkerLease<'_>, WebSsrError> {
        let permit = self
            .permits
            .acquire()
            .await
            .map_err(|_| WebSsrError::Runtime("SSR worker pool closed".to_owned()))?;
        let worker = self
            .idle_workers
            .lock()
            .pop()
            .ok_or_else(|| WebSsrError::Runtime("SSR worker pool exhausted".to_owned()))?;
        Ok(WorkerLease {
            pool: self,
            worker: Some(worker),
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
            let worker = lease
                .worker
                .as_ref()
                .ok_or_else(|| WebSsrError::Runtime("missing leased SSR worker".to_owned()))?;
            execute_in_worker(worker, &bundle, req, bridge, budget).await
        })
    }

    fn reload(&self, source: String) -> BoxFuture<'_, Result<(), WebSsrError>> {
        Box::pin(async move {
            let lease = self.acquire_worker().await?;
            let worker = lease
                .worker
                .as_ref()
                .ok_or_else(|| WebSsrError::Runtime("missing leased SSR worker".to_owned()))?;
            let candidate = compile_bundle(&worker.runtime, &source).await?;
            *self.bundle.write() = candidate;
            Ok(())
        })
    }

    fn total_memory_bytes(&self) -> BoxFuture<'_, usize> {
        Box::pin(async move {
            let Ok(_all) = self.permits.acquire_many(self.pool_size as u32).await else {
                return 0;
            };
            let workers = std::mem::take(&mut *self.idle_workers.lock());
            let mut total = 0usize;
            for w in &workers {
                let usage = w.runtime.memory_usage().await;
                total = total.saturating_add(usage.malloc_size.max(0) as usize);
            }
            *self.idle_workers.lock() = workers;
            total
        })
    }

    fn shutdown(&self) -> BoxFuture<'_, ()> {
        Box::pin(async move {
            let Ok(_all) = self.permits.acquire_many(self.pool_size as u32).await else {
                return;
            };
            let workers = std::mem::take(&mut *self.idle_workers.lock());
            for w in &workers {
                w.runtime.idle().await;
                w.runtime.run_gc().await;
            }
            *self.idle_workers.lock() = workers;
        })
    }
}

async fn create_configured_runtime(
    max_memory_bytes: usize,
    max_stack_bytes: usize,
) -> Result<AsyncRuntime, WebSsrError> {
    let runtime = AsyncRuntime::new()
        .map_err(|err| WebSsrError::Runtime(format!("create AsyncRuntime failed: {err}")))?;
    runtime.set_memory_limit(max_memory_bytes).await;
    runtime.set_max_stack_size(max_stack_bytes).await;
    runtime
        .set_loader(WhitelistResolver, WhitelistLoader::new())
        .await;
    Ok(runtime)
}

async fn execute_in_worker(
    worker: &Worker,
    bundle: &CompiledBundle,
    req: KxedSsrRequest,
    bridge: SsrRequestBridge,
    budget: Duration,
) -> Result<KxedSsrResult, WebSsrError> {
    let deadline = Instant::now() + budget;
    let interrupted = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&interrupted);
    let request_id = req.context.trace_id.clone();
    let rejections = RejectionLog::default();
    worker
        .runtime
        .set_host_promise_rejection_tracker(Some(rejections.tracker()))
        .await;

    worker
        .runtime
        .set_interrupt_handler(Some(Box::new(move || {
            flag.load(Ordering::Relaxed) || Instant::now() >= deadline
        })))
        .await;

    let ctx = match AsyncContext::full(&worker.runtime).await {
        Ok(ctx) => ctx,
        Err(err) => {
            worker.runtime.set_interrupt_handler(None).await;
            worker
                .runtime
                .set_host_promise_rejection_tracker(None)
                .await;
            return Err(WebSsrError::Runtime(format!(
                "create request AsyncContext failed: {err}"
            )));
        }
    };

    let req_json = serde_json::to_string(&req)
        .map_err(|err| WebSsrError::Runtime(format!("serialize KxedSsrRequest failed: {err}")))?;
    let timer_guard = TimerGuard::new();
    let timer_for_ctx = timer_guard.clone();
    let bundle_cloned = bundle.clone();
    let (tx, mut rx) = oneshot::channel::<Result<String, String>>();
    let shared_tx = Arc::new(SyncMutex::new(Some(tx)));

    let setup_result = ctx
        .with(move |ctx| {
            install_sandbox_globals(&ctx, bridge, timer_for_ctx, deadline)
                .catch(&ctx)
                .map_err(|err| format_caught_error(&err))?;
            dispatch_render(&ctx, &bundle_cloned, &req_json, shared_tx)
        })
        .await;

    let outcome = match setup_result {
        Err(err) => Ok(Err(err)),
        Ok(()) => {
            let tokio_deadline = tokio::time::Instant::from_std(deadline);
            tokio::time::timeout_at(tokio_deadline, async {
                let drive_fut = worker.runtime.drive();
                tokio::pin!(drive_fut);
                tokio::select! {
                    biased;
                    res = &mut rx => match res {
                        Ok(r) => r,
                        Err(_) => std::future::pending().await,
                    },
                    () = &mut drive_fut => match rx.await {
                        Ok(r) => r,
                        Err(_) => std::future::pending().await,
                    },
                }
            })
            .await
        }
    };

    interrupted.store(true, Ordering::Release);
    timer_guard.cancel_all();
    worker.runtime.set_interrupt_handler(None).await;
    drop(ctx);
    worker.runtime.idle().await;
    worker
        .runtime
        .set_host_promise_rejection_tracker(None)
        .await;
    rejections.report(&request_id);

    let count = worker.requests_since_gc.fetch_add(1, Ordering::Relaxed) + 1;
    let should_gc =
        !matches!(outcome, Ok(Ok(_))) || count.is_multiple_of(DEFAULT_GC_INTERVAL_REQUESTS) || {
            let usage = worker.runtime.memory_usage().await;
            (usage.malloc_size.max(0) as usize) > worker.max_memory_bytes / 2
        };
    if should_gc {
        worker.runtime.run_gc().await;
    }

    match outcome {
        Ok(Ok(result_json)) => serde_json::from_str::<KxedSsrResult>(&result_json)
            .map_err(|err| WebSsrError::Runtime(format!("invalid KxedSsrResult JSON: {err}"))),
        Ok(Err(msg)) => {
            if Instant::now() >= deadline || msg.contains("interrupted") {
                Err(WebSsrError::Timeout)
            } else {
                Err(WebSsrError::Runtime(msg))
            }
        }
        Err(_elapsed) => Err(WebSsrError::Timeout),
    }
}
