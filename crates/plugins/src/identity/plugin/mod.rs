//! 统一身份框架插件装配（`IdentityPlugin`）、能力标记、`Settings` 运行时热策略桥接与后台清理任务。

mod sql_wire;

use crate::auth::AnonymousPaths;
use crate::identity::compat::UtcTimestamp;
use crate::identity::config::{IdentityBackendKind, IdentityConfig};
use crate::identity::hooks::SharedIdentityHooks;
use crate::identity::public_id::PublicIdGenerator;
use crate::identity::routes::IdentityRoutes;
use crate::identity::service::{IdentityHandle, IdentityService};
use crate::identity::store::{MemoryIdentityStore, SharedIdentityStore};
use crate::identity::tenancy::TenancyService;
use kxed_core::command::CommandProcess;
use kxed_core::crypto::{AppKey, AppKeyRing};
use kxed_core::plugin::{
    BatchLoopOptions, CapabilityHint, HttpStage, Plugin, PluginBuild, PluginCapability,
    PluginDeclaration, PluginError, PluginResult, PluginRun, ProcessLocalProbe,
};
use kxed_core::{ProcessLocalSurface, ProcessLocalUse};
pub use sql_wire::apply_runtime_overrides;
#[cfg(feature = "settings")]
pub use sql_wire::sync_runtime_overrides_from_settings;
use std::sync::Arc;
use std::time::Duration;

const DEFAULT_CLEANUP_INTERVAL: Duration = Duration::from_secs(600);
const DEFAULT_CLEANUP_BATCH_SIZE: u64 = 500;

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
    backend: IdentityBackend,
    config_override: Option<IdentityConfig>,
    routes_prefix: String,
    mount_routes: bool,
    enable_tenancy: bool,
    hooks: Option<SharedIdentityHooks>,
    public_id_gen: Option<Arc<dyn PublicIdGenerator>>,
    keyring_override: Option<AppKeyRing>,
    cleanup_interval: Duration,
}

impl Default for IdentityPlugin {
    fn default() -> Self {
        Self::with_memory()
    }
}

impl IdentityPlugin {
    pub fn with_memory() -> Self {
        Self::from_backend(IdentityBackend::Memory)
    }

    pub fn with_sql() -> Self {
        Self::from_backend(IdentityBackend::Sql)
    }

    pub fn with_store(store: SharedIdentityStore) -> Self {
        Self::from_backend(IdentityBackend::Custom(store))
    }

    fn from_backend(backend: IdentityBackend) -> Self {
        Self {
            backend,
            config_override: None,
            routes_prefix: "/api/auth".to_owned(),
            mount_routes: true,
            enable_tenancy: false,
            hooks: None,
            public_id_gen: None,
            keyring_override: None,
            cleanup_interval: DEFAULT_CLEANUP_INTERVAL,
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

    pub const fn name(&self) -> &'static str {
        "identity"
    }

    fn effective_config(&self, probe: &ProcessLocalProbe) -> PluginResult<IdentityConfig> {
        if let Some(ref cfg) = self.config_override {
            cfg.policy
                .validate()
                .map_err(|e| PluginError::config(e.to_string()))?;
            return Ok(cfg.clone());
        }
        Ok((*probe.config::<IdentityConfig>()?).clone())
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
        if matches!(self.backend, IdentityBackend::Sql) {
            dependencies.require::<crate::seaorm::SeaOrmPlugin>();
            #[cfg(feature = "seaorm-migration")]
            {
                let (tables, opts) =
                    sql_wire::migration_plan(self.config_override.as_ref(), self.enable_tenancy);
                dependencies.publish(crate::seaorm::PluginMigrations::new(
                    "identity",
                    crate::seaorm::PRIORITY_ACCOUNTS,
                    move || {
                        crate::identity::store::sql::identity_migrations(
                            tables.clone(),
                            opts.clone(),
                        )
                    },
                ));
            }
        }
        #[cfg(feature = "settings")]
        dependencies.after_capability::<crate::settings::SettingsCapability>();
        dependencies.after_capability::<crate::auth::AuthCapability>();
    }

    fn build(&mut self, ctx: &mut PluginBuild) -> PluginResult {
        if !self.mount_routes {
            return Ok(());
        }
        let Some(anonymous) = ctx.app_state().get::<AnonymousPaths>() else {
            return Ok(());
        };
        let config = self.effective_config(&ctx.process_local_probe()?)?;
        let raw_dummy: [u8; 64] =
            std::array::from_fn(|i| (i as u8).wrapping_mul(31).wrapping_add(17));
        let dummy =
            AppKey::from_bytes(&raw_dummy).map_err(|e| PluginError::config(e.to_string()))?;
        let svc = IdentityService::new(
            Arc::new(MemoryIdentityStore::new()),
            config,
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
        let config = self.effective_config(probe)?;
        if matches!(self.backend, IdentityBackend::Sql)
            || config.backend == IdentityBackendKind::Sql
        {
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
        let config = self.effective_config(probe)?;
        let mut uses = Vec::new();
        if matches!(self.backend, IdentityBackend::Memory) {
            uses.push(ProcessLocalUse::new(
                ProcessLocalSurface::Identity,
                "identity uses MemoryIdentityStore which is process-local",
            ));
        }
        if config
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
        let config = self.effective_config(&ctx.process_local_probe()?)?;
        let keyring = sql_wire::resolve_keyring(self.keyring_override.as_ref(), &ctx)?;
        let is_readonly_cmd = CommandProcess::is_active(&ctx.app_state());
        let store: SharedIdentityStore = match &self.backend {
            IdentityBackend::Memory => Arc::new(MemoryIdentityStore::new()),
            IdentityBackend::Custom(custom) => Arc::clone(custom),
            IdentityBackend::Sql => {
                sql_wire::build_sql_store(&ctx, &config, self.enable_tenancy, is_readonly_cmd)
                    .await?
            }
        };
        let mut service = IdentityService::new(store, config.clone(), keyring)
            .map_err(|err| PluginError::config(err.to_string()))?;
        if let Some(ref hooks) = self.hooks {
            service = service.with_hooks(Arc::clone(hooks));
        }
        if let Some(ref gen) = self.public_id_gen {
            service = service.with_public_id_generator(Arc::clone(gen));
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
        #[cfg(feature = "settings")]
        sync_runtime_overrides_from_settings(&ctx.app_state(), &handle).await;

        let (cleanup_handle, realm) = (handle.clone(), config.default_realm.clone());
        let retention_days = config.policy.sessions.revoked_retention_days;
        #[cfg(feature = "settings")]
        let cleanup_state = ctx.app_state();
        ctx.spawn_batch_worker(
            "identity-cleanup",
            BatchLoopOptions::fixed_delay(self.cleanup_interval),
            move |_| {
                let (handle, realm) = (cleanup_handle.clone(), realm.clone());
                #[cfg(feature = "settings")]
                let state = cleanup_state.clone();
                async move {
                    let now = UtcTimestamp::now();
                    let revoked_before =
                        now.checked_sub(Duration::from_secs(retention_days.saturating_mul(86_400)));
                    let _ = handle
                        .purge_expired_guests(&realm, DEFAULT_CLEANUP_BATCH_SIZE)
                        .await;
                    let _ = handle
                        .store()
                        .purge_expired_sessions(now, revoked_before, DEFAULT_CLEANUP_BATCH_SIZE)
                        .await;
                    #[cfg(feature = "settings")]
                    sync_runtime_overrides_from_settings(&state, &handle).await;
                }
            },
        )
    }
}
