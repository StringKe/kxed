mod adapters;

use self::adapters::{DynLogStore, DynTransport};
use crate::consensus::commands::ConsensusStatusReader;
use crate::consensus::config::{ConsensusConfig, ConsensusMode};
use crate::consensus::engine::{ConsensusEngine, RaftEngine, StandaloneEngine};
use crate::consensus::handle::ConsensusHandle;
use crate::consensus::log_store::{FileWalLogStore, LogStore, MemoryLogStore};
use crate::consensus::state_machine::StateMachine;
use crate::consensus::transport::{ConsensusTransport, TcpConsensusTransport};
use kxed_core::plugin::{
    Plugin, PluginBuild, PluginCapability, PluginDeclaration, PluginError, PluginHealth, PluginId,
    PluginResult, PluginRun, PluginStop, PluginStopToken, ProcessLocalProbe,
};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;
use tokio_util::sync::CancellationToken;

const HEALTH_POLL_INTERVAL: Duration = Duration::from_millis(200);
const DRAIN_TRANSFER_FRACTION: f32 = 0.5;
const DRAIN_TRANSFER_FLOOR: Duration = Duration::from_millis(200);

/// 声明共识复制状态机能力已注册的能力标记。
pub struct ConsensusCapability;

impl PluginCapability for ConsensusCapability {}

/// 复制状态机与共识插件，实现 `kxed_core::plugin::Plugin` 六阶段生命周期。
/// 负责在 `build` 注入 [`ConsensusHandle<SM>`]，在 `start`/`ready` 驱动引擎与健康探针，在 `begin_drain`/`drain`/`shutdown` 平滑移交领导权并刷盘退出。
pub struct ConsensusPlugin<SM: StateMachine> {
    state_machine: Option<SM>,
    config_override: Option<ConsensusConfig>,
    custom_store: Option<Arc<dyn LogStore>>,
    custom_transport: Option<Arc<dyn ConsensusTransport>>,
    handle: ConsensusHandle<SM>,
    engine: Option<Arc<dyn ConsensusEngine<SM>>>,
    engine_stop: Option<CancellationToken>,
}

impl<SM: StateMachine> ConsensusPlugin<SM> {
    /// 使用指定业务状态机构造共识插件（默认读取 `consensus` 配置段，零配置单机直通）。
    pub fn new(state_machine: SM) -> Self {
        Self {
            state_machine: Some(state_machine),
            config_override: None,
            custom_store: None,
            custom_transport: None,
            handle: ConsensusHandle::unbound(),
            engine: None,
            engine_stop: None,
        }
    }

    /// 显式提供 `ConsensusConfig`（优先于配置仓库中的 `consensus` 段）。
    pub fn with_config(mut self, config: ConsensusConfig) -> Self {
        self.config_override = Some(config);
        self
    }

    /// 注入自定义 `LogStore` 实现（例如自研 NVMe / SQL / RocksDB 存储层）。
    pub fn with_log_store<S: LogStore>(mut self, store: Arc<S>) -> Self {
        self.custom_store = Some(store);
        self
    }

    /// 注入自定义 `ConsensusTransport` 实现（例如测试用 `InMemoryTransport` 或自定义 RPC 传输）。
    pub fn with_transport<T: ConsensusTransport>(mut self, transport: Arc<T>) -> Self {
        self.custom_transport = Some(transport);
        self
    }

    fn resolve_config(&self, probe: &ProcessLocalProbe) -> PluginResult<ConsensusConfig> {
        if let Some(ref cfg) = self.config_override {
            return Ok(cfg.clone());
        }
        let cfg = probe.config::<ConsensusConfig>()?;
        Ok((*cfg).clone())
    }

    fn resolve_config_run(&self, ctx: &PluginRun) -> PluginResult<ConsensusConfig> {
        if let Some(ref cfg) = self.config_override {
            return Ok(cfg.clone());
        }
        let cfg = ctx.config::<ConsensusConfig>()?;
        Ok((*cfg).clone())
    }

    fn open_store(&self, config: &ConsensusConfig) -> PluginResult<Arc<DynLogStore>> {
        if let Some(ref custom) = self.custom_store {
            return Ok(Arc::new(DynLogStore(Arc::clone(custom))));
        }
        match &config.data_dir {
            Some(dir) => {
                let wal = FileWalLogStore::open(dir)
                    .map_err(|err| PluginError::message(err.to_string()))?;
                Ok(Arc::new(DynLogStore(Arc::new(wal))))
            }
            None => Ok(Arc::new(DynLogStore(Arc::new(MemoryLogStore::new())))),
        }
    }

    fn open_transport(&self, config: &ConsensusConfig) -> PluginResult<Arc<DynTransport>> {
        if let Some(ref custom) = self.custom_transport {
            return Ok(Arc::new(DynTransport(Arc::clone(custom))));
        }
        let listen_addr = config.listen_addr.ok_or_else(|| {
            PluginError::config("consensus.listen_addr is required in cluster mode")
        })?;
        let psk = config.psk.as_ref().ok_or_else(|| {
            PluginError::config("consensus.psk is required in cluster mode")
        })?;
        let peers: HashMap<_, _> = config.peers.iter().map(|p| (p.id, p.addr)).collect();
        let tcp = TcpConsensusTransport::new(
            config.node_id,
            listen_addr,
            peers,
            psk,
            config.rpc_timeout,
        )
        .map_err(|err| PluginError::config(err.to_string()))?;
        Ok(Arc::new(DynTransport(Arc::new(tcp))))
    }
}

impl<SM: StateMachine> Plugin for ConsensusPlugin<SM> {
    fn declare(&self, declaration: &mut PluginDeclaration) {
        declaration.provide_capability::<ConsensusCapability>();
    }

    fn embedded_plugins() -> Vec<PluginId> {
        vec![PluginId::of::<ConsensusCapability>()]
    }

    fn check_config(&self, probe: &ProcessLocalProbe) -> PluginResult {
        let config = self.resolve_config(probe)?;
        config
            .validate_runtime(self.custom_store.is_some())
            .map_err(|err| PluginError::config(err.to_string()))
    }

    fn build(&mut self, ctx: &mut PluginBuild) -> PluginResult {
        ctx.provide(self.handle.clone())?;
        Ok(())
    }

    async fn start(&mut self, ctx: PluginRun) -> PluginResult {
        let config = self.resolve_config_run(&ctx)?;
        config
            .validate_runtime(self.custom_store.is_some())
            .map_err(|err| PluginError::config(err.to_string()))?;

        let sm = self
            .state_machine
            .take()
            .ok_or_else(|| PluginError::message("consensus state machine already consumed"))?;
        let store = self.open_store(&config)?;
        let engine_stop = CancellationToken::new();
        self.engine_stop = Some(engine_stop.clone());

        let mode = config.mode;
        let members = config.cluster_node_ids();
        let engine: Arc<dyn ConsensusEngine<SM>> = match config.mode {
            ConsensusMode::Standalone => {
                let standalone = StandaloneEngine::open(&config, sm, store)
                    .map_err(|err| PluginError::message(err.to_string()))?;
                Arc::new(standalone)
            }
            ConsensusMode::Cluster => {
                let transport = self.open_transport(&config)?;
                let (raft, driver) =
                    RaftEngine::build(config, sm, store, transport, engine_stop.clone())
                        .map_err(|err| PluginError::message(err.to_string()))?;
                let crate::consensus::engine::raft::RaftDriverParts {
                    actor,
                    transport: drv_transport,
                    rpc_handler,
                    stop: drv_stop,
                } = driver.split();

                let bridge_stop = ctx.stop_token();
                let bridge_cancel = drv_stop.clone();
                ctx.spawn("consensus-stop-bridge", async move {
                    bridge_stop.cancelled().await;
                    bridge_cancel.cancel();
                    Ok(())
                })?;

                let transport_cancel = drv_stop.clone();
                ctx.spawn("consensus-transport", async move {
                    drv_transport
                        .serve(rpc_handler, transport_cancel)
                        .await
                        .map_err(|err| PluginError::message(err.to_string()))
                })?;

                ctx.spawn("consensus-raft-actor", async move {
                    actor.run().await;
                    Ok(())
                })?;

                raft
            }
        };

        self.handle.bind(Arc::clone(&engine));
        self.engine = Some(Arc::clone(&engine));
        let status_handle = self.handle.clone();
        ctx.provide(ConsensusStatusReader::new(mode, members, move || {
            status_handle.status().ok()
        }))?;

        let health = ctx.health();
        let health_engine = Arc::clone(&engine);
        let health_stop = ctx.stop_token();
        ctx.spawn("consensus-health-probe", async move {
            drive_health_probe(health_engine, health, health_stop).await;
            Ok(())
        })?;

        Ok(())
    }

    async fn ready(&mut self, ctx: PluginRun) -> PluginResult {
        if let Some(ref engine) = self.engine {
            let status = engine.status();
            if status.is_healthy() {
                ctx.health().ready();
            } else {
                ctx.health().not_ready_soft("consensus waiting for quorum");
            }
        }
        Ok(())
    }

    async fn begin_drain(&mut self, ctx: PluginStop) -> PluginResult {
        if let Some(ref engine) = self.engine {
            let budget = ctx.slice(DRAIN_TRANSFER_FRACTION, DRAIN_TRANSFER_FLOOR);
            let _ = tokio::time::timeout(budget, engine.begin_drain()).await;
        }
        Ok(())
    }

    async fn drain(&mut self, _ctx: PluginStop) -> PluginResult {
        if let Some(ref stop) = self.engine_stop {
            stop.cancel();
        }
        Ok(())
    }

    async fn shutdown(&mut self, _ctx: PluginStop) -> PluginResult {
        if let Some(stop) = self.engine_stop.take() {
            stop.cancel();
        }
        let _ = self.handle.unbind();
        if let Some(engine) = self.engine.take() {
            engine
                .shutdown()
                .await
                .map_err(|err| PluginError::message(err.to_string()))?;
        }
        Ok(())
    }
}

impl<SM: StateMachine> Drop for ConsensusPlugin<SM> {
    fn drop(&mut self) {
        if let Some(stop) = self.engine_stop.take() {
            stop.cancel();
        }
    }
}

async fn drive_health_probe<SM: StateMachine>(
    engine: Arc<dyn ConsensusEngine<SM>>,
    health: PluginHealth,
    stop: PluginStopToken,
) {
    let mut ticker = tokio::time::interval(HEALTH_POLL_INTERVAL);
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        tokio::select! {
            () = stop.cancelled() => return,
            _ = ticker.tick() => {
                let status = engine.status();
                if status.is_healthy() {
                    health.ready();
                } else {
                    health.not_ready_soft("consensus has no active leader or quorum");
                }
            }
        }
    }
}
