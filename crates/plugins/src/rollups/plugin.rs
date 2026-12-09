use crate::rollups::clock::SharedRollupClock;
use crate::rollups::config::{RollupsConfig, RollupsGuardMode};
use crate::rollups::engine::{wrap_registered, RegisteredRollup, RollupEngine};
use crate::rollups::error::RollupError;
use crate::rollups::handle::Rollups;
use crate::rollups::model::RollupSpec;
use crate::rollups::snapshot::{SnapshotBackend, SnapshotUsageCollector};
use crate::rollups::store::{RollupLedgerStore, RollupStore, RollupTables};
use crate::seaorm::sea_orm::DatabaseConnection;
use crate::seaorm::SeaOrmPlugin;
use kxed_core::command::CommandProcess;
use kxed_core::plugin::{
    Plugin, PluginCapability, PluginDeclaration, PluginError, PluginResult, PluginRun,
    PluginStopToken, ProcessLocalProbe,
};
use kxed_core::{ProcessLocalSurface, ProcessLocalUse, ProcessTopology};
use std::sync::Arc;
use std::time::Duration;

const PROCESS_LOCAL_SCHEDULER: &str = "rollups.scheduler_enabled = true without a shared Redis CachePlugin only uses a process-local write lock, allowing cluster nodes to run overlapping rollup ticks; register CachePlugin with cache.backend = \"redis\" and RedisPlugin (feature `cache-redis`), disable rollups.scheduler_enabled on non-worker nodes, or set fabric.allow_process_local = [\"cache\"]";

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
    tables: Option<RollupTables>,
    tables_error: Option<String>,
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
        match RollupTables::with_prefix(prefix.as_ref()) {
            Ok(tables) => {
                self.tables = Some(tables);
                self.tables_error = None;
            }
            Err(error) => {
                self.tables_error = Some(error.to_string());
            }
        }
        self
    }

    /// 显式覆写默认 SQL 账本表名配置。
    #[must_use]
    pub fn with_tables(mut self, tables: RollupTables) -> Self {
        match tables.validate() {
            Ok(()) => {
                self.tables = Some(tables);
                self.tables_error = None;
            }
            Err(error) => {
                self.tables_error = Some(error.to_string());
            }
        }
        self
    }
}

impl Plugin for RollupsPlugin {
    fn declare(&self, dependencies: &mut PluginDeclaration) {
        dependencies
            .require::<SeaOrmPlugin>()
            .provide_capability::<RollupsCapability>();
        #[cfg(feature = "cache")]
        dependencies.after::<crate::cache::CachePlugin>();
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
        if let Some(error) = &self.tables_error {
            return Err(PluginError::config(error.clone()));
        }
        Self::check_type_config(probe)?;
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
        if let Some(error) = &self.tables_error {
            return Err(PluginError::config(error.clone()));
        }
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
            let sql_store = if let Some(tables) = self.tables.clone() {
                RollupStore::with_tables(db, tables).map_err(PluginError::message_from)?
            } else {
                RollupStore::new(db, &config.table_prefix).map_err(PluginError::message_from)?
            };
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
        if !command && config.scheduler_enabled {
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
            let stop = ctx.stop_token();
            let scheduled = handle.clone();
            ctx.spawn("rollups-scheduler", run_scheduler(scheduled, stop))?;
        }
        Ok(())
    }
}

async fn run_scheduler(rollups: Arc<Rollups>, stop: PluginStopToken) -> PluginResult {
    let poll = rollups
        .config()
        .tick_interval
        .min(Duration::from_secs(60))
        .max(Duration::from_secs(1));
    let mut interval = tokio::time::interval(poll);
    interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        tokio::select! {
            _ = stop.cancelled() => return Ok(()),
            _ = interval.tick() => {
                if let Err(error) = rollups.run_tick().await {
                    tracing::warn!(error = %error, "scheduled rollup tick failed");
                }
                if let Err(error) = rollups.run_work(Some(1)).await {
                    tracing::warn!(error = %error, "scheduled rollup worker round failed");
                }
            }
        }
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

#[cfg(feature = "cache")]
fn has_shared_cache_in_probe(probe: &ProcessLocalProbe) -> PluginResult<bool> {
    if !probe.is_registered::<crate::cache::CachePlugin>() {
        return Ok(false);
    }
    let cache = probe.config::<crate::cache::CacheConfig>()?;
    match cache.backend {
        crate::cache::CacheBackendKind::Memory => Ok(false),
        crate::cache::CacheBackendKind::Redis => Ok(cfg!(feature = "cache-redis")),
        crate::cache::CacheBackendKind::Database => {
            #[cfg(feature = "cache-sql")]
            {
                if !probe.is_registered::<crate::seaorm::SeaOrmPlugin>() {
                    return Ok(false);
                }
                let database = probe.config::<crate::seaorm::DatabaseConfig>()?;
                Ok(!database.is_process_local())
            }
            #[cfg(not(feature = "cache-sql"))]
            {
                Ok(false)
            }
        }
    }
}

#[cfg(not(feature = "cache"))]
fn has_shared_cache_in_probe(_probe: &ProcessLocalProbe) -> PluginResult<bool> {
    Ok(false)
}

fn enforce_cluster_lock_backend(
    ctx: &PluginRun,
    #[cfg(feature = "cache")] has_cache: bool,
) -> PluginResult {
    #[cfg(feature = "cache")]
    let shared_cache = has_cache
        && ctx
            .app_state()
            .get::<crate::cache::CacheScope>()
            .is_some_and(|scope| scope.locality() == crate::cache::CacheLocality::Shared);
    #[cfg(not(feature = "cache"))]
    let shared_cache = false;
    if shared_cache {
        return Ok(());
    }
    let Some(topology) = ctx.app_state().get::<ProcessTopology>() else {
        return Ok(());
    };
    let uses = [ProcessLocalUse::new(
        ProcessLocalSurface::Cache,
        PROCESS_LOCAL_SCHEDULER,
    )];
    topology.check_process_local(&uses)?;
    if !topology.acknowledges_process_local(ProcessLocalSurface::Cache) {
        topology.when_clustered(|| {
            tracing::warn!(
                "rollups: this process joined a cluster with rollups.scheduler_enabled = true without a shared Redis cache; {PROCESS_LOCAL_SCHEDULER}"
            );
        });
    }
    Ok(())
}
