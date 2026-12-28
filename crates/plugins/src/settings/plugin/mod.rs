mod refresh;
mod tables_override;

use crate::seaorm::SeaOrmPlugin;
use crate::seaorm::audit::history::{AuditLogStore, AuditTables, probe_table};
use crate::seaorm::sea_orm::DatabaseConnection;
use crate::seaorm::sea_orm_migration::MigrationTrait;
use crate::settings::SettingsConfig;
use crate::settings::events::{SettingsChangeEvent, SettingsEventBus};
use crate::settings::flags::handle::{DeclaredFeature, check_name};
use crate::settings::flags::store::{FeatureFlagStore, SqlFeatureFlagStore};
use crate::settings::flags::{FeatureMeta, FeatureRollout, FeatureSnapshot, Features};
use crate::settings::groups::handle::Groups;
use crate::settings::groups::store::{SettingsStore, SqlSettingsStore};
use crate::settings::tables::{SettingsSchemaMigration, SettingsTables};
use crate::settings::trace::SettingsTraceContributor;
use kxed_core::command::CommandProcess;
use kxed_core::plugin::{
    Plugin, PluginBuild, PluginCapability, PluginDeclaration, PluginError, PluginResult, PluginRun,
    ProcessLocalProbe,
};
use refresh::{missing_flags_table, missing_groups_table, refresh};
use std::collections::HashMap;
use std::sync::Arc;
#[cfg(feature = "seaorm-migration")]
use std::sync::Mutex;
use tables_override::SettingsTableOverride;
use tokio::sync::broadcast;

/// 依赖运行期配置组与特性开关能力的 plugin 用 `require_capability::<SettingsCapability>()` 排在本 plugin 之后。
pub struct SettingsCapability;

impl PluginCapability for SettingsCapability {
    const HINT: Option<kxed_core::plugin::CapabilityHint> = Some(
        kxed_core::plugin::CapabilityHint::new("SettingsPlugin::new()", "settings"),
    );
}

/// 在 SeaORM 连接（或自定义 [`SettingsStore`] / [`FeatureFlagStore`]）之上统一提供运行期配置组与特性开关。
/// 配置组经 `#[derive(SettingsGroup)]` 声明，特性开关经 [`SettingsPlugin::with_feature`] 声明；
/// 默认 SQL 表由应用的 Migrator 建立（[`SettingsPlugin::migrations`] / [`SettingsPlugin::migrations_with`]），服务进程按单一 `settings.refresh_interval` 统一后台重读。
#[derive(Default)]
pub struct SettingsPlugin {
    features: Vec<(String, FeatureRollout, FeatureMeta)>,
    audit_log: bool,
    tables: SettingsTableOverride,
    #[cfg(feature = "seaorm-migration")]
    resolved_tables: Arc<Mutex<Option<SettingsTables>>>,
    #[cfg(feature = "seaorm-migration")]
    resolved_audit_tables: Arc<Mutex<Option<AuditTables>>>,
    settings_store: Option<Arc<dyn SettingsStore>>,
    feature_store: Option<Arc<dyn FeatureFlagStore>>,
    global_snapshot: FeatureSnapshot,
    event_bus: SettingsEventBus,
}

impl SettingsPlugin {
    pub fn new() -> Self {
        Self::default()
    }

    /// 返回可在插件装配阶段传给同步钩子的全局开关快照句柄；启动、写操作与定时刷新时自动更新同一份底层快照。
    pub fn snapshot(&self) -> FeatureSnapshot {
        self.global_snapshot.clone()
    }

    /// 返回共享的进程内设置与特性开关变更广播总线句柄。
    pub fn event_bus(&self) -> SettingsEventBus {
        self.event_bus.clone()
    }

    /// 在插件装配阶段预先订阅设置与特性开关的进程内脱敏变更事件流。
    pub fn subscribe(&self) -> broadcast::Receiver<SettingsChangeEvent> {
        self.event_bus.subscribe()
    }

    /// 每次保存设置组或写入开关覆盖在同一事务里写一条审计记录；
    /// 表由应用 Migrator 里的 `audit::history_migrations()` 建，服务进程启动时读不到这张表就启动失败。
    #[must_use]
    pub fn with_audit_log(mut self) -> Self {
        self.audit_log = true;
        self
    }

    /// 指定审计日志写入与探测使用的自定义 [`AuditTables`]（优先级高于 [`Self::with_audit_table_prefix`] 与全局默认值）。
    #[must_use]
    pub fn with_audit_tables(mut self, tables: AuditTables) -> Self {
        self.tables.set_audit_tables(tables);
        self
    }

    /// 按统一表前缀指定审计日志表名（如 `"app"` 或 `"app_"` -> `app_audit_log`）；非法前缀将在预检与启动阶段拒绝。
    #[must_use]
    pub fn with_audit_table_prefix(mut self, prefix: impl AsRef<str>) -> Self {
        self.tables.set_audit_prefix(prefix.as_ref());
        self
    }

    value_builders! {
        /// 注入自定义 [`SettingsStore`] 实现，替代默认 [`SqlSettingsStore`]。
        #[must_use]
        with_settings_store(store: Arc<dyn SettingsStore>) => settings_store = Some(store);
        /// 注入自定义 [`FeatureFlagStore`] 实现，替代默认 [`SqlFeatureFlagStore`]。
        #[must_use]
        with_feature_store(store: Arc<dyn FeatureFlagStore>) => feature_store = Some(store);
    }

    /// 指定自定义 [`SettingsTables`] 表名配置（优先级高于 [`Self::with_table_prefix`] 与全局默认值）。
    #[must_use]
    pub fn with_tables(mut self, tables: SettingsTables) -> Self {
        self.tables.set_tables(tables);
        self
    }

    /// 按统一前缀配置 3 张设置/特性开关表名（如 `"app"` 或 `"app_"` -> `app_settings`、`app_features`、`app_features_write_lock`）；非法前缀将在预检与启动阶段拒绝。
    #[must_use]
    pub fn with_table_prefix(mut self, prefix: impl AsRef<str>) -> Self {
        self.tables.set_prefix(prefix.as_ref());
        self
    }

    /// 当前显式配置的表名（未覆写时返回组件默认表名）。
    pub fn tables(&self) -> SettingsTables {
        self.tables.preview_tables()
    }

    /// 声明一个特性开关与它没有覆盖时的放量。名字只用 `[a-z0-9_.-]`，1 到 `MAX_FEATURE_NAME_BYTES` 字节，不能重复；不合规的声明由预检与启动以同一条配置错误拒绝。
    #[must_use]
    pub fn with_feature(self, name: impl Into<String>, rollout: FeatureRollout) -> Self {
        self.with_feature_meta(name, rollout, FeatureMeta::default())
    }

    /// 声明一个特性开关、缺省放量以及管理页展示用的业务名称与用途说明。
    #[must_use]
    pub fn with_feature_meta(
        mut self,
        name: impl Into<String>,
        rollout: FeatureRollout,
        meta: FeatureMeta,
    ) -> Self {
        let name = name.into();
        self.global_snapshot
            .seed(&name, rollout.admits(&name, None));
        self.features.push((name, rollout, meta));
        self
    }

    /// 默认表名（`kxed_settings`、`kxed_features`、`kxed_features_write_lock`）的建表迁移与存量注释补齐迁移。
    /// 应用把它们并进自己的 `Migrator::migrations()`，与业务表在同一把迁移锁下执行；建表迁移的 `down` 删除对应表。
    pub fn migrations() -> Vec<Box<dyn MigrationTrait>> {
        Self::migrations_with(SettingsTables::default())
    }

    /// 自定义 [`SettingsTables`] 的建表迁移与存量注释补齐迁移。
    pub fn migrations_with(tables: SettingsTables) -> Vec<Box<dyn MigrationTrait>> {
        vec![
            Box::new(SettingsSchemaMigration::new(tables.clone())),
            crate::settings::comments::comments_migration(tables),
        ]
    }

    fn uses_sql_store(&self) -> bool {
        self.settings_store.is_none() || self.feature_store.is_none()
    }
}

impl Plugin for SettingsPlugin {
    fn declare(&self, dependencies: &mut PluginDeclaration) {
        dependencies.provide_capability::<SettingsCapability>();
        if self.uses_sql_store() {
            dependencies.require::<SeaOrmPlugin>();
        }
        #[cfg(any(feature = "domain-events", feature = "i18n-db"))]
        dependencies.after::<kxed_runtime::event::EventPlugin>();
        #[cfg(feature = "seaorm-migration")]
        self.tables.publish_migrations(
            self.uses_sql_store(),
            self.audit_log,
            Arc::clone(&self.resolved_tables),
            Arc::clone(&self.resolved_audit_tables),
            dependencies,
        );
    }

    fn build(&mut self, ctx: &mut PluginBuild) -> PluginResult {
        #[cfg(feature = "seaorm-migration")]
        {
            let probe = ctx.process_local_probe()?;
            self.tables.resolve_for_build(
                self.uses_sql_store(),
                self.audit_log,
                &probe,
                &ctx.app_state(),
                &self.resolved_tables,
                &self.resolved_audit_tables,
            )?;
        }
        ctx.register_trace_contributor(Arc::new(SettingsTraceContributor))
    }

    /// 预检对没有任何取值的 section 不做校验，这里读一次才与 start 同结论；两个类型共用一个组名同样是配置错误。
    fn check_type_config(probe: &ProcessLocalProbe) -> PluginResult {
        probe.config::<SettingsConfig>()?;
        match crate::settings::groups::registry::shared_name() {
            Some(message) => Err(PluginError::config(message)),
            None => Ok(()),
        }
    }

    fn check_config(&self, probe: &ProcessLocalProbe) -> PluginResult {
        Self::check_type_config(probe)?;
        if self.uses_sql_store() {
            self.tables.resolve_tables(probe)?;
        }
        if self.audit_log {
            self.tables.resolve_audit_tables(probe, None)?;
        }
        let mut seen = std::collections::HashSet::new();
        for (name, rollout, _) in &self.features {
            check_name(name).map_err(PluginError::config)?;
            if !seen.insert(name.as_str()) {
                return Err(PluginError::config(format!(
                    "settings: feature `{name}` is declared twice"
                )));
            }
            if rollout.percent_value().is_some_and(|percent| percent > 100) {
                return Err(PluginError::config(format!(
                    "settings: feature `{name}` rolls out to more than 100 percent"
                )));
            }
        }
        Ok(())
    }

    async fn start(&mut self, ctx: PluginRun) -> PluginResult {
        let config = ctx.config::<SettingsConfig>()?;
        let probe = ctx.process_local_probe()?;
        let tables = if self.uses_sql_store() {
            self.tables.resolve_tables(&probe)?
        } else {
            SettingsTables::default()
        };
        let audit_tables = self
            .tables
            .resolve_audit_tables(&probe, Some(&ctx.app_state()))?;

        let db = if self.uses_sql_store() {
            Some(ctx.require_state::<DatabaseConnection>()?)
        } else {
            ctx.app_state().get::<DatabaseConnection>()
        };

        let settings_store: Arc<dyn SettingsStore> = match self.settings_store.clone() {
            Some(store) => store,
            None => {
                let db = db.clone().ok_or_else(|| {
                    PluginError::config("SettingsPlugin requires DatabaseConnection")
                })?;
                Arc::new(
                    SqlSettingsStore::new(db, tables.clone())
                        .with_audit_log(self.audit_log)
                        .with_audit_tables(audit_tables.clone()),
                )
            }
        };
        #[cfg(any(feature = "domain-events", feature = "i18n-db"))]
        if let Some(events) = ctx.app_state().get::<kxed_runtime::event::EventService>() {
            self.event_bus.bind_event_service(events);
        }
        ctx.provide(self.event_bus.clone())?;
        let groups = ctx.provide(Groups::with_event_bus(
            settings_store,
            self.event_bus.clone(),
        ))?;
        let declared: HashMap<Arc<str>, DeclaredFeature> = self
            .features
            .iter()
            .map(|(name, rollout, meta)| {
                (
                    Arc::from(name.as_str()),
                    DeclaredFeature {
                        rollout: *rollout,
                        meta: meta.clone(),
                    },
                )
            })
            .collect();
        let feature_store: Arc<dyn FeatureFlagStore> = match self.feature_store.clone() {
            Some(store) => store,
            None => {
                let db = db.clone().ok_or_else(|| {
                    PluginError::config("SettingsPlugin requires DatabaseConnection")
                })?;
                Arc::new(
                    SqlFeatureFlagStore::new(db, tables.clone())
                        .with_audit_log(self.audit_log)
                        .with_audit_tables(audit_tables.clone()),
                )
            }
        };
        let features = ctx.provide(Features::with_event_bus(
            declared,
            feature_store,
            self.global_snapshot.clone(),
            self.event_bus.clone(),
        ))?;
        // 命令进程不自动迁移，`migrate up` 自己就要先启动全部 plugin：缺表与首次读表只在服务进程进行。
        if CommandProcess::is_active(&ctx.app_state()) {
            return Ok(());
        }
        groups.refresh().await.map_err(missing_groups_table)?;
        features.refresh().await.map_err(missing_flags_table)?;
        if self.audit_log {
            if let Some(audit_store) = ctx.app_state().get::<Arc<dyn AuditLogStore>>() {
                audit_store.probe().await.map_err(|_| {
                    PluginError::config(format!(
                        "SettingsPlugin::with_audit_log needs the {} table: put audit::history_migrations() first in the application Migrator",
                        audit_tables.audit_log
                    ))
                })?;
            } else if let Some(db) = db {
                probe_table(&*db, &audit_tables).await.map_err(|_| {
                    PluginError::config(format!(
                        "SettingsPlugin::with_audit_log needs the {} table: put audit::history_migrations() first in the application Migrator",
                        audit_tables.audit_log
                    ))
                })?;
            }
        }
        let reload = move || {
            let groups = groups.clone();
            let features = features.clone();
            async move {
                let groups_res = groups.refresh().await;
                let features_res = features.refresh().await;
                match (groups_res, features_res) {
                    (Ok(()), Ok(())) => Ok(()),
                    (Err(error), _) => Err(error.to_string()),
                    (Ok(()), Err(error)) => Err(error.to_string()),
                }
            }
        };
        let refreshing = refresh(reload, config.refresh_interval, ctx.stop_token());
        ctx.spawn("settings-refresh", refreshing)
    }
}

#[cfg(test)]
mod tests;
