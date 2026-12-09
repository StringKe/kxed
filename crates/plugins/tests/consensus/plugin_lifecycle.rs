use kxed_core::command::{command_registrations, ParsedArgs};
use kxed_core::plugin::LifecyclePhase;
use kxed_core::testing::PluginHarness;
use kxed_core::SecretString;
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
