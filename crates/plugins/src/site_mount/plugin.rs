use crate::object_store::{ObjectStoreCapability, ObjectStoreClient};
use crate::site_mount::SiteMountHtmlHook;
use crate::site_mount::SiteMountState;
use crate::site_mount::config::{
    SiteMountConfig, validate_cache_dir, validate_fallback_host, validate_public_paths,
};
use crate::site_mount::registry::SiteMountRegistry;
use crate::site_mount::serve::router;
use kxed_core::plugin::{
    CapabilityHint, Plugin, PluginBuild, PluginCapability, PluginDeclaration, PluginError,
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
    public: Option<bool>,
    public_paths: Option<Vec<String>>,
}

impl Default for SiteMountPlugin {
    fn default() -> Self {
        Self {
            registry: SiteMountRegistry::new(),
            cache_dir: None,
            html_hook: None,
            public: None,
            public_paths: None,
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

    /// 显式控制整站匿名暴露策略：`Some(true)` 登记 `"/"` 前缀，`Some(false)` 关闭自动匿名登记。
    #[must_use]
    pub fn with_public(mut self, public: bool) -> Self {
        self.public = Some(public);
        self
    }

    /// 指定向 `AnonymousPaths` 登记的公开路径前缀列表（覆盖 `site_mount.public_paths`）。
    #[must_use]
    pub fn with_public_paths<I>(mut self, paths: I) -> Self
    where
        I: IntoIterator,
        I::Item: Into<String>,
    {
        self.public_paths = Some(paths.into_iter().map(Into::into).collect());
        self
    }

    fn effective_cache_dir(&self, config: &SiteMountConfig) -> PathBuf {
        self.cache_dir
            .clone()
            .unwrap_or_else(|| config.cache_dir.clone())
    }

    fn effective_public_paths<'a>(&'a self, config: &'a SiteMountConfig) -> &'a [String] {
        self.public_paths.as_deref().unwrap_or(&config.public_paths)
    }

    #[cfg(feature = "auth")]
    fn anonymous_targets(&self, config: &SiteMountConfig) -> (Vec<String>, bool) {
        let public_paths = self.effective_public_paths(config);
        match self.public {
            Some(true) => (vec!["/".to_owned()], false),
            Some(false) => (public_paths.to_vec(), false),
            None if config.public => (vec!["/".to_owned()], false),
            None if !public_paths.is_empty() => (public_paths.to_vec(), false),
            // 默认仅放行精确根路径 GET/HEAD，既保证公开站首页可达又防止洞穿同进程 `/api/*`。
            None => (Vec::new(), true),
        }
    }
}

impl Plugin for SiteMountPlugin {
    fn declare(&self, declaration: &mut PluginDeclaration) {
        declaration.provide_capability::<SiteMountCapability>();
        declaration.require_capability::<ObjectStoreCapability>();
        #[cfg(feature = "auth")]
        declaration.after::<crate::auth::AuthPlugin>();
    }

    fn check_type_config(probe: &ProcessLocalProbe) -> PluginResult {
        let config = probe.config::<SiteMountConfig>()?;
        validate_cache_dir(&config.cache_dir)
            .map_err(|error| PluginError::config(error.to_string()))?;
        validate_fallback_host(&config.fallback_host)
            .map_err(|error| PluginError::config(error.to_string()))?;
        validate_public_paths(&config.public_paths)
            .map_err(|error| PluginError::config(error.to_string()))
    }

    fn check_config(&self, probe: &ProcessLocalProbe) -> PluginResult {
        let config = probe.config::<SiteMountConfig>()?;
        validate_cache_dir(&self.effective_cache_dir(&config))
            .map_err(|error| PluginError::config(error.to_string()))?;
        validate_fallback_host(&config.fallback_host)
            .map_err(|error| PluginError::config(error.to_string()))?;
        validate_public_paths(self.effective_public_paths(&config))
            .map_err(|error| PluginError::config(error.to_string()))?;
        #[cfg(feature = "auth")]
        if probe.is_registered::<crate::auth::AuthPlugin>() {
            let auth = probe.config::<crate::auth::AuthConfig>()?;
            let (prefixes, root_get) = self.anonymous_targets(&config);
            let conflict = prefixes
                .iter()
                .map(String::as_str)
                .chain(root_get.then_some("/"))
                .find(|path| auth.required_paths.iter().any(|req| req == path));
            if let Some(conflict) = conflict {
                return Err(PluginError::config(format!(
                    "path {conflict} is registered as anonymous/passthrough by a plugin and also listed in auth.required_paths: remove it from auth.required_paths"
                )));
            }
        }
        Ok(())
    }

    fn build(&mut self, ctx: &mut PluginBuild) -> PluginResult {
        #[cfg(feature = "auth")]
        {
            let config = ctx.config::<SiteMountConfig>()?;
            validate_public_paths(self.effective_public_paths(&config))
                .map_err(|error| PluginError::config(error.to_string()))?;
            if let Some(registry) = ctx.app_state().get::<crate::auth::AnonymousPaths>() {
                let (prefixes, root_get) = self.anonymous_targets(&config);
                for prefix in &prefixes {
                    registry.register(prefix)?;
                }
                if root_get {
                    registry.register_method_exact(axum::http::Method::GET, "/")?;
                    registry.register_method_exact(axum::http::Method::HEAD, "/")?;
                }
            }
        }
        #[cfg(not(feature = "auth"))]
        let _ = ctx;
        Ok(())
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
        ctx.http_fallback_route(fallback_router)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kxed_core::ConfigLoader;

    #[test]
    fn check_type_config_validates_cache_dir_and_fallback_host() {
        let bad_host = ConfigLoader::testing()
            .with_override("site_mount.fallback_host", "https://bad.example")
            .unwrap()
            .load()
            .unwrap();
        let err = SiteMountPlugin::check_type_config(&ProcessLocalProbe::new(bad_host, Vec::new()))
            .expect_err("invalid fallback host");
        assert!(err.is_configuration(), "{err}");

        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("not-a-dir");
        std::fs::write(&file, b"x").unwrap();
        let bad_dir = ConfigLoader::testing()
            .with_override("site_mount.cache_dir", file.display().to_string())
            .unwrap()
            .load()
            .unwrap();
        let err = SiteMountPlugin::check_type_config(&ProcessLocalProbe::new(bad_dir, Vec::new()))
            .expect_err("file as cache_dir");
        assert!(err.is_configuration(), "{err}");

        let ok = ConfigLoader::testing()
            .with_override("site_mount.cache_dir", tmp.path().display().to_string())
            .unwrap()
            .with_override("site_mount.fallback_host", "site.example.com")
            .unwrap()
            .load()
            .unwrap();
        SiteMountPlugin::check_type_config(&ProcessLocalProbe::new(ok, Vec::new()))
            .expect("valid site_mount config");
    }

    #[cfg(feature = "auth")]
    #[tokio::test]
    async fn site_mount_registers_anonymous_paths_without_punching_through_api() {
        use crate::auth::AuthPlugin;
        use crate::object_store::ObjectStorePlugin;
        use axum::body::Body;
        use axum::http::{Request, StatusCode};
        use axum::routing::get;
        use kxed_core::testing::PluginHarness;
        use tower::ServiceExt as _;

        let tmp = tempfile::tempdir().unwrap();
        let api = axum::Router::new().route("/api/secret", get(|| async { "secret" }));
        let mut running = PluginHarness::new()
            .config_override("auth.default_policy", "required")
            .config_override(
                "object_store.local.root",
                tmp.path().join("store").display().to_string(),
            )
            .config_override(
                "site_mount.cache_dir",
                tmp.path().join("cache").display().to_string(),
            )
            .plugin(AuthPlugin::new())
            .plugin(ObjectStorePlugin::new())
            .plugin(SiteMountPlugin::new())
            .boot_http(api, None)
            .await
            .expect("boot");
        let http = running.http().unwrap();

        // /api/secret 依然受 AuthPlugin 保护返 401。
        let api_res = http
            .clone()
            .oneshot(Request::get("/api/secret").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(api_res.status(), StatusCode::UNAUTHORIZED);

        // 根路径 GET / 绕过 AuthLayer 401，直达 SiteMountPlugin（未登记主机故返 404 而非 401）。
        let root_res = http
            .oneshot(
                Request::get("/")
                    .header("host", "unknown.example")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(root_res.status(), StatusCode::NOT_FOUND);
        running.shutdown().await.unwrap();
    }
}
