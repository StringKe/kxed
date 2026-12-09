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
    let (resp, _) = actor
        .on_append_entries(AppendEntriesReq {
            term: 1,
            leader_id: 1,
            prev_log_index: 0,
            prev_log_term: 0,
            entries,
            leader_commit: 5,
        })
        .await;
    assert!(resp.success);
    assert_eq!(actor.commit_index, 5);
    assert_eq!(actor.last_applied, 5);
    assert_eq!(store.last_log_id().unwrap().index, 5);

    // 同一任期携带更小 prev_log_index=2、空条目、leader_commit=6 的延迟心跳到达。
    let (stale_resp, _) = actor
        .on_append_entries(AppendEntriesReq {
            term: 1,
            leader_id: 1,
            prev_log_index: 2,
            prev_log_term: 1,
            entries: Vec::new(),
            leader_commit: 6,
        })
        .await;
    assert!(stale_resp.success);

    assert_eq!(actor.commit_index, 5);
    assert!(actor.commit_index >= actor.last_applied);
}

/// 属性测试：任意乱序、重复、截断或推进的 AppendEntries 序列下，`commit_index` 单调不减且始终 `>= last_applied`（对应 fix 6ce58768f）。
#[test]
fn proptest_append_entries_sequences_preserve_commit_index_monotonicity() {
    use crate::proptest_support::run_cases;

    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();

    run_cases(64, 0x6ce5_8768_0002, |rng, seed| {
        let config = ConsensusConfig {
            node_id: 2,
            peers: vec![
                PeerConfig::new(1, SocketAddr::from(([127, 0, 0, 1], 7001))),
                PeerConfig::new(3, SocketAddr::from(([127, 0, 0, 1], 7003))),
            ],
            ..ConsensusConfig::default()
        };
        let store = Arc::new(MemoryLogStore::new());
        let network = FaultNetwork::new(seed);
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

        let mut leader_term = 1u64;
        let mut leader_log: Vec<LogEntry> = Vec::new();
        let mut prev_commit = 0u64;
        let mut prev_applied = 0u64;

        let steps = rng.range(10, 35);
        for step in 0..steps {
            if rng.usize(6) == 0 {
                leader_term += 1;
            }
            if rng.bool() {
                let add = rng.range(1, 3);
                for _ in 0..add {
                    let next_idx = leader_log.len() as u64 + 1;
                    leader_log.push(LogEntry::blank(next_idx, leader_term));
                }
            }

            let max_prev = leader_log.len();
            let prev_log_index = rng.range(0, max_prev) as u64;
            let prev_log_term = if prev_log_index == 0 {
                0
            } else {
                leader_log[(prev_log_index - 1) as usize].term
            };

            let send_entries = if rng.bool() {
                Vec::new()
            } else {
                let start = prev_log_index as usize;
                let end = (start + rng.range(0, 4)).min(leader_log.len());
                leader_log[start..end].to_vec()
            };
            let leader_commit = rng.range(0, leader_log.len() + 3) as u64;
            let req_term = if rng.usize(8) == 0 && leader_term > 1 {
                leader_term - 1
            } else {
                leader_term
            };

            let _ = rt.block_on(actor.on_append_entries(AppendEntriesReq {
                term: req_term,
                leader_id: 1,
                prev_log_index,
                prev_log_term,
                entries: send_entries,
                leader_commit,
            }));

            assert!(
                actor.commit_index >= prev_commit,
                "seed={seed} step={step}: commit_index regressed from {prev_commit} to {}",
                actor.commit_index
            );
            assert!(
                actor.last_applied >= prev_applied,
                "seed={seed} step={step}: last_applied regressed from {prev_applied} to {}",
                actor.last_applied
            );
            assert!(
                actor.commit_index >= actor.last_applied,
                "seed={seed} step={step}: commit_index {} < last_applied {}",
                actor.commit_index,
                actor.last_applied
            );
            prev_commit = actor.commit_index;
            prev_applied = actor.last_applied;
        }
    });
}
