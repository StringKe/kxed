use crate::web_ssr::bridge::SsrRequestBridge;
use crate::web_ssr::bytecode::{dispatch_render, CompiledBundle};
use crate::web_ssr::config::DEFAULT_GC_INTERVAL_REQUESTS;
use crate::web_ssr::context::{KxedSsrRequest, KxedSsrResult};
use crate::web_ssr::error::WebSsrError;
use crate::web_ssr::failure::ScriptError;
use crate::web_ssr::rejections::RejectionLog;
use crate::web_ssr::sandbox::{install_sandbox_globals, WhitelistLoader, WhitelistResolver};
use crate::web_ssr::timers::TimerGuard;
use parking_lot::Mutex as SyncMutex;
use rquickjs::{AsyncContext, AsyncRuntime, CatchResultExt, Ctx};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::oneshot;

pub(crate) struct Worker {
    pub(crate) runtime: AsyncRuntime,
    requests_since_gc: AtomicUsize,
    max_memory_bytes: usize,
}

impl Worker {
    pub(crate) fn new(runtime: AsyncRuntime, max_memory_bytes: usize) -> Self {
        Self {
            runtime,
            requests_since_gc: AtomicUsize::new(0),
            max_memory_bytes,
        }
    }
}

pub(crate) async fn create_configured_runtime(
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

pub(crate) async fn execute_in_worker(
    worker: &Worker,
    bundle: &CompiledBundle,
    req: KxedSsrRequest,
    bridge: SsrRequestBridge,
    budget: Duration,
) -> Result<KxedSsrResult, WebSsrError> {
    let request_id = req.context.trace_id.clone();
    let req_json = serde_json::to_string(&req)
        .map_err(|err| WebSsrError::Runtime(format!("serialize KxedSsrRequest failed: {err}")))?;
    let bundle = bundle.clone();
    let result_json = run_in_worker(
        worker,
        &request_id,
        budget,
        move |ctx, guard, deadline, tx| {
            install_sandbox_globals(&ctx, bridge, guard.clone(), deadline)
                .catch(&ctx)
                .map_err(|err| ScriptError::from_caught(&err))?;
            dispatch_render(&ctx, &bundle, &req_json, Arc::new(SyncMutex::new(Some(tx))))
        },
    )
    .await?;
    serde_json::from_str::<KxedSsrResult>(&result_json)
        .map_err(|err| WebSsrError::Runtime(format!("invalid KxedSsrResult JSON: {err}")))
}

/// 在 Worker 内新建隔离 `AsyncContext` 执行一次渲染：受预算超时与中断保护，结束后清理定时器、
/// 报告未处理 rejection，并按间隔或内存水位触发 GC。
pub(crate) async fn run_in_worker(
    worker: &Worker,
    request_id: &str,
    budget: Duration,
    setup: impl FnOnce(
            Ctx<'_>,
            &TimerGuard,
            Instant,
            oneshot::Sender<Result<String, ScriptError>>,
        ) -> Result<(), ScriptError>
        + Send,
) -> Result<String, WebSsrError> {
    let deadline = Instant::now() + budget;
    let interrupted = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&interrupted);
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

    let timer_guard = TimerGuard::new();
    let timer_for_ctx = timer_guard.clone();
    let (tx, mut rx) = oneshot::channel::<Result<String, ScriptError>>();
    let setup_result = ctx
        .with(move |ctx| setup(ctx, &timer_for_ctx, deadline, tx))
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
    rejections.report(request_id);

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
        Ok(Ok(result_json)) => Ok(result_json),
        Ok(Err(failure)) => {
            let rendered = failure.to_string();
            if Instant::now() >= deadline || rendered.contains("interrupted") {
                Err(WebSsrError::Timeout)
            } else {
                tracing::error!(
                    target: "kxed::web_ssr",
                    request_id,
                    name = failure.name.as_str(),
                    message = failure.message.as_str(),
                    error = rendered.as_str(),
                    stack = failure.stack.as_str(),
                    "SSR render script threw"
                );
                Err(WebSsrError::Runtime(rendered))
            }
        }
        Err(_elapsed) => Err(WebSsrError::Timeout),
    }
}
