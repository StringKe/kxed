mod actor;
mod apply;
mod driver;
mod election;
mod engine;
mod proposals;
mod replication;
#[cfg(test)]
mod replication_tests;
mod snapshot;

pub use actor::RaftActor;
pub use driver::{RaftBuildResult, RaftDriver, RaftDriverParts, RaftRpcHandler};
pub use engine::RaftEngine;

use crate::consensus::error::ConsensusError;
use crate::consensus::state_machine::StateMachine;
use crate::consensus::transport::{
    AppendEntriesResp, ConsensusRpc, ConsensusRpcResponse, InstallSnapshotChunkResp,
    RequestVoteResp,
};
use crate::consensus::types::{ClientRequestId, LogIndex, NodeId, SnapshotMeta, Term};
use std::collections::HashSet;
use tokio::sync::oneshot;
use tokio::time::Instant;

pub(super) const MAX_FORWARD_RETRIES: usize = 3;
/// 单次快照安装允许接收的最大载荷字节数（防止畸形元信息触发 OOM）。
pub const MAX_SNAPSHOT_BYTES: u64 = 256 * 1024 * 1024;
pub(super) const INITIAL_SNAPSHOT_CAP_BYTES: usize = 1024 * 1024;

pub(super) enum ActorCommand<SM: StateMachine> {
    ProposeRaw {
        commands: Vec<(Vec<u8>, Option<ClientRequestId>)>,
        reply: oneshot::Sender<Result<Vec<Vec<u8>>, ConsensusError>>,
    },
    ReadIndex {
        reply: oneshot::Sender<Result<LogIndex, ConsensusError>>,
    },
    LocalRead {
        query: SM::Query,
        reply: oneshot::Sender<SM::QueryResponse>,
    },
    WaitAppliedAndRead {
        target_index: LogIndex,
        query: SM::Query,
        reply: oneshot::Sender<Result<SM::QueryResponse, ConsensusError>>,
    },
    TriggerSnapshot {
        reply: oneshot::Sender<Result<SnapshotMeta, ConsensusError>>,
    },
    TransferLeadership {
        target: Option<NodeId>,
        reply: oneshot::Sender<Result<(), ConsensusError>>,
    },
    BeginDrain {
        reply: oneshot::Sender<()>,
    },
    InboundRpc {
        from: NodeId,
        request: ConsensusRpc,
        reply: oneshot::Sender<ConsensusRpcResponse>,
    },
    VoteResponse {
        from: NodeId,
        term_sent: Term,
        response: RequestVoteResp,
    },
    AppendResponse {
        from: NodeId,
        term_sent: Term,
        last_sent_index: LogIndex,
        read_round: Option<u64>,
        response: Result<AppendEntriesResp, ConsensusError>,
    },
    SnapshotSent {
        from: NodeId,
        term_sent: Term,
        last_included_index: LogIndex,
        response: Result<InstallSnapshotChunkResp, ConsensusError>,
    },
}

pub(super) type RawProposalBatch = (
    Vec<(Vec<u8>, Option<ClientRequestId>)>,
    oneshot::Sender<Result<Vec<Vec<u8>>, ConsensusError>>,
);

pub(super) struct PendingProposal {
    pub(super) end_index: LogIndex,
    /// 记录批次内每条指令对应的结果槽：已命中幂等表的直接填 `Cached(bytes)`，否则记录日志索引等待应用。
    pub(super) slots: Vec<ProposalSlot>,
    pub(super) reply: oneshot::Sender<Result<Vec<Vec<u8>>, ConsensusError>>,
}

pub(super) enum ProposalSlot {
    Cached(Vec<u8>),
    PendingIndex(LogIndex),
}

pub(super) struct PendingReadIndex {
    pub(super) round: u64,
    pub(super) term: Term,
    pub(super) read_index: LogIndex,
    pub(super) acks: HashSet<NodeId>,
    pub(super) reply: oneshot::Sender<Result<LogIndex, ConsensusError>>,
}

pub(super) struct PendingAppliedRead<SM: StateMachine> {
    pub(super) target_index: LogIndex,
    pub(super) query: SM::Query,
    pub(super) reply: oneshot::Sender<Result<SM::QueryResponse, ConsensusError>>,
}

pub(super) struct PendingTransfer {
    pub(super) target: NodeId,
    pub(super) deadline: Instant,
    pub(super) timeout_sent: bool,
    pub(super) reply: oneshot::Sender<Result<(), ConsensusError>>,
}

pub(super) struct IncomingSnapshot {
    pub(super) meta: SnapshotMeta,
    pub(super) buffer: Vec<u8>,
}
