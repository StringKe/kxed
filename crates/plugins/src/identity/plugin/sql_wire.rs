//! 统一身份插件的 SQL 存储装配与 `PluginMigrations` 条件发布辅助模块。

use crate::identity::config::{IdentityConfig, RuntimePolicyOverrides};
use crate::identity::service::IdentityHandle;
#[cfg(feature = "seaorm")]
use crate::identity::store::sql::{IdentitySchemaOptions, SqlIdentityStore};
#[cfg(feature = "seaorm")]
use crate::identity::store::IdentityTables;
use crate::identity::store::SharedIdentityStore;
use kxed_core::crypto::{AppConfig, AppKey, AppKeyRing};
#[cfg(feature = "settings")]
use kxed_core::plugin::AppState;
use kxed_core::plugin::{PluginError, PluginResult, PluginRun};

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

/// 从已挂载的 `SettingsPlugin` 读取 [`RuntimePolicyOverrides`] 并实时热应用到 [`IdentityHandle`]。
#[cfg(feature = "settings")]
pub async fn sync_runtime_overrides_from_settings(state: &AppState, handle: &IdentityHandle) {
    if let Some(groups) = state.get::<crate::settings::groups::handle::Groups>() {
        if let Ok((overrides, _)) = groups.read::<RuntimePolicyOverrides>().await {
            apply_runtime_overrides(handle, overrides);
        }
    }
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
