use crate::web_ssr::config::{
    normalize_unrendered_routes, parse_anonymous_cache_control, validate_origin, LimitOverrides,
    WebSsrConfig, MAX_BUDGET_SECS,
};
use crate::web_ssr::cookie::SsrCookiePolicy;
use crate::web_ssr::cors_exempt::collect_cors_exempt_paths;
use crate::web_ssr::csp::validate_csp_policy;
use crate::web_ssr::error::WebSsrError;
use crate::web_ssr::hook::{SsrContributor, SsrDocumentHook, UnrenderedDocumentHook};
use crate::web_ssr::http::router;
use crate::web_ssr::runtime::SsrRuntime;
use crate::web_ssr::startup::{build_runtime_and_state, StartupInputs};
use crate::web_ssr::watcher::{start_hot_reload_watcher, DevWatcherHandle};
use axum::http::Method;
use kxed_core::command::RouteInfo;
use kxed_core::plugin::{
    HttpStage, Plugin, PluginBuild, PluginCapability, PluginDeclaration, PluginError, PluginResult,
    PluginRun, PluginStop, ProcessLocalProbe,
};
use kxed_core::{is_path_rule, ConfigRepository};
use parking_lot::Mutex;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::Semaphore;

/// `WebSsrPlugin` 注册后向插件依赖图发布的能力标记。
pub struct WebSsrCapability;

impl PluginCapability for WebSsrCapability {}

/// 框架无关嵌入式 QuickJS + 白名单 `llrt_*` Web SSR 插件。
#[derive(Default)]
pub struct WebSsrPlugin {
    dir: Option<PathBuf>,
    origin: Option<String>,
    mount_path: Option<String>,
    limits: LimitOverrides,
    cookie_policy: SsrCookiePolicy,
    unrendered_routes: Vec<String>,
    contributors: Vec<Arc<dyn SsrContributor>>,
    document_hooks: Vec<Arc<dyn SsrDocumentHook>>,
    dev_vite_client: Option<String>,
    dev_vite_enabled: bool,
    csp_nonce_header: Option<bool>,
    csp_policy: Option<String>,
    anonymous_cache_control: Option<String>,
    watcher: Mutex<Option<DevWatcherHandle>>,
    runtime: Mutex<Option<Arc<dyn SsrRuntime>>>,
}

impl WebSsrPlugin {
    pub fn new() -> Self {
        Self::default()
    }

    #[must_use]
    pub fn with_dir(mut self, dir: impl Into<PathBuf>) -> Self {
        self.dir = Some(dir.into());
        self
    }

    #[must_use]
    pub fn with_origin(mut self, origin: impl Into<String>) -> Self {
        self.origin = Some(origin.into());
        self
    }

    #[must_use]
    pub fn with_mount_path(mut self, mount_path: impl Into<String>) -> Self {
        self.mount_path = Some(mount_path.into());
        self
    }

    #[must_use]
    pub fn with_pool_size(mut self, pool_size: usize) -> Self {
        self.limits.pool_size = Some(pool_size.max(1));
        self
    }

    pub fn with_limits(
        mut self,
        concurrency: usize,
        budget: Duration,
    ) -> Result<Self, WebSsrError> {
        if !(1..=Semaphore::MAX_PERMITS).contains(&concurrency)
            || budget.is_zero()
            || budget > Duration::from_secs(MAX_BUDGET_SECS)
        {
            return Err(WebSsrError::Runtime(
                "web_ssr requires concurrency >= 1 and 0 < budget <= 60s".to_owned(),
            ));
        }
        self.limits.max_concurrency = Some(concurrency);
        self.limits.budget = Some(budget);
        Ok(self)
    }

    /// 名额满时最多排队的请求数；`0` 表示满额立即 503。缺省为并发名额的 4 倍。
    pub fn with_max_queued(mut self, max_queued: usize) -> Result<Self, WebSsrError> {
        if max_queued > Semaphore::MAX_PERMITS {
            return Err(WebSsrError::Runtime(
                "web_ssr max_queued must not exceed Semaphore::MAX_PERMITS".to_owned(),
            ));
        }
        self.limits.max_queued = Some(max_queued);
        Ok(self)
    }

    #[must_use]
    pub fn with_runtime_bounds(
        mut self,
        max_memory_bytes: usize,
        max_stack_bytes: usize,
        max_calls_per_render: usize,
    ) -> Self {
        self.limits.max_memory_bytes = Some(max_memory_bytes);
        self.limits.max_stack_bytes = Some(max_stack_bytes);
        self.limits.max_calls_per_render = Some(max_calls_per_render.max(1));
        self
    }

    #[must_use]
    pub fn with_cookie_policy(mut self, policy: SsrCookiePolicy) -> Self {
        self.cookie_policy = policy;
        self
    }

    pub fn with_unrendered_routes<I>(mut self, routes: I) -> Result<Self, WebSsrError>
    where
        I: IntoIterator,
        I::Item: Into<String>,
    {
        self.unrendered_routes = normalize_unrendered_routes(routes)?;
        Ok(self)
    }

    #[must_use]
    pub fn with_contributor(mut self, contributor: impl SsrContributor) -> Self {
        self.contributors.push(Arc::new(contributor));
        self
    }

    #[must_use]
    pub fn with_document_hook(mut self, hook: impl SsrDocumentHook) -> Self {
        self.document_hooks.push(Arc::new(hook));
        self
    }

    /// 注册同时在 SSR 与 `unrendered_routes` / 降级壳页路径生效的 `SsrDocumentHook`。
    #[must_use]
    pub fn with_unrendered_document_hook(mut self, hook: impl SsrDocumentHook) -> Self {
        self.document_hooks
            .push(Arc::new(UnrenderedDocumentHook(hook)));
        self
    }

    /// 开启或关闭自动将每请求 `csp_nonce` 注入 HTTP `Content-Security-Policy` 响应头。
    #[must_use]
    pub fn with_csp_nonce_header(mut self, enabled: bool) -> Self {
        self.csp_nonce_header = Some(enabled);
        self
    }

    /// 指定自动注入每请求 `csp_nonce` 的基准 CSP 策略模板（支持 `{nonce}` 占位符）并默认开启自动注入。
    #[must_use]
    pub fn with_csp_policy(mut self, policy: impl Into<String>) -> Self {
        self.csp_policy = Some(policy.into());
        if self.csp_nonce_header.is_none() {
            self.csp_nonce_header = Some(true);
        }
        self
    }

    /// 指定匿名 SSR 页面的默认 `Cache-Control` 响应头值（不覆盖页面显式设置，已登录或写 Cookie 时仍强制 `private, no-store`）。
    #[must_use]
    pub fn with_anonymous_cache_control(mut self, value: impl Into<String>) -> Self {
        self.anonymous_cache_control = Some(value.into());
        self
    }

    /// 开启开发期 Vite 联动：监听 `server/ssr.js` 变更热重载 QuickJS 池，并在 HTML 注入 `/@vite/client`。
    #[must_use]
    pub fn with_dev_vite(mut self) -> Self {
        self.dev_vite_enabled = true;
        if self.dev_vite_client.is_none() {
            self.dev_vite_client = Some("/@vite/client".to_owned());
        }
        self
    }

    /// 自定义开发期 Vite 客户端脚本地址并启用监听热重载。
    #[must_use]
    pub fn with_dev_vite_client(mut self, client_url: impl Into<String>) -> Self {
        self.dev_vite_enabled = true;
        self.dev_vite_client = Some(client_url.into());
        self
    }

    fn effective_mount(&self, config: &WebSsrConfig) -> String {
        self.mount_path
            .clone()
            .unwrap_or_else(|| config.mount_path.clone())
    }
}

impl Plugin for WebSsrPlugin {
    fn declare(&self, dependencies: &mut PluginDeclaration) {
        dependencies.provide_capability::<WebSsrCapability>();
    }

    fn check_type_config(probe: &ProcessLocalProbe) -> PluginResult {
        probe.config::<WebSsrConfig>().map(drop)
    }

    fn check_config(&self, probe: &ProcessLocalProbe) -> PluginResult {
        let config = probe.config::<WebSsrConfig>()?;
        let mount = self.effective_mount(&config);
        if !is_path_rule(&mount) {
            return Err(PluginError::config(format!(
                "WebSsrPlugin mount_path {mount:?} is not a valid path rule"
            )));
        }
        if let Some(origin) = self.origin.as_deref().or(config.origin.as_deref()) {
            validate_origin(origin).map_err(|err| PluginError::config(err.to_string()))?;
        }
        if let Some(policy) = self.csp_policy.as_deref().or(config.csp_policy.as_deref()) {
            validate_csp_policy(policy).map_err(PluginError::config)?;
        }
        if let Some(cache_control) = self
            .anonymous_cache_control
            .as_deref()
            .or(config.anonymous_cache_control.as_deref())
        {
            parse_anonymous_cache_control(cache_control).map_err(PluginError::config)?;
        }
        Ok(())
    }

    /// 在 `build` 阶段发布静态资产与 PWA 根文件 CORS 豁免清单，供 `SecurityPlugin` 在 `start` 阶段自动合并。
    fn build(&mut self, ctx: &mut PluginBuild) -> PluginResult {
        ctx.register_trace_contributor(Arc::new(crate::web_ssr::trace::WebSsrTraceContributor))?;
        let config = ctx.config::<WebSsrConfig>()?;
        let mount = self.effective_mount(&config);
        let dir = self.dir.as_deref().or(config.dir.as_deref());
        ctx.provide(collect_cors_exempt_paths(&mount, dir))?;
        Ok(())
    }

    fn routes(&self, config: &ConfigRepository) -> PluginResult<Vec<RouteInfo>> {
        let cfg = config.config::<WebSsrConfig>()?;
        let mount = self.effective_mount(&cfg);
        let mount = mount.trim_end_matches('/');
        let root = if mount.is_empty() {
            "/".to_owned()
        } else {
            mount.to_owned()
        };
        Ok(vec![
            RouteInfo::http([Method::GET], root),
            RouteInfo::http([Method::GET], format!("{mount}/{{*path}}")),
        ])
    }

    async fn start(&mut self, ctx: PluginRun) -> PluginResult {
        let config = ctx.config::<WebSsrConfig>()?;
        let (dir, runtime, state) = build_runtime_and_state(
            &ctx,
            &config,
            StartupInputs {
                dir: self.dir.as_ref(),
                origin: self.origin.as_deref(),
                limits: &self.limits,
                cookie_policy: &self.cookie_policy,
                unrendered_routes: &self.unrendered_routes,
                contributors: &self.contributors,
                document_hooks: &self.document_hooks,
                dev_vite_client: self.dev_vite_client.as_deref(),
                dev_vite_enabled: self.dev_vite_enabled,
                csp_nonce_header: self.csp_nonce_header,
                csp_policy: self.csp_policy.as_deref(),
                anonymous_cache_control: self.anonymous_cache_control.as_deref(),
            },
        )
        .await?;

        *self.runtime.lock() = Some(runtime);

        if self.dev_vite_enabled || config.dev_vite_client.is_some() {
            let handle = start_hot_reload_watcher(&dir, &state)?;
            *self.watcher.lock() = Some(handle);
        }

        let mount = self.effective_mount(&config);
        let ssr_router = router(state, &mount);
        ctx.http_transform(HttpStage::ApplicationHooks, move |graphs| {
            graphs.merge_main(ssr_router)
        })
    }

    async fn shutdown(&mut self, _ctx: PluginStop) -> PluginResult {
        if let Some(handle) = self.watcher.lock().take() {
            let _ = handle.stop_tx.send(());
        }
        let runtime = self.runtime.lock().take();
        if let Some(runtime) = runtime {
            runtime.shutdown().await;
        }
        Ok(())
    }
}
