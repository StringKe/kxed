//! `LedgerPlugin` 生命周期实现：配置预检、多进程本地存储拦截、存储装配、健康探针与优雅排空。

use std::sync::Arc;

use kxed_core::command::CommandProcess;
use kxed_core::plugin::{
    Plugin, PluginCapability, PluginDeclaration, PluginError, PluginResult, PluginRun, PluginStop,
    ProcessLocalProbe,
};
use kxed_core::{ProcessLocalSurface, ProcessLocalUse};

use crate::config::{LedgerBackendKind, LedgerConfig};
use crate::core::LedgerPolicy;
use crate::runtime::{
    InstalledLedgerPlacement, LedgerEventSink, LedgerPlacement, LedgerService, LocalLedgerPlacement,
};
use crate::store::{LedgerStore, LocalWalStore, MemoryLedgerStore};

const PROCESS_LOCAL_MEMORY: &str = "ledger.backend = \"memory\" stores balances in process memory and loses data across restarts or peers; use ledger.backend = \"sql\" with SeaOrmPlugin (facade feature ledger-sql), or set fabric.allow_process_local = [\"ledger\"]";
const PROCESS_LOCAL_WAL: &str = "ledger.backend = \"wal\" writes to a node-local directory and cannot be shared across cluster nodes; use ledger.backend = \"sql\" with SeaOrmPlugin (facade feature ledger-sql), or set fabric.allow_process_local = [\"ledger\"]";

/// 声明复式账本能力已就绪的能力标记。
#[derive(Clone, Copy, Debug, Default)]
pub struct LedgerCapability;

impl PluginCapability for LedgerCapability {}

/// 复式账本官方插件：按 `ledger` 配置段装配存储与分片运行时并向 `AppState` 提供 [`LedgerService`]。
#[derive(Default)]
pub struct LedgerPlugin {
    store: Option<Arc<dyn LedgerStore>>,
    placement: Option<Arc<dyn LedgerPlacement>>,
    policy: Option<Arc<dyn LedgerPolicy>>,
    event_sink: Option<Arc<dyn LedgerEventSink>>,
    service: Option<LedgerService>,
    #[cfg(feature = "storage-sql")]
    table_prefix: Option<String>,
    #[cfg(feature = "storage-sql")]
    tables: Option<crate::store::sql::LedgerTables>,
}

impl LedgerPlugin {
    /// 创建默认 [`LedgerPlugin`] 实例。
    pub fn new() -> Self {
        Self::default()
    }

    /// 显式注入自定义 [`LedgerStore`]，优先级高于配置中的 `ledger.backend`。
    pub fn with_store(mut self, store: Arc<dyn LedgerStore>) -> Self {
        self.store = Some(store);
        self
    }

    /// 显式注入自定义 [`LedgerPlacement`]，优先级高于宿主注入的 [`InstalledLedgerPlacement`]。
    pub fn with_placement(mut self, placement: Arc<dyn LedgerPlacement>) -> Self {
        self.placement = Some(placement);
        self
    }

    /// 注入业务自定义同步账务风控策略 [`LedgerPolicy`]。
    pub fn with_policy(mut self, policy: Arc<dyn LedgerPolicy>) -> Self {
        self.policy = Some(policy);
        self
    }

    /// 注入关键账本提交与快照事件接收槽 [`LedgerEventSink`]（可用于桥接 `EventEmitter` 或业务审计）。
    pub fn with_event_sink(mut self, sink: Arc<dyn LedgerEventSink>) -> Self {
        self.event_sink = Some(sink);
        self
    }

    /// 为 SQL 账本存储设置统一表名前缀（如 `"app"` -> `app_ledger_groups` 等 5 张表，优先级高于 `ledger.table_prefix`）。
    #[cfg(feature = "storage-sql")]
    pub fn with_table_prefix(mut self, prefix: impl Into<String>) -> Self {
        self.table_prefix = Some(prefix.into());
        self
    }

    /// 逐表覆写 SQL 账本存储使用的 5 张核心表名（优先级高于 [`Self::with_table_prefix`] 与 `ledger.table_prefix`）。
    #[cfg(feature = "storage-sql")]
    pub fn with_tables(mut self, tables: crate::store::sql::LedgerTables) -> Self {
        self.tables = Some(tables);
        self
    }

    #[cfg(feature = "storage-sql")]
    fn resolved_tables(
        &self,
        config: Option<&LedgerConfig>,
    ) -> PluginResult<crate::store::sql::LedgerTables> {
        if let Some(tables) = &self.tables {
            tables
                .validate()
                .map_err(|err| PluginError::config(err.to_string()))?;
            return Ok(tables.clone());
        }
        let prefix = self
            .table_prefix
            .as_deref()
            .or_else(|| config.and_then(|cfg| cfg.table_prefix.as_deref()));
        if let Some(prefix) = prefix {
            return crate::store::sql::LedgerTables::with_prefix(prefix)
                .map_err(|err| PluginError::config(err.to_string()));
        }
        Ok(crate::store::sql::LedgerTables::default())
    }
}

impl Plugin for LedgerPlugin {
    fn declare(&self, declaration: &mut PluginDeclaration) {
        declaration.provide_capability::<LedgerCapability>();
        #[cfg(feature = "storage-sql")]
        {
            declaration.after::<kxed_plugins::seaorm::SeaOrmPlugin>();
            if self.store.is_none()
                && let Ok(tables) = self.resolved_tables(None)
            {
                declaration.publish(kxed_plugins::seaorm::PluginMigrations::new(
                    "ledger",
                    kxed_plugins::seaorm::PRIORITY_PLUGIN,
                    move || crate::store::sql::ledger_migrations_with_tables(tables.clone()),
                ));
            }
        }
    }

    fn process_local_surfaces(
        &self,
        probe: &ProcessLocalProbe,
    ) -> PluginResult<Vec<ProcessLocalUse>> {
        let local =
            |reason: String| vec![ProcessLocalUse::new(ProcessLocalSurface::Ledger, reason)];
        let from_check = |res: Result<bool, String>| match res {
            Ok(false) => Vec::new(),
            Ok(true) => local(PROCESS_LOCAL_MEMORY.to_string()),
            Err(r) => local(format!(
                "ledger is unable to verify whether its SQLite database is a process-local in-memory database ({r}); switch to a shared database or set fabric.allow_process_local = [\"ledger\"]"
            )),
        };
        if let Some(store) = &self.store {
            return Ok(from_check(store.check_process_local()));
        }
        Ok(match probe.config::<LedgerConfig>()?.backend {
            LedgerBackendKind::Memory => local(PROCESS_LOCAL_MEMORY.to_string()),
            LedgerBackendKind::Wal => local(PROCESS_LOCAL_WAL.to_string()),
            LedgerBackendKind::Sql => {
                #[cfg(feature = "storage-sql")]
                if probe.is_registered::<kxed_plugins::seaorm::SeaOrmPlugin>() {
                    return Ok(from_check(
                        kxed_plugins::seaorm::check_database_process_local(probe)?,
                    ));
                }
                Vec::new()
            }
        })
    }

    fn check_type_config(probe: &ProcessLocalProbe) -> PluginResult {
        let config = probe.config::<LedgerConfig>()?;
        if matches!(config.backend, LedgerBackendKind::Sql) {
            check_sql_prerequisites(probe)?;
        }
        Ok(())
    }

    fn check_config(&self, probe: &ProcessLocalProbe) -> PluginResult {
        let _config = probe.config::<LedgerConfig>()?;
        #[cfg(feature = "storage-sql")]
        self.resolved_tables(Some(&_config))?;
        if self.store.is_some() {
            return Ok(());
        }
        Self::check_type_config(probe)
    }

    async fn start(&mut self, ctx: PluginRun) -> PluginResult {
        let config = ctx.config::<LedgerConfig>()?;
        let command = CommandProcess::is_active(&ctx.app_state());
        let store = match &self.store {
            Some(store) => Arc::clone(store),
            None => {
                #[cfg(feature = "storage-sql")]
                let tables = self.resolved_tables(Some(&config))?;
                #[cfg(feature = "storage-sql")]
                {
                    build_store(&config, &ctx, command, tables).await?
                }
                #[cfg(not(feature = "storage-sql"))]
                {
                    build_store(&config, &ctx, command).await?
                }
            }
        };
        let placement = self
            .placement
            .clone()
            .or_else(|| {
                ctx.app_state()
                    .get::<InstalledLedgerPlacement>()
                    .map(|installed| installed.placement())
            })
            .unwrap_or_else(|| Arc::new(LocalLedgerPlacement::new()));

        let mut service = LedgerService::new(store, placement, config.runtime_config());
        if let Some(policy) = &self.policy {
            service = service.with_policy(Arc::clone(policy));
        }
        if let Some(sink) = &self.event_sink {
            service = service.with_event_sink(Arc::clone(sink));
        }

        ctx.provide(service.clone())?;
        self.service = Some(service);
        ctx.health().ready();
        Ok(())
    }

    async fn drain(&mut self, _ctx: PluginStop) -> PluginResult {
        if let Some(service) = &self.service {
            service
                .drain()
                .await
                .map_err(|err| PluginError::message(err.to_string()))?;
        }
        Ok(())
    }

    async fn shutdown(&mut self, _ctx: PluginStop) -> PluginResult {
        if let Some(service) = self.service.take() {
            service
                .shutdown()
                .await
                .map_err(|err| PluginError::message(err.to_string()))?;
        }
        Ok(())
    }
}

async fn build_store(
    config: &LedgerConfig,
    ctx: &PluginRun,
    command: bool,
    #[cfg(feature = "storage-sql")] tables: crate::store::sql::LedgerTables,
) -> PluginResult<Arc<dyn LedgerStore>> {
    match config.backend {
        LedgerBackendKind::Memory => Ok(Arc::new(MemoryLedgerStore::new())),
        LedgerBackendKind::Wal => {
            let store = LocalWalStore::open(&config.wal_dir)
                .map_err(|err| PluginError::message(format!("ledger wal open failed: {err}")))?;
            Ok(Arc::new(store))
        }
        LedgerBackendKind::Sql => {
            #[cfg(feature = "storage-sql")]
            {
                build_sql_store(ctx, tables, command).await
            }
            #[cfg(not(feature = "storage-sql"))]
            {
                let _ = command;
                build_sql_store(ctx).await
            }
        }
    }
}

#[cfg(feature = "storage-sql")]
fn check_sql_prerequisites(probe: &ProcessLocalProbe) -> PluginResult {
    if !probe.is_registered::<kxed_plugins::seaorm::SeaOrmPlugin>() {
        return Err(PluginError::config(
            "ledger.backend = \"sql\" requires SeaOrmPlugin to be registered",
        ));
    }
    Ok(())
}

#[cfg(not(feature = "storage-sql"))]
fn check_sql_prerequisites(_probe: &ProcessLocalProbe) -> PluginResult {
    Err(PluginError::config(
        "ledger.backend = \"sql\" requires the kxed feature `ledger-sql` (kxed-plugins feature `ledger-sql`)",
    ))
}

#[cfg(feature = "storage-sql")]
async fn build_sql_store(
    ctx: &PluginRun,
    tables: crate::store::sql::LedgerTables,
    command: bool,
) -> PluginResult<Arc<dyn LedgerStore>> {
    let conn = ctx.require_state::<kxed_plugins::seaorm::DatabaseConnection>()?;
    let store = crate::store::SqlLedgerStore::new((*conn).clone())
        .and_then(|store| store.with_tables(tables))
        .map_err(|err| PluginError::message(err.to_string()))?;
    // 只读命令进程（如 migrate status / down）严禁在 start() 执行建表 DDL。
    if !command {
        store
            .ensure_schema()
            .await
            .map_err(|err| PluginError::message(format!("ledger sql schema init failed: {err}")))?;
    }
    Ok(Arc::new(store))
}

#[cfg(not(feature = "storage-sql"))]
async fn build_sql_store(_ctx: &PluginRun) -> PluginResult<Arc<dyn LedgerStore>> {
    Err(PluginError::config(
        "ledger.backend = \"sql\" requires the kxed feature `ledger-sql` (kxed-plugins feature `ledger-sql`)",
    ))
}

#[cfg(all(test, feature = "storage-sql"))]
mod table_prefix_tests {
    use super::LedgerPlugin;
    use crate::config::LedgerConfig;
    use crate::store::sql::LedgerTables;

    #[test]
    fn plugin_resolves_prefix_config_and_explicit_table_override() {
        let cfg = LedgerConfig {
            table_prefix: Some("cfg_app".to_owned()),
            ..LedgerConfig::default()
        };
        let from_cfg = LedgerPlugin::new().resolved_tables(Some(&cfg)).unwrap();
        assert_eq!(from_cfg.groups, "cfg_app_ledger_groups");

        let plugin = LedgerPlugin::new().with_table_prefix("pay");
        let tables = plugin.resolved_tables(Some(&cfg)).unwrap();
        assert_eq!(tables.groups, "pay_ledger_groups");
        assert_eq!(tables.accounts, "pay_ledger_accounts");
        assert_eq!(tables.events, "pay_ledger_events");
        assert_eq!(tables.transfers, "pay_ledger_transfers");
        assert_eq!(tables.tombstones, "pay_ledger_tombstones");

        let custom = LedgerTables::new("g1", "a1", "e1", "tr1", "tb1").unwrap();
        let overridden = LedgerPlugin::new()
            .with_table_prefix("pay")
            .with_tables(custom.clone());
        assert_eq!(overridden.resolved_tables(Some(&cfg)).unwrap(), custom);

        let invalid = LedgerPlugin::new().with_table_prefix("1bad");
        assert!(invalid.resolved_tables(None).is_err());
    }
}
