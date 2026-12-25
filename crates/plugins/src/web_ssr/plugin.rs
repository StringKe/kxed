use crate::web_ssr::config::{
    LimitOverrides, MAX_BUDGET_SECS, WebSsrConfig, normalize_unrendered_routes,
};
use crate::web_ssr::cookie::SsrCookiePolicy;
#[cfg(feature = "security")]
use crate::web_ssr::cors_exempt::collect_cors_exempt_paths;
use crate::web_ssr::error::WebSsrError;
use crate::web_ssr::hook::{SsrContributor, SsrDocumentHook, UnrenderedDocumentHook};
use crate::web_ssr::http::{WebSsrState, router};
use crate::web_ssr::public_paths::{
    check_anonymous_conflicts, effective_public, register_anonymous, validate_effective_config,
};
use crate::web_ssr::runtime::SsrRuntime;
use crate::web_ssr::startup::{StartupInputs, build_runtime_and_state};
use crate::web_ssr::watcher::{DevWatcherHandle, start_hot_reload_watcher};
use axum::http::Method;
use kxed_core::ConfigRepository;
use kxed_core::command::RouteInfo;
use kxed_core::plugin::{
    HttpStage, Plugin, PluginBuild, PluginCapability, PluginDeclaration, PluginResult, PluginRun,
    PluginStop, ProcessLocalProbe,
};
use parking_lot::Mutex;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::Ordering;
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
    public: Option<bool>,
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
    state: Mutex<Option<Arc<WebSsrState>>>,
}

impl WebSsrPlugin {
    pub fn new() -> Self {
        Self::default()
    }

    value_builders! {
        #[must_use]
        with_dir(dir: impl Into<PathBuf>) => dir = Some(dir.into());
        #[must_use]
        with_origin(origin: impl Into<String>) => origin = Some(origin.into());
        #[must_use]
        with_mount_path(mount_path: impl Into<String>) => mount_path = Some(mount_path.into());
    }

    /// 显式控制是否向 `AnonymousPaths` 登记公开前端入口与静态资产（覆写 `web_ssr.public`）。
    #[must_use]
    pub fn with_public(mut self, public: bool) -> Self {
        self.public = Some(public);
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
        #[cfg(feature = "security")]
        dependencies.after_capability::<crate::security::SecurityCapability>();
        #[cfg(feature = "auth")]
        dependencies.after_capability::<crate::auth::AuthCapability>();
        #[cfg(feature = "settings")]
        dependencies.after_capability::<crate::settings::SettingsCapability>();
        #[cfg(feature = "i18n")]
        dependencies.after::<crate::i18n::I18nPlugin>();
    }

    fn check_type_config(probe: &ProcessLocalProbe) -> PluginResult {
        let config = probe.config::<WebSsrConfig>()?;
        validate_effective_config(
            &config.mount_path,
            config.origin.as_deref(),
            config.csp_policy.as_deref(),
            config.anonymous_cache_control.as_deref(),
            config.dir.as_deref(),
        )
    }

    fn check_config(&self, probe: &ProcessLocalProbe) -> PluginResult {
        let config = probe.config::<WebSsrConfig>()?;
        let mount = self.effective_mount(&config);
        let dir = self.dir.as_deref().or(config.dir.as_deref());
        validate_effective_config(
            &mount,
            self.origin.as_deref().or(config.origin.as_deref()),
            self.csp_policy.as_deref().or(config.csp_policy.as_deref()),
            self.anonymous_cache_control
                .as_deref()
                .or(config.anonymous_cache_control.as_deref()),
            dir,
        )?;
        check_anonymous_conflicts(probe, effective_public(self.public, &config), &mount, dir)
    }

    /// 在 `build` 阶段向通用 `CorsExemptPaths` 与 `AnonymousPaths` 注册豁免路径，供 `SecurityPlugin` 与 `AuthPlugin` 在 `start` 阶段自动合并。
    fn build(&mut self, ctx: &mut PluginBuild) -> PluginResult {
        ctx.register_trace_contributor(Arc::new(crate::web_ssr::trace::WebSsrTraceContributor))?;
        let config = ctx.config::<WebSsrConfig>()?;
        let mount = self.effective_mount(&config);
        let dir = self.dir.as_deref().or(config.dir.as_deref());
        #[cfg(feature = "security")]
        if let Some(cors) = ctx.app_state().get::<crate::security::CorsExemptPaths>() {
            let exempt = collect_cors_exempt_paths(&mount, dir);
            for prefix in &exempt.prefixes {
                cors.register_prefix(prefix)?;
            }
            for path in &exempt.exact_paths {
                cors.register_exact(path)?;
            }
        }
        register_anonymous(ctx, effective_public(self.public, &config), &mount, dir)?;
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
        *self.state.lock() = Some(Arc::clone(&state));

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

    async fn ready(&mut self, ctx: PluginRun) -> PluginResult {
        if let Some(state) = self.state.lock().as_ref() {
            if let Some(rpc) = ctx
                .app_state()
                .get::<Arc<kxed_runtime::procedure::RpcState>>()
            {
                state
                    .api_version
                    .store(rpc.api_version(), Ordering::Release);
            }
        }
        Ok(())
    }

    async fn shutdown(&mut self, _ctx: PluginStop) -> PluginResult {
        if let Some(handle) = self.watcher.lock().take() {
            let _ = handle.stop_tx.send(());
        }
        self.state.lock().take();
        let runtime = self.runtime.lock().take();
        if let Some(runtime) = runtime {
            runtime.shutdown().await;
        }
        Ok(())
    }
}
