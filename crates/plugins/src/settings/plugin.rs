use crate::seaorm::audit::history::{
    probe_table, AuditLogStore, AuditTables, AuditTablesError,
};
use crate::seaorm::sea_orm::DatabaseConnection;
use crate::seaorm::sea_orm_migration::MigrationTrait;
use crate::seaorm::SeaOrmPlugin;
use crate::settings::flags::handle::{check_name, DeclaredFeature};
use crate::settings::flags::store::{FeatureFlagStore, SqlFeatureFlagStore};
use crate::settings::flags::{
    FeatureMeta, FeatureRollout, FeatureSnapshot, Features, FeaturesError,
};
use crate::settings::groups::handle::Groups;
use crate::settings::groups::store::{SettingsStore, SqlSettingsStore};
use crate::settings::groups::SettingsError;
use crate::settings::tables::{SettingsSchemaMigration, SettingsTables, SettingsTablesError};
use crate::settings::SettingsConfig;
use kxed_core::command::CommandProcess;
use kxed_core::plugin::{
    Plugin, PluginDeclaration, PluginError, PluginResult, PluginRun, PluginStopToken,
    ProcessLocalProbe,
};
use std::collections::HashMap;
use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

/// 在 SeaORM 连接（或自定义 [`SettingsStore`] / [`FeatureFlagStore`]）之上统一提供运行期配置组与特性开关。
/// 配置组经 `#[derive(SettingsGroup)]` 声明，特性开关经 [`SettingsPlugin::with_feature`] 声明；
/// 默认 SQL 表由应用的 Migrator 建立（[`SettingsPlugin::migrations`] / [`SettingsPlugin::migrations_with`]），服务进程按单一 `settings.refresh_interval` 统一后台重读。
#[derive(Default)]
pub struct SettingsPlugin {
    features: Vec<(String, FeatureRollout, FeatureMeta)>,
    audit_log: bool,
    audit_tables: Option<AuditTables>,
    tables: SettingsTables,
    settings_store: Option<Arc<dyn SettingsStore>>,
    feature_store: Option<Arc<dyn FeatureFlagStore>>,
    global_snapshot: FeatureSnapshot,
}

impl SettingsPlugin {
    pub fn new() -> Self {
        Self::default()
    }

    /// 返回可在插件装配阶段传给同步钩子的全局开关快照句柄；启动、写操作与定时刷新时自动更新同一份底层快照。
    pub fn snapshot(&self) -> FeatureSnapshot {
        self.global_snapshot.clone()
    }

    /// 每次保存设置组或写入开关覆盖在同一事务里写一条审计记录；
    /// 表由应用 Migrator 里的 `audit::history_migrations()` 建，服务进程启动时读不到这张表就启动失败。
    #[must_use]
    pub fn with_audit_log(mut self) -> Self {
        self.audit_log = true;
        self
    }

    /// 指定审计日志写入与探测使用的自定义 [`AuditTables`]。
    #[must_use]
    pub fn with_audit_tables(mut self, tables: AuditTables) -> Self {
        self.audit_tables = Some(tables);
        self
    }

    /// 按统一表前缀指定审计日志表名（如 `"app"` -> `app_audit_log`）。
    pub fn with_audit_table_prefix(self, prefix: &str) -> Result<Self, AuditTablesError> {
        Ok(self.with_audit_tables(AuditTables::with_prefix(prefix)?))
    }

    /// 注入自定义 [`SettingsStore`] 实现，替代默认 [`SqlSettingsStore`]。
    #[must_use]
    pub fn with_settings_store(mut self, store: Arc<dyn SettingsStore>) -> Self {
        self.settings_store = Some(store);
        self
    }

    /// 注入自定义 [`FeatureFlagStore`] 实现，替代默认 [`SqlFeatureFlagStore`]。
    #[must_use]
    pub fn with_feature_store(mut self, store: Arc<dyn FeatureFlagStore>) -> Self {
        self.feature_store = Some(store);
        self
    }

    /// 指定自定义 [`SettingsTables`] 表名配置（默认 `kxed_settings`、`kxed_features`、`kxed_features_write_lock`）。
    #[must_use]
    pub fn with_tables(mut self, tables: SettingsTables) -> Self {
        self.tables = tables;
        self
    }

    /// 按统一前缀配置 3 张设置/特性开关表名（如 `"app"` -> `app_settings`、`app_features`、`app_features_write_lock`）。
    pub fn with_table_prefix(self, prefix: &str) -> Result<Self, SettingsTablesError> {
        Ok(self.with_tables(SettingsTables::with_prefix(prefix)?))
    }

    /// 当前配置的表名。
    pub fn tables(&self) -> &SettingsTables {
        &self.tables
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

    /// 默认表名（`kxed_settings`、`kxed_features`、`kxed_features_write_lock`）的单条干净建表迁移。
    /// 应用把它并进自己的 `Migrator::migrations()`，与业务表在同一把迁移锁下执行；`down` 删除对应表。
    pub fn migrations() -> Vec<Box<dyn MigrationTrait>> {
        Self::migrations_with(SettingsTables::default())
    }

    /// 自定义 [`SettingsTables`] 的单条干净建表迁移。
    pub fn migrations_with(tables: SettingsTables) -> Vec<Box<dyn MigrationTrait>> {
        vec![Box::new(SettingsSchemaMigration::new(tables))]
    }

    fn uses_sql_store(&self) -> bool {
        self.settings_store.is_none() || self.feature_store.is_none()
    }
}

impl Plugin for SettingsPlugin {
    fn declare(&self, dependencies: &mut PluginDeclaration) {
        if self.uses_sql_store() {
            dependencies.require::<SeaOrmPlugin>();
        }
        #[cfg(feature = "seaorm-migration")]
        {
            if self.uses_sql_store() {
                let tables = self.tables.clone();
                dependencies.publish(crate::seaorm::PluginMigrations::new(
                    "settings",
                    crate::seaorm::PRIORITY_PLUGIN,
                    move || Self::migrations_with(tables.clone()),
                ));
            }
            if self.audit_log {
                if let Some(audit_tables) = self.audit_tables.clone() {
                    dependencies.publish(crate::seaorm::PluginMigrations::new(
                        "settings",
                        crate::seaorm::PRIORITY_AUDIT,
                        move || {
                            crate::seaorm::audit::history::history_migrations_with(
                                audit_tables.clone(),
                            )
                        },
                    ));
                } else {
                    dependencies.publish(crate::seaorm::PluginMigrations::audit("settings"));
                }
            }
        }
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
        self.tables.validate().map_err(PluginError::config)?;
        if let Some(audit_tables) = &self.audit_tables {
            audit_tables.validate().map_err(PluginError::config)?;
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
        self.tables.validate().map_err(PluginError::config)?;
        let audit_tables = self
            .audit_tables
            .clone()
            .or_else(|| {
                ctx.app_state()
                    .get::<AuditTables>()
                    .map(|tables| (*tables).clone())
            })
            .unwrap_or_default();
        audit_tables.validate().map_err(PluginError::config)?;

        let db = if self.uses_sql_store() {
            Some(ctx.require_state::<DatabaseConnection>()?)
        } else {
            ctx.app_state().get::<DatabaseConnection>()
        };

        let settings_store: Arc<dyn SettingsStore> = match self.settings_store.clone() {
            Some(store) => store,
            None => {
                let db = db
                    .clone()
                    .ok_or_else(|| PluginError::config("SettingsPlugin requires DatabaseConnection"))?;
                Arc::new(
                    SqlSettingsStore::new(db, self.tables.clone())
                        .with_audit_log(self.audit_log)
                        .with_audit_tables(audit_tables.clone()),
                )
            }
        };
        let groups = ctx.provide(Groups::new(settings_store))?;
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
                let db = db
                    .clone()
                    .ok_or_else(|| PluginError::config("SettingsPlugin requires DatabaseConnection"))?;
                Arc::new(
                    SqlFeatureFlagStore::new(db, self.tables.clone())
                        .with_audit_log(self.audit_log)
                        .with_audit_tables(audit_tables.clone()),
                )
            }
        };
        let features = ctx.provide(Features::new(
            declared,
            feature_store,
            self.global_snapshot.clone(),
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

/// 读不到表时保留上一份快照，故障与恢复各写一条日志，不随间隔逐次刷屏。
/// 进行中的重读也随 stop 放弃：黑洞里的连接让查询一直挂着，等它会耗尽停机预算，关池也等不到连接归还。
async fn refresh<F, Fut>(reload: F, interval: Duration, stop: PluginStopToken) -> PluginResult
where
    F: Fn() -> Fut,
    Fut: Future<Output = Result<(), String>>,
{
    crate::seaorm::sql::run_reload_loop(
        reload,
        interval,
        stop,
        || tracing::info!("settings and feature overrides are readable again"),
        |error| {
            tracing::warn!(%error, "settings or feature overrides could not be reloaded; keeping the last snapshot");
        },
    )
    .await
}

fn missing_groups_table(error: SettingsError) -> PluginError {
    match error {
        SettingsError::Unavailable => PluginError::message(error.to_string()),
        _ => PluginError::message(
            "the settings table is missing or outdated: put SettingsPlugin::migrations() into the Migrator registered with SeaOrmPlugin::new().migrate::<Migrator>(lock), or run `migrate up`",
        ),
    }
}

fn missing_flags_table(error: FeaturesError) -> PluginError {
    match error {
        FeaturesError::Unavailable | FeaturesError::OverridesExhausted => {
            PluginError::message(error.to_string())
        }
        _ => PluginError::message(
            "the feature override table is missing or outdated: put SettingsPlugin::migrations() into the Migrator registered with SeaOrmPlugin::new().migrate::<Migrator>(lock), or run `migrate up`",
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::{refresh, SettingsPlugin};
    use crate::settings::flags::handle::DeclaredFeature;
    use crate::settings::flags::store::{
        FeatureFlagStore, FeatureOverrideRow, FeatureStoreFuture, SqlFeatureFlagStore,
    };
    use crate::settings::flags::{FeatureMeta, FeatureRollout, FeatureSnapshot, Features};
    use crate::settings::groups::handle::Groups;
    use crate::settings::groups::store::{
        SettingsRow, SettingsStore, SettingsStoreFuture, SqlSettingsStore,
    };
    use crate::settings::groups::{SettingsError, SettingsGroup};
    use crate::settings::tables::SettingsTables;
    use kxed_core::plugin::PluginStopSignal;
    use kxed_core::testing::{pin_callsite_interest, EVENT_LIMIT};
    use serde::{Deserialize, Serialize};
    use std::collections::HashMap;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};
    use std::time::Duration;
    use tokio::sync::Notify;
    use tracing::field::{Field, Visit};
    use tracing::span::{Attributes, Id, Record};
    use tracing::{Event, Metadata, Subscriber};

    #[derive(Default)]
    struct Messages(Mutex<Vec<String>>);

    impl Messages {
        fn drain(&self) -> Vec<String> {
            std::mem::take(&mut self.0.lock().unwrap())
        }
    }

    struct Collect(Vec<String>);

    impl Visit for Collect {
        fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
            if field.name() == "message" {
                self.0
                    .push(format!("{value:?}").trim_matches('"').to_owned());
            }
        }
    }

    struct Recording(Arc<Messages>);

    impl Subscriber for Recording {
        fn enabled(&self, _: &Metadata<'_>) -> bool {
            true
        }

        fn new_span(&self, _: &Attributes<'_>) -> Id {
            Id::from_u64(1)
        }

        fn record(&self, _: &Id, _: &Record<'_>) {}

        fn record_follows_from(&self, _: &Id, _: &Id) {}

        fn event(&self, event: &Event<'_>) {
            let mut collect = Collect(Vec::new());
            event.record(&mut collect);
            self.0 .0.lock().unwrap().extend(collect.0);
        }

        fn enter(&self, _: &Id) {}

        fn exit(&self, _: &Id) {}
    }

    /// 黑洞里的连接让重读一直不返回；stop 之后循环立即结束，不等这次重读。
    #[tokio::test]
    async fn a_reload_that_never_returns_ends_with_the_stop() {
        let entered = Arc::new(Notify::new());
        let reloading = entered.clone();
        let reload = move || {
            reloading.notify_one();
            std::future::pending()
        };
        let (signal, stop) = PluginStopSignal::new();
        let looping = tokio::spawn(refresh(reload, Duration::from_millis(1), stop));
        tokio::time::timeout(EVENT_LIMIT, entered.notified())
            .await
            .expect("the loop starts a reload");
        signal.cancel();
        let ended = tokio::time::timeout(EVENT_LIMIT, looping).await;
        assert!(matches!(ended, Ok(Ok(Ok(())))), "{ended:?}");
    }

    /// 重读失败只在首次失败与恢复时各写一条日志，中间连续失败保持静默。
    #[tokio::test]
    async fn a_run_of_failures_logs_once_and_a_recovery_clears_it() {
        pin_callsite_interest();
        let attempts = Arc::new(AtomicUsize::new(0));
        let seen = attempts.clone();
        let reload = move || {
            let outcome = seen.fetch_add(1, Ordering::SeqCst);
            async move {
                if outcome < 3 {
                    Err("unavailable".to_owned())
                } else {
                    Ok(())
                }
            }
        };
        let (signal, stop) = PluginStopSignal::new();
        let messages = Arc::new(Messages::default());
        let observed = messages.clone();
        let guard = tracing::subscriber::set_default(Recording(observed));
        let looping = tokio::spawn(refresh(reload, Duration::from_millis(1), stop));
        let settled = tokio::time::timeout(EVENT_LIMIT, async {
            while attempts.load(Ordering::SeqCst) < 4 {
                tokio::time::sleep(Duration::from_millis(1)).await;
            }
        })
        .await;
        assert!(settled.is_ok(), "the loop keeps reloading after a recovery");
        signal.cancel();
        assert!(matches!(
            tokio::time::timeout(EVENT_LIMIT, looping).await,
            Ok(Ok(Ok(())))
        ));
        drop(guard);
        let seen = messages.drain();
        assert_eq!(seen.len(), 2, "{seen:?}");
        assert!(seen[0].contains("could not be reloaded"), "{seen:?}");
        assert!(seen[1].contains("readable again"), "{seen:?}");
    }

    #[test]
    fn migrations_is_consolidated_into_a_single_clean_migration() {
        let default_migs = SettingsPlugin::migrations();
        assert_eq!(default_migs.len(), 1);
        assert_eq!(default_migs[0].name(), "m20261023_000001_kxed_settings");

        let custom = SettingsTables::with_prefix("acme").unwrap();
        let custom_migs = SettingsPlugin::migrations_with(custom);
        assert_eq!(custom_migs.len(), 1);
        assert_eq!(custom_migs[0].name(), "m20261023_000001_acme_settings");
    }

    #[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
    struct CustomGroup {
        retries: u32,
    }

    impl SettingsGroup for CustomGroup {
        const NAME: &'static str = "custom_group";
        const LABEL: &'static str = "Custom";
        const FIELDS: &'static [crate::settings::SettingsField] = &[];
    }

    #[derive(Default)]
    struct MemorySettingsStore {
        rows: Mutex<HashMap<String, (String, i64)>>,
    }

    impl SettingsStore for MemorySettingsStore {
        fn load(&self) -> SettingsStoreFuture<'_, Result<Vec<SettingsRow>, SettingsError>> {
            let rows = self
                .rows
                .lock()
                .unwrap()
                .iter()
                .map(|(name, (payload, version))| SettingsRow {
                    name: name.clone(),
                    payload: payload.clone(),
                    version: *version,
                })
                .collect();
            Box::pin(async move { Ok(rows) })
        }

        fn save(
            &self,
            name: &str,
            payload: String,
            expected: i64,
            _changed: Vec<String>,
        ) -> SettingsStoreFuture<'_, Result<i64, SettingsError>> {
            let mut guard = self.rows.lock().unwrap();
            let current = guard.get(name).map(|(_, v)| *v).unwrap_or(0);
            if current != expected {
                let conflict = name.to_owned();
                return Box::pin(async move { Err(SettingsError::VersionConflict(conflict)) });
            }
            let next = expected + 1;
            guard.insert(name.to_owned(), (payload, next));
            Box::pin(async move { Ok(next) })
        }
    }

    #[derive(Default)]
    struct MemoryFeatureStore {
        rows: Mutex<HashMap<(String, String), bool>>,
    }

    impl FeatureFlagStore for MemoryFeatureStore {
        fn load(
            &self,
        ) -> FeatureStoreFuture<'_, Result<Vec<FeatureOverrideRow>, crate::settings::FeaturesError>>
        {
            let rows = self
                .rows
                .lock()
                .unwrap()
                .iter()
                .map(|((feature, scope), active)| FeatureOverrideRow {
                    feature: feature.clone(),
                    scope: scope.clone(),
                    active: *active,
                })
                .collect();
            Box::pin(async move { Ok(rows) })
        }

        fn write(
            &self,
            feature: &str,
            scope: &str,
            active: bool,
        ) -> FeatureStoreFuture<'_, Result<(), crate::settings::FeaturesError>> {
            self.rows
                .lock()
                .unwrap()
                .insert((feature.to_owned(), scope.to_owned()), active);
            Box::pin(async { Ok(()) })
        }

        fn remove(
            &self,
            feature: &str,
            scope: &str,
        ) -> FeatureStoreFuture<'_, Result<bool, crate::settings::FeaturesError>> {
            let removed = self
                .rows
                .lock()
                .unwrap()
                .remove(&(feature.to_owned(), scope.to_owned()))
                .is_some();
            Box::pin(async move { Ok(removed) })
        }
    }

    #[tokio::test]
    async fn custom_settings_and_feature_stores_work_end_to_end() {
        let settings_store = Arc::new(MemorySettingsStore::default());
        let feature_store = Arc::new(MemoryFeatureStore::default());

        let plugin = SettingsPlugin::new()
            .with_settings_store(settings_store.clone())
            .with_feature_store(feature_store.clone())
            .with_feature("beta", FeatureRollout::none());
        assert!(!plugin.uses_sql_store());

        let groups = Groups::new(settings_store);
        let (initial, v0) = groups.read::<CustomGroup>().await.unwrap();
        assert_eq!(initial, CustomGroup { retries: 0 });
        assert_eq!(v0, 0);

        let v1 = groups
            .save::<CustomGroup>(serde_json::json!({"retries": 5}), 0)
            .await
            .unwrap();
        assert_eq!(v1, 1);
        let (loaded, v_loaded) = groups.read::<CustomGroup>().await.unwrap();
        assert_eq!(loaded, CustomGroup { retries: 5 });
        assert_eq!(v_loaded, 1);

        let declared = HashMap::from([(
            Arc::from("beta"),
            DeclaredFeature {
                rollout: FeatureRollout::none(),
                meta: FeatureMeta::default(),
            },
        )]);
        let features = Features::new(declared, feature_store, FeatureSnapshot::default());
        assert!(!features.is_active("beta", "user:1").await.unwrap());
        features.enable("beta", Some("user:1")).await.unwrap();
        assert!(features.is_active("beta", "user:1").await.unwrap());
        assert!(features.reset("beta", Some("user:1")).await.unwrap());
        assert!(!features.is_active("beta", "user:1").await.unwrap());
    }

    #[cfg(feature = "seaorm-sqlite")]
    #[tokio::test]
    async fn sql_stores_and_single_migration_work_with_custom_table_prefix() {
        use crate::seaorm::audit::history::{history_migrations_with, records_with, AuditTables};
        use crate::seaorm::sea_orm::Database;
        use crate::seaorm::sea_orm_migration::SchemaManager;

        let db = Arc::new(Database::connect("sqlite::memory:").await.unwrap());
        let tables = SettingsTables::with_prefix("tenant_a").unwrap();
        let audit_tables = AuditTables::with_prefix("tenant_a").unwrap();
        let plugin = SettingsPlugin::new()
            .with_table_prefix("tenant_a")
            .unwrap()
            .with_audit_table_prefix("tenant_a")
            .unwrap()
            .with_audit_log();
        assert_eq!(plugin.tables(), &tables);

        let manager = SchemaManager::new(&*db);
        for mig in history_migrations_with(audit_tables.clone()) {
            mig.up(&manager).await.unwrap();
        }
        for mig in SettingsPlugin::migrations_with(tables.clone()) {
            mig.up(&manager).await.unwrap();
        }

        let settings_store = Arc::new(
            SqlSettingsStore::new(db.clone(), tables.clone())
                .with_audit_log(true)
                .with_audit_tables(audit_tables.clone()),
        );
        let groups = Groups::new(settings_store);
        let v1 = groups
            .save::<CustomGroup>(serde_json::json!({"retries": 9}), 0)
            .await
            .unwrap();
        assert_eq!(v1, 1);
        let (loaded, v_loaded) = groups.read::<CustomGroup>().await.unwrap();
        assert_eq!(loaded.retries, 9);
        assert_eq!(v_loaded, 1);

        let feature_store = Arc::new(
            SqlFeatureFlagStore::new(db.clone(), tables.clone())
                .with_audit_log(true)
                .with_audit_tables(audit_tables.clone()),
        );
        let declared = HashMap::from([(
            Arc::from("rollout-x"),
            DeclaredFeature {
                rollout: FeatureRollout::none(),
                meta: FeatureMeta::default(),
            },
        )]);
        let features = Features::new(declared, feature_store, FeatureSnapshot::default());
        features.enable("rollout-x", None).await.unwrap();
        assert!(features.is_active("rollout-x", "user:9").await.unwrap());
        assert!(features.reset("rollout-x", None).await.unwrap());

        // 审计记录写入自定义前缀审计表，且 entity 为自定义表名
        let settings_audit = records_with(&*db, &audit_tables, "tenant_a_settings")
            .await
            .unwrap();
        assert_eq!(settings_audit.len(), 1);
        let features_audit = records_with(&*db, &audit_tables, "tenant_a_features")
            .await
            .unwrap();
        assert_eq!(features_audit.len(), 2);

        // down 清理全部 3 张自定义表
        for mig in SettingsPlugin::migrations_with(tables) {
            mig.down(&manager).await.unwrap();
        }
    }
}
