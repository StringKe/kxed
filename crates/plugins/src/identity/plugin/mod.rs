//! 统一身份框架插件装配（`IdentityPlugin`）、能力标记、`Settings` 运行时热策略桥接与后台清理任务。

mod sql_wire;

use crate::auth::AnonymousPaths;
use crate::identity::config::IdentityConfig;
use crate::identity::hooks::SharedIdentityHooks;
use crate::identity::public_id::PublicIdGenerator;
use crate::identity::routes::IdentityRoutes;
use crate::identity::service::{IdentityHandle, IdentityService};
#[cfg(feature = "seaorm-migration")]
use crate::identity::store::IdentityTables;
#[cfg(feature = "seaorm-migration")]
use crate::identity::store::sql::IdentitySchemaOptions;
use crate::identity::store::{MemoryIdentityStore, SharedIdentityStore};
use crate::identity::tenancy::TenancyService;
use kxed_core::command::CommandProcess;
use kxed_core::crypto::{AppKey, AppKeyRing};
use kxed_core::plugin::{
    CapabilityHint, HttpStage, Plugin, PluginBuild, PluginCapability, PluginDeclaration,
    PluginError, PluginResult, PluginRun, ProcessLocalProbe,
};
use kxed_core::{ProcessLocalSurface, ProcessLocalUse};
pub use sql_wire::apply_runtime_overrides;
#[cfg(feature = "settings")]
pub use sql_wire::sync_runtime_overrides_from_settings;
use std::sync::Arc;
#[cfg(feature = "seaorm-migration")]
use std::sync::Mutex;
use std::time::Duration;

const DEFAULT_CLEANUP_INTERVAL: Duration = Duration::from_secs(600);

/// 统一身份底座能力标记，供下游插件在 `Plugin::declare` 中声明能力依赖。
pub struct IdentityCapability;

impl PluginCapability for IdentityCapability {
    const HINT: Option<CapabilityHint> = Some(CapabilityHint::new("IdentityPlugin", "identity"));
}

/// 统一身份插件的存储后端选择。
#[derive(Clone)]
pub enum IdentityBackend {
    Memory,
    /// SQL 关系型存储（TiDB / MySQL 8 / PostgreSQL / SQLite），自动对接 `SqlIdentityStore` 与 `PluginMigrations`。
    Sql,
    Custom(SharedIdentityStore),
}

/// 统一身份插件：自动装配四表内核服务、标准路由、匿名路径、后台清理与 `Settings` 热策略覆盖。
pub struct IdentityPlugin {
    backend_override: Option<IdentityBackend>,
    config_override: Option<IdentityConfig>,
    routes_prefix: String,
    mount_routes: bool,
    enable_tenancy: bool,
    hooks: Option<SharedIdentityHooks>,
    public_id_gen: Option<Arc<dyn PublicIdGenerator>>,
    keyring_override: Option<AppKeyRing>,
    cleanup_interval: Duration,
    #[cfg(feature = "settings")]
    settings_sync_interval: Option<Duration>,
    #[cfg(feature = "seaorm-migration")]
    resolved_migrations: Arc<Mutex<Option<(IdentityTables, IdentitySchemaOptions)>>>,
}

impl Default for IdentityPlugin {
    fn default() -> Self {
        Self::new()
    }
}

impl IdentityPlugin {
    /// 按 `[identity]` 配置选择存储后端（默认 `memory`，配置 `identity.backend = "sql"` 时自动使用 SQL）。
    pub fn new() -> Self {
        Self::from_backend_override(None)
    }

    pub fn with_memory() -> Self {
        Self::from_backend_override(Some(IdentityBackend::Memory))
    }

    pub fn with_sql() -> Self {
        Self::from_backend_override(Some(IdentityBackend::Sql))
    }

    pub fn with_store(store: SharedIdentityStore) -> Self {
        Self::from_backend_override(Some(IdentityBackend::Custom(store)))
    }

    fn from_backend_override(backend_override: Option<IdentityBackend>) -> Self {
        Self {
            backend_override,
            config_override: None,
            routes_prefix: "/api/auth".to_owned(),
            mount_routes: true,
            enable_tenancy: false,
            hooks: None,
            public_id_gen: None,
            keyring_override: None,
            cleanup_interval: DEFAULT_CLEANUP_INTERVAL,
            #[cfg(feature = "settings")]
            settings_sync_interval: None,
            #[cfg(feature = "seaorm-migration")]
            resolved_migrations: Arc::new(Mutex::new(None)),
        }
    }

    value_builders! {
        #[must_use]
        with_config(config: IdentityConfig) => config_override = Some(config);
        #[must_use]
        with_routes_prefix(prefix: impl Into<String>) => routes_prefix = prefix.into();
        #[must_use]
        without_routes() => mount_routes = false;
        #[must_use]
        with_tenancy() => enable_tenancy = true;
        #[must_use]
        with_hooks(hooks: SharedIdentityHooks) => hooks = Some(hooks);
        #[must_use]
        with_public_id_generator(generator: Arc<dyn PublicIdGenerator>) => public_id_gen = Some(generator);
        #[must_use]
        with_keyring(keyring: AppKeyRing) => keyring_override = Some(keyring);
        #[must_use]
        with_cleanup_interval(interval: Duration) => cleanup_interval = interval.max(Duration::from_secs(1));
    }

    /// 覆写只读 `Settings` 运行时策略覆写的周期同步间隔（默认跟随 `settings.refresh_interval`）。
    #[cfg(feature = "settings")]
    #[must_use]
    pub fn with_settings_sync_interval(mut self, interval: Duration) -> Self {
        self.settings_sync_interval = Some(interval.max(Duration::from_millis(10)));
        self
    }

    #[cfg(test)]
    #[must_use]
    pub(crate) fn with_cleanup_interval_for_test(mut self, interval: Duration) -> Self {
        self.cleanup_interval = interval.max(Duration::from_millis(1));
        self
    }

    pub const fn name(&self) -> &'static str {
        "identity"
    }

    fn resolve_storage(
        &self,
        probe: &ProcessLocalProbe,
    ) -> PluginResult<sql_wire::ResolvedIdentityStorage> {
        sql_wire::resolve_storage(
            self.backend_override.as_ref(),
            self.config_override.as_ref(),
            self.enable_tenancy,
            probe,
        )
    }

    fn build_routes(
        &self,
        handle: IdentityHandle,
        tenancy: Option<TenancyService>,
    ) -> IdentityRoutes {
        let mut routes = IdentityRoutes::new(handle).prefix(self.routes_prefix.clone());
        if let Some(t) = tenancy {
            routes = routes.with_tenancy(t);
        }
        routes
    }
}

impl Plugin for IdentityPlugin {
    fn declare(&self, dependencies: &mut PluginDeclaration) {
        dependencies.provide_capability::<IdentityCapability>();
        #[cfg(feature = "seaorm")]
        {
            match self.backend_override {
                Some(IdentityBackend::Sql) => {
                    dependencies.require::<crate::seaorm::SeaOrmPlugin>();
                }
                None => {
                    dependencies.after::<crate::seaorm::SeaOrmPlugin>();
                }
                Some(IdentityBackend::Memory | IdentityBackend::Custom(_)) => {}
            }
            #[cfg(feature = "seaorm-migration")]
            if matches!(self.backend_override, None | Some(IdentityBackend::Sql)) {
                sql_wire::publish_migrations(Arc::clone(&self.resolved_migrations), dependencies);
            }
        }
        #[cfg(feature = "settings")]
        dependencies.after_capability::<crate::settings::SettingsCapability>();
        dependencies.after_capability::<crate::auth::AuthCapability>();
    }

    fn build(&mut self, ctx: &mut PluginBuild) -> PluginResult {
        let probe = ctx.process_local_probe()?;
        let resolved = self.resolve_storage(&probe)?;
        #[cfg(feature = "seaorm-migration")]
        {
            let plan = resolved
                .tables
                .clone()
                .map(|tables| (tables, resolved.schema_opts.clone()));
            *self
                .resolved_migrations
                .lock()
                .unwrap_or_else(|e| e.into_inner()) = plan;
        }
        if !self.mount_routes {
            return Ok(());
        }
        let Some(anonymous) = ctx.app_state().get::<AnonymousPaths>() else {
            return Ok(());
        };
        let raw_dummy: [u8; 64] =
            std::array::from_fn(|i| (i as u8).wrapping_mul(31).wrapping_add(17));
        let dummy =
            AppKey::from_bytes(&raw_dummy).map_err(|e| PluginError::config(e.to_string()))?;
        let svc = IdentityService::new(
            Arc::new(MemoryIdentityStore::new()),
            resolved.config,
            AppKeyRing::new(dummy, None),
        )
        .map_err(|e| PluginError::config(e.to_string()))?;
        let routes = self.build_routes(IdentityHandle::new(svc), None);
        for (method, path) in routes.public_anonymous_paths() {
            anonymous.register_method_exact(method, &path)?;
        }
        if let Some(oauth_prefix) = routes.public_oauth_prefix() {
            anonymous.register(&oauth_prefix)?;
        }
        Ok(())
    }

    fn check_type_config(probe: &ProcessLocalProbe) -> PluginResult {
        probe
            .config::<IdentityConfig>()?
            .policy
            .validate()
            .map_err(|err| PluginError::config(err.to_string()))
    }

    fn check_config(&self, probe: &ProcessLocalProbe) -> PluginResult {
        Self::check_type_config(probe)?;
        let resolved = self.resolve_storage(probe)?;
        if matches!(resolved.backend, IdentityBackend::Sql) {
            #[cfg(feature = "seaorm")]
            if !probe.is_registered::<crate::seaorm::SeaOrmPlugin>() {
                return Err(PluginError::config(
                    "identity sql backend requires SeaOrmPlugin to be registered",
                ));
            }
            #[cfg(not(feature = "seaorm"))]
            return Err(PluginError::config(
                "identity sql backend requires kxed-plugins `seaorm` feature",
            ));
        }
        Ok(())
    }

    fn process_local_surfaces(
        &self,
        probe: &ProcessLocalProbe,
    ) -> PluginResult<Vec<ProcessLocalUse>> {
        let resolved = self.resolve_storage(probe)?;
        let mut uses = Vec::new();
        if matches!(&resolved.backend, IdentityBackend::Memory)
            || matches!(&resolved.backend, IdentityBackend::Custom(s) if s.is_process_local())
        {
            uses.push(ProcessLocalUse::new(
                ProcessLocalSurface::Identity,
                "identity uses MemoryIdentityStore which is process-local",
            ));
        }
        if resolved
            .config
            .session_read_cache_ttl_secs
            .is_some_and(|ttl| ttl > 0)
        {
            uses.push(ProcessLocalUse::new(
                ProcessLocalSurface::Cache,
                "identity enables in-process session_read_cache_ttl_secs",
            ));
        }
        Ok(uses)
    }

    async fn start(&mut self, ctx: PluginRun) -> PluginResult {
        let resolved = self.resolve_storage(&ctx.process_local_probe()?)?;
        let config = resolved.config;
        let keyring = sql_wire::resolve_keyring(self.keyring_override.as_ref(), &ctx)?;
        let is_readonly_cmd = CommandProcess::is_active(&ctx.app_state());
        let store: SharedIdentityStore = match resolved.backend {
            IdentityBackend::Memory => Arc::new(MemoryIdentityStore::new()),
            IdentityBackend::Custom(custom) => custom,
            IdentityBackend::Sql => {
                #[cfg(feature = "seaorm")]
                {
                    let tables = resolved.tables.ok_or_else(|| {
                        PluginError::config("identity sql backend requires resolved tables")
                    })?;
                    sql_wire::build_sql_store(&ctx, tables, &resolved.schema_opts, is_readonly_cmd)
                        .await?
                }
                #[cfg(not(feature = "seaorm"))]
                {
                    sql_wire::build_sql_store(&ctx, is_readonly_cmd).await?
                }
            }
        };
        let mut service = IdentityService::new(store, config.clone(), keyring)
            .map_err(|err| PluginError::config(err.to_string()))?;
        if let Some(ref hooks) = self.hooks {
            service = service.with_hooks(Arc::clone(hooks));
        }
        if let Some(ref generator) = self.public_id_gen {
            service = service.with_public_id_generator(Arc::clone(generator));
        }
        if let Some(bus) = kxed_core::event_bus::PluginEventBus::from_state(&ctx.app_state()) {
            service.events().attach_plugin_event_bus(bus);
        }
        let service_arc = Arc::new(service);
        let handle = IdentityHandle::from_arc(Arc::clone(&service_arc));
        ctx.provide(service_arc)?;
        ctx.provide(handle.clone())?;

        let tenancy = (self.enable_tenancy || config.enable_tenancy_tables)
            .then(|| TenancyService::new(handle.clone()));
        if let Some(ref svc) = tenancy {
            ctx.provide(svc.clone())?;
        }
        if self.mount_routes {
            let router = self.build_routes(handle.clone(), tenancy).build();
            ctx.http_transform(HttpStage::ApplicationHooks, move |g| g.merge_main(router))?;
        }
        if is_readonly_cmd {
            return Ok(());
        }
        sql_wire::spawn_background_tasks(
            &ctx,
            &handle,
            &config,
            self.cleanup_interval,
            #[cfg(feature = "settings")]
            self.settings_sync_interval,
        )
        .await
    }
}
