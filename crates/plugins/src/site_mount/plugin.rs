use crate::object_store::{ObjectStoreCapability, ObjectStoreClient};
use crate::site_mount::config::{validate_cache_dir, validate_fallback_host, SiteMountConfig};
use crate::site_mount::registry::SiteMountRegistry;
use crate::site_mount::serve::router;
use crate::site_mount::SiteMountHtmlHook;
use crate::site_mount::SiteMountState;
use kxed_core::plugin::{
    CapabilityHint, HttpStage, Plugin, PluginCapability, PluginDeclaration, PluginError,
    PluginResult, PluginRun, ProcessLocalProbe,
};
use std::path::PathBuf;
use std::sync::Arc;

/// `SiteMountPlugin` 注册后向插件依赖图发布的能力标记。
pub struct SiteMountCapability;

impl PluginCapability for SiteMountCapability {
    const HINT: Option<CapabilityHint> =
        Some(CapabilityHint::new("SiteMountPlugin::new()", "site-mount"));
}

/// 按主机名把对象存储里的网站产物挂载到 HTTP 兜底路由；启动时把 [`SiteMountRegistry`] 放进 AppState，其他路由优先于兜底。
pub struct SiteMountPlugin {
    registry: SiteMountRegistry,
    cache_dir: Option<PathBuf>,
    html_hook: Option<Arc<dyn SiteMountHtmlHook>>,
}

impl Default for SiteMountPlugin {
    fn default() -> Self {
        Self {
            registry: SiteMountRegistry::new(),
            cache_dir: None,
            html_hook: None,
        }
    }
}

impl SiteMountPlugin {
    pub fn new() -> Self {
        Self::default()
    }

    /// 使用调用方持有的注册表句柄，便于在插件启动前后通过同一份映射登记主机与切换版本。
    #[must_use]
    pub fn with_registry(mut self, registry: SiteMountRegistry) -> Self {
        self.registry = registry;
        self
    }

    /// 覆盖 `site_mount.cache_dir`。
    #[must_use]
    pub fn with_cache_dir(mut self, dir: impl Into<PathBuf>) -> Self {
        self.cache_dir = Some(dir.into());
        self
    }

    /// 设置 HTML 出页前的占位回调；不设置时 HTML 原样输出。
    #[must_use]
    pub fn with_html_hook(mut self, hook: impl SiteMountHtmlHook) -> Self {
        self.html_hook = Some(Arc::new(hook));
        self
    }

    fn effective_cache_dir(&self, config: &SiteMountConfig) -> PathBuf {
        self.cache_dir
            .clone()
            .unwrap_or_else(|| config.cache_dir.clone())
    }
}

impl Plugin for SiteMountPlugin {
    fn declare(&self, declaration: &mut PluginDeclaration) {
        declaration.provide_capability::<SiteMountCapability>();
        declaration.require_capability::<ObjectStoreCapability>();
    }

    fn check_type_config(probe: &ProcessLocalProbe) -> PluginResult {
        probe.config::<SiteMountConfig>().map(drop)
    }

    fn check_config(&self, probe: &ProcessLocalProbe) -> PluginResult {
        let config = probe.config::<SiteMountConfig>()?;
        validate_cache_dir(&self.effective_cache_dir(&config))
            .map_err(|error| PluginError::config(error.to_string()))?;
        validate_fallback_host(&config.fallback_host)
            .map_err(|error| PluginError::config(error.to_string()))
    }

    async fn start(&mut self, ctx: PluginRun) -> PluginResult {
        let config = ctx.config::<SiteMountConfig>()?;
        let cache_dir = self.effective_cache_dir(&config);
        validate_cache_dir(&cache_dir).map_err(|error| PluginError::config(error.to_string()))?;
        validate_fallback_host(&config.fallback_host)
            .map_err(|error| PluginError::config(error.to_string()))?;
        tokio::fs::create_dir_all(&cache_dir)
            .await
            .map_err(|error| {
                PluginError::message(format!(
                    "site_mount: cannot create cache directory {}: {error}",
                    cache_dir.display()
                ))
            })?;
        let fallback = config.fallback_host.trim();
        if !fallback.is_empty() {
            self.registry
                .set_fallback_host(Some(fallback))
                .map_err(|error| PluginError::config(error.to_string()))?;
        }
        let stores = ctx.require_state::<ObjectStoreClient>()?;
        let state = Arc::new(SiteMountState::new(
            self.registry.clone(),
            stores,
            cache_dir,
            self.html_hook.clone(),
        ));
        let fallback_router = router(state);
        ctx.provide(self.registry.clone())?;
        ctx.http_transform(HttpStage::ApplicationHooks, move |graphs| {
            graphs.merge_main(fallback_router)
        })
    }
}
