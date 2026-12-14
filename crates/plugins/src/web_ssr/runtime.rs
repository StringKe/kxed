use crate::web_ssr::bridge::SsrRequestBridge;
use crate::web_ssr::config::DEFAULT_GC_INTERVAL_REQUESTS;
use crate::web_ssr::context::{KxedSsrRequest, KxedSsrResult};
use crate::web_ssr::error::WebSsrError;
use crate::web_ssr::sandbox::{install_sandbox_globals, WhitelistLoader, WhitelistResolver};
use crate::web_ssr::timers::TimerGuard;
use futures_util::future::BoxFuture;
use parking_lot::{Mutex as SyncMutex, RwLock};
use rquickjs::prelude::Func;
use rquickjs::{AsyncContext, AsyncRuntime, CatchResultExt, CaughtError, Ctx, Function, Module};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::{oneshot, Mutex};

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

/// 预热后的 QuickJS-NG (`rquickjs`) Worker 池：每请求创建隔离 `AsyncContext` 并周期 GC，
/// 强制内存上限、栈上限与 `interrupt_handler` 超时硬中断。
pub(crate) struct QuickJsSsrPool {
    workers: Vec<Mutex<Worker>>,
    next_worker: AtomicUsize,
    source: RwLock<Arc<str>>,
}

impl QuickJsSsrPool {
    pub async fn new(
        source: String,
        pool_size: usize,
        max_memory_bytes: usize,
        max_stack_bytes: usize,
    ) -> Result<Self, WebSsrError> {
        let count = pool_size.max(1);
        let source_arc: Arc<str> = Arc::from(source);
        let mut workers = Vec::with_capacity(count);
        for _ in 0..count {
            let worker =
                create_warmed_worker(&source_arc, max_memory_bytes, max_stack_bytes).await?;
            workers.push(Mutex::new(worker));
        }
        Ok(Self {
            workers,
            next_worker: AtomicUsize::new(0),
            source: RwLock::new(source_arc),
        })
    }

    async fn acquire_worker(&self) -> tokio::sync::MutexGuard<'_, Worker> {
        let start = self.next_worker.fetch_add(1, Ordering::Relaxed) % self.workers.len();
        for offset in 0..self.workers.len() {
            let idx = (start + offset) % self.workers.len();
            if let Ok(guard) = self.workers[idx].try_lock() {
                return guard;
            }
        }
        self.workers[start].lock().await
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
            let source = Arc::clone(&*self.source.read());
            let worker = self.acquire_worker().await;
            execute_in_worker(&worker, &source, req, bridge, budget).await
        })
    }

    fn reload(&self, source: String) -> BoxFuture<'_, Result<(), WebSsrError>> {
        Box::pin(async move {
            let candidate: Arc<str> = Arc::from(source);
            let worker = self.acquire_worker().await;
            validate_module_compile(&worker.runtime, &candidate).await?;
            *self.source.write() = candidate;
            Ok(())
        })
    }

    fn total_memory_bytes(&self) -> BoxFuture<'_, usize> {
        Box::pin(async move {
            let mut total = 0usize;
            for worker in &self.workers {
                let guard = worker.lock().await;
                let usage = guard.runtime.memory_usage().await;
                total = total.saturating_add(usage.malloc_size.max(0) as usize);
            }
            total
        })
    }

    fn shutdown(&self) -> BoxFuture<'_, ()> {
        Box::pin(async move {
            for worker in &self.workers {
                let guard = worker.lock().await;
                guard.runtime.idle().await;
                guard.runtime.run_gc().await;
            }
        })
    }
}

async fn create_warmed_worker(
    source: &str,
    max_memory_bytes: usize,
    max_stack_bytes: usize,
) -> Result<Worker, WebSsrError> {
    let runtime = AsyncRuntime::new()
        .map_err(|err| WebSsrError::Runtime(format!("create AsyncRuntime failed: {err}")))?;
    runtime.set_memory_limit(max_memory_bytes).await;
    runtime.set_max_stack_size(max_stack_bytes).await;
    runtime
        .set_loader(WhitelistResolver, WhitelistLoader::new())
        .await;
    validate_module_compile(&runtime, source).await?;
    Ok(Worker {
        runtime,
        requests_since_gc: AtomicUsize::new(0),
        max_memory_bytes,
    })
}

async fn validate_module_compile(runtime: &AsyncRuntime, source: &str) -> Result<(), WebSsrError> {
    let ctx = AsyncContext::full(runtime)
        .await
        .map_err(|err| WebSsrError::Runtime(format!("create warmup AsyncContext failed: {err}")))?;
    let src = source.to_owned();
    let compiled = ctx
        .with(move |ctx| {
            Module::declare(ctx.clone(), "ssr.js", src.into_bytes())
                .catch(&ctx)
                .map(|_| ())
                .map_err(|err| format_caught_error(&err))
        })
        .await;
    drop(ctx);
    runtime.idle().await;
    compiled.map_err(WebSsrError::Runtime)
}

async fn execute_in_worker(
    worker: &Worker,
    source: &str,
    req: KxedSsrRequest,
    bridge: SsrRequestBridge,
    budget: Duration,
) -> Result<KxedSsrResult, WebSsrError> {
    let deadline = Instant::now() + budget;
    let interrupted = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&interrupted);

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
            return Err(WebSsrError::Runtime(format!(
                "create request AsyncContext failed: {err}"
            )));
        }
    };

    let req_json = serde_json::to_string(&req)
        .map_err(|err| WebSsrError::Runtime(format!("serialize KxedSsrRequest failed: {err}")))?;
    let timer_guard = TimerGuard::new();
    let timer_for_ctx = timer_guard.clone();
    let src = source.to_owned();
    let (tx, mut rx) = oneshot::channel::<Result<String, String>>();
    let shared_tx = Arc::new(SyncMutex::new(Some(tx)));

    let setup_result = ctx
        .with(move |ctx| {
            install_sandbox_globals(&ctx, bridge, timer_for_ctx, deadline)
                .catch(&ctx)
                .map_err(|err| format_caught_error(&err))?;
            dispatch_render(&ctx, &src, &req_json, shared_tx)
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

    let count = worker.requests_since_gc.fetch_add(1, Ordering::Relaxed) + 1;
    let should_gc = count.is_multiple_of(DEFAULT_GC_INTERVAL_REQUESTS) || {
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

type RenderResultSender = Arc<SyncMutex<Option<oneshot::Sender<Result<String, String>>>>>;

fn dispatch_render<'js>(
    ctx: &Ctx<'js>,
    source: &str,
    req_json: &str,
    shared_tx: RenderResultSender,
) -> Result<(), String> {
    let module = Module::declare(ctx.clone(), "ssr.js", source.as_bytes())
        .catch(ctx)
        .map_err(|err| format_caught_error(&err))?;
    let (evaluated, eval_promise) = module
        .eval()
        .catch(ctx)
        .map_err(|err| format_caught_error(&err))?;
    let ns = evaluated
        .namespace()
        .catch(ctx)
        .map_err(|err| format_caught_error(&err))?;

    let ok_tx = Arc::clone(&shared_tx);
    let resolve_fn = Func::from(move |json: String| -> rquickjs::Result<()> {
        if let Some(tx) = ok_tx.lock().take() {
            let _ = tx.send(Ok(json));
        }
        Ok(())
    });

    let err_tx = shared_tx;
    let reject_fn = Func::from(move |msg: String| -> rquickjs::Result<()> {
        if let Some(tx) = err_tx.lock().take() {
            let _ = tx.send(Err(msg));
        }
        Ok(())
    });

    let runner: Function = ctx
        .eval(
            r#"(evalPromise, ns, reqJson, resolveFn, rejectFn) => {
                const formatErr = (e) => e instanceof Error
                    ? ((e.stack ? `${e.message}\n${e.stack}` : e.message) + (e.cause ? `\nCaused by: ${formatErr(e.cause)}` : ''))
                    : String(e);
                Promise.resolve(evalPromise).then(() => {
                    try {
                        const fn = ns?.render ?? ns?.default?.render ?? globalThis.render;
                        if (typeof fn !== 'function') {
                            rejectFn('server/ssr.js must export async function render(req)');
                            return;
                        }
                        const req = JSON.parse(reqJson);
                        return Promise.resolve(fn(req)).then(
                            (res) => {
                                try {
                                    resolveFn(JSON.stringify(res ?? {}));
                                } catch (serErr) {
                                    rejectFn(formatErr(serErr));
                                }
                            },
                            (err) => rejectFn(formatErr(err))
                        );
                    } catch (syncErr) {
                        rejectFn(formatErr(syncErr));
                    }
                }, (evalErr) => rejectFn(formatErr(evalErr)));
            }"#,
        )
        .catch(ctx)
        .map_err(|err| format_caught_error(&err))?;

    runner
        .call::<_, ()>((eval_promise, ns, req_json, resolve_fn, reject_fn))
        .catch(ctx)
        .map_err(|err| format_caught_error(&err))
}

fn format_caught_error(err: &CaughtError<'_>) -> String {
    match err {
        CaughtError::Exception(ex) => {
            let msg = ex.message().unwrap_or_else(|| "JS exception".to_owned());
            match ex.stack() {
                Some(stack) if !stack.trim().is_empty() => format!("{msg}\n{stack}"),
                _ => msg,
            }
        }
        CaughtError::Value(val) => format!("JS thrown value: {val:?}"),
        CaughtError::Error(e) => e.to_string(),
    }
}
