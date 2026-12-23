//! 统一身份插件的 SQL 存储装配与 `PluginMigrations` 条件发布辅助模块。

use crate::identity::compat::UtcTimestamp;
use crate::identity::config::{IdentityConfig, RuntimePolicyOverrides};
use crate::identity::service::IdentityHandle;
#[cfg(feature = "seaorm")]
use crate::identity::store::sql::{IdentitySchemaOptions, SqlIdentityStore};
#[cfg(feature = "seaorm")]
use crate::identity::store::IdentityTables;
use crate::identity::store::SharedIdentityStore;
#[cfg(feature = "settings")]
use kxed_core::command::CommandProcess;
use kxed_core::crypto::{AppConfig, AppKey, AppKeyRing};
#[cfg(feature = "settings")]
use kxed_core::plugin::AppState;
use kxed_core::plugin::{BatchLoopOptions, PluginError, PluginResult, PluginRun};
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

/// 供 `Plugin::declare` 阶段条件发布 [`crate::seaorm::PluginMigrations`] 的表名与选项快照。
#[cfg(feature = "seaorm-migration")]
pub(crate) fn migration_plan(
    config_override: Option<&IdentityConfig>,
    enable_tenancy_flag: bool,
) -> (IdentityTables, IdentitySchemaOptions) {
    let cfg = config_override.cloned().unwrap_or_default();
    let tables = IdentityTables::with_prefix(&cfg.table_prefix)
        .unwrap_or_else(|_| IdentityTables::default());
    let mut opts = schema_options_from_config(&cfg);
    if enable_tenancy_flag {
        opts.enable_tenancy_tables = true;
    }
    (tables, opts)
}

/// 启动期从 `SeaOrmPlugin` 获取连接池、按非只读进程幂等建表/补注释并返回 [`SqlIdentityStore`]。
#[cfg(feature = "seaorm")]
pub(crate) async fn build_sql_store(
    ctx: &PluginRun,
    config: &IdentityConfig,
    enable_tenancy_flag: bool,
    is_readonly_command: bool,
) -> PluginResult<SharedIdentityStore> {
    let db = ctx
        .app_state()
        .get::<sea_orm::DatabaseConnection>()
        .ok_or_else(|| {
            PluginError::config("identity sql backend requires SeaOrmPlugin DatabaseConnection")
        })?;
    let tables = IdentityTables::with_prefix(&config.table_prefix)
        .map_err(|err| PluginError::config(err.to_string()))?;
    let store = SqlIdentityStore::new((*db).clone(), tables);
    if !is_readonly_command {
        let mut opts = schema_options_from_config(config);
        if enable_tenancy_flag {
            opts.enable_tenancy_tables = true;
        }
        store
            .ensure_schema(&opts)
            .await
            .map_err(|err| PluginError::from(err.to_string()))?;
    }
    Ok(std::sync::Arc::new(store))
}

#[cfg(not(feature = "seaorm"))]
pub(crate) async fn build_sql_store(
    _ctx: &PluginRun,
    _config: &IdentityConfig,
    _enable_tenancy_flag: bool,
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
    if let Some(groups) = state.get::<crate::settings::groups::handle::Groups>() {
        if let Ok((overrides, _)) = groups.read::<RuntimePolicyOverrides>().await {
            apply_runtime_overrides(handle, overrides);
        }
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
