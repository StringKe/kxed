use super::RaftEngine;
use crate::consensus::config::{ConsensusConfig, PeerConfig};
use crate::consensus::log_store::{LogStore, MemoryLogStore};
use crate::consensus::state_machine::KvStateMachine;
use crate::consensus::transport::{AppendEntriesReq, FaultNetwork};
use crate::consensus::types::LogEntry;
use std::net::SocketAddr;
use std::sync::Arc;
use tokio_util::sync::CancellationToken;

/// INV-02 回归保护：同任期乱序到达的旧 AppendEntries 心跳绝不能使 follower 的 `commit_index` 倒退。
#[tokio::test]
async fn reordered_append_entries_never_regresses_commit_index() {
    let config = ConsensusConfig {
        node_id: 2,
        peers: vec![
            PeerConfig::new(1, SocketAddr::from(([127, 0, 0, 1], 7001))),
            PeerConfig::new(3, SocketAddr::from(([127, 0, 0, 1], 7003))),
        ],
        ..ConsensusConfig::default()
    };
    let store = Arc::new(MemoryLogStore::new());
    let network = FaultNetwork::new(7);
    let transport = network.transport(2);
    let stop = CancellationToken::new();

    let (_engine, driver) = RaftEngine::build(
        config,
        KvStateMachine::new(),
        Arc::clone(&store),
        transport,
        stop,
    )
    .unwrap();
    let mut actor = driver.split().actor;

    let entries: Vec<LogEntry> = (1..=5).map(|idx| LogEntry::blank(idx, 1)).collect();
    let (resp, _) = actor.on_append_entries(AppendEntriesReq {
        term: 1,
        leader_id: 1,
        prev_log_index: 0,
        prev_log_term: 0,
        entries,
        leader_commit: 5,
    });
    assert!(resp.success);
    assert_eq!(actor.commit_index, 5);
    assert_eq!(actor.last_applied, 5);
    assert_eq!(store.last_log_id().unwrap().index, 5);

    // 同一任期携带更小 prev_log_index=2、空条目、leader_commit=6 的延迟心跳到达。
    let (stale_resp, _) = actor.on_append_entries(AppendEntriesReq {
        term: 1,
        leader_id: 1,
        prev_log_index: 2,
        prev_log_term: 1,
        entries: Vec::new(),
        leader_commit: 6,
    });
    assert!(stale_resp.success);

    assert_eq!(actor.commit_index, 5);
    assert!(actor.commit_index >= actor.last_applied);
}
