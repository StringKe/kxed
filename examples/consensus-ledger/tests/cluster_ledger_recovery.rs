mod common;

use common::{boot_cluster_node, lookup_account_linearizable, reserve_local_addr, wait_for_leader};
use kxed::plugins::consensus::NodeId;
use kxed_example_consensus_ledger::ledger::{
    CreateAccountRequest, LedgerCommand, LedgerQuery, LedgerQueryResponse, LedgerResponse, Transfer,
};
use std::collections::HashMap;
use std::net::SocketAddr;
use std::time::Duration;
use tempfile::TempDir;

const FOLLOWER_CATCHUP_TIMEOUT: Duration = Duration::from_secs(8);

#[tokio::test]
async fn three_node_cluster_leader_failover_preserves_all_entries() {
    let dirs: HashMap<NodeId, TempDir> = [1, 2, 3]
        .into_iter()
        .map(|id| (id, TempDir::new().unwrap()))
        .collect();
    let addrs: HashMap<NodeId, SocketAddr> = [1, 2, 3]
        .into_iter()
        .map(|id| (id, reserve_local_addr()))
        .collect();

    let mut nodes = HashMap::new();
    for id in [1, 2, 3] {
        nodes.insert(
            id,
            boot_cluster_node(id, &addrs, dirs[&id].path(), 1_000).await,
        );
    }

    let old_leader = wait_for_leader(&nodes, None, Duration::from_secs(5)).await;

    // 写入账户并执行一笔转账
    nodes[&old_leader]
        .handle
        .propose_batch(vec![
            (
                LedgerCommand::CreateAccount(CreateAccountRequest {
                    id: 1,
                    ledger: 1,
                    initial_balance: 10_000,
                    allow_overdraft: false,
                }),
                None,
            ),
            (
                LedgerCommand::CreateAccount(CreateAccountRequest {
                    id: 2,
                    ledger: 1,
                    initial_balance: 0,
                    allow_overdraft: false,
                }),
                None,
            ),
            (
                LedgerCommand::CreateTransfers {
                    atomic: true,
                    transfers: vec![Transfer {
                        id: 5001,
                        debit_account_id: 1,
                        credit_account_id: 2,
                        ledger: 1,
                        amount: 4_000,
                    }],
                },
                None,
            ),
        ])
        .await
        .expect("commit before failover");

    // 模拟 Leader 宕机
    let mut crashed_leader = nodes.remove(&old_leader).unwrap();
    crashed_leader.harness.shutdown().await.unwrap();

    // 等待剩余 2 节点自动切主
    let new_leader = wait_for_leader(&nodes, Some(old_leader), Duration::from_secs(6)).await;
    assert_ne!(new_leader, old_leader);

    // 验证新 Leader 不丢账
    let a1 = lookup_account_linearizable(&nodes[&new_leader].handle, 1)
        .await
        .unwrap();
    let a2 = lookup_account_linearizable(&nodes[&new_leader].handle, 2)
        .await
        .unwrap();
    assert_eq!(a1.balance, 6_000);
    assert_eq!(a2.balance, 4_000);

    // 切主后继续写入新转账成功
    let after_failover = nodes[&new_leader]
        .handle
        .propose(LedgerCommand::CreateTransfers {
            atomic: true,
            transfers: vec![Transfer {
                id: 5002,
                debit_account_id: 1,
                credit_account_id: 2,
                ledger: 1,
                amount: 1_500,
            }],
        })
        .await
        .expect("propose on new leader");
    assert!(matches!(
        after_failover,
        LedgerResponse::TransfersCommitted { applied: 1, .. }
    ));

    let a1_after = lookup_account_linearizable(&nodes[&new_leader].handle, 1)
        .await
        .unwrap();
    let a2_after = lookup_account_linearizable(&nodes[&new_leader].handle, 2)
        .await
        .unwrap();
    assert_eq!(a1_after.balance, 4_500);
    assert_eq!(a2_after.balance, 5_500);

    for (_, mut node) in nodes {
        node.harness.shutdown().await.unwrap();
    }
}

#[tokio::test]
async fn follower_restart_catches_up_via_snapshot_and_log_replay() {
    let dirs: HashMap<NodeId, TempDir> = [1, 2, 3]
        .into_iter()
        .map(|id| (id, TempDir::new().unwrap()))
        .collect();
    let addrs: HashMap<NodeId, SocketAddr> = [1, 2, 3]
        .into_iter()
        .map(|id| (id, reserve_local_addr()))
        .collect();

    // 调低 snapshot_threshold 以便在停机期间触发快照与前缀日志清理
    let mut nodes = HashMap::new();
    for id in [1, 2, 3] {
        nodes.insert(id, boot_cluster_node(id, &addrs, dirs[&id].path(), 8).await);
    }

    let leader_id = wait_for_leader(&nodes, None, Duration::from_secs(5)).await;
    let follower_id = [1, 2, 3].into_iter().find(|&id| id != leader_id).unwrap();

    // 先创建两个账户，确保 3 节点都落盘
    nodes[&leader_id]
        .handle
        .propose_batch(vec![
            (
                LedgerCommand::CreateAccount(CreateAccountRequest {
                    id: 100,
                    ledger: 1,
                    initial_balance: 100_000,
                    allow_overdraft: false,
                }),
                None,
            ),
            (
                LedgerCommand::CreateAccount(CreateAccountRequest {
                    id: 200,
                    ledger: 1,
                    initial_balance: 0,
                    allow_overdraft: false,
                }),
                None,
            ),
        ])
        .await
        .expect("create initial accounts");

    // 停止一个 Follower
    let mut stopped = nodes.remove(&follower_id).unwrap();
    stopped.harness.shutdown().await.unwrap();

    // 停机期间在剩余 2 节点上写入 15 笔转账并触发快照压缩（清理前缀日志）
    for seq in 1..=15u64 {
        let resp = nodes[&leader_id]
            .handle
            .propose(LedgerCommand::CreateTransfers {
                atomic: true,
                transfers: vec![Transfer {
                    id: 9_000 + seq,
                    debit_account_id: 100,
                    credit_account_id: 200,
                    ledger: 1,
                    amount: 100,
                }],
            })
            .await
            .expect("commit transfer while follower is down");
        assert!(matches!(
            resp,
            LedgerResponse::TransfersCommitted { applied: 1, .. }
        ));
    }

    let snap_meta = nodes[&leader_id]
        .handle
        .trigger_snapshot()
        .await
        .expect("trigger snapshot on leader");
    assert!(snap_meta.last_included_index >= 15);

    // 快照后再追加 3 笔新日志，同时覆盖 InstallSnapshot + AppendEntries 尾日志追赶
    for seq in 16..=18u64 {
        let resp = nodes[&leader_id]
            .handle
            .propose(LedgerCommand::CreateTransfers {
                atomic: true,
                transfers: vec![Transfer {
                    id: 9_000 + seq,
                    debit_account_id: 100,
                    credit_account_id: 200,
                    ledger: 1,
                    amount: 100,
                }],
            })
            .await
            .expect("commit post-snapshot transfer");
        assert!(matches!(
            resp,
            LedgerResponse::TransfersCommitted { applied: 1, .. }
        ));
    }

    // 从原 WAL 目录重启 Follower，验证其通过快照安装 + 日志追赶恢复至最新余额
    let restarted = boot_cluster_node(follower_id, &addrs, dirs[&follower_id].path(), 8).await;
    nodes.insert(follower_id, restarted);

    let deadline = tokio::time::Instant::now() + FOLLOWER_CATCHUP_TIMEOUT;
    loop {
        if let Ok(LedgerQueryResponse::Account(Some(a200))) = nodes[&follower_id]
            .handle
            .read(LedgerQuery::LookupAccount { id: 200 })
            .await
        {
            if a200.balance == 1_800 {
                let a100 = lookup_account_linearizable(&nodes[&follower_id].handle, 100)
                    .await
                    .unwrap();
                assert_eq!(a100.balance, 98_200);
                break;
            }
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "restarted follower did not catch up via snapshot + log replay"
        );
        tokio::time::sleep(Duration::from_millis(40)).await;
    }

    let follower_status = nodes[&follower_id].handle.status().unwrap();
    assert!(
        follower_status.last_snapshot_index >= snap_meta.last_included_index,
        "expected follower to install leader snapshot (got {}, leader snapshot {})",
        follower_status.last_snapshot_index,
        snap_meta.last_included_index
    );

    for (_, mut node) in nodes {
        node.harness.shutdown().await.unwrap();
    }
}
