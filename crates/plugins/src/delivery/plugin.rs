#[cfg(feature = "delivery-sql")]
use crate::delivery::DeliveryTablesError;
use crate::delivery::crypto::DeliverySigningKey;
use crate::delivery::events::{DeliveryEventEmitter, DeliveryEventListener};
use crate::delivery::store::{DeliveryStore, DeliveryTables, MemoryDeliveryStore};
use crate::delivery::{DeliveryConfig, DeliveryHandle, http};
#[cfg(feature = "delivery-sql")]
use kxed_core::command::CommandProcess;
use kxed_core::command::RouteInfo;
use kxed_core::http::Method;
use kxed_core::plugin::{
    HttpStage, Plugin, PluginBuild, PluginDeclaration, PluginError, PluginResult, PluginRun,
    ProcessLocalProbe,
};
use kxed_core::{
    ConfigRepository, ExposeSecret, ProcessLocalSurface, ProcessLocalUse, ProcessTopology,
    is_path_rule,
};
use std::sync::Arc;

const PROCESS_LOCAL_MEMORY: &str = "DeliveryPlugin uses MemoryDeliveryStore, so published releases and asset blobs only exist in this process; enable DeliveryPlugin::with_sql_store() with a shared database or inject a shared DeliveryStore, or set fabric.allow_process_local = [\"object_store\"]";
#[cfg(feature = "delivery-sql")]
const PROCESS_LOCAL_DATABASE: &str = "DeliveryPlugin SQL store points at an in-memory SQLite database, so published releases and asset blobs are process-local; use PostgreSQL/MySQL/TiDB or set fabric.allow_process_local = [\"object_store\"]";

/// 通用交付与吊销控制面插件能力标记（`DeliveryPlugin` 启动后发布）。
pub struct DeliveryCapability;

impl kxed_core::plugin::PluginCapability for DeliveryCapability {}

/// 通用客户端交付、OTA 热更新、原生底座升级、按需分包与吊销控制面插件。
/// 同时服务 Tauri、CapacitorJS、自研跨平台 WebView 与 Native Shell，默认挂载于 `/_delivery`。
#[derive(Default)]
pub struct DeliveryPlugin {
    prefix: Option<String>,
    store: Option<Arc<dyn DeliveryStore>>,
    signing_key: Option<DeliverySigningKey>,
    public_base_url: Option<String>,
    tables: DeliveryTables,
    listeners: Vec<DeliveryEventListener>,
    #[cfg(feature = "delivery-sql")]
    use_sql_store: bool,
}

impl DeliveryPlugin {
    /// 创建默认通用交付插件实例（未注入自定义存储且未启用 SQL 时默认使用 [`MemoryDeliveryStore`]）。
    pub fn new() -> Self {
        Self::default()
    }

    /// 覆盖 HTTP 路由前缀（默认读取 `[delivery].prefix`，缺省 `"/_delivery"`）。
    #[must_use]
    pub fn with_prefix(mut self, prefix: impl Into<String>) -> Self {
        self.prefix = Some(prefix.into());
        self
    }

    /// 覆盖对外公共基础 URL（优先级高于 `[delivery].public_base_url`）。
    #[must_use]
    pub fn with_public_base_url(mut self, base_url: impl Into<String>) -> Self {
        self.public_base_url = Some(base_url.into());
        self
    }

    /// 注入自定义 [`DeliveryStore`] 实现（完全替换框架默认内存或 SQL 存储）。
    #[must_use]
    pub fn with_store(mut self, store: Arc<dyn DeliveryStore>) -> Self {
        self.store = Some(store);
        #[cfg(feature = "delivery-sql")]
        {
            self.use_sql_store = false;
        }
        self
    }

    /// 注入 Ed25519 更新清单签名密钥（用于签发 `latest.json.sig`），优先级高于 `[delivery].signing_key_base64`。
    #[must_use]
    pub fn with_signing_key(mut self, key: DeliverySigningKey) -> Self {
        self.signing_key = Some(key);
        self
    }

    /// 注册标准脱敏事件回调钩子（发布热更新包、底座、分包、吊销列表与上传资产时通知）。
    #[must_use]
    pub fn with_event_listener(mut self, listener: DeliveryEventListener) -> Self {
        self.listeners.push(listener);
        self
    }

    /// 启用默认 SQL 持久化后端（[`crate::delivery::SqlDeliveryStore`]，复用 `SeaOrmPlugin` 连接，使用当前 [`DeliveryTables`]）。
    #[cfg(feature = "delivery-sql")]
    #[cfg_attr(docsrs, doc(cfg(feature = "delivery-sql")))]
    #[must_use]
    pub fn with_sql_store(mut self) -> Self {
        self.use_sql_store = true;
        self
    }

    /// 为默认 SQL 后端按统一前缀派生 5 张物理表名（如 `"hub"` -> `hub_delivery_bundles` 等），同时自动启用 SQL 后端。
    #[cfg(feature = "delivery-sql")]
    #[cfg_attr(docsrs, doc(cfg(feature = "delivery-sql")))]
    pub fn with_table_prefix(mut self, prefix: &str) -> Result<Self, DeliveryTablesError> {
        self.tables = DeliveryTables::with_prefix(prefix)?;
        self.use_sql_store = true;
        Ok(self)
    }

    /// 为默认 SQL 后端逐表覆写物理表名配置，同时自动启用 SQL 后端。
    #[cfg(feature = "delivery-sql")]
    #[cfg_attr(docsrs, doc(cfg(feature = "delivery-sql")))]
    pub fn with_tables(mut self, tables: DeliveryTables) -> Result<Self, DeliveryTablesError> {
        tables.validate()?;
        self.tables = tables;
        self.use_sql_store = true;
        Ok(self)
    }

    fn effective_prefix(&self, config: &DeliveryConfig) -> String {
        self.prefix.clone().unwrap_or_else(|| config.prefix.clone())
    }

    fn effective_public_base_url(&self, config: &DeliveryConfig) -> Option<String> {
        self.public_base_url
            .clone()
            .or_else(|| config.public_base_url.clone())
    }

    fn validate_effective(
        &self,
        config: &DeliveryConfig,
    ) -> PluginResult<Option<DeliverySigningKey>> {
        let prefix = self.effective_prefix(config);
        if !is_path_rule(&prefix) {
            return Err(PluginError::config(format!(
                "DeliveryPlugin prefix {prefix:?} is not a valid path rule"
            )));
        }
        if let Some(base) = self.effective_public_base_url(config)
            && !(base.starts_with("http://") || base.starts_with("https://"))
        {
            return Err(PluginError::config(format!(
                "DeliveryPlugin public_base_url {base:?} must start with http:// or https://"
            )));
        }
        self.tables
            .validate()
            .map_err(|err| PluginError::config(err.to_string()))?;
        self.effective_signing_key(config)
    }

    fn effective_signing_key(
        &self,
        config: &DeliveryConfig,
    ) -> PluginResult<Option<DeliverySigningKey>> {
        if let Some(key) = &self.signing_key {
            return Ok(Some(key.clone()));
        }
        parse_config_signing_key(config)
    }
}

fn parse_config_signing_key(config: &DeliveryConfig) -> PluginResult<Option<DeliverySigningKey>> {
    if let Some(secret) = &config.signing_key_base64 {
        let key = DeliverySigningKey::from_base64(secret.expose_secret())
            .map_err(|err| PluginError::config(format!("delivery.signing_key_base64: {err}")))?;
        return Ok(Some(key));
    }
    Ok(None)
}

impl Plugin for DeliveryPlugin {
    fn declare(&self, dependencies: &mut PluginDeclaration) {
        dependencies.provide_capability::<DeliveryCapability>();
        #[cfg(feature = "delivery-sql")]
        if self.use_sql_store && self.store.is_none() {
            dependencies.require_capability::<crate::seaorm::DatabaseCapability>();
            #[cfg(feature = "seaorm-migration")]
            {
                let tables = self.tables.clone();
                dependencies.publish(crate::seaorm::PluginMigrations::new(
                    "delivery",
                    crate::seaorm::PRIORITY_PLUGIN,
                    move || crate::delivery::delivery_migrations_with_tables(tables.clone()),
                ));
            }
        }
    }

    fn build(&mut self, ctx: &mut PluginBuild) -> PluginResult {
        ctx.register_trace_contributor(Arc::new(crate::delivery::trace::DeliveryTraceContributor))
    }

    fn process_local_surfaces(
        &self,
        probe: &ProcessLocalProbe,
    ) -> PluginResult<Vec<ProcessLocalUse>> {
        if let Some(store) = &self.store {
            return Ok(match store.check_process_local() {
                Ok(false) => Vec::new(),
                Ok(true) => vec![ProcessLocalUse::new(
                    ProcessLocalSurface::ObjectStore,
                    PROCESS_LOCAL_MEMORY,
                )],
                Err(reason) => vec![ProcessLocalUse::new(
                    ProcessLocalSurface::ObjectStore,
                    format!(
                        "delivery is unable to verify whether its SQLite database is a process-local in-memory database ({reason}); switch to a shared database or set fabric.allow_process_local = [\"object_store\"]"
                    ),
                )],
            });
        }
        #[cfg(feature = "delivery-sql")]
        if self.use_sql_store {
            if probe.is_registered::<crate::seaorm::SeaOrmPlugin>() {
                return Ok(match crate::seaorm::check_database_process_local(probe)? {
                    Ok(false) => Vec::new(),
                    Ok(true) => vec![ProcessLocalUse::new(
                        ProcessLocalSurface::ObjectStore,
                        PROCESS_LOCAL_DATABASE,
                    )],
                    Err(reason) => vec![ProcessLocalUse::new(
                        ProcessLocalSurface::ObjectStore,
                        crate::seaorm::format_indeterminate_reason(
                            "delivery",
                            "object_store",
                            &reason,
                        ),
                    )],
                });
            }
            return Ok(Vec::new());
        }
        let _ = probe;
        Ok(vec![ProcessLocalUse::new(
            ProcessLocalSurface::ObjectStore,
            PROCESS_LOCAL_MEMORY,
        )])
    }

    fn check_type_config(probe: &ProcessLocalProbe) -> PluginResult {
        let config = probe.config::<DeliveryConfig>()?;
        let _ = parse_config_signing_key(&config)?;
        Ok(())
    }

    fn check_config(&self, probe: &ProcessLocalProbe) -> PluginResult {
        let config = probe.config::<DeliveryConfig>()?;
        let _ = self.validate_effective(&config)?;
        #[cfg(feature = "delivery-sql")]
        if self.use_sql_store
            && self.store.is_none()
            && probe.is_registered::<crate::seaorm::SeaOrmPlugin>()
        {
            probe.config::<crate::seaorm::DatabaseConfig>()?;
        }
        Ok(())
    }

    fn routes(&self, config: &ConfigRepository) -> PluginResult<Vec<RouteInfo>> {
        let cfg = config.config::<DeliveryConfig>()?;
        let base = self.effective_prefix(&cfg);
        let base = base.trim_end_matches('/');
        Ok(vec![
            RouteInfo::http(
                [Method::GET],
                format!("{base}/updates/{{app_id}}/{{channel}}/{{file}}"),
            ),
            RouteInfo::http(
                [Method::GET],
                format!("{base}/updates/{{app_id}}/{{channel}}/assets/{{file_name}}"),
            ),
            RouteInfo::http(
                [Method::GET],
                format!("{base}/updates/{{app_id}}/{{channel}}/packs/{{pack_id}}/{{file}}"),
            ),
            RouteInfo::http(
                [Method::GET],
                format!(
                    "{base}/updates/{{app_id}}/{{channel}}/packs/{{pack_id}}/assets/{{file_name}}"
                ),
            ),
            RouteInfo::http(
                [Method::GET],
                format!("{base}/revocations/{{app_id}}/{{file}}"),
            ),
        ])
    }

    async fn start(&mut self, ctx: PluginRun) -> PluginResult {
        let config = ctx.config::<DeliveryConfig>()?;
        let signing_key = self.validate_effective(&config)?;
        let prefix = self.effective_prefix(&config);
        let public_base_url = self.effective_public_base_url(&config);
        let store: Arc<dyn DeliveryStore> = if let Some(custom) = &self.store {
            custom.clone()
        } else {
            #[cfg(feature = "delivery-sql")]
            if self.use_sql_store {
                let db = ctx.require_state::<crate::seaorm::DatabaseConnection>()?;
                let sql = crate::delivery::SqlDeliveryStore::with_tables(
                    (*db).clone(),
                    self.tables.clone(),
                );
                if !CommandProcess::is_active(&ctx.app_state()) {
                    sql.ensure_schema()
                        .await
                        .map_err(|err| PluginError::message(err.to_string()))?;
                }
                Arc::new(sql)
            } else {
                warn_memory_if_clustered(&ctx);
                Arc::new(MemoryDeliveryStore::new())
            }
            #[cfg(not(feature = "delivery-sql"))]
            {
                warn_memory_if_clustered(&ctx);
                Arc::new(MemoryDeliveryStore::new())
            }
        };

        let emitter = DeliveryEventEmitter::new();
        for listener in &self.listeners {
            emitter.add_listener(Arc::clone(listener));
        }
        #[cfg(any(feature = "domain-events", feature = "i18n-db"))]
        let emitter =
            emitter.with_event_service(ctx.app_state().get::<kxed_runtime::event::EventService>());

        let handle = ctx.provide(
            DeliveryHandle::new(store, signing_key, prefix)
                .with_public_base_url(public_base_url)
                .with_event_emitter(emitter),
        )?;

        let api_router = http::router(handle);
        ctx.http_transform(HttpStage::ApplicationHooks, move |graphs| {
            graphs.merge_main(api_router)
        })
    }
}

fn warn_memory_if_clustered(ctx: &PluginRun) {
    if let Ok(topology) = ctx.require_state::<ProcessTopology>()
        && !topology.acknowledges_process_local(ProcessLocalSurface::ObjectStore)
    {
        topology.when_clustered(|| {
            tracing::warn!(target: "kxed::delivery", "{PROCESS_LOCAL_MEMORY}");
        });
    }
}
