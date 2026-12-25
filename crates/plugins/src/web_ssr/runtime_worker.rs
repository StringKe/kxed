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

const MAX_IDLE_DRAIN_ERRORS: usize = 64;
const MAX_IDLE_DRAIN_BUDGET: Duration = Duration::from_millis(200);

pub(crate) struct Worker {
    pub(crate) runtime: AsyncRuntime,
    requests_since_gc: AtomicUsize,
    max_memory_bytes: usize,
    max_stack_bytes: usize,
    pub(crate) poisoned: bool,
}

impl Worker {
    pub(crate) fn new(
        runtime: AsyncRuntime,
        max_memory_bytes: usize,
        max_stack_bytes: usize,
    ) -> Self {
        Self {
            runtime,
            requests_since_gc: AtomicUsize::new(0),
            max_memory_bytes,
            max_stack_bytes,
            poisoned: false,
        }
    }
}

/// 循环排空 runtime 剩余微任务队列，直到 `idle()` 返回 `Ok(())` 或达到失败次数/时间上限。
/// 返回 `true` 表示队列已清空，`false` 表示达到上限仍有残留任务（调用方应丢弃并重建 runtime）。
pub(crate) async fn drain_idle(runtime: &AsyncRuntime, context: &str) -> bool {
    let deadline = Instant::now() + MAX_IDLE_DRAIN_BUDGET;
    let tokio_deadline = tokio::time::Instant::from_std(deadline);
    runtime
        .set_interrupt_handler(Some(Box::new(move || Instant::now() >= deadline)))
        .await;
    let mut errors = 0usize;
    let drained = loop {
        match tokio::time::timeout_at(tokio_deadline, runtime.idle()).await {
            Ok(Ok(())) => break true,
            Ok(Err(err)) => {
                errors += 1;
                tracing::warn!(
                    target: "kxed::web_ssr",
                    context,
                    attempt = errors,
                    error = %err,
                    "SSR queued job threw during idle drain"
                );
                if errors >= MAX_IDLE_DRAIN_ERRORS || Instant::now() >= deadline {
                    break false;
                }
                tokio::task::yield_now().await;
            }
            Err(_elapsed) => {
                tracing::warn!(
                    target: "kxed::web_ssr",
                    context,
                    errors,
                    "SSR idle drain timed out with pending jobs"
                );
                break false;
            }
        }
    };
    runtime.set_interrupt_handler(None).await;
    drained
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

fn job_script_error(message: String) -> ScriptError {
    ScriptError {
        name: "JobError".to_owned(),
        message,
        stack: String::new(),
        cause: None,
    }
}

pub(crate) async fn execute_in_worker(
    worker: &mut Worker,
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
    worker: &mut Worker,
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
            let timer_check = timer_guard.clone();
            tokio::time::timeout_at(tokio_deadline, async {
                let mut last_job_err: Option<String> = None;
                loop {
                    let drive_fut = worker.runtime.drive();
                    tokio::pin!(drive_fut);
                    tokio::select! {
                        biased;
                        res = &mut rx => match res {
                            Ok(r) => break r,
                            Err(_) => break std::future::pending().await,
                        },
                        drive_res = &mut drive_fut => match rx.try_recv() {
                            Ok(r) => break r,
                            Err(oneshot::error::TryRecvError::Closed) => {
                                let msg = drive_res.err().map(|e| e.to_string()).or_else(|| last_job_err.take());
                                match msg {
                                    Some(message) => break Err(job_script_error(message)),
                                    None => break std::future::pending().await,
                                }
                            }
                            Err(oneshot::error::TryRecvError::Empty) => match drive_res {
                                Ok(()) => {
                                    if !timer_check.has_active() {
                                        if let Some(msg) = last_job_err.take() {
                                            break Err(job_script_error(msg));
                                        }
                                    }
                                    match rx.await {
                                        Ok(r) => break r,
                                        Err(_) => break std::future::pending().await,
                                    }
                                }
                                // 后台任务抛错后不立即中止，优先等渲染结果落地或活跃定时器清空；
                                // 若页面抛错后永不返回结果且仍有定时器活跃，则会等满预算后以 504 返回（原为立刻 500）。
                                Err(err) => {
                                    tracing::warn!(
                                        target: "kxed::web_ssr",
                                        request_id,
                                        error = %err,
                                        "SSR background job threw"
                                    );
                                    last_job_err = Some(err.to_string());
                                    tokio::task::yield_now().await;
                                }
                            },
                        },
                    }
                }
            })
            .await
        }
    };

    interrupted.store(true, Ordering::Release);
    timer_guard.cancel_all();
    drop(ctx);
    let drained = drain_idle(&worker.runtime, request_id).await;
    worker
        .runtime
        .set_host_promise_rejection_tracker(None)
        .await;
    rejections.report(request_id);

    if !drained {
        tracing::warn!(
            target: "kxed::web_ssr",
            request_id,
            "SSR worker failed to drain idle queue; rebuilding runtime"
        );
        match create_configured_runtime(worker.max_memory_bytes, worker.max_stack_bytes).await {
            Ok(fresh_rt) => {
                worker.runtime = fresh_rt;
                worker.requests_since_gc.store(0, Ordering::Relaxed);
            }
            Err(err) => {
                tracing::warn!(
                    target: "kxed::web_ssr",
                    request_id,
                    error = %err,
                    "SSR worker runtime rebuild failed; retiring worker"
                );
                worker.poisoned = true;
            }
        }
    } else {
        let count = worker.requests_since_gc.fetch_add(1, Ordering::Relaxed) + 1;
        let should_gc = !matches!(outcome, Ok(Ok(_)))
            || count.is_multiple_of(DEFAULT_GC_INTERVAL_REQUESTS)
            || {
                let usage = worker.runtime.memory_usage().await;
                (usage.malloc_size.max(0) as usize) > worker.max_memory_bytes / 2
            };
        if should_gc {
            worker.runtime.run_gc().await;
        }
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
