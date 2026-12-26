pub mod raft;
pub mod standalone;

use crate::consensus::error::ConsensusError;
use crate::consensus::state_machine::StateMachine;
use crate::consensus::types::{ClientRequestId, ClusterStatus, NodeId, SnapshotMeta};
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet, VecDeque};

pub use raft::RaftEngine;
pub use standalone::StandaloneEngine;

/// 共识协议内核抽象（统一封装 `RaftEngine`、`StandaloneEngine` 及未来的 VSR 等协议实现）。
#[async_trait]
pub trait ConsensusEngine<SM: StateMachine>: Send + Sync + 'static {
    /// 提交单条业务命令，等待多数派持久提交并应用到状态机后返回执行结果。
    async fn propose(
        &self,
        command: SM::Command,
        request_id: Option<ClientRequestId>,
    ) -> Result<SM::Response, ConsensusError> {
        let mut results = self.propose_batch(vec![(command, request_id)]).await?;
        results
            .pop()
            .ok_or_else(|| ConsensusError::storage("empty batch response"))
    }

    /// 批量提交业务命令（面向高吞吐组提交场景，如账本批量记账），按原顺序返回执行结果。
    async fn propose_batch(
        &self,
        commands: Vec<(SM::Command, Option<ClientRequestId>)>,
    ) -> Result<Vec<SM::Response>, ConsensusError>;

    /// 执行线性一致只读查询（在 Raft 模式下经 ReadIndex 确认当前多数派租约后再读本地状态机）。
    async fn linearizable_read(
        &self,
        query: SM::Query,
    ) -> Result<SM::QueryResponse, ConsensusError>;

    /// 执行本地弱一致只读查询（直接读取本节点当前已应用的状态机，不跨节点通信）。
    async fn local_read(&self, query: SM::Query) -> Result<SM::QueryResponse, ConsensusError>;

    /// 获取节点当前角色、任期、Leader 与日志进度快照。
    fn status(&self) -> ClusterStatus;

    /// 主动触发一次状态机快照与前缀日志清理。
    async fn trigger_snapshot(&self) -> Result<SnapshotMeta, ConsensusError>;

    /// 若当前节点为 Leader，将领导权平滑转移给目标节点（`None` 时自动选择日志最新的 Follower）。
    async fn transfer_leadership(&self, target: Option<NodeId>) -> Result<(), ConsensusError>;

    /// 进入排空阶段：停止接纳新提案，并在本机为 Leader 时尝试平滑移交领导权。
    async fn begin_drain(&self) -> Result<(), ConsensusError>;

    /// 停止引擎后台循环并刷盘关闭。
    async fn shutdown(&self) -> Result<(), ConsensusError>;
}

/// 引擎级快照封装：将业务状态机快照与幂等去重表状态一并持久化，对 `StateMachine` 实现完全透明。
#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct EngineSnapshotEnvelope {
    pub state_machine_data: Vec<u8>,
    pub dedup_entries: Vec<(ClientRequestId, Vec<u8>)>,
}

/// 有界客户端请求幂等去重表（按 FIFO 淘汰旧记录），防止重试或 Leader 切换引起双写。
#[derive(Clone, Debug)]
pub(crate) struct DedupTable {
    capacity: usize,
    order: VecDeque<ClientRequestId>,
    responses: HashMap<ClientRequestId, Vec<u8>>,
}

impl DedupTable {
    pub fn new(capacity: usize) -> Self {
        Self {
            capacity,
            order: VecDeque::with_capacity(capacity.min(1024)),
            responses: HashMap::with_capacity(capacity.min(1024)),
        }
    }

    pub fn get(&self, id: &ClientRequestId) -> Option<&[u8]> {
        self.responses.get(id).map(Vec::as_slice)
    }

    pub fn insert(&mut self, id: ClientRequestId, response_bytes: Vec<u8>) {
        if self.capacity == 0 {
            return;
        }
        if self.responses.contains_key(&id) {
            return;
        }
        while self.responses.len() >= self.capacity {
            if let Some(oldest) = self.order.pop_front() {
                self.responses.remove(&oldest);
            } else {
                break;
            }
        }
        self.order.push_back(id);
        self.responses.insert(id, response_bytes);
    }

    pub fn export(&self) -> Vec<(ClientRequestId, Vec<u8>)> {
        self.order
            .iter()
            .filter_map(|id| self.responses.get(id).map(|v| (*id, v.clone())))
            .collect()
    }

    pub fn restore(&mut self, entries: Vec<(ClientRequestId, Vec<u8>)>) {
        self.order.clear();
        self.responses.clear();
        for (id, bytes) in entries {
            self.insert(id, bytes);
        }
    }
}

/// 批量规划阶段对去重窗口的查找结果。
pub(crate) enum DedupLookup<'a> {
    Miss,
    HitExisting(&'a [u8]),
    HitPending(usize),
}

/// 在不提前修改已提交 [`DedupTable`] 的前提下，按单批内顺序逐项模拟 FIFO 去重窗口的推进与淘汰。
#[derive(Default)]
pub(crate) struct DedupWindowTracker {
    evicted_from_existing: usize,
    evicted_existing: HashSet<ClientRequestId>,
    pending_order: VecDeque<ClientRequestId>,
    pending_positions: HashMap<ClientRequestId, usize>,
}

impl DedupWindowTracker {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn lookup<'a>(&self, base: &'a DedupTable, id: ClientRequestId) -> DedupLookup<'a> {
        if base.capacity == 0 {
            return DedupLookup::Miss;
        }
        if let Some(&src_idx) = self.pending_positions.get(&id) {
            return DedupLookup::HitPending(src_idx);
        }
        if !self.evicted_existing.contains(&id)
            && let Some(bytes) = base.get(&id)
        {
            return DedupLookup::HitExisting(bytes);
        }
        DedupLookup::Miss
    }

    pub fn record_miss(&mut self, base: &DedupTable, id: ClientRequestId, batch_idx: usize) {
        if base.capacity == 0 {
            return;
        }
        let remaining_existing = base.order.len().saturating_sub(self.evicted_from_existing);
        let mut active = remaining_existing + self.pending_order.len();
        while active >= base.capacity {
            if self.evicted_from_existing < base.order.len() {
                let oldest = base.order[self.evicted_from_existing];
                self.evicted_from_existing += 1;
                self.evicted_existing.insert(oldest);
                active -= 1;
            } else if let Some(oldest) = self.pending_order.pop_front() {
                self.pending_positions.remove(&oldest);
                active -= 1;
            } else {
                break;
            }
        }
        self.pending_order.push_back(id);
        self.pending_positions.insert(id, batch_idx);
    }
}

pub(crate) fn encode_engine_snapshot<SM: StateMachine>(
    sm: &SM,
    dedup: &DedupTable,
) -> Result<Vec<u8>, ConsensusError> {
    let envelope = EngineSnapshotEnvelope {
        state_machine_data: sm.snapshot(),
        dedup_entries: dedup.export(),
    };
    postcard::to_stdvec(&envelope)
        .map_err(|err| ConsensusError::snapshot(format!("encode engine snapshot: {err}")))
}

pub(crate) fn decode_engine_snapshot<SM: StateMachine>(
    sm: &mut SM,
    dedup: &mut DedupTable,
    data: &[u8],
) -> Result<(), ConsensusError> {
    let envelope: EngineSnapshotEnvelope = postcard::from_bytes(data)
        .map_err(|err| ConsensusError::snapshot(format!("decode engine snapshot: {err}")))?;
    sm.install_snapshot(&envelope.state_machine_data)?;
    dedup.restore(envelope.dedup_entries);
    Ok(())
}
