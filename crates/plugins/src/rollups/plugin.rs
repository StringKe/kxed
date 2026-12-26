use crate::rollups::clock::SharedRollupClock;
use crate::rollups::config::{RollupsConfig, RollupsGuardMode};
use crate::rollups::engine::{RegisteredRollup, RollupEngine, wrap_registered};
use crate::rollups::error::RollupError;
use crate::rollups::handle::Rollups;
use crate::rollups::model::RollupSpec;
use crate::rollups::scheduler::{
    PROCESS_LOCAL_SCHEDULER, enforce_cluster_lock_backend, has_shared_cache_in_probe,
    run_scheduler_round, scheduler_poll_interval,
};
use crate::rollups::snapshot::{SnapshotBackend, SnapshotUsageCollector};
use crate::rollups::store::{RollupLedgerStore, RollupStore, RollupTables};
use crate::seaorm::SeaOrmPlugin;
use crate::seaorm::sea_orm::DatabaseConnection;
use kxed_core::command::CommandProcess;
use kxed_core::plugin::{
    BatchLoopOptions, Plugin, PluginBuild, PluginCapability, PluginDeclaration, PluginError,
    PluginResult, PluginRun, ProcessLocalProbe,
};
use kxed_core::{ProcessLocalSurface, ProcessLocalUse};
use parking_lot::Mutex;
use std::sync::Arc;

/// 依赖预聚合能力的插件通过 `require_capability::<RollupsCapability>()` 排在本插件之后。
pub struct RollupsCapability;

impl PluginCapability for RollupsCapability {
    const HINT: Option<kxed_core::plugin::CapabilityHint> = Some(
        kxed_core::plugin::CapabilityHint::new("RollupsPlugin::new()", "rollups"),
    );
}

/// 增量预聚合插件：提供 [`Rollups`] 句柄、账本表启动检查与可选后台刻度/按天重算调度循环。
#[derive(Default)]
pub struct RollupsPlugin {
    specs: Vec<Arc<dyn RegisteredRollup>>,
    clock: Option<SharedRollupClock>,
    usage_collector: Option<Arc<dyn SnapshotUsageCollector>>,
    guard_mode_override: Option<RollupsGuardMode>,
    untracked_columns: Vec<(String, String)>,
    custom_store: Option<Arc<dyn RollupLedgerStore>>,
    table_prefix: Option<String>,
    explicit_tables: Option<Result<RollupTables, RollupError>>,
    resolved_tables: Arc<Mutex<Option<RollupTables>>>,
}

impl RollupsPlugin {
    pub fn new() -> Self {
        Self::default()
    }

    /// 登记一张强类型增量汇总表规范。
    #[must_use]
    pub fn with_rollup<R: RollupSpec>(mut self, spec: R) -> Self {
        self.specs.push(wrap_registered(spec));
        self
    }

    /// 注入自定义物理时钟（常用于集成测试与确定性回放）。
    #[must_use]
    pub fn with_clock(mut self, clock: SharedRollupClock) -> Self {
        self.clock = Some(clock);
        self
    }

    /// 注入自定义快照资源用量采集器（如 TiDB RU 采集）。
    #[must_use]
    pub fn with_usage_collector(mut self, collector: Arc<dyn SnapshotUsageCollector>) -> Self {
        self.usage_collector = Some(collector);
        self
    }

    /// 显式覆写写入护栏模式（高于配置文件默认值）。
    #[must_use]
    pub fn with_guard_mode(mut self, mode: RollupsGuardMode) -> Self {
        self.guard_mode_override = Some(mode);
        self
    }

    /// 登记框架或业务中无需刷游标列的豁免列（如 `users.remember_token`）。
    #[must_use]
    pub fn with_untracked_column(
        mut self,
        table: impl Into<String>,
        column: impl Into<String>,
    ) -> Self {
        self.untracked_columns.push((table.into(), column.into()));
        self
    }

    /// 注入自定义账本存储实现，替代默认 SQL `RollupStore`。
    #[must_use]
    pub fn with_store(mut self, store: Arc<dyn RollupLedgerStore>) -> Self {
        self.custom_store = Some(store);
        self
    }

    /// 为默认 SQL 账本表指定统一前缀（如 `"app"` 或 `"app_"` -> `app_rollup_windows` / `app_rollup_marks`）。
    #[must_use]
    pub fn with_table_prefix(mut self, prefix: impl AsRef<str>) -> Self {
        self.table_prefix = Some(prefix.as_ref().to_owned());
        self
    }

    /// 显式覆写默认 SQL 账本表名配置（优先级高于 [`Self::with_table_prefix`] 与全局默认值）。
    #[must_use]
    pub fn with_tables(mut self, tables: RollupTables) -> Self {
        self.explicit_tables = Some(tables.validate().map(|()| tables));
        self
    }

    fn resolve_tables(
        &self,
        probe: &ProcessLocalProbe,
        config: &RollupsConfig,
    ) -> PluginResult<RollupTables> {
        if let Some(explicit) = &self.explicit_tables {
            return explicit
                .clone()
                .map_err(|error| PluginError::config(error.to_string()));
        }
        if let Some(prefix) = &self.table_prefix {
            return RollupTables::with_prefix(prefix)
                .map_err(|error| PluginError::config(error.to_string()));
        }
        if probe.configured("rollups.table_prefix")? {
            return RollupTables::with_prefix(&config.table_prefix)
                .map_err(|error| PluginError::config(error.to_string()));
        }
        if let Some(default_prefix) = probe.storage_defaults().table_prefix() {
            return RollupTables::with_prefix(default_prefix)
                .map_err(|error| PluginError::config(error.to_string()));
        }
        RollupTables::with_prefix(&config.table_prefix)
            .map_err(|error| PluginError::config(error.to_string()))
    }
}

impl Plugin for RollupsPlugin {
    fn declare(&self, dependencies: &mut PluginDeclaration) {
        dependencies
            .require::<SeaOrmPlugin>()
            .provide_capability::<RollupsCapability>();
        #[cfg(feature = "cache")]
        dependencies.after::<crate::cache::CachePlugin>();
        if self.custom_store.is_none() {
            let resolved = Arc::clone(&self.resolved_tables);
            let fallback = self
                .explicit_tables
                .as_ref()
                .and_then(|res| res.as_ref().ok().cloned())
                .or_else(|| {
                    self.table_prefix
                        .as_deref()
                        .and_then(|p| RollupTables::with_prefix(p).ok())
                });
            dependencies.publish(crate::seaorm::PluginMigrations::new(
                "rollups",
                crate::seaorm::PRIORITY_PLUGIN,
                move || {
                    resolved
                        .lock()
                        .clone()
                        .or_else(|| fallback.clone())
                        .map(RollupStore::migrations_unchecked)
                        .unwrap_or_default()
                },
            ));
        }
    }

    fn build(&mut self, ctx: &mut PluginBuild) -> PluginResult {
        if self.custom_store.is_some() {
            *self.resolved_tables.lock() = None;
            return Ok(());
        }
        let probe = ctx.process_local_probe()?;
        let config = ctx.config::<RollupsConfig>()?;
        let tables = self.resolve_tables(&probe, &config)?;
        *self.resolved_tables.lock() = Some(tables);
        Ok(())
    }

    fn process_local_surfaces(
        &self,
        probe: &ProcessLocalProbe,
    ) -> PluginResult<Vec<ProcessLocalUse>> {
        let config = probe.config::<RollupsConfig>()?;
        if !config.scheduler_enabled || has_shared_cache_in_probe(probe)? {
            return Ok(Vec::new());
        }
        Ok(vec![ProcessLocalUse::new(
            ProcessLocalSurface::Cache,
            PROCESS_LOCAL_SCHEDULER,
        )])
    }

    fn check_type_config(probe: &ProcessLocalProbe) -> PluginResult {
        probe.config::<RollupsConfig>()?;
        Ok(())
    }

    fn check_config(&self, probe: &ProcessLocalProbe) -> PluginResult {
        Self::check_type_config(probe)?;
        if self.custom_store.is_none() {
            let config = probe.config::<RollupsConfig>()?;
            self.resolve_tables(probe, &config)?;
        }
        let mut names = std::collections::BTreeSet::new();
        for spec in &self.specs {
            if !names.insert(spec.name()) {
                return Err(PluginError::message(format!(
                    "duplicate rollup registration `{}`",
                    spec.name()
                )));
            }
        }
        Ok(())
    }

    async fn start(&mut self, ctx: PluginRun) -> PluginResult {
        let probe = ctx.process_local_probe()?;
        let mut config = (*ctx.config::<RollupsConfig>()?).clone();
        if let Some(mode) = self.guard_mode_override {
            config.write_guard_mode = mode;
        }
        #[cfg(feature = "cache")]
        let cache = ctx
            .app_state()
            .get::<crate::cache::Cache>()
            .map(|arc| (*arc).clone());

        let store: Arc<dyn RollupLedgerStore> = if let Some(custom) = self.custom_store.clone() {
            custom
        } else {
            let db = ctx.require_state::<DatabaseConnection>()?;
            let tables = self.resolve_tables(&probe, &config)?;
            let sql_store =
                RollupStore::with_tables(db, tables).map_err(PluginError::message_from)?;
            #[cfg(feature = "cache")]
            let sql_store = if let Some(cache) = cache.clone() {
                sql_store.with_cache(cache)
            } else {
                sql_store
            };
            Arc::new(sql_store)
        };

        let mut snapshot = SnapshotBackend::new(config.tidb_as_of_enabled);
        if let Some(clock) = self.clock.clone() {
            snapshot = snapshot.with_clock(clock);
        }
        if let Some(collector) = self.usage_collector.clone() {
            snapshot = snapshot.with_usage_collector(collector);
        }

        let mut engine = RollupEngine::with_ledger_store(store.clone(), config.clone(), snapshot);
        for spec in &self.specs {
            for rule in spec.watch_rules() {
                engine.write_guard().register_rule(rule);
            }
            engine.rollups.push(spec.clone());
        }
        for (table, column) in &self.untracked_columns {
            engine
                .write_guard()
                .register_untracked_column(table, column);
        }

        let command = CommandProcess::is_active(&ctx.app_state());
        if !command && config.scheduler_enabled && ctx.has_background_workers() {
            enforce_cluster_lock_backend(
                &ctx,
                #[cfg(feature = "cache")]
                cache.is_some(),
            )?;
        }
        if !command {
            store.check_tables().await.map_err(missing_tables)?;
        }

        #[cfg(feature = "cache")]
        let rollups = match cache {
            Some(cache) => Rollups::new(engine).with_cache(cache),
            None => Rollups::new(engine),
        };
        #[cfg(not(feature = "cache"))]
        let rollups = Rollups::new(engine);

        let handle = ctx.provide(rollups)?;
        if !command && config.scheduler_enabled && !self.specs.is_empty() {
            let poll = scheduler_poll_interval(&handle);
            let scheduled = handle.clone();
            ctx.spawn_batch_worker(
                "rollups-scheduler",
                BatchLoopOptions::fixed_rate_skip(poll),
                move |batch_ctx| {
                    let scheduled = Arc::clone(&scheduled);
                    async move {
                        run_scheduler_round(&scheduled, &batch_ctx).await;
                    }
                },
            )?;
        }
        Ok(())
    }
}

fn missing_tables(error: RollupError) -> PluginError {
    match error {
        RollupError::Unavailable(_) => PluginError::message(error.to_string()),
        _ => PluginError::message(
            "rollup ledger tables are missing or outdated: include RollupStore::migrations(prefix) in your Migrator registered with SeaOrmPlugin::new().migrate::<Migrator>(lock), or run `migrate up`",
        ),
    }
}

trait PluginErrorExt {
    fn message_from(error: RollupError) -> Self;
}

impl PluginErrorExt for PluginError {
    fn message_from(error: RollupError) -> Self {
        Self::message(error.to_string())
    }
}
