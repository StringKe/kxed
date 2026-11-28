//! 复制状态机与共识插件（第 3 层抽象）：提供可插拔的 Raft 共识引擎、单机直通引擎、
//! 顺序追加 WAL 日志存储、独立私网 TCP / 内存故障注入传输与确定性批量状态机抽象。

#![cfg_attr(docsrs, feature(doc_cfg))]

mod commands;
pub mod config;
pub mod engine;
pub mod error;
pub mod handle;
pub mod log_store;
pub mod plugin;
pub mod state_machine;
pub mod transport;
pub mod types;

/// 共识测试与故障注入工具（内存传输、故障网络、内存日志与存储契约测试套件）。
pub mod testing {
    pub use crate::log_store::{log_store_contract_tests, MemoryLogStore};
    pub use crate::transport::{FaultNetwork, InMemoryTransport};
}

pub use config::{ConsensusConfig, ConsensusMode, PeerConfig};
pub use engine::{ConsensusEngine, RaftEngine, StandaloneEngine};
pub use error::ConsensusError;
pub use handle::ConsensusHandle;
pub use log_store::{
    log_store_contract_tests, FileWalLogStore, LogStore, MemoryLogStore, VoteState,
};
pub use plugin::{ConsensusCapability, ConsensusPlugin};
pub use state_machine::{
    KvCommand, KvQuery, KvQueryResponse, KvResponse, KvStateMachine, StateMachine,
};
pub use transport::{
    ConsensusRpc, ConsensusRpcResponse, ConsensusTransport, RpcHandler, TcpConsensusTransport,
};
pub use types::{
    ClientRequestId, ClusterStatus, CommittedEntry, EntryPayload, LogEntry, LogId, LogIndex,
    NodeId, NodeRole, Snapshot, SnapshotMeta, Term,
};
