use super::actor::RaftActor;
use super::engine::RaftEngine;
use super::ActorCommand;
use crate::consensus::config::ConsensusConfig;
use crate::consensus::engine::{decode_engine_snapshot, DedupTable};
use crate::consensus::error::ConsensusError;
use crate::consensus::log_store::LogStore;
use crate::consensus::state_machine::StateMachine;
use crate::consensus::transport::{
    ConsensusRpc, ConsensusRpcResponse, ConsensusTransport, RpcHandler,
};
use crate::consensus::types::{ClusterStatus, LogIndex, NodeId, NodeRole};
use async_trait::async_trait;
use parking_lot::RwLock;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};
use tokio::sync::{mpsc, oneshot};
use tokio::task::JoinSet;
use tokio_util::sync::CancellationToken;

/// `RaftDriver::split` 返回的后台组件集合。
pub struct RaftDriverParts<SM, S, T>
where
    SM: StateMachine,
    S: LogStore,
    T: ConsensusTransport,
{
    pub actor: RaftActor<SM, S, T>,
    pub transport: Arc<T>,
    pub rpc_handler: Arc<RaftRpcHandler<SM>>,
    pub stop: CancellationToken,
}

/// `RaftEngine::build` 返回的引擎句柄与后台驱动。
pub type RaftBuildResult<SM, S, T> =
    Result<(Arc<RaftEngine<SM, S, T>>, RaftDriver<SM, S, T>), ConsensusError>;

/// 引擎后台驱动句柄：由调用方或 `ConsensusPlugin` 在受管任务中运行 `run_loop` 与 `run_transport`。
pub struct RaftDriver<SM, S, T>
where
    SM: StateMachine,
    S: LogStore,
    T: ConsensusTransport,
{
    actor: RaftActor<SM, S, T>,
    transport: Arc<T>,
    rpc_handler: Arc<RaftRpcHandler<SM>>,
    stop: CancellationToken,
}

impl<SM, S, T> RaftDriver<SM, S, T>
where
    SM: StateMachine,
    S: LogStore,
    T: ConsensusTransport,
{
    /// 运行入站 RPC 服务循环（直至 `stop` 取消）。
    pub async fn run_transport(
        self_transport: Arc<T>,
        handler: Arc<RaftRpcHandler<SM>>,
        stop: CancellationToken,
    ) -> Result<(), ConsensusError> {
        self_transport.serve(handler, stop).await
    }

    /// 拆分为独立可并行的后台组件，便于分别登记到 `PluginRun::spawn`。
    pub fn split(self) -> RaftDriverParts<SM, S, T> {
        RaftDriverParts {
            actor: self.actor,
            transport: self.transport,
            rpc_handler: self.rpc_handler,
            stop: self.stop,
        }
    }

    /// 在单个异步任务中同时运行传输监听与 Raft 状态机事件循环（适合测试与独立运行场景）。
    pub async fn run(self) -> Result<(), ConsensusError> {
        let RaftDriverParts {
            actor,
            transport,
            rpc_handler,
            stop,
        } = self.split();
        let transport_stop = stop.clone();
        let transport_task = tokio::spawn(async move {
            let _ = transport.serve(rpc_handler, transport_stop).await;
        });
        actor.run().await;
        stop.cancel();
        let _ = transport_task.await;
        Ok(())
    }
}

pub struct RaftRpcHandler<SM: StateMachine> {
    cmd_tx: mpsc::Sender<ActorCommand<SM>>,
}

#[async_trait]
impl<SM: StateMachine> RpcHandler for RaftRpcHandler<SM> {
    async fn handle_rpc(&self, from: NodeId, request: ConsensusRpc) -> ConsensusRpcResponse {
        let (reply_tx, reply_rx) = oneshot::channel();
        let send = self
            .cmd_tx
            .send(ActorCommand::InboundRpc {
                from,
                request,
                reply: reply_tx,
            })
            .await;
        if send.is_err() {
            return ConsensusRpcResponse::Error("consensus actor stopped".to_owned());
        }
        match reply_rx.await {
            Ok(resp) => resp,
            Err(_) => ConsensusRpcResponse::Error("consensus actor dropped reply".to_owned()),
        }
    }
}

impl<SM, S, T> RaftEngine<SM, S, T>
where
    SM: StateMachine,
    S: LogStore,
    T: ConsensusTransport,
{
    /// 构建 `RaftEngine` 与其后台驱动 `RaftDriver`（恢复持久化投票、快照与日志）。
    pub fn build(
        config: ConsensusConfig,
        mut state_machine: SM,
        log_store: Arc<S>,
        transport: Arc<T>,
        stop: CancellationToken,
    ) -> RaftBuildResult<SM, S, T> {
        let vote = log_store.read_vote()?;
        let mut dedup = DedupTable::new(config.dedup_capacity);
        let mut last_applied: LogIndex = 0;
        let mut last_snapshot_index: LogIndex = 0;

        if let Some(snapshot) = log_store.load_snapshot()? {
            if !snapshot.is_valid() {
                return Err(ConsensusError::snapshot(
                    "corrupted snapshot on raft startup",
                ));
            }
            decode_engine_snapshot(&mut state_machine, &mut dedup, &snapshot.data)?;
            last_applied = snapshot.meta.last_included_index;
            last_snapshot_index = snapshot.meta.last_included_index;
        }

        let last_log = log_store.last_log_id()?;
        let peers: Vec<NodeId> = config
            .cluster_node_ids()
            .into_iter()
            .filter(|&id| id != config.node_id)
            .collect();

        let initial_status = ClusterStatus {
            node_id: config.node_id,
            role: NodeRole::Follower,
            current_term: vote.current_term,
            leader_id: None,
            commit_index: last_applied,
            last_applied,
            last_log_index: last_log.index,
            last_snapshot_index,
            accepting_writes: true,
        };
        let status = Arc::new(RwLock::new(initial_status));
        let (cmd_tx, cmd_rx) = mpsc::channel(4096);

        let engine = Arc::new(Self {
            node_id: config.node_id,
            proposal_timeout: config.proposal_timeout,
            rpc_timeout: config.rpc_timeout,
            cmd_tx: cmd_tx.clone(),
            status: Arc::clone(&status),
            transport: Arc::clone(&transport),
            log_store: Arc::clone(&log_store),
            stop: stop.clone(),
        });

        let rpc_handler = Arc::new(RaftRpcHandler {
            cmd_tx: cmd_tx.clone(),
        });

        let rng_seed = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(1)
            ^ config.node_id.wrapping_mul(0x9E37_79B9_7F4A_7C15);

        let actor = RaftActor {
            node_id: config.node_id,
            peers,
            config,
            sm: state_machine,
            dedup,
            log_store,
            transport: Arc::clone(&transport),
            status,
            cmd_tx,
            cmd_rx,
            stop: stop.clone(),
            role: NodeRole::Follower,
            current_term: vote.current_term,
            voted_for: vote.voted_for,
            leader_id: None,
            commit_index: last_applied,
            last_applied,
            last_snapshot_index,
            accepting_writes: true,
            votes_received: HashSet::new(),
            next_index: HashMap::new(),
            match_index: HashMap::new(),
            replicating: HashSet::new(),
            leader_noop_index: 0,
            pending_proposals: Vec::new(),
            pending_reads: Vec::new(),
            pending_applied_reads: Vec::new(),
            next_read_round: 1,
            pending_transfer: None,
            incoming_snapshot: None,
            in_flight_rpcs: JoinSet::new(),
            rng_state: if rng_seed == 0 { 1 } else { rng_seed },
        };

        let driver = RaftDriver {
            actor,
            transport,
            rpc_handler,
            stop,
        };

        Ok((engine, driver))
    }
}
