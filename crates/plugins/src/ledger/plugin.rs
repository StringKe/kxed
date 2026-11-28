//! `LedgerPlugin` 生命周期实现：配置预检、多进程本地存储拦截、存储装配、健康探针与优雅排空。

use std::sync::Arc;

use kxed_core::plugin::{
    Plugin, PluginCapability, PluginDeclaration, PluginError, PluginResult, PluginRun, PluginStop,
    ProcessLocalProbe,
};
use kxed_core::{ProcessLocalSurface, ProcessLocalUse};

use crate::ledger::config::{LedgerBackendKind, LedgerConfig};
use crate::ledger::core::LedgerPolicy;
use crate::ledger::runtime::{
    InstalledLedgerPlacement, LedgerPlacement, LedgerService, LocalLedgerPlacement,
};
use crate::ledger::store::{LedgerStore, LocalWalStore, MemoryLedgerStore};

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
    service: Option<LedgerService>,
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
}

impl Plugin for LedgerPlugin {
    fn declare(&self, declaration: &mut PluginDeclaration) {
        declaration.provide_capability::<LedgerCapability>();
        #[cfg(feature = "ledger-sql")]
        declaration.after::<crate::seaorm::SeaOrmPlugin>();
    }

    fn process_local_surfaces(
        &self,
        probe: &ProcessLocalProbe,
    ) -> PluginResult<Vec<ProcessLocalUse>> {
        if self.store.is_some() {
            return Ok(Vec::new());
        }
        let config = probe.config::<LedgerConfig>()?;
        Ok(match config.backend {
            LedgerBackendKind::Memory => vec![ProcessLocalUse::new(
                ProcessLocalSurface::Ledger,
                PROCESS_LOCAL_MEMORY,
            )],
            LedgerBackendKind::Wal => vec![ProcessLocalUse::new(
                ProcessLocalSurface::Ledger,
                PROCESS_LOCAL_WAL,
            )],
            LedgerBackendKind::Sql => Vec::new(),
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
        if self.store.is_some() {
            return Ok(());
        }
        Self::check_type_config(probe)
    }

    async fn start(&mut self, ctx: PluginRun) -> PluginResult {
        let config = ctx.config::<LedgerConfig>()?;
        let store = match &self.store {
            Some(store) => Arc::clone(store),
            None => build_store(&config, &ctx).await?,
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

async fn build_store(config: &LedgerConfig, ctx: &PluginRun) -> PluginResult<Arc<dyn LedgerStore>> {
    match config.backend {
        LedgerBackendKind::Memory => Ok(Arc::new(MemoryLedgerStore::new())),
        LedgerBackendKind::Wal => {
            let store = LocalWalStore::open(&config.wal_dir)
                .map_err(|err| PluginError::message(format!("ledger wal open failed: {err}")))?;
            Ok(Arc::new(store))
        }
        LedgerBackendKind::Sql => build_sql_store(ctx).await,
    }
}

#[cfg(feature = "ledger-sql")]
fn check_sql_prerequisites(probe: &ProcessLocalProbe) -> PluginResult {
    if !probe.is_registered::<crate::seaorm::SeaOrmPlugin>() {
        return Err(PluginError::config(
            "ledger.backend = \"sql\" requires SeaOrmPlugin to be registered",
        ));
    }
    Ok(())
}

#[cfg(not(feature = "ledger-sql"))]
fn check_sql_prerequisites(_probe: &ProcessLocalProbe) -> PluginResult {
    Err(PluginError::config(
        "ledger.backend = \"sql\" requires the kxed feature `ledger-sql` (kxed-plugin-ledger feature `storage-sql`)",
    ))
}

#[cfg(feature = "ledger-sql")]
async fn build_sql_store(ctx: &PluginRun) -> PluginResult<Arc<dyn LedgerStore>> {
    let conn = ctx.require_state::<crate::seaorm::DatabaseConnection>()?;
    let store = crate::ledger::store::SqlLedgerStore::new((*conn).clone())
        .map_err(|err| PluginError::message(err.to_string()))?;
    store
        .ensure_schema()
        .await
        .map_err(|err| PluginError::message(format!("ledger sql schema init failed: {err}")))?;
    Ok(Arc::new(store))
}

#[cfg(not(feature = "ledger-sql"))]
async fn build_sql_store(_ctx: &PluginRun) -> PluginResult<Arc<dyn LedgerStore>> {
    Err(PluginError::config(
        "ledger.backend = \"sql\" requires the kxed feature `ledger-sql` (kxed-plugin-ledger feature `storage-sql`)",
    ))
}
