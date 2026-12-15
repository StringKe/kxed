use crate::web_ssr::admission::{RenderAdmission, DEFAULT_QUEUE_PER_SLOT};
use crate::web_ssr::config::{
    default_pool_size, normalize_unrendered_routes, validate_origin, WebSsrConfig,
    DEFAULT_BUDGET_MS, DEFAULT_CONCURRENCY, DEFAULT_MAX_SSR_CALLS, DEFAULT_MEMORY_LIMIT_BYTES,
    DEFAULT_STACK_LIMIT_BYTES, MAX_BUDGET_SECS,
};
use crate::web_ssr::cookie::SsrCookiePolicy;
use crate::web_ssr::error::WebSsrError;
use crate::web_ssr::hook::{SsrContributor, SsrDocumentHook};
use crate::web_ssr::http::{router, WebSsrState};
use crate::web_ssr::http_assets::{collect_declared_features, collect_framework_auth_cookies};
use crate::web_ssr::runtime::{QuickJsSsrPool, SsrRuntime};
use crate::web_ssr::smoke::verify_dist_artifacts;
use crate::web_ssr::watcher::{start_hot_reload_watcher, DevWatcherHandle};
use axum::http::Method;
use kxed_core::command::RouteInfo;
use kxed_core::plugin::{
    HttpStage, Plugin, PluginCapability, PluginDeclaration, PluginError, PluginResult, PluginRun,
    PluginStop, ProcessLocalProbe,
};
use kxed_core::{is_path_rule, ConfigRepository};
use parking_lot::{Mutex, RwLock};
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
    pool_size: Option<usize>,
    max_concurrency: Option<usize>,
    max_queued: Option<usize>,
    budget: Option<Duration>,
    max_memory_bytes: Option<usize>,
    max_stack_bytes: Option<usize>,
    max_calls_per_render: Option<usize>,
    cookie_policy: SsrCookiePolicy,
    unrendered_routes: Vec<String>,
    contributors: Vec<Arc<dyn SsrContributor>>,
    document_hooks: Vec<Arc<dyn SsrDocumentHook>>,
    dev_vite_client: Option<String>,
    dev_vite_enabled: bool,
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
        self.pool_size = Some(pool_size.max(1));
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
        self.max_concurrency = Some(concurrency);
        self.budget = Some(budget);
        Ok(self)
    }

    /// 名额满时最多排队的请求数；`0` 表示满额立即 503。缺省为并发名额的 4 倍。
    pub fn with_max_queued(mut self, max_queued: usize) -> Result<Self, WebSsrError> {
        if max_queued > Semaphore::MAX_PERMITS {
            return Err(WebSsrError::Runtime(
                "web_ssr max_queued must not exceed Semaphore::MAX_PERMITS".to_owned(),
            ));
        }
        self.max_queued = Some(max_queued);
        Ok(self)
    }

    #[must_use]
    pub fn with_runtime_bounds(
        mut self,
        max_memory_bytes: usize,
        max_stack_bytes: usize,
        max_calls_per_render: usize,
    ) -> Self {
        self.max_memory_bytes = Some(max_memory_bytes);
        self.max_stack_bytes = Some(max_stack_bytes);
        self.max_calls_per_render = Some(max_calls_per_render.max(1));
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
        let dir = self
            .dir
            .clone()
            .or_else(|| config.dir.clone())
            .ok_or_else(|| PluginError::config("web_ssr.dir must be configured"))?;
        let origin_raw = self
            .origin
            .clone()
            .or_else(|| config.origin.clone())
            .unwrap_or_else(|| "http://127.0.0.1".to_owned());
        let origin =
            validate_origin(&origin_raw).map_err(|err| PluginError::config(err.to_string()))?;

        let verified = verify_dist_artifacts(&dir)
            .map_err(|err| PluginError::message(format!("web_ssr startup verify failed: {err}")))?;

        let pool_size = self.pool_size.unwrap_or_else(|| {
            if config.pool_size > 0 {
                config.pool_size
            } else {
                default_pool_size()
            }
        });
        let max_concurrency = self
            .max_concurrency
            .unwrap_or(config.max_concurrency.max(DEFAULT_CONCURRENCY.min(1)));
        let max_queued = self
            .max_queued
            .or(config.max_queued)
            .unwrap_or(max_concurrency.saturating_mul(DEFAULT_QUEUE_PER_SLOT))
            .min(Semaphore::MAX_PERMITS);
        let budget = self.budget.unwrap_or_else(|| {
            let d = config
                .render_budget()
                .unwrap_or_else(|_| Duration::from_millis(DEFAULT_BUDGET_MS));
            if d.is_zero() {
                Duration::from_millis(DEFAULT_BUDGET_MS)
            } else {
                d
            }
        });
        let max_memory_bytes = self
            .max_memory_bytes
            .unwrap_or(config.max_memory_bytes.max(DEFAULT_MEMORY_LIMIT_BYTES));
        let max_stack_bytes = self
            .max_stack_bytes
            .unwrap_or(config.max_stack_bytes.max(DEFAULT_STACK_LIMIT_BYTES));
        let max_calls = self.max_calls_per_render.unwrap_or(
            config
                .max_calls_per_render
                .max(DEFAULT_MAX_SSR_CALLS.min(1)),
        );

        let runtime: Arc<dyn SsrRuntime> = Arc::new(
            QuickJsSsrPool::new(
                verified.ssr_source,
                pool_size,
                max_memory_bytes,
                max_stack_bytes,
            )
            .await
            .map_err(|err| PluginError::message(err.to_string()))?,
        );

        let extra_auth_cookies = collect_framework_auth_cookies(&ctx);
        let declared_features = collect_declared_features(&ctx).await;

        let mut contributors = self.contributors.clone();
        contributors.sort_by_key(|c| c.priority());
        let mut document_hooks = self.document_hooks.clone();
        document_hooks.sort_by_key(|h| h.priority());

        let dev_vite_client = if self.dev_vite_enabled {
            self.dev_vite_client
                .clone()
                .or_else(|| config.dev_vite_client.clone())
                .or_else(|| Some("/@vite/client".to_owned()))
        } else {
            config.dev_vite_client.clone()
        };

        let api_version = ctx
            .app_state()
            .get::<Arc<kxed_runtime::procedure::RpcState>>()
            .map(|s| s.api_version())
            .unwrap_or(1);

        let state = Arc::new(WebSsrState {
            web_dir: dir.join("web"),
            index_html: RwLock::new(verified.index_html),
            build_id: RwLock::new(verified.build_id),
            origin,
            runtime: Arc::clone(&runtime),
            admission: RenderAdmission::new(max_concurrency, max_queued),
            budget,
            max_calls,
            api_version,
            cookie_policy: self.cookie_policy.clone(),
            extra_auth_cookies,
            unrendered_routes: self.unrendered_routes.clone(),
            contributors,
            document_hooks,
            declared_features,
            dev_vite_client,
        });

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
