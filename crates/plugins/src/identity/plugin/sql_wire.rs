//! 统一身份插件的 SQL 存储装配与 `PluginMigrations` 条件发布辅助模块。

use crate::identity::compat::UtcTimestamp;
use crate::identity::config::{IdentityBackendKind, IdentityConfig, RuntimePolicyOverrides};
use crate::identity::plugin::IdentityBackend;
use crate::identity::service::IdentityHandle;
#[cfg(feature = "seaorm")]
use crate::identity::store::IdentityTables;
use crate::identity::store::SharedIdentityStore;
#[cfg(feature = "seaorm")]
use crate::identity::store::sql::{IdentitySchemaOptions, SqlIdentityStore};
use kxed_core::ConfigSection;
#[cfg(feature = "settings")]
use kxed_core::command::CommandProcess;
use kxed_core::crypto::{AppConfig, AppKey, AppKeyRing};
#[cfg(feature = "settings")]
use kxed_core::plugin::AppState;
use kxed_core::plugin::{
    BatchLoopOptions, PluginError, PluginResult, PluginRun, ProcessLocalProbe,
};
use std::time::Duration;

const DEFAULT_CLEANUP_BATCH_SIZE: u64 = 500;
#[cfg(feature = "settings")]
const DEFAULT_SETTINGS_SYNC_INTERVAL: Duration = Duration::from_secs(5);

/// 根据 [`IdentityConfig`] 计算需要建表的四核心表 + 可选表集合与 TiDB TTL 配置。
#[cfg(feature = "seaorm")]
pub(crate) fn schema_options_from_config(config: &IdentityConfig) -> IdentitySchemaOptions {
    let mut opts = IdentitySchemaOptions {
        enable_auth_events_table: config.enable_auth_events_table,
        enable_merges_table: config.enable_merges_table,
        enable_tenancy_tables: config.enable_tenancy_tables,
        auth_events_tidb_ttl_days: config.auth_events_tidb_ttl_days,
    };
    if let Some(days) = config.auth_events_tidb_ttl_days {
        opts = opts.with_auth_events_tidb_ttl_days(days);
    }
    opts
}

/// 预检、迁移、启动与运行共用的唯一存储与表名解析结果。
pub(crate) struct ResolvedIdentityStorage {
    pub(crate) backend: IdentityBackend,
    pub(crate) config: IdentityConfig,
    #[cfg(feature = "seaorm")]
    pub(crate) tables: Option<IdentityTables>,
    #[cfg(feature = "seaorm")]
    pub(crate) schema_opts: IdentitySchemaOptions,
}

/// 在预检、构建、迁移与运行前解析唯一后端与表名，拦截显式构造器与配置文件的后端冲突。
pub(crate) fn resolve_storage(
    backend_override: Option<&IdentityBackend>,
    config_override: Option<&IdentityConfig>,
    enable_tenancy_flag: bool,
    probe: &ProcessLocalProbe,
) -> PluginResult<ResolvedIdentityStorage> {
    let mut config = match config_override {
        Some(cfg) => {
            cfg.validate()
                .map_err(|err| PluginError::config(err.to_string()))?;
            cfg.clone()
        }
        None => {
            let cfg = (*probe.config::<IdentityConfig>()?).clone();
            cfg.policy
                .validate()
                .map_err(|err| PluginError::config(err.to_string()))?;
            cfg
        }
    };
    let backend_configured = config_override.is_some() || probe.configured("identity.backend")?;
    let backend = match backend_override {
        None => match config.backend {
            IdentityBackendKind::Memory => IdentityBackend::Memory,
            IdentityBackendKind::Sql => IdentityBackend::Sql,
        },
        Some(IdentityBackend::Memory) => {
            if backend_configured && config.backend == IdentityBackendKind::Sql {
                return Err(PluginError::config(
                    "identity: constructor explicitly selected memory backend, which conflicts with configured identity.backend = \"sql\"",
                ));
            }
            config.backend = IdentityBackendKind::Memory;
            IdentityBackend::Memory
        }
        Some(IdentityBackend::Sql) => {
            if backend_configured && config.backend == IdentityBackendKind::Memory {
                return Err(PluginError::config(
                    "identity: constructor explicitly selected sql backend, which conflicts with configured identity.backend = \"memory\"",
                ));
            }
            config.backend = IdentityBackendKind::Sql;
            IdentityBackend::Sql
        }
        Some(IdentityBackend::Custom(store)) => {
            IdentityBackend::Custom(std::sync::Arc::clone(store))
        }
    };

    #[cfg(feature = "seaorm")]
    let tables = if matches!(backend, IdentityBackend::Sql) {
        let prefix_configured =
            config_override.is_some() || probe.configured("identity.table_prefix")?;
        if !prefix_configured && let Some(default_prefix) = probe.storage_defaults().table_prefix()
        {
            config.table_prefix = default_prefix.to_owned();
        }
        Some(
            IdentityTables::with_prefix(&config.table_prefix)
                .map_err(|err| PluginError::config(err.to_string()))?,
        )
    } else {
        None
    };

    #[cfg(feature = "seaorm")]
    let mut schema_opts = schema_options_from_config(&config);
    #[cfg(feature = "seaorm")]
    if enable_tenancy_flag {
        schema_opts.enable_tenancy_tables = true;
    }

    Ok(ResolvedIdentityStorage {
        backend,
        config,
        #[cfg(feature = "seaorm")]
        tables,
        #[cfg(feature = "seaorm")]
        schema_opts,
    })
}

/// 供 `IdentityPlugin::declare` 发布的惰性迁移句柄，在 `build` 阶段填入解析后的唯一表名与选项。
#[cfg(feature = "seaorm-migration")]
pub(crate) fn publish_migrations(
    resolved: std::sync::Arc<std::sync::Mutex<Option<(IdentityTables, IdentitySchemaOptions)>>>,
    dependencies: &mut kxed_core::plugin::PluginDeclaration,
) {
    dependencies.publish(crate::seaorm::PluginMigrations::new(
        "identity",
        crate::seaorm::PRIORITY_ACCOUNTS,
        move || {
            resolved
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clone()
                .map(|(tables, opts)| {
                    crate::identity::store::sql::identity_migrations(tables, opts)
                })
                .unwrap_or_default()
        },
    ));
}

/// 启动期从 `SeaOrmPlugin` 获取连接池、遵守 `database.auto_migrate` 策略并返回 [`SqlIdentityStore`]。
#[cfg(feature = "seaorm")]
pub(crate) async fn build_sql_store(
    ctx: &PluginRun,
    tables: IdentityTables,
    opts: &IdentitySchemaOptions,
    is_readonly_command: bool,
) -> PluginResult<SharedIdentityStore> {
    let db = ctx
        .app_state()
        .get::<sea_orm::DatabaseConnection>()
        .ok_or_else(|| {
            PluginError::config("identity sql backend requires SeaOrmPlugin DatabaseConnection")
        })?;
    let store = SqlIdentityStore::new((*db).clone(), tables);
    let auto_migrate = ctx
        .config::<crate::seaorm::DatabaseConfig>()
        .map(|cfg| {
            cfg.auto_migrate
                .should_migrate_on_startup(ctx.process_role())
        })
        .unwrap_or(true);
    #[cfg(feature = "seaorm-migration")]
    let managed_by_seaorm = ctx
        .app_state()
        .get::<crate::seaorm::SeaOrmMigrations>()
        .is_some();
    #[cfg(not(feature = "seaorm-migration"))]
    let managed_by_seaorm = false;
    if !is_readonly_command && auto_migrate && !managed_by_seaorm {
        store
            .ensure_schema(opts)
            .await
            .map_err(|err| PluginError::from(err.to_string()))?;
    }
    Ok(std::sync::Arc::new(store))
}

#[cfg(not(feature = "seaorm"))]
pub(crate) async fn build_sql_store(
    _ctx: &PluginRun,
    _is_readonly_command: bool,
) -> PluginResult<SharedIdentityStore> {
    Err(PluginError::config(
        "identity sql backend requires kxed-plugins `seaorm` feature",
    ))
}

/// 将运行期热策略覆盖立即应用到 [`IdentityHandle`]。
pub fn apply_runtime_overrides(handle: &IdentityHandle, overrides: RuntimePolicyOverrides) {
    handle.apply_runtime_overrides(overrides);
}

#[cfg(feature = "settings")]
impl crate::settings::SettingsGroup for RuntimePolicyOverrides {
    const NAME: &'static str = "identity_runtime_overrides";
    const LABEL: &'static str = "Identity Runtime Overrides";
    const FIELDS: &'static [crate::settings::SettingsField] = {
        use crate::settings::{SettingsField as F, SettingsFieldKind as K};
        &[
            F::new("self_registration_enabled", "Self Registration", K::Bool).optional(),
            F::new("invite_only", "Invite Only", K::Bool).optional(),
            F::new("api_key_issuance_paused", "Pause API Key", K::Bool).optional(),
            F::new("require_mfa_all", "Require MFA For All", K::Bool).optional(),
        ]
    };
}

/// 从已挂载的 `SettingsPlugin` 读取 [`RuntimePolicyOverrides`] 并实时热应用到 [`IdentityHandle`]。命令进程里不读：`migrate up` 首次运行时设置表还没建。
#[cfg(feature = "settings")]
pub async fn sync_runtime_overrides_from_settings(state: &AppState, handle: &IdentityHandle) {
    if CommandProcess::is_active(state) {
        return;
    }
    if let Some(groups) = state.get::<crate::settings::groups::handle::Groups>()
        && let Ok((overrides, _)) = groups.read::<RuntimePolicyOverrides>().await
    {
        apply_runtime_overrides(handle, overrides);
    }
}

/// 在全角色下启动只读 `Settings` 热策略覆写同步循环，并在 worker/all 角色下启动写库过期清理。
pub(super) async fn spawn_background_tasks(
    ctx: &PluginRun,
    handle: &IdentityHandle,
    config: &IdentityConfig,
    cleanup_interval: Duration,
    #[cfg(feature = "settings")] settings_sync_interval: Option<Duration>,
) -> PluginResult {
    #[cfg(feature = "settings")]
    {
        sync_runtime_overrides_from_settings(&ctx.app_state(), handle).await;
        if ctx
            .app_state()
            .get::<crate::settings::groups::handle::Groups>()
            .is_some()
        {
            let sync_interval = settings_sync_interval.unwrap_or_else(|| {
                ctx.config::<crate::settings::SettingsConfig>()
                    .map(|cfg| cfg.refresh_interval)
                    .unwrap_or(DEFAULT_SETTINGS_SYNC_INTERVAL)
            });
            let sync_state = ctx.app_state();
            let sync_handle = handle.clone();
            let stop = ctx.stop_token();
            ctx.spawn("identity-settings-sync", async move {
                let mut ticker = tokio::time::interval(sync_interval);
                ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
                // 启动阶段已同步首轮，跳过首次立即触发的节拍。
                ticker.tick().await;
                loop {
                    tokio::select! {
                        biased;
                        _ = stop.cancelled() => return Ok(()),
                        _ = ticker.tick() => {}
                    }
                    tokio::select! {
                        biased;
                        _ = stop.cancelled() => return Ok(()),
                        _ = sync_runtime_overrides_from_settings(&sync_state, &sync_handle) => {}
                    }
                }
            })?;
        }
    }

    let (cleanup_handle, realm) = (handle.clone(), config.default_realm.clone());
    let retention_days = config.policy.sessions.revoked_retention_days;
    ctx.spawn_batch_worker(
        "identity-cleanup",
        BatchLoopOptions::fixed_delay(cleanup_interval),
        move |_| {
            let (handle, realm) = (cleanup_handle.clone(), realm.clone());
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
            }
        },
    )
}

pub(crate) fn resolve_keyring(
    override_ring: Option<&AppKeyRing>,
    ctx: &PluginRun,
) -> PluginResult<AppKeyRing> {
    override_ring
        .cloned()
        .or_else(|| ctx.app_state().get::<AppKeyRing>().map(|r| (*r).clone()))
        .or_else(|| {
            ctx.app_state()
                .get::<AppKey>()
                .map(|k| AppKeyRing::new((*k).clone(), None))
        })
        .or_else(|| ctx.config::<AppConfig>().ok().and_then(|c| c.keyring()))
        .ok_or_else(|| {
            PluginError::config("IdentityPlugin requires app.key (AppKeyRing) to be configured")
        })
}

pub(crate) fn process_local_reason(
    backend: &super::IdentityBackend,
    probe: &kxed_core::plugin::ProcessLocalProbe,
) -> PluginResult<Option<&'static str>> {
    match backend {
        super::IdentityBackend::Memory => Ok(Some(
            "identity uses MemoryIdentityStore which is process-local",
        )),
        super::IdentityBackend::Custom(s) if s.is_process_local() => Ok(Some(
            "identity uses a process-local store (in-memory store or in-memory SQLite) injected via IdentityPlugin::with_store(...)",
        )),
        super::IdentityBackend::Sql => {
            #[cfg(feature = "seaorm")]
            if probe.is_registered::<crate::seaorm::SeaOrmPlugin>()
                && crate::seaorm::database_is_process_local(probe)?
            {
                return Ok(Some(
                    "identity sql backend uses SeaOrmPlugin backed by an in-memory SQLite database, which is process-local",
                ));
            }
            let _ = probe;
            Ok(None)
        }
        _ => Ok(None),
    }
}
