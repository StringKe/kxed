use super::RaftEngine;
use crate::consensus::config::{ConsensusConfig, PeerConfig};
use crate::consensus::log_store::{LogStore, MemoryLogStore};
use crate::consensus::state_machine::KvStateMachine;
use crate::consensus::transport::{AppendEntriesReq, FaultNetwork};
use crate::consensus::types::LogEntry;
use std::net::SocketAddr;
use std::sync::Arc;
use tokio_util::sync::CancellationToken;

/// INV-02 反例：同任期乱序到达的旧 AppendEntries 心跳会把 follower 的 `commit_index` 回退到 `last_applied` 之下。
#[tokio::test]
async fn counterexample_reordered_append_entries_regresses_commit_index() {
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

    // 正常收到任期 1 的 5 条日志并推进 commit_index 与 last_applied 至 5。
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

    // 同一任期一条携带更小 prev_log_index=2、空条目、leader_commit=6 的延迟心跳到达。
    let (stale_resp, _) = actor.on_append_entries(AppendEntriesReq {
        term: 1,
        leader_id: 1,
        prev_log_index: 2,
        prev_log_term: 1,
        entries: Vec::new(),
        leader_commit: 6,
    });
    assert!(stale_resp.success);

    // 反例证成：commit_index 从 5 倒退为 2，破坏单调性与 commit_index >= last_applied 不变量。
    assert_eq!(actor.commit_index, 2);
    assert!(actor.commit_index < actor.last_applied);
}
