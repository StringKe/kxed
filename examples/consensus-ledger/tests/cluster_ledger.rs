mod common;

use common::{boot_cluster_node, lookup_account_linearizable, reserve_local_addr, wait_for_leader};
use kxed::plugins::consensus::{ClientRequestId, ConsensusConfig, NodeId, NodeRole};
use kxed::testing::TestApp;
use kxed_example_consensus_ledger::ledger::{
    AccountView, CreateAccountRequest, LedgerCommand, LedgerResponse, Transfer,
    TransferRejectReason,
};
use kxed_example_consensus_ledger::{build_app, NodeStatusResponse};
use std::collections::HashMap;
use std::net::SocketAddr;
use std::time::Duration;
use tempfile::TempDir;

#[tokio::test]
async fn standalone_http_ledger_batch_transfers_and_snapshot() {
    let dir = TempDir::new().unwrap();
    let cfg = ConsensusConfig::standalone(Some(dir.path().to_path_buf()));
    let app = TestApp::start(build_app(Some(cfg)))
        .await
        .expect("start standalone ledger TestApp");

    // 1. 通过 HTTP 创建账户 1（初始余额 1000）与账户 2（初始余额 0）
    let resp = app
        .post("/accounts")
        .json(&serde_json::json!({
            "id": 1,
            "ledger": 1,
            "initial_balance": 1000,
            "client_id": 7,
            "request_seq": 1
        }))
        .await;
    assert_eq!(resp.status(), 201);
    let acct1: AccountView = resp.json();
    assert_eq!(acct1.balance, 1000);

    let resp = app
        .post("/accounts")
        .json(&serde_json::json!({
            "id": 2,
            "ledger": 1,
            "initial_balance": 0
        }))
        .await;
    assert_eq!(resp.status(), 201);

    // 2. 批量原子转账成功（两笔合计 350）
    let resp = app
        .post("/transfers")
        .json(&serde_json::json!({
            "atomic": true,
            "transfers": [
                { "id": 101, "debit_account_id": 1, "credit_account_id": 2, "ledger": 1, "amount": 200 },
                { "id": 102, "debit_account_id": 1, "credit_account_id": 2, "ledger": 1, "amount": 150 }
            ]
        }))
        .await;
    assert_eq!(resp.status(), 200);
    let body: serde_json::Value = resp.json();
    assert_eq!(body["applied"], 2);

    // 3. 余额不足整批原子拒绝（返回 422，零部分扣款）
    let resp = app
        .post("/transfers")
        .json(&serde_json::json!({
            "atomic": true,
            "transfers": [
                { "id": 103, "debit_account_id": 1, "credit_account_id": 2, "ledger": 1, "amount": 100 },
                { "id": 104, "debit_account_id": 1, "credit_account_id": 2, "ledger": 1, "amount": 900 }
            ]
        }))
        .await;
    assert_eq!(resp.status(), 422);
    let body: serde_json::Value = resp.json();
    assert_eq!(body["failed_index"], 1);
    assert_eq!(body["reason"], "insufficient_funds");

    // 4. 线性一致读余额，确认未受失败批次污染
    let acct1: AccountView = app.get("/accounts/1").await.json();
    let acct2: AccountView = app.get("/accounts/2").await.json();
    assert_eq!(acct1.balance, 650);
    assert_eq!(acct2.balance, 350);

    // 5. 检查节点状态与主动触发快照
    let status: NodeStatusResponse = app.get("/status").await.json();
    assert_eq!(status.role, NodeRole::Standalone);
    let snap: serde_json::Value = app.post("/snapshot").await.json();
    assert!(snap["last_included_index"].as_u64().unwrap() >= 3);

    app.shutdown().await.unwrap();
}

#[tokio::test]
async fn three_node_cluster_atomic_transfers_and_linearizable_reads() {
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

    let leader_id = wait_for_leader(&nodes, None, Duration::from_secs(5)).await;
    let follower_id = [1, 2, 3].into_iter().find(|&id| id != leader_id).unwrap();

    // 在 Leader 上创建 3 个账户
    let init_results = nodes[&leader_id]
        .handle
        .propose_batch(vec![
            (
                LedgerCommand::CreateAccount(CreateAccountRequest {
                    id: 10,
                    ledger: 1,
                    initial_balance: 500,
                    allow_overdraft: false,
                }),
                Some(ClientRequestId::new(1, 1)),
            ),
            (
                LedgerCommand::CreateAccount(CreateAccountRequest {
                    id: 20,
                    ledger: 1,
                    initial_balance: 200,
                    allow_overdraft: false,
                }),
                Some(ClientRequestId::new(1, 2)),
            ),
            (
                LedgerCommand::CreateAccount(CreateAccountRequest {
                    id: 30,
                    ledger: 1,
                    initial_balance: 0,
                    allow_overdraft: false,
                }),
                Some(ClientRequestId::new(1, 3)),
            ),
        ])
        .await
        .expect("create accounts batch");
    assert_eq!(init_results.len(), 3);

    // 批量原子转账成功：10 -> 20 (150), 20 -> 30 (300)
    let ok_batch = nodes[&leader_id]
        .handle
        .propose(LedgerCommand::CreateTransfers {
            atomic: true,
            transfers: vec![
                Transfer {
                    id: 1001,
                    debit_account_id: 10,
                    credit_account_id: 20,
                    ledger: 1,
                    amount: 150,
                },
                Transfer {
                    id: 1002,
                    debit_account_id: 20,
                    credit_account_id: 30,
                    ledger: 1,
                    amount: 300,
                },
            ],
        })
        .await
        .expect("atomic batch transfers");
    assert!(matches!(
        ok_batch,
        LedgerResponse::TransfersCommitted { applied: 2, .. }
    ));

    // 余额不足整批原子拒绝：10 余额为 350，第一笔 200 可过、第二笔 200 超出，必须整批回滚
    let rejected_batch = nodes[&leader_id]
        .handle
        .propose(LedgerCommand::CreateTransfers {
            atomic: true,
            transfers: vec![
                Transfer {
                    id: 1003,
                    debit_account_id: 10,
                    credit_account_id: 30,
                    ledger: 1,
                    amount: 200,
                },
                Transfer {
                    id: 1004,
                    debit_account_id: 10,
                    credit_account_id: 30,
                    ledger: 1,
                    amount: 200,
                },
            ],
        })
        .await
        .expect("rejected atomic batch");
    assert_eq!(
        rejected_batch,
        LedgerResponse::TransfersBatchRejected {
            failed_index: 1,
            transfer_id: 1004,
            reason: TransferRejectReason::InsufficientFunds,
        }
    );

    // 逐条模式：第一笔成功（10 -> 30: 50），第二笔余额不足被拒（10 -> 30: 500）
    let partial = nodes[&leader_id]
        .handle
        .propose(LedgerCommand::CreateTransfers {
            atomic: false,
            transfers: vec![
                Transfer {
                    id: 1005,
                    debit_account_id: 10,
                    credit_account_id: 30,
                    ledger: 1,
                    amount: 50,
                },
                Transfer {
                    id: 1006,
                    debit_account_id: 10,
                    credit_account_id: 30,
                    ledger: 1,
                    amount: 500,
                },
            ],
        })
        .await
        .expect("per-item transfers");
    match partial {
        LedgerResponse::TransfersCommitted { applied, outcomes } => {
            assert_eq!(applied, 1);
            assert!(outcomes[0].applied);
            assert!(!outcomes[1].applied);
            assert_eq!(
                outcomes[1].reason,
                Some(TransferRejectReason::InsufficientFunds)
            );
        }
        other => panic!("unexpected response: {other:?}"),
    }

    // 在 Leader 与 Follower 上分别执行线性一致读，验证余额完全一致且总额守恒（300 + 50 + 350 = 700）
    for node_id in [leader_id, follower_id] {
        let a10 = lookup_account_linearizable(&nodes[&node_id].handle, 10)
            .await
            .unwrap();
        let a20 = lookup_account_linearizable(&nodes[&node_id].handle, 20)
            .await
            .unwrap();
        let a30 = lookup_account_linearizable(&nodes[&node_id].handle, 30)
            .await
            .unwrap();
        assert_eq!(a10.balance, 300);
        assert_eq!(a20.balance, 50);
        assert_eq!(a30.balance, 350);
        assert_eq!(a10.balance + a20.balance + a30.balance, 700);
    }

    for (_, mut node) in nodes {
        node.harness.shutdown().await.unwrap();
    }
}
