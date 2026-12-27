use crate::delivery::{
    DeliveryCapability, DeliveryHandle, DeliverySigningKey, DeliveryStore, MemoryDeliveryStore,
};
#[cfg(feature = "nsh-sql")]
use crate::nsh::NshTablesError;
use crate::nsh::events::{NshEventEmitter, NshEventListener};
#[cfg(feature = "nsh-sql")]
use crate::nsh::routes::PROCESS_LOCAL_DATABASE;
use crate::nsh::routes::{
    PROCESS_LOCAL_MEMORY, collect_routes, parse_config_signing_key, warn_memory_if_clustered,
};
use crate::nsh::store::{NshStore, NshTables, NshToDeliveryStoreAdapter};
use crate::nsh::{NshConfig, NshHandle, NshSigningKey, NshWebConfig, http, web};
#[cfg(feature = "nsh-sql")]
use kxed_core::command::CommandProcess;
use kxed_core::command::RouteInfo;
use kxed_core::plugin::{
    HttpStage, Plugin, PluginBuild, PluginDeclaration, PluginError, PluginResult, PluginRun,
    ProcessLocalProbe,
};
use kxed_core::{ConfigRepository, ProcessLocalSurface, ProcessLocalUse, is_path_rule};
use std::path::PathBuf;
use std::sync::Arc;

/// Native Shell 插件能力标记（`NshPlugin` 启动后发布）。
pub struct NshCapability;

impl kxed_core::plugin::PluginCapability for NshCapability {}

/// Native Shell（[nsh.dev](https://nsh.dev)）全栈服务端集成插件薄门面。
/// 底层委托 [`DeliveryHandle`] 提供 `.nshpkg` 与原生 App 更新分发，并保留 Web 静态托管/dev 代理及 `nsh-ssr` 原生自绘渲染。
#[derive(Default)]
pub struct NshPlugin {
    prefix: Option<String>,
    store: Option<Arc<dyn NshStore>>,
    signing_key: Option<NshSigningKey>,
    web: Option<NshWebConfig>,
    #[cfg(feature = "nsh-ssr")]
    ssr: Option<super::NshSsr>,
    tables: NshTables,
    listeners: Vec<NshEventListener>,
    #[cfg(feature = "nsh-sql")]
    use_sql_store: bool,
    shared_delivery: bool,
}

impl NshPlugin {
    /// 创建默认 Native Shell 插件实例（未注入自定义存储、未启用 SQL 且未启用共享 Delivery 时默认使用内存存储）。
    pub fn new() -> Self {
        Self::default()
    }

    /// 复用同应用内已注册的 [`crate::delivery::DeliveryPlugin`] 提供的 [`DeliveryHandle`]，
    /// 在保留 `/_nsh/...` 兼容路由的同时避免重复维护存储与吊销表。
    #[must_use]
    pub fn with_shared_delivery(mut self) -> Self {
        self.shared_delivery = true;
        self
    }

    /// 覆盖 HTTP 路由前缀（默认读取 `[nsh].prefix`，缺省 `"/_nsh"`）。
    #[must_use]
    pub fn with_prefix(mut self, prefix: impl Into<String>) -> Self {
        self.prefix = Some(prefix.into());
        self
    }

    /// 注入自定义 [`NshStore`] 实现（完全替换框架默认内存或 SQL 存储）。
    #[must_use]
    pub fn with_store(mut self, store: Arc<dyn NshStore>) -> Self {
        self.store = Some(store);
        self.shared_delivery = false;
        #[cfg(feature = "nsh-sql")]
        {
            self.use_sql_store = false;
        }
        self
    }

    /// 注入 Ed25519 更新清单签名密钥（用于签发 `latest.json.sig`），优先级高于 `[nsh].signing_key_base64`。
    #[must_use]
    pub fn with_signing_key(mut self, key: NshSigningKey) -> Self {
        self.signing_key = Some(key);
        self
    }

    /// 注册标准脱敏事件回调钩子（发布 `.nshpkg`、原生 App、吊销列表、上传资产与构建清单时通知）。
    #[must_use]
    pub fn with_event_listener(mut self, listener: NshEventListener) -> Self {
        self.listeners.push(listener);
        self
    }

    /// 挂载 NSH Web 静态托管或开发代理配置。
    #[must_use]
    pub fn with_web(mut self, web: NshWebConfig) -> Self {
        #[cfg(feature = "nsh-ssr")]
        {
            self.ssr = None;
        }
        self.web = Some(web);
        self
    }

    /// 挂载同一版本的服务端应用和 Web 资源。页面路由由应用加载器决定。
    #[cfg(feature = "nsh-ssr")]
    #[must_use]
    pub fn with_ssr(mut self, ssr: super::NshSsr) -> Self {
        self.web = Some(NshWebConfig::static_dir("/", ssr.web_dir()));
        self.ssr = Some(ssr);
        self
    }

    /// 快捷挂载 `nsh package --target web` 静态产物目录。
    #[must_use]
    pub fn with_web_dir(self, mount_path: impl Into<String>, dist_dir: impl Into<PathBuf>) -> Self {
        self.with_web(NshWebConfig::static_dir(mount_path, dist_dir))
    }

    /// 快捷挂载本地 `nsh dev` 反向代理。
    #[must_use]
    pub fn with_web_dev_proxy(
        self,
        mount_path: impl Into<String>,
        upstream_url: impl Into<String>,
    ) -> Self {
        self.with_web(NshWebConfig::dev_proxy(mount_path, upstream_url))
    }

    /// 启用默认 SQL 持久化后端（[`crate::nsh::SqlNshStore`]，复用 `SeaOrmPlugin` 连接，使用当前 [`NshTables`]）。
    #[cfg(feature = "nsh-sql")]
    #[cfg_attr(docsrs, doc(cfg(feature = "nsh-sql")))]
    #[must_use]
    pub fn with_sql_store(mut self) -> Self {
        self.use_sql_store = true;
        self
    }

    /// 为默认 SQL 后端按统一前缀派生 4 张物理表名（如 `"hub"` -> `hub_nsh_packages` 等），同时自动启用 SQL 后端。
    #[cfg(feature = "nsh-sql")]
    #[cfg_attr(docsrs, doc(cfg(feature = "nsh-sql")))]
    pub fn with_table_prefix(mut self, prefix: &str) -> Result<Self, NshTablesError> {
        self.tables = NshTables::with_prefix(prefix)?;
        self.use_sql_store = true;
        Ok(self)
    }

    /// 为默认 SQL 后端逐表覆写物理表名配置，同时自动启用 SQL 后端。
    #[cfg(feature = "nsh-sql")]
    #[cfg_attr(docsrs, doc(cfg(feature = "nsh-sql")))]
    pub fn with_tables(mut self, tables: NshTables) -> Result<Self, NshTablesError> {
        tables.validate()?;
        self.tables = tables;
        self.use_sql_store = true;
        Ok(self)
    }

    fn effective_prefix(&self, config: &NshConfig) -> String {
        self.prefix.clone().unwrap_or_else(|| config.prefix.clone())
    }

    fn effective_web(&self, config: &NshConfig) -> Option<NshWebConfig> {
        self.web.clone().or_else(|| config.web_config())
    }

    fn validate_effective(&self, config: &NshConfig) -> PluginResult<Option<DeliverySigningKey>> {
        let prefix = self.effective_prefix(config);
        if !is_path_rule(&prefix) {
            return Err(PluginError::config(format!(
                "NshPlugin prefix {prefix:?} is not a valid path rule"
            )));
        }
        if let Some(web) = self.effective_web(config) {
            web.validate().map_err(PluginError::config)?;
        }
        self.tables
            .validate()
            .map_err(|err| PluginError::config(err.to_string()))?;
        if self.shared_delivery {
            Ok(None)
        } else {
            self.effective_signing_key(config)
        }
    }

    fn effective_signing_key(
        &self,
        config: &NshConfig,
    ) -> PluginResult<Option<DeliverySigningKey>> {
        if let Some(key) = &self.signing_key {
            return Ok(Some(key.clone()));
        }
        parse_config_signing_key(config)
    }
}

impl Plugin for NshPlugin {
    fn declare(&self, dependencies: &mut PluginDeclaration) {
        dependencies.provide_capability::<NshCapability>();
        if self.shared_delivery {
            dependencies.require_capability::<DeliveryCapability>();
        }
        #[cfg(feature = "nsh-sql")]
        if !self.shared_delivery && self.use_sql_store && self.store.is_none() {
            dependencies.require_capability::<crate::seaorm::DatabaseCapability>();
            #[cfg(feature = "seaorm-migration")]
            {
                let tables = self.tables.clone();
                dependencies.publish(crate::seaorm::PluginMigrations::new(
                    "nsh",
                    crate::seaorm::PRIORITY_PLUGIN,
                    move || crate::nsh::nsh_migrations_with_tables(tables.clone()),
                ));
            }
        }
    }

    fn build(&mut self, ctx: &mut PluginBuild) -> PluginResult {
        ctx.register_trace_contributor(Arc::new(crate::nsh::trace::NshTraceContributor))
    }

    fn process_local_surfaces(
        &self,
        probe: &ProcessLocalProbe,
    ) -> PluginResult<Vec<ProcessLocalUse>> {
        if self.shared_delivery || self.store.as_ref().is_some_and(|s| !s.is_process_local()) {
            return Ok(Vec::new());
        }
        #[cfg(feature = "nsh-sql")]
        if self.store.is_none() && self.use_sql_store {
            if probe.is_registered::<crate::seaorm::SeaOrmPlugin>()
                && probe
                    .config::<crate::seaorm::DatabaseConfig>()?
                    .is_process_local()
            {
                return Ok(vec![ProcessLocalUse::new(
                    ProcessLocalSurface::ObjectStore,
                    PROCESS_LOCAL_DATABASE,
                )]);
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
        let config = probe.config::<NshConfig>()?;
        let _ = parse_config_signing_key(&config)?;
        Ok(())
    }

    fn check_config(&self, probe: &ProcessLocalProbe) -> PluginResult {
        let config = probe.config::<NshConfig>()?;
        let _ = self.validate_effective(&config)?;
        #[cfg(feature = "nsh-sql")]
        if !self.shared_delivery
            && self.use_sql_store
            && self.store.is_none()
            && probe.is_registered::<crate::seaorm::SeaOrmPlugin>()
        {
            probe.config::<crate::seaorm::DatabaseConfig>()?;
        }
        Ok(())
    }

    fn routes(&self, config: &ConfigRepository) -> PluginResult<Vec<RouteInfo>> {
        let cfg = config.config::<NshConfig>()?;
        Ok(collect_routes(
            &self.effective_prefix(&cfg),
            self.effective_web(&cfg),
        ))
    }

    async fn start(&mut self, ctx: PluginRun) -> PluginResult {
        let config = ctx.config::<NshConfig>()?;
        let signing_key = self.validate_effective(&config)?;
        let prefix = self.effective_prefix(&config);

        let delivery_handle: Arc<DeliveryHandle> = if self.shared_delivery {
            ctx.require_state::<DeliveryHandle>()?
        } else {
            let store: Arc<dyn DeliveryStore> = if let Some(custom) = &self.store {
                Arc::new(NshToDeliveryStoreAdapter(custom.clone()))
            } else {
                #[cfg(feature = "nsh-sql")]
                if self.use_sql_store {
                    let db = ctx.require_state::<crate::seaorm::DatabaseConnection>()?;
                    let sql = crate::delivery::SqlDeliveryStore::with_tables(
                        (*db).clone(),
                        self.tables.to_delivery_tables(),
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
                #[cfg(not(feature = "nsh-sql"))]
                {
                    warn_memory_if_clustered(&ctx);
                    Arc::new(MemoryDeliveryStore::new())
                }
            };
            Arc::new(DeliveryHandle::new(store, signing_key, prefix.clone()))
        };

        let emitter = NshEventEmitter::new();
        for listener in &self.listeners {
            emitter.add_listener(Arc::clone(listener));
        }
        #[cfg(any(feature = "domain-events", feature = "i18n-db"))]
        let emitter =
            emitter.with_event_service(ctx.app_state().get::<kxed_runtime::event::EventService>());

        let nsh_handle = ctx.provide(
            NshHandle::from_delivery_with_prefix(delivery_handle.clone(), prefix.clone())
                .with_event_emitter(emitter),
        )?;
        let mount_api = !self.shared_delivery
            || prefix.trim_end_matches('/') != delivery_handle.prefix().trim_end_matches('/');
        let web_router = self.effective_web(&config).as_ref().map(|web| {
            #[cfg(feature = "nsh-ssr")]
            if let Some(ssr) = &self.ssr {
                return web::ssr_router(web, ssr.clone());
            }
            web::router(web)
        });
        let mounted = match (mount_api, web_router) {
            (true, Some(web)) => http::router(nsh_handle).merge(web),
            (true, None) => http::router(nsh_handle),
            (false, Some(web)) => web,
            (false, None) => return Ok(()),
        };
        ctx.http_transform(HttpStage::ApplicationHooks, move |graphs| {
            graphs.merge_main(mounted)
        })
    }
}
