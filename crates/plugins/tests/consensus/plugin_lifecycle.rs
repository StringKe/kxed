use kxed_core::SecretString;
use kxed_core::command::{ParsedArgs, command_registrations};
use kxed_core::plugin::LifecyclePhase;
use kxed_core::testing::PluginHarness;
use kxed_plugins::consensus::testing::{FaultNetwork, MemoryLogStore};
use kxed_plugins::consensus::{
    ClientRequestId, ConsensusConfig, ConsensusHandle, ConsensusPlugin, KvCommand, KvQuery,
    KvQueryResponse, KvResponse, KvStateMachine, NodeRole, PeerConfig,
};
use std::net::SocketAddr;
use std::sync::Arc;
use tempfile::TempDir;

#[tokio::test]
async fn standalone_plugin_full_lifecycle_and_state_machine_ops() {
    let dir = TempDir::new().unwrap();
    let cfg = ConsensusConfig::standalone(Some(dir.path().to_path_buf()));

    let mut running = PluginHarness::new()
        .plugin(ConsensusPlugin::new(KvStateMachine::new()).with_config(cfg))
        .boot()
        .await
        .unwrap();

    assert_eq!(running.lifecycle_phase(), LifecyclePhase::Ready);
    assert!(running.readiness().is_ready());
    assert!(
        running
            .status::<ConsensusPlugin<KvStateMachine>>()
            .unwrap()
            .ready
    );

    let handle = running
        .require_state::<ConsensusHandle<KvStateMachine>>()
        .unwrap();
    assert_eq!(handle.status().unwrap().role, NodeRole::Standalone);

    let prev = handle
        .propose_idempotent(
            KvCommand::Put {
                key: b"hello".to_vec(),
                value: b"world".to_vec(),
            },
            ClientRequestId::new(1, 1),
        )
        .await
        .unwrap();
    assert_eq!(prev, KvResponse::Previous(None));

    // 幂等重放不覆盖
    let replay = handle
        .propose_idempotent(
            KvCommand::Put {
                key: b"hello".to_vec(),
                value: b"other".to_vec(),
            },
            ClientRequestId::new(1, 1),
        )
        .await
        .unwrap();
    assert_eq!(replay, KvResponse::Previous(None));

    let read = handle
        .read(KvQuery::Get {
            key: b"hello".to_vec(),
        })
        .await
        .unwrap();
    assert_eq!(read, KvQueryResponse::Value(Some(b"world".to_vec())));

    let snap = handle.trigger_snapshot().await.unwrap();
    assert_eq!(snap.last_included_index, 1);

    let registration = command_registrations()
        .into_iter()
        .find(|reg| reg.path == ["consensus", "status"])
        .expect("consensus status command is registered");
    let parsed = (registration.parse)(&ParsedArgs::new()).unwrap();
    let status_out = (registration.run)(parsed, running.app().clone())
        .await
        .unwrap()
        .to_json();
    assert_eq!(status_out["node_id"], serde_json::json!(1));
    assert_eq!(status_out["mode"], serde_json::json!("standalone"));
    assert_eq!(status_out["role"], serde_json::json!("standalone"));
    assert_eq!(status_out["term"], serde_json::json!(1));
    assert_eq!(status_out["leader_id"], serde_json::json!(1));
    assert_eq!(status_out["commit_index"], serde_json::json!(1));
    assert_eq!(status_out["last_applied"], serde_json::json!(1));
    assert_eq!(status_out["last_snapshot_index"], serde_json::json!(1));
    assert_eq!(status_out["members"], serde_json::json!(["1"]));

    running.shutdown().await.unwrap();
    assert_eq!(running.lifecycle_phase(), LifecyclePhase::Stopped);
    assert!(running.state::<ConsensusHandle<KvStateMachine>>().is_none());
}

#[tokio::test]
async fn cluster_config_without_persistent_store_or_invalid_node_id_fails_closed() {
    // 1. 多节点模式未配置 data_dir 且未注入自定义 LogStore 必须 fail-closed
    let missing_store = ConsensusConfig::cluster(
        1,
        SocketAddr::from(([127, 0, 0, 1], 19001)),
        vec![PeerConfig::new(
            2,
            SocketAddr::from(([127, 0, 0, 1], 19002)),
        )],
        None,
    );
    let err = PluginHarness::new()
        .plugin(ConsensusPlugin::new(KvStateMachine::new()).with_config(missing_store))
        .boot()
        .await
        .err()
        .expect("cluster mode without persistent store must fail closed");
    assert!(
        err.to_string().contains("data_dir"),
        "unexpected error: {err}"
    );

    // 2. node_id = 0 非法，必须 fail-closed
    let invalid_id = ConsensusConfig::cluster(
        0,
        SocketAddr::from(([127, 0, 0, 1], 19001)),
        vec![],
        Some(std::path::PathBuf::from("/tmp/unused-consensus-test")),
    );
    let err = PluginHarness::new()
        .plugin(ConsensusPlugin::new(KvStateMachine::new()).with_config(invalid_id))
        .boot()
        .await
        .err()
        .expect("node_id=0 must fail closed");
    assert!(
        err.to_string().contains("node_id"),
        "unexpected error: {err}"
    );

    // 3. 多节点模式缺少 consensus.psk 必须 fail-closed
    let missing_psk = ConsensusConfig::cluster(
        1,
        SocketAddr::from(([127, 0, 0, 1], 19001)),
        vec![],
        Some(std::path::PathBuf::from("/tmp/unused-consensus-test")),
    );
    let err = PluginHarness::new()
        .plugin(ConsensusPlugin::new(KvStateMachine::new()).with_config(missing_psk))
        .boot()
        .await
        .err()
        .expect("cluster mode without psk must fail closed");
    assert!(
        err.to_string().contains("consensus.psk"),
        "unexpected error: {err}"
    );
}

#[tokio::test]
async fn cluster_plugin_with_custom_memory_store_and_transport_lifecycle() {
    let network = FaultNetwork::new(7);
    let mut cfg =
        ConsensusConfig::cluster(1, SocketAddr::from(([127, 0, 0, 1], 19101)), vec![], None);
    cfg.psk = Some(SecretString::from("test-cluster-psk"));

    let mut running = PluginHarness::new()
        .plugin(
            ConsensusPlugin::new(KvStateMachine::new())
                .with_config(cfg)
                .with_log_store(Arc::new(MemoryLogStore::new()))
                .with_transport(network.transport(1)),
        )
        .boot()
        .await
        .unwrap();

    assert_eq!(running.lifecycle_phase(), LifecyclePhase::Ready);

    let registration = command_registrations()
        .into_iter()
        .find(|reg| reg.path == ["consensus", "status"])
        .expect("consensus status command is registered");
    let parsed = (registration.parse)(&ParsedArgs::new()).unwrap();
    let status_out = (registration.run)(parsed, running.app().clone())
        .await
        .unwrap()
        .to_json();
    assert_eq!(status_out["node_id"], serde_json::json!(1));
    assert_eq!(status_out["mode"], serde_json::json!("cluster"));
    assert_eq!(status_out["members"], serde_json::json!(["1"]));
    assert_eq!(status_out["accepting_writes"], serde_json::json!(true));

    running.shutdown().await.unwrap();
    assert_eq!(running.lifecycle_phase(), LifecyclePhase::Stopped);
}

#[tokio::test]
async fn standalone_propose_batch_dedup_window_and_restart_replay() {
    let put = |value: u8| KvCommand::Put {
        key: b"key".to_vec(),
        value: vec![value],
    };
    let x = ClientRequestId::new(1, 1);
    let y = ClientRequestId::new(2, 1);

    for cap in [0usize, 1, 2, 10_000] {
        for batch in [false, true] {
            let dir = TempDir::new().unwrap();
            let mut cfg = ConsensusConfig::standalone(Some(dir.path().to_path_buf()));
            cfg.dedup_capacity = cap;
            cfg.snapshot_threshold = 0;

            let mut running = PluginHarness::new()
                .plugin(ConsensusPlugin::new(KvStateMachine::new()).with_config(cfg.clone()))
                .boot()
                .await
                .unwrap();
            let h = running
                .require_state::<ConsensusHandle<KvStateMachine>>()
                .unwrap();

            let replies = if batch {
                h.propose_batch(vec![
                    (put(b'A'), Some(x)),
                    (put(b'B'), Some(y)),
                    (put(b'A'), Some(x)),
                ])
                .await
                .unwrap()
            } else {
                vec![
                    h.propose_idempotent(put(b'A'), x).await.unwrap(),
                    h.propose_idempotent(put(b'B'), y).await.unwrap(),
                    h.propose_idempotent(put(b'A'), x).await.unwrap(),
                ]
            };

            let expect_dedup_hit = cap >= 2;
            let expected_value = if expect_dedup_hit { b'B' } else { b'A' };
            let expected_third_reply = if expect_dedup_hit {
                KvResponse::Previous(None)
            } else {
                KvResponse::Previous(Some(vec![b'B']))
            };
            assert_eq!(
                replies,
                vec![
                    KvResponse::Previous(None),
                    KvResponse::Previous(Some(vec![b'A'])),
                    expected_third_reply,
                ],
                "cap={cap} batch={batch}"
            );
            assert_eq!(
                h.read(KvQuery::Get {
                    key: b"key".to_vec()
                })
                .await
                .unwrap(),
                KvQueryResponse::Value(Some(vec![expected_value])),
                "cap={cap} batch={batch}"
            );
            let status = h.status().unwrap();
            assert_eq!(
                status.last_applied,
                if expect_dedup_hit { 2 } else { 3 },
                "cap={cap} batch={batch}"
            );
            running.shutdown().await.unwrap();

            // 重启并从 WAL 回放，确认状态机与去重窗口完全一致。
            let mut restarted = PluginHarness::new()
                .plugin(ConsensusPlugin::new(KvStateMachine::new()).with_config(cfg))
                .boot()
                .await
                .unwrap();
            let h2 = restarted
                .require_state::<ConsensusHandle<KvStateMachine>>()
                .unwrap();
            assert_eq!(
                h2.read(KvQuery::Get {
                    key: b"key".to_vec()
                })
                .await
                .unwrap(),
                KvQueryResponse::Value(Some(vec![expected_value])),
                "restart cap={cap} batch={batch}"
            );
            // 窗口内重复提交仍命中首次应答。
            let replay = h2.propose_idempotent(put(b'C'), x).await.unwrap();
            if expect_dedup_hit {
                assert_eq!(replay, KvResponse::Previous(None));
                assert_eq!(
                    h2.read(KvQuery::Get {
                        key: b"key".to_vec()
                    })
                    .await
                    .unwrap(),
                    KvQueryResponse::Value(Some(vec![b'B']))
                );
            }
            restarted.shutdown().await.unwrap();
        }
    }

    // 跨批淘汰：容量为 2 时，批内前两条新请求将淘汰旧窗口里的 x，因此同批第三条 x 必须重新执行。
    let dir = TempDir::new().unwrap();
    let mut cfg = ConsensusConfig::standalone(Some(dir.path().to_path_buf()));
    cfg.dedup_capacity = 2;
    let mut running = PluginHarness::new()
        .plugin(ConsensusPlugin::new(KvStateMachine::new()).with_config(cfg))
        .boot()
        .await
        .unwrap();
    let h = running
        .require_state::<ConsensusHandle<KvStateMachine>>()
        .unwrap();
    let w = ClientRequestId::new(3, 1);
    let z = ClientRequestId::new(4, 1);
    h.propose_batch(vec![(put(b'A'), Some(x)), (put(b'W'), Some(w))])
        .await
        .unwrap();
    let replies = h
        .propose_batch(vec![
            (put(b'B'), Some(y)),
            (put(b'Z'), Some(z)),
            (put(b'A'), Some(x)),
        ])
        .await
        .unwrap();
    assert_eq!(replies[2], KvResponse::Previous(Some(vec![b'Z'])));
    assert_eq!(
        h.read(KvQuery::Get {
            key: b"key".to_vec()
        })
        .await
        .unwrap(),
        KvQueryResponse::Value(Some(vec![b'A']))
    );
    running.shutdown().await.unwrap();
}
