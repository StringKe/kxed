use super::*;
use kxed_core::SecretString;

const ALPHA: &str = "cluster-secret-alpha-0123456789abcdef";
const BETA: &str = "cluster-secret-beta-0123456789abcdef";

fn psk_config(node: u128, cluster: &str, psk: &str) -> FabricConfig {
    let mut config = controlled_config(node, cluster);
    config.psk = Some(SecretString::from(psk));
    config
}

async fn wait_until(label: &str, condition: impl Fn() -> bool) {
    tokio::time::timeout(Duration::from_secs(10), async {
        while !condition() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("{label}"));
}

/// PSK 部署的端到端合同：gossip kv 带 MAC 后成员仍能收敛，TCP 握手带角色与
/// 连接绑定后 mesh 仍能形成，ask 正常往返。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_psk_pair_forms_a_mesh_and_completes_an_ask() {
    let secret = ALPHA;
    let larger = FabricHandle::boot(
        psk_config(200, "psk-mesh-contract", secret),
        Arc::new(EchoHandler),
    )
    .await
    .expect("psk acceptor");
    let mut smaller_config = psk_config(100, "psk-mesh-contract", secret);
    smaller_config.seeds = vec![larger.gossip_advertise().expect("gossip").to_string()];
    smaller_config.placement_quorum = 2;
    let smaller = FabricHandle::boot(smaller_config, Arc::new(EchoHandler))
        .await
        .expect("psk dialer");
    wait_for_pair(&smaller, &larger).await;

    let reply = smaller
        .ask(
            Dest::Node(larger.local_id()),
            40,
            Bytes::from_static(b"psk"),
            Duration::from_secs(5),
        )
        .await
        .expect("psk ask");
    assert_eq!(reply, Bytes::from_static(b"psk"));
    assert_eq!(smaller.metrics().auth_reject.load(Ordering::Relaxed), 0);
    assert_eq!(larger.metrics().auth_reject.load(Ordering::Relaxed), 0);
    assert_eq!(
        larger.metrics().gossip_auth_reject.load(Ordering::Relaxed),
        0
    );

    smaller.shutdown().await;
    larger.shutdown().await;
}

/// PSK 不一致或加入方缺 PSK 的进程互相不可见：gossip 的 cluster_id 与 kv MAC 都
/// 不成立，双方的成员视图各自只有自己；被当作 seed 的一侧把这类报文计入
/// `gossip_auth_reject`，告警因此能发现密钥不一致。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_mismatched_or_missing_psk_node_never_joins_and_the_seed_counts_it() {
    for (cluster, joiner_psk) in [
        ("psk-split-contract", Some(BETA)),
        ("psk-missing-contract", None),
    ] {
        let larger = FabricHandle::boot(psk_config(200, cluster, ALPHA), CountingHandler::new())
            .await
            .expect("psk acceptor");
        let mut smaller_config = controlled_config(100, cluster);
        smaller_config.psk = joiner_psk.map(SecretString::from);
        smaller_config.seeds = vec![larger.gossip_advertise().expect("gossip").to_string()];
        smaller_config.placement_quorum = 2;
        let smaller = FabricHandle::boot(smaller_config, CountingHandler::new())
            .await
            .expect("joiner");

        wait_until("the seed counts the mismatched gossip", || {
            larger.metrics().gossip_auth_reject.load(Ordering::Relaxed) > 0
        })
        .await;
        tokio::time::sleep(Duration::from_secs(2)).await;
        assert_eq!(smaller.live_nodes(), vec![smaller.local_id()]);
        assert_eq!(larger.live_nodes(), vec![larger.local_id()]);
        assert_eq!(smaller.session_count(), 0);
        assert_eq!(larger.session_count(), 0);

        smaller.shutdown().await;
        larger.shutdown().await;
    }
}

/// 不持 PSK 的一方即使知道带后缀的 cluster_id，它的 gossip 也在报文层被丢弃：读不到
/// 任何成员 kv，也就无从构造删除 `fabric_addr` 或钉高版本的 delta。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_peer_without_the_psk_learns_no_member_state_from_gossip() {
    use chitchat::transport::UdpTransport;
    use chitchat::{
        spawn_chitchat, ChitchatConfig, ChitchatId, FailureDetectorConfig, ProtocolVersion,
    };

    let (cluster, secret) = ("psk-packet-contract", ALPHA);
    let member = FabricHandle::boot(psk_config(600, cluster, secret), CountingHandler::new())
        .await
        .expect("psk member");
    let key = crate::auth::AuthKey::from_secret(&SecretString::from(secret));
    let listen: std::net::SocketAddr = "127.0.0.1:0".parse().unwrap();
    let outsider = spawn_chitchat(
        ChitchatConfig {
            chitchat_id: ChitchatId::new("outsider".to_owned(), 1, listen),
            cluster_id: crate::membership::gossip_cluster_id(cluster, Some(&key)),
            gossip_interval: Duration::from_millis(50),
            listen_addr: listen,
            seed_nodes: vec![member.gossip_advertise().expect("gossip").to_string()],
            failure_detector_config: FailureDetectorConfig::default(),
            marked_for_deletion_grace_period: Duration::from_secs(60),
            catchup_callback: None,
            extra_liveness_predicate: None,
            protocol_version: ProtocolVersion::V0,
        },
        Vec::new(),
        &UdpTransport,
    )
    .await
    .expect("outsider gossip");

    tokio::time::sleep(Duration::from_secs(2)).await;
    let known = outsider.chitchat().lock().await.node_states().len();
    assert_eq!(
        known, 1,
        "the outsider learned member state without the PSK"
    );
    assert_eq!(member.live_nodes(), vec![member.local_id()]);

    outsider.shutdown().await.unwrap();
    member.shutdown().await;
}

/// accept 侧：任何不持 PSK 的对端完成不了握手，并计入 auth_reject。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_inbound_handshake_without_the_psk_counts_an_auth_reject() {
    let handle = FabricHandle::boot(
        psk_config(300, "psk-inbound-contract", ALPHA),
        CountingHandler::new(),
    )
    .await
    .expect("psk fabric");
    let mut stream = TcpStream::connect(handle.cluster_advertise().expect("fabric addr"))
        .await
        .expect("inbound connection");
    let result = exchange_hello(
        &mut stream,
        PeerHello {
            node: NodeId(999),
            generation: 1,
            capabilities: NodeCapabilities::ALL,
            task_gates: TaskAdmissionGates::OPEN,
        },
        &WireShapes::default(),
        None,
        HandshakeRole::Initiator,
    )
    .await;
    assert_eq!(
        result.unwrap_err().kind(),
        std::io::ErrorKind::PermissionDenied
    );
    wait_until("inbound auth reject was not counted", || {
        handle.metrics().auth_reject.load(Ordering::Relaxed) > 0
    })
    .await;
    handle.shutdown().await;
}

/// dial 侧：对端不持 PSK 时握手失败同样计入 auth_reject，不再静默丢弃。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_outbound_handshake_without_the_psk_counts_an_auth_reject() {
    let handle = boot_inner(
        psk_config(400, "psk-outbound-contract", ALPHA),
        CountingHandler::new(),
        false,
        Arc::new(|| true),
    )
    .await
    .expect("psk fabric");
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("plain peer");
    let plain_addr = listener.local_addr().expect("plain peer addr");
    let plain = tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.expect("plain accept");
        let _ = exchange_hello(
            &mut stream,
            PeerHello {
                node: NodeId(500),
                generation: 1,
                capabilities: NodeCapabilities::ALL,
                task_gates: TaskAdmissionGates::OPEN,
            },
            &WireShapes::default(),
            None,
            HandshakeRole::Responder,
        )
        .await;
    });

    let mut peer = live_peer(500, 1, NodeCapabilities::ALL);
    peer.fabric_addr = plain_addr;
    let result = dial_peer(&handle, peer).await;
    assert_eq!(
        result.unwrap_err().kind(),
        std::io::ErrorKind::PermissionDenied
    );
    assert!(handle.metrics().auth_reject.load(Ordering::Relaxed) > 0);

    plain.abort();
    handle.shutdown().await;
}
