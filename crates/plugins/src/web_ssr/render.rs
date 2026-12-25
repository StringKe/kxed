//! 进程内 QuickJS 渲染库：传入模板 bundle 与 `KxedSsrRequest`，返回 `KxedSsrResult`；与
//! `WebSsrPlugin` 共用 Worker 池、沙箱、内存/栈上限与超时。每次渲染使用独立 `AsyncContext`，
//! 不保留跨次状态。

use crate::web_ssr::admission::RenderAdmission;
use crate::web_ssr::bridge::SsrRequestBridge;
use crate::web_ssr::bytecode::{CompiledBundle, compile_bundle};
use crate::web_ssr::config::{
    DEFAULT_BUDGET_MS, DEFAULT_CONCURRENCY, DEFAULT_MEMORY_LIMIT_BYTES, default_pool_size,
};
use crate::web_ssr::context::{KxedSsrRequest, KxedSsrResult};
use crate::web_ssr::error::WebSsrError;
use crate::web_ssr::runtime::WorkerPool;
use crate::web_ssr::runtime_worker::{
    Worker, create_configured_runtime, drain_idle, execute_in_worker,
};
use crate::web_ssr::stack_exec::LargeStackExecutor;
use kxed_core::AppCtx;
use kxed_core::plugin::AppState;
use std::sync::Arc;
use std::time::Duration;
use tokio::time::Instant;
use url::Url;

/// 渲染库默认并发渲染数。
pub const DEFAULT_RENDER_CONCURRENCY: usize = DEFAULT_CONCURRENCY;
/// 渲染库默认单次渲染预算。
pub const DEFAULT_RENDER_BUDGET: Duration = Duration::from_millis(DEFAULT_BUDGET_MS);
/// 渲染库默认单 Worker 内存上限。
pub const DEFAULT_RENDER_MEMORY_LIMIT: usize = DEFAULT_MEMORY_LIMIT_BYTES;

/// 渲染库资源限额。`Default` 取值与投放前调试一致的保守值：并发 4、排队 16、预算 2 秒、
/// 单 Worker 64 MiB。
#[derive(Clone, Debug)]
pub struct SsrRenderConfig {
    pool_size: usize,
    concurrency: usize,
    max_queued: usize,
    budget: Duration,
    max_memory_bytes: usize,
    max_stack_bytes: usize,
    use_large_stack_thread: bool,
}

impl Default for SsrRenderConfig {
    fn default() -> Self {
        let concurrency = DEFAULT_RENDER_CONCURRENCY;
        Self {
            pool_size: default_pool_size(),
            concurrency,
            max_queued: concurrency * 4,
            budget: DEFAULT_RENDER_BUDGET,
            max_memory_bytes: DEFAULT_RENDER_MEMORY_LIMIT,
            max_stack_bytes: crate::web_ssr::config::DEFAULT_STACK_LIMIT_BYTES,
            use_large_stack_thread: false,
        }
    }
}

impl SsrRenderConfig {
    #[must_use]
    pub fn with_pool_size(mut self, pool_size: usize) -> Self {
        self.pool_size = pool_size.max(1);
        self
    }

    #[must_use]
    pub fn with_concurrency(mut self, concurrency: usize) -> Self {
        self.concurrency = concurrency.max(1);
        self
    }

    #[must_use]
    pub fn with_max_queued(mut self, max_queued: usize) -> Self {
        self.max_queued = max_queued;
        self
    }

    #[must_use]
    pub fn with_budget(mut self, budget: Duration) -> Self {
        self.budget = budget;
        self
    }

    /// 单个 QuickJS Runtime 内存上限（字节）；单次分配超过时渲染失败。
    #[must_use]
    pub fn with_max_memory_bytes(mut self, bytes: usize) -> Self {
        self.max_memory_bytes = bytes.max(1);
        self
    }

    /// 单个 QuickJS Runtime 调用栈上限；超过 1 MiB 时 QuickJS 改用专用大栈线程执行。
    #[must_use]
    pub fn with_max_stack_bytes(mut self, bytes: usize) -> Self {
        self.max_stack_bytes = bytes.max(1);
        self.use_large_stack_thread = self.use_large_stack_thread || bytes > 1024 * 1024;
        self
    }
}

struct RendererInner {
    workers: WorkerPool,
    admission: RenderAdmission,
    budget: Duration,
    max_memory_bytes: usize,
    max_stack_bytes: usize,
}

/// 共享 Worker 池的 QuickJS 渲染器。克隆共享同一池；不用时调用 [`SsrRenderer::shutdown`] 回收。
#[derive(Clone)]
pub struct SsrRenderer {
    inner: Arc<RendererInner>,
}

impl SsrRenderer {
    /// 按配置预热 Worker 池。需要 Tokio 运行时上下文。
    pub async fn new(config: SsrRenderConfig) -> Result<Self, WebSsrError> {
        if config.concurrency == 0 || config.budget.is_zero() {
            return Err(WebSsrError::Runtime(
                "concurrency must be >= 1 and budget must be > 0".to_owned(),
            ));
        }
        let count = config.pool_size.max(1);
        let stack_exec = config
            .use_large_stack_thread
            .then(LargeStackExecutor::new)
            .transpose()?;
        let memory = config.max_memory_bytes;
        let stack = config.max_stack_bytes;
        let init = async move {
            let mut workers = Vec::with_capacity(count);
            for _ in 0..count {
                let rt = create_configured_runtime(memory, stack).await?;
                workers.push(Worker::new(rt, memory, stack));
            }
            Ok::<_, WebSsrError>(workers)
        };
        let workers = match &stack_exec {
            Some(exec) => exec.run(init).await??,
            None => init.await?,
        };
        Ok(Self {
            inner: Arc::new(RendererInner {
                workers: WorkerPool::new(
                    workers,
                    config.max_memory_bytes,
                    config.max_stack_bytes,
                    stack_exec,
                ),
                admission: RenderAdmission::new(config.concurrency, config.max_queued),
                budget: config.budget,
                max_memory_bytes: config.max_memory_bytes,
                max_stack_bytes: config.max_stack_bytes,
            }),
        })
    }

    /// 编译一份模板 bundle（导出 `render(req)` 的 ESM 源码）。编译在独立 Runtime 中进行，不占用池内 Worker。
    pub async fn compile(&self, source: &str) -> Result<SsrTemplate, WebSsrError> {
        if source.trim().is_empty() {
            return Err(WebSsrError::Runtime(
                "template bundle source must not be empty".to_owned(),
            ));
        }
        crate::web_ssr::smoke::scan_ssr_bundle_blacklisted_imports(source)?;
        let src = source.to_owned();
        let memory = self.inner.max_memory_bytes;
        let stack = self.inner.max_stack_bytes;
        let workers = &self.inner.workers;
        let compile = async move {
            let runtime = create_configured_runtime(memory, stack).await?;
            let compiled = compile_bundle(&runtime, &src).await;
            let _ = drain_idle(&runtime, "compile").await;
            runtime.run_gc().await;
            drop(runtime);
            compiled
        };
        let bundle = match workers.stack_exec() {
            Some(exec) => exec.run(compile).await?,
            None => compile.await,
        }?;
        Ok(SsrTemplate {
            renderer: Arc::clone(&self.inner),
            bundle: Arc::new(bundle),
        })
    }

    /// 编译并渲染一份模板，适合一次性冒烟；重复使用请先 [`Self::compile`]。
    pub async fn render_source(
        &self,
        source: &str,
        req: KxedSsrRequest,
    ) -> Result<KxedSsrResult, WebSsrError> {
        self.compile(source).await?.render(req).await
    }

    /// 回收池内 Worker 的临时内存；不关闭渲染器，之后仍可继续渲染。
    pub async fn shutdown(&self) {
        self.inner.workers.shutdown().await;
    }
}

/// 已编译的模板 bundle，可克隆并跨并发渲染共享。同一 bundle 连续渲染多页多语言时只编译一次。
#[derive(Clone)]
pub struct SsrTemplate {
    renderer: Arc<RendererInner>,
    bundle: Arc<CompiledBundle>,
}

impl SsrTemplate {
    /// 用一份 `KxedSsrRequest` 渲染页面。模板拿不到任何 Procedure 调用能力；超时与内存超限分别返回
    /// [`WebSsrError::Timeout`] 与 [`WebSsrError::Runtime`]，排队已满返回 [`WebSsrError::Busy`]。
    pub async fn render(&self, req: KxedSsrRequest) -> Result<KxedSsrResult, WebSsrError> {
        let deadline = Instant::now() + self.renderer.budget;
        let permit = self
            .renderer
            .admission
            .admit(deadline)
            .await
            .map_err(|err| {
                if err.status().as_u16() == 503 {
                    WebSsrError::Busy
                } else {
                    WebSsrError::Timeout
                }
            })?;

        let origin = Url::parse(&req.url)
            .ok()
            .and_then(|url| {
                let host = url.host_str()?;
                let authority = match url.port() {
                    Some(port) => format!("{host}:{port}"),
                    None => host.to_owned(),
                };
                Url::parse(&format!("{}://{authority}/", url.scheme())).ok()
            })
            .unwrap_or_else(|| Url::parse("http://127.0.0.1/").expect("static origin"));
        let trace_id = req.context.trace_id.clone();
        let bridge = SsrRequestBridge::new(
            AppCtx::new(AppState::default()),
            tokio::runtime::Handle::current(),
            origin,
            trace_id,
            req.context.api_version,
            0,
        );
        let bundle = CompiledBundle::clone(&self.bundle);
        let budget = self.renderer.budget;
        let mut lease = self.renderer.workers.acquire_worker().await?;
        let workers = &self.renderer.workers;
        let result = workers
            .run_on_executor(async move {
                let worker = lease
                    .worker
                    .as_mut()
                    .ok_or_else(|| WebSsrError::Runtime("missing leased SSR worker".to_owned()))?;
                execute_in_worker(worker, &bundle, req, bridge, budget).await
            })
            .await?;
        drop(permit);
        result
    }
}
