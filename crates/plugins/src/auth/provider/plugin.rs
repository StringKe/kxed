use super::{
    http, MemoryOAuthProviderStore, OAuthAuditSink, OAuthPageRenderer, OAuthProviderBackendKind,
    OAuthProviderConfig, OAuthProviderError, OAuthProviderService, OAuthProviderStore,
    OAuthProviderTables, OAuthSubjectSource, SigningKey, SigningKeySet,
};
use crate::auth::{AnonymousPaths, AuthCapability};
use crate::http_client::HttpClient;
use crate::security::RateLimiter;
use kxed_core::audit::AuditConfig;
use kxed_core::command::RouteInfo;
use kxed_core::plugin::{
    HttpStage, Plugin, PluginBuild, PluginCapability, PluginDeclaration, PluginError, PluginResult,
    PluginRun, ProcessLocalProbe,
};
use kxed_core::{AppCtx, AppErr, ConfigRepository, ProcessLocalSurface, ProcessLocalUse};
use std::sync::Arc;
use std::time::Duration;

const LOGOUT_WORKER_INTERVAL: Duration = Duration::from_secs(2);
const CLEANUP_INTERVAL: Duration = Duration::from_secs(300);

/// 声明 OAuth 2.1 / OIDC 服务端能力已就绪的插件标记。
#[derive(Clone, Copy, Debug, Default)]
pub struct OAuthProviderCapability;

impl PluginCapability for OAuthProviderCapability {
    const HINT: Option<kxed_core::plugin::CapabilityHint> =
        Some(kxed_core::plugin::CapabilityHint::new(
            "OAuthProviderPlugin::new(subject_source)",
            "auth-oauth-provider",
        ));
}

/// 在任意持有 `AppCtx` 的上下文中获取 [`OAuthProviderService`] 的扩展 trait。
pub trait AppCtxOAuthProvider {
    /// 获取已启用的 OAuth 2.1 / OIDC 服务端句柄；未启用或未注册返回 500 `state_not_registered`。
    fn oauth_provider(&self) -> Result<Arc<OAuthProviderService>, AppErr>;
}

impl<C: AsRef<AppCtx> + ?Sized> AppCtxOAuthProvider for C {
    #[track_caller]
    fn oauth_provider(&self) -> Result<Arc<OAuthProviderService>, AppErr> {
        self.as_ref().require_state::<OAuthProviderService>()
    }
}

/// OAuth 2.1 授权服务器 + OIDC 身份提供方 + Device Code 独立插件。
/// 当 `[oauth_provider].enabled = false`（默认）时不加载密钥、不注册任何路由、不启动后台任务，保持零开销。
pub struct OAuthProviderPlugin {
    subjects: Arc<dyn OAuthSubjectSource>,
    store: Option<Arc<dyn OAuthProviderStore>>,
    signing_keys: Option<SigningKeySet>,
    audit: Option<Arc<dyn OAuthAuditSink>>,
    page_renderer: Option<Arc<dyn OAuthPageRenderer>>,
    tables: OAuthProviderTables,
}

impl OAuthProviderPlugin {
    /// 使用宿主实现的 [`OAuthSubjectSource`] 构造插件实例。
    pub fn new(subjects: impl OAuthSubjectSource) -> Self {
        Self {
            subjects: Arc::new(subjects),
            store: None,
            signing_keys: None,
            audit: None,
            page_renderer: None,
            tables: OAuthProviderTables::default(),
        }
    }

    /// 注入自定义持久化存储实现（覆写 `oauth_provider.backend` 配置）。
    #[must_use]
    pub fn with_store(mut self, store: Arc<dyn OAuthProviderStore>) -> Self {
        self.store = Some(store);
        self
    }

    /// 编程式注入签名密钥集（优先级高于配置中的 `signing_key` / `previous_signing_keys`）。
    #[must_use]
    pub fn with_signing_keys(mut self, keys: SigningKeySet) -> Self {
        self.signing_keys = Some(keys);
        self
    }

    /// 注入自定义审计事件接收器。
    #[must_use]
    pub fn with_audit_sink(mut self, sink: Arc<dyn OAuthAuditSink>) -> Self {
        self.audit = Some(sink);
        self
    }

    /// 注入自定义 OAuth 交互页面渲染器。
    #[must_use]
    pub fn with_page_renderer(mut self, renderer: Arc<dyn OAuthPageRenderer>) -> Self {
        self.page_renderer = Some(renderer);
        self
    }

    /// 按统一前缀派生 6 张 SQL 物理表名。
    pub fn with_table_prefix(mut self, prefix: &str) -> Result<Self, OAuthProviderError> {
        self.tables = OAuthProviderTables::with_prefix(prefix)?;
        Ok(self)
    }

    /// 逐表覆写 SQL 物理表名。
    pub fn with_tables(mut self, tables: OAuthProviderTables) -> Result<Self, OAuthProviderError> {
        tables.validate()?;
        self.tables = tables;
        Ok(self)
    }

    fn resolve_signing_keys(&self, config: &OAuthProviderConfig) -> PluginResult<SigningKeySet> {
        if let Some(keys) = &self.signing_keys {
            return Ok(keys.clone());
        }
        let current_cfg = config.signing_key.as_ref().ok_or_else(|| {
            PluginError::config(
                "oauth_provider.enabled=true requires oauth_provider.signing_key or OAuthProviderPlugin::with_signing_keys",
            )
        })?;
        let current = SigningKey::from_config(current_cfg)
            .map_err(|err| PluginError::config(err.to_string()))?;
        let mut previous = Vec::with_capacity(config.previous_signing_keys.len());
        for prev in &config.previous_signing_keys {
            previous.push(
                SigningKey::from_config(prev)
                    .map_err(|err| PluginError::config(err.to_string()))?,
            );
        }
        SigningKeySet::new(current, previous).map_err(|err| PluginError::config(err.to_string()))
    }
}

impl Plugin for OAuthProviderPlugin {
    fn declare(&self, dependencies: &mut PluginDeclaration) {
        dependencies.provide_capability::<OAuthProviderCapability>();
        dependencies.after::<crate::auth::AuthPlugin>();
        dependencies.after::<crate::security::SecurityPlugin>();
        dependencies.after::<crate::http_client::HttpClientPlugin>();
        #[cfg(any(feature = "auth-sql", feature = "seaorm"))]
        dependencies.after::<crate::seaorm::SeaOrmPlugin>();
        #[cfg(any(feature = "auth-redis", feature = "redis"))]
        dependencies.after::<crate::redis::RedisPlugin>();
        let _ = core::any::TypeId::of::<AuthCapability>();
    }

    fn check_type_config(probe: &ProcessLocalProbe) -> PluginResult {
        probe.config::<OAuthProviderConfig>().map(drop)
    }

    fn check_config(&self, probe: &ProcessLocalProbe) -> PluginResult {
        let config = probe.config::<OAuthProviderConfig>()?;
        if !config.enabled {
            return Ok(());
        }
        self.tables
            .validate()
            .map_err(|err| PluginError::config(err.to_string()))?;
        let _ = self.resolve_signing_keys(&config)?;
        Ok(())
    }

    fn process_local_surfaces(
        &self,
        probe: &ProcessLocalProbe,
    ) -> PluginResult<Vec<ProcessLocalUse>> {
        let config = probe.config::<OAuthProviderConfig>()?;
        if !config.enabled {
            return Ok(Vec::new());
        }
        let is_memory = match &self.store {
            Some(store) => store.is_process_local(),
            None => config.backend == OAuthProviderBackendKind::Memory,
        };
        if is_memory {
            Ok(vec![ProcessLocalUse::new(
                ProcessLocalSurface::Auth,
                "oauth_provider uses in-memory storage; switch oauth_provider.backend to `sql` or `redis` for multi-node deployments",
            )])
        } else {
            Ok(Vec::new())
        }
    }

    fn routes(&self, config: &ConfigRepository) -> PluginResult<Vec<RouteInfo>> {
        let cfg = config.config::<OAuthProviderConfig>()?;
        if !cfg.enabled {
            return Ok(Vec::new());
        }
        Ok(http::route_infos(&cfg))
    }

    fn build(&mut self, ctx: &mut PluginBuild) -> PluginResult {
        let cfg = ctx.config::<OAuthProviderConfig>()?;
        if !cfg.enabled {
            return Ok(());
        }
        if let Some(paths) = ctx.app_state().get::<AnonymousPaths>() {
            for path in http::anonymous_paths(&cfg) {
                paths.register_exact(&path)?;
            }
            for path in http::passthrough_paths(&cfg) {
                paths.register_passthrough_exact(&path)?;
            }
        }
        Ok(())
    }

    async fn start(&mut self, ctx: PluginRun) -> PluginResult {
        let config = ctx.config::<OAuthProviderConfig>()?;
        if !config.enabled {
            return Ok(());
        }
        let keys = self.resolve_signing_keys(&config)?;
        let actor_id = ctx.config::<AuditConfig>()?.actor_id_kind();
        let store: Arc<dyn OAuthProviderStore> = if let Some(custom) = &self.store {
            Arc::clone(custom)
        } else {
            match config.backend {
                OAuthProviderBackendKind::Memory => Arc::new(MemoryOAuthProviderStore::new()),
                OAuthProviderBackendKind::Database => {
                    #[cfg(any(feature = "auth-sql", feature = "seaorm"))]
                    {
                        let db = ctx.require_state::<crate::seaorm::DatabaseConnection>()?;
                        let sql = super::SqlOAuthProviderStore::with_tables(
                            (*db).clone(),
                            self.tables.clone(),
                            actor_id,
                        );
                        sql.ensure_schema()
                            .await
                            .map_err(|err| PluginError::message(err.to_string()))?;
                        Arc::new(sql)
                    }
                    #[cfg(not(any(feature = "auth-sql", feature = "seaorm")))]
                    {
                        let _ = actor_id;
                        return Err(PluginError::config(
                            "oauth_provider.backend=database requires `auth-sql` or `seaorm`",
                        ));
                    }
                }
                OAuthProviderBackendKind::Redis => {
                    #[cfg(any(feature = "auth-redis", feature = "redis"))]
                    {
                        let pool = ctx.require_state::<crate::redis::RedisPool>()?;
                        let mut redis = super::RedisOAuthProviderStore::new((*pool).clone());
                        let prefix = config.redis_key_prefix.clone().or_else(|| {
                            ctx.config::<kxed_core::crypto::AppConfig>()
                                .ok()
                                .and_then(|app| {
                                    app.effective_slug()
                                        .map(|_| app.redis_prefix("oauth_provider"))
                                })
                        });
                        if let Some(prefix) = prefix {
                            redis = redis
                                .with_key_prefix(prefix)
                                .map_err(|err| PluginError::config(err.to_string()))?;
                        }
                        Arc::new(redis)
                    }
                    #[cfg(not(any(feature = "auth-redis", feature = "redis")))]
                    {
                        return Err(PluginError::config(
                            "oauth_provider.backend=redis requires `auth-redis` or `redis`",
                        ));
                    }
                }
            }
        };
        let mut service =
            OAuthProviderService::new((*config).clone(), keys, store, Arc::clone(&self.subjects))
                .map_err(|err| PluginError::message(err.to_string()))?;
        if let Ok(app_cfg) = ctx.config::<kxed_core::crypto::AppConfig>() {
            if let Some(key) = app_cfg.keys().next() {
                let mut derived = [0_u8; 32];
                key.derive("kxed.oauth_provider.csrf.v1", &mut derived);
                service = service.with_csrf_secret(derived);
            }
        }
        if let Some(sink) = &self.audit {
            service = service.with_audit_sink(Arc::clone(sink));
        }
        if let Some(renderer) = &self.page_renderer {
            service = service.with_page_renderer(Arc::clone(renderer));
        }
        if let Some(http) = ctx.app_state().get::<HttpClient>() {
            service = service.with_http_client((*http).clone());
        }
        if let Some(limiter) = ctx.app_state().get::<RateLimiter>() {
            service = service.with_rate_limiter((*limiter).clone());
        }
        service
            .sync_static_clients()
            .await
            .map_err(|err| PluginError::message(err.to_string()))?;
        let service = ctx.provide(service)?;
        let api_router = http::router(Arc::clone(&service));
        ctx.http_transform(HttpStage::ApplicationHooks, move |graphs| {
            graphs.merge_main(api_router)
        })
    }

    async fn ready(&mut self, ctx: PluginRun) -> PluginResult {
        let config = ctx.config::<OAuthProviderConfig>()?;
        if !config.enabled {
            return Ok(());
        }
        let service = ctx.require_state::<OAuthProviderService>()?;
        let stop = ctx.stop_token();
        let logout_service = Arc::clone(&service);
        let logout_stop = stop.clone();
        ctx.spawn_worker("oauth-provider-logout-relay", async move {
            loop {
                tokio::select! {
                    biased;
                    _ = logout_stop.cancelled() => return Ok(()),
                    _ = tokio::time::sleep(LOGOUT_WORKER_INTERVAL) => {}
                }
                let _ = logout_service.process_due_logout_deliveries(32).await;
            }
        })?;
        ctx.spawn_worker("oauth-provider-cleanup", async move {
            loop {
                tokio::select! {
                    biased;
                    _ = stop.cancelled() => return Ok(()),
                    _ = tokio::time::sleep(CLEANUP_INTERVAL) => {}
                }
                if let Ok(now) = super::crypto::now_unix_secs() {
                    let _ = service
                        .store()
                        .purge_expired(now.saturating_sub(3600))
                        .await;
                }
            }
        })
    }
}
