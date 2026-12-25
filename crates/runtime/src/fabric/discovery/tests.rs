use super::*;
use crate::fabric::config::{FabricMembershipBackend, FabricSettings};
use crate::fabric::handle::{CountingHandler, EchoHandler, FabricHandle};
use crate::fabric::membership::{MembershipBackend, StaticMembership, StaticPeer};
use crate::fabric::types::{Dest, KIND_EVENT, NodeId, ProcessCapabilities};
use bytes::Bytes;
use parking_lot::Mutex;
use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};

#[tokio::test]
async fn static_peer_discovery_reports_configured_addresses() {
    let addr_a: SocketAddr = "127.0.0.1:7901".parse().unwrap();
    let addr_b: SocketAddr = "127.0.0.1:7902".parse().unwrap();
    let discovery =
        StaticPeerDiscovery::new([addr_a, addr_b]).with_refresh_interval(Duration::from_millis(10));
    let (ctx, cancel) = DiscoveryCtx::standalone(
        NodeId(1),
        "test-cluster",
        Some("127.0.0.1:7900".parse().unwrap()),
        Duration::from_millis(50),
    );
    assert_eq!(discovery.name(), "static-peers");
    assert_eq!(
        discovery.discover(&ctx).await.unwrap(),
        vec![addr_a, addr_b]
    );

    let (sink, mut rx) = PeerSink::channel();
    let task = tokio::spawn(async move {
        discovery.run(ctx, sink).await;
    });
    let first = tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, rx.recv())
        .await
        .expect("received first addr")
        .unwrap();
    let second = tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, rx.recv())
        .await
        .expect("received second addr")
        .unwrap();
    assert_eq!(vec![first, second], vec![addr_a, addr_b]);
    cancel.cancel();
    tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, task)
        .await
        .expect("discovery loop exited after cancel")
        .unwrap();
}

struct InMemoryStorageClient {
    records: Mutex<HashMap<(String, String), SocketAddr>>,
    removed: AtomicUsize,
}

impl InMemoryStorageClient {
    fn new() -> Self {
        Self {
            records: Mutex::new(HashMap::new()),
            removed: AtomicUsize::new(0),
        }
    }
}

#[async_trait]
impl StorageDiscoveryClient for InMemoryStorageClient {
    async fn sync_peer_seed(
        &self,
        cluster_id: &str,
        node_hex: &str,
        gossip_addr: SocketAddr,
        _ttl: Duration,
    ) -> anyhow::Result<Vec<SocketAddr>> {
        let mut map = self.records.lock();
        map.insert((cluster_id.to_owned(), node_hex.to_owned()), gossip_addr);
        Ok(map
            .iter()
            .filter(|((c, n), _)| c == cluster_id && n != node_hex)
            .map(|(_, addr)| *addr)
            .collect())
    }

    async fn remove_peer_seed(&self, cluster_id: &str, node_hex: &str) {
        self.records
            .lock()
            .remove(&(cluster_id.to_owned(), node_hex.to_owned()));
        self.removed.fetch_add(1, Ordering::SeqCst);
    }
}

#[tokio::test]
async fn storage_discovery_syncs_peers_and_cleans_up_on_cancel() {
    let client = Arc::new(InMemoryStorageClient::new());
    let peer_addr: SocketAddr = "127.0.0.1:7902".parse().unwrap();
    client
        .records
        .lock()
        .insert(("cluster-a".to_owned(), NodeId(2).hex()), peer_addr);

    let discovery = StorageDiscovery::new(client.clone())
        .with_ttl(Duration::from_secs(10))
        .with_intervals(Duration::from_millis(10), Duration::from_millis(50));
    let (ctx, cancel) = DiscoveryCtx::standalone(
        NodeId(1),
        "cluster-a",
        Some("127.0.0.1:7901".parse().unwrap()),
        Duration::from_millis(10),
    );
    let (sink, mut rx) = PeerSink::channel();
    let task = tokio::spawn(async move {
        discovery.run(ctx, sink).await;
    });

    let found = tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, rx.recv())
        .await
        .expect("storage discovery emitted peer")
        .unwrap();
    assert_eq!(found, peer_addr);
    assert!(
        client
            .records
            .lock()
            .contains_key(&("cluster-a".to_owned(), NodeId(1).hex()))
    );

    cancel.cancel();
    tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, task)
        .await
        .expect("storage discovery stopped")
        .unwrap();
    assert_eq!(client.removed.load(Ordering::SeqCst), 1);
    assert!(
        !client
            .records
            .lock()
            .contains_key(&("cluster-a".to_owned(), NodeId(1).hex()))
    );
}

/// 验证通过 `FabricBuilder::with_discovery` 注入自定义发现器后，能够把候选地址投递到成员面并触发 `hint_peer`。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn custom_discovery_injected_via_builder_feeds_membership_hints() {
    let hinted_addr: SocketAddr = "127.0.0.1:19999".parse().unwrap();
    let backend = Arc::new(StaticMembership::new(NodeId(10), []));
    let discovery =
        StaticPeerDiscovery::new([hinted_addr]).with_refresh_interval(Duration::from_millis(15));

    let mut cfg = FabricSettings::with_ephemeral_ports().unwrap();
    cfg.node_id = NodeId(10);
    cfg.membership_backend = FabricMembershipBackend::Static;

    let handle = FabricHandle::builder(cfg, CountingHandler::new())
        .with_membership_arc(backend.clone())
        .with_discovery(discovery)
        .boot()
        .await
        .unwrap();

    assert_eq!(handle.membership_backend(), FabricMembershipBackend::Static);
    assert!(handle.gossip_bound().is_none());
    assert!(handle.cluster_bound().is_some());

    tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, async {
        while !backend.hinted_peers().contains(&hinted_addr) {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("custom discovery did not hint peer into membership backend");

    handle.shutdown().await;
    assert!(backend.is_closed());
}

/// 验证两个使用 `StaticMembership`（无 UDP）的 `FabricHandle` 可以建立加密 TCP 会话并完成跨节点 `ask`。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn static_membership_nodes_form_tcp_session_without_udp() {
    let backend_a = Arc::new(StaticMembership::new(NodeId(101), []));
    let backend_b = Arc::new(StaticMembership::new(NodeId(102), []));

    let make_cfg = |id: u128| {
        let mut cfg = FabricSettings::with_ephemeral_ports().unwrap();
        cfg.node_id = NodeId(id);
        cfg.generation = 1;
        cfg.capabilities = ProcessCapabilities::ALL;
        cfg.membership_backend = FabricMembershipBackend::Static;
        cfg.placement_quorum = 2;
        cfg
    };

    let node_a = FabricHandle::builder(make_cfg(101), Arc::new(EchoHandler))
        .with_membership_arc(backend_a.clone())
        .boot()
        .await
        .unwrap();
    let node_b = FabricHandle::builder(make_cfg(102), Arc::new(EchoHandler))
        .with_membership_arc(backend_b.clone())
        .boot()
        .await
        .unwrap();

    assert!(node_a.gossip_bound().is_none());
    assert!(node_b.gossip_bound().is_none());

    let addr_a = node_a.cluster_advertise().unwrap();
    let addr_b = node_b.cluster_advertise().unwrap();
    backend_a.upsert_peer(StaticPeer::new(NodeId(102), addr_b));
    backend_b.upsert_peer(StaticPeer::new(NodeId(101), addr_a));

    tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, async {
        while !node_a.is_peer_accepting(NodeId(102)) || !node_b.is_peer_accepting(NodeId(101)) {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("static membership pair did not establish TCP session");

    let reply = node_a
        .ask(
            Dest::Node(NodeId(102)),
            KIND_EVENT,
            Bytes::from_static(b"hello-static"),
            Duration::from_secs(2),
        )
        .await
        .expect("ask over static membership session");
    assert_eq!(reply, Bytes::from_static(b"hello-static"));

    node_a.shutdown().await;
    node_b.shutdown().await;
}

/// 验证当 `MembershipBackend::supports_ephemeral_kv()` 返回 `false` 时，mesh_loop 不写入高频软状态键 `queue_depth` / `conn_count`，仍正常写入控制面键。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn backend_without_ephemeral_kv_skips_high_frequency_load_writes() {
    let backend = Arc::new(StaticMembership::new(NodeId(201), []));
    assert!(!backend.supports_ephemeral_kv());

    let mut cfg = FabricSettings::with_ephemeral_ports().unwrap();
    cfg.node_id = NodeId(201);
    cfg.membership_backend = FabricMembershipBackend::Static;

    let handle = FabricHandle::builder(cfg, CountingHandler::new())
        .with_membership_arc(backend.clone())
        .boot()
        .await
        .unwrap();

    handle.set_queue_depth(42);
    handle.set_connection_count(17);

    tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, async {
        while backend.local_kv("accepting").is_none() || backend.local_kv("work_intake").is_none() {
            tokio::time::sleep(Duration::from_millis(15)).await;
        }
    })
    .await
    .expect("control-plane kv keys were not written to StaticMembership");

    // 再经过至少两个 mesh tick，确认高频负载键始终不会被写入。
    tokio::time::sleep(Duration::from_millis(250)).await;
    assert_eq!(backend.local_kv("queue_depth"), None);
    assert_eq!(backend.local_kv("conn_count"), None);
    assert_eq!(backend.local_kv("accepting").as_deref(), Some("true"));

    handle.shutdown().await;
    assert!(backend.is_closed());
}

struct EphemeralKvRecordingBackend {
    node_id: NodeId,
    kvs: parking_lot::RwLock<std::collections::BTreeMap<String, String>>,
}

impl EphemeralKvRecordingBackend {
    fn new(node_id: NodeId) -> Self {
        Self {
            node_id,
            kvs: parking_lot::RwLock::new(std::collections::BTreeMap::new()),
        }
    }

    fn kv(&self, key: &str) -> Option<String> {
        self.kvs.read().get(key).cloned()
    }
}

#[async_trait]
impl crate::fabric::membership::MembershipBackend for EphemeralKvRecordingBackend {
    fn name(&self) -> &'static str {
        "ephemeral-recording"
    }

    fn local_id(&self) -> NodeId {
        self.node_id
    }

    fn live_peers(&self) -> crate::fabric::membership::LivePeerSnapshot {
        crate::fabric::membership::LivePeerSnapshot {
            peers: Vec::new(),
            observed_nodes: 1,
            gossip_stats: None,
        }
    }

    async fn set_kv(&self, key: &str, value: &str) {
        self.kvs.write().insert(key.to_owned(), value.to_owned());
    }

    async fn hint_peer(&self, _addr: SocketAddr) -> anyhow::Result<()> {
        Ok(())
    }

    async fn shutdown_by(&self, _deadline: std::time::Instant) -> (anyhow::Result<()>, bool) {
        (Ok(()), true)
    }

    fn abort(&self) {}
}

/// 验证默认 `supports_ephemeral_kv() == true` 的后端仍正常接收 `queue_depth` 与 `conn_count`。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn backend_with_ephemeral_kv_receives_load_writes() {
    let backend = Arc::new(EphemeralKvRecordingBackend::new(NodeId(202)));
    assert!(backend.supports_ephemeral_kv());

    let mut cfg = FabricSettings::with_ephemeral_ports().unwrap();
    cfg.node_id = NodeId(202);

    let handle = FabricHandle::builder(cfg, CountingHandler::new())
        .with_membership_arc(backend.clone())
        .boot()
        .await
        .unwrap();

    handle.set_queue_depth(9);
    handle.set_connection_count(5);

    tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, async {
        while backend.kv("queue_depth").as_deref() != Some("9")
            || backend.kv("conn_count").as_deref() != Some("5")
        {
            tokio::time::sleep(Duration::from_millis(15)).await;
        }
    })
    .await
    .expect("ephemeral kv keys were not written when supports_ephemeral_kv() is true");

    handle.shutdown().await;
}
