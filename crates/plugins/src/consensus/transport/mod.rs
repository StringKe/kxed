pub mod memory;
pub mod tcp;

use crate::consensus::error::ConsensusError;
use crate::consensus::types::{ClientRequestId, LogEntry, LogIndex, NodeId, SnapshotMeta, Term};
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use tokio_util::sync::CancellationToken;

pub use memory::{FaultNetwork, InMemoryTransport};
pub use tcp::TcpConsensusTransport;

/// Raft 投票请求。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RequestVoteReq {
    pub term: Term,
    pub candidate_id: NodeId,
    pub last_log_index: LogIndex,
    pub last_log_term: Term,
}

/// Raft 投票响应。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RequestVoteResp {
    pub term: Term,
    pub vote_granted: bool,
}

/// Raft 日志复制与心跳请求。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppendEntriesReq {
    pub term: Term,
    pub leader_id: NodeId,
    pub prev_log_index: LogIndex,
    pub prev_log_term: Term,
    pub entries: Vec<LogEntry>,
    pub leader_commit: LogIndex,
}

/// Raft 日志复制响应（携带快速冲突回退提示）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppendEntriesResp {
    pub term: Term,
    pub success: bool,
    pub match_index: LogIndex,
    pub conflict_index: Option<LogIndex>,
    pub conflict_term: Option<Term>,
}

/// 大快照流式分片安装请求。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstallSnapshotChunkReq {
    pub term: Term,
    pub leader_id: NodeId,
    pub meta: SnapshotMeta,
    pub offset: u64,
    pub data: Vec<u8>,
    pub done: bool,
}

/// 快照分片安装响应。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstallSnapshotChunkResp {
    pub term: Term,
    pub accepted: bool,
}

/// Leadership Transfer 通知目标 Follower 立即发起选举的请求。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TimeoutNowReq {
    pub term: Term,
    pub leader_id: NodeId,
}

/// Leadership Transfer 响应。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TimeoutNowResp {
    pub term: Term,
    pub started_election: bool,
}

/// Follower 转发给 Leader 的批量写请求。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ForwardWriteReq {
    pub commands: Vec<(Vec<u8>, Option<ClientRequestId>)>,
}

/// Follower 写转发响应。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ForwardWriteResp {
    Committed(Vec<Vec<u8>>),
    NotLeader { leader_id: Option<NodeId> },
    Rejected(String),
}

/// Follower 向 Leader 请求线性一致读索引。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReadIndexReq {
    pub from: NodeId,
}

/// 线性一致读索引响应。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ReadIndexResp {
    Ready(LogIndex),
    NotLeader { leader_id: Option<NodeId> },
    Rejected(String),
}

/// 节点间共识 RPC 请求统一枚举。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ConsensusRpc {
    RequestVote(RequestVoteReq),
    AppendEntries(AppendEntriesReq),
    InstallSnapshotChunk(InstallSnapshotChunkReq),
    TimeoutNow(TimeoutNowReq),
    ForwardWrite(ForwardWriteReq),
    ReadIndex(ReadIndexReq),
}

/// 节点间共识 RPC 响应统一枚举。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ConsensusRpcResponse {
    RequestVote(RequestVoteResp),
    AppendEntries(AppendEntriesResp),
    InstallSnapshotChunk(InstallSnapshotChunkResp),
    TimeoutNow(TimeoutNowResp),
    ForwardWrite(ForwardWriteResp),
    ReadIndex(ReadIndexResp),
    Error(String),
}

/// 入站共识 RPC 处理接口，由引擎实现并注册到 `ConsensusTransport::serve`。
#[async_trait]
pub trait RpcHandler: Send + Sync + 'static {
    async fn handle_rpc(&self, from: NodeId, request: ConsensusRpc) -> ConsensusRpcResponse;
}

/// 节点间共识传输抽象：默认实现 [`TcpConsensusTransport`] 复用 `kxed_runtime::cluster_transport` 加密帧通道，
/// 测试或特殊部署也可替换为 `InMemoryTransport` 或自定义传输。
#[async_trait]
pub trait ConsensusTransport: Send + Sync + 'static {
    /// 向目标节点发送单次共识 RPC 并等待响应。
    async fn send_rpc(
        &self,
        target: NodeId,
        request: ConsensusRpc,
    ) -> Result<ConsensusRpcResponse, ConsensusError>;

    /// 启动入站 RPC 服务循环，直至 `stop` 令牌取消。
    async fn serve(
        &self,
        handler: Arc<dyn RpcHandler>,
        stop: CancellationToken,
    ) -> Result<(), ConsensusError>;
}
