use super::*;
use crate::fabric::auth::{FabricKey, FabricKeyring, KeySlot};
use kxed_core::SecretString;

const ALPHA: &str = "cluster-secret-alpha-0123456789abcdef";
const BETA: &str = "cluster-secret-beta-0123456789abcdef";

fn psk_config(node: u128, cluster: &str, psk: &str) -> FabricSettings {
    let mut config = controlled_config(node, cluster);
    config.psk = Some(crate::fabric::FabricPsk::new(SecretString::from(psk)));
    config
}

async fn wait_until(label: &str, condition: impl Fn() -> bool) {
    tokio::time::timeout(EVENT_LIMIT, async {
        while !condition() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("{label}"));
}

fn gossip_accepts(handle: &FabricHandle) -> u64 {
    let keys = &handle.metrics().keys;
    keys.gossip_accepts(KeySlot::Primary) + keys.gossip_accepts(KeySlot::Accept)
}

fn stranger_hello(node: u128) -> PeerHello {
    PeerHello {
        node: NodeId(node),
        generation: 1,
        capabilities: ProcessCapabilities::ALL,
        task_gates: TaskAdmissionGates::OPEN,
    }
}

/// PSK 部署的端到端合同：gossip 经 AEAD 封装后成员仍能收敛，Noise 握手后 mesh 形成，ask 正常往返。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_psk_pair_forms_a_mesh_and_completes_an_ask() {
    let larger = FabricHandle::boot(
        psk_config(200, "psk-mesh-contract", ALPHA),
        Arc::new(EchoHandler),
    )
    .await
    .expect("psk acceptor");
    let mut smaller_config = psk_config(100, "psk-mesh-contract", ALPHA);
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

/// 对端经端口转发（DNAT）到达时 session 照常建立：密钥只来自 PSK 与临时 DH，不绑定 TCP 地址。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_psk_pair_forms_a_mesh_through_a_port_forwarder() {
    let forwarder = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let target = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let target_addr = target.local_addr().unwrap();
    drop(target);
    let mut larger_config = psk_config(200, "psk-dnat-contract", ALPHA);
    larger_config.cluster_bind = target_addr;
    larger_config.cluster_advertise = forwarder.local_addr().unwrap();
    let larger = FabricHandle::boot(larger_config, Arc::new(EchoHandler))
        .await
        .expect("forwarded acceptor");
    let forwarding = tokio::spawn(async move {
        loop {
            let (mut inbound, _) = forwarder.accept().await.unwrap();
            tokio::spawn(async move {
                let mut outbound = TcpStream::connect(target_addr).await.unwrap();
                let _ = tokio::io::copy_bidirectional(&mut inbound, &mut outbound).await;
            });
        }
    });
    let mut smaller_config = psk_config(100, "psk-dnat-contract", ALPHA);
    smaller_config.seeds = vec![larger.gossip_advertise().expect("gossip").to_string()];
    smaller_config.placement_quorum = 2;
    let smaller = FabricHandle::boot(smaller_config, Arc::new(EchoHandler))
        .await
        .expect("dialer");
    wait_for_pair(&smaller, &larger).await;
    let reply = smaller
        .ask(
            Dest::Node(larger.local_id()),
            40,
            Bytes::from_static(b"dnat"),
            Duration::from_secs(5),
        )
        .await
        .expect("forwarded ask");
    assert_eq!(reply, Bytes::from_static(b"dnat"));

    forwarding.abort();
    smaller.shutdown().await;
    larger.shutdown().await;
}

/// PSK 不一致或加入方缺 PSK（回环默认 key）的进程互相不可见：gossip datagram 解不开，双方的成员视图各自只有自己；被当作 seed 的一侧按 header 的 key_id 不符计入 `gossip_auth_reject`。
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
        smaller_config.psk =
            joiner_psk.map(|psk| crate::fabric::FabricPsk::new(SecretString::from(psk)));
        smaller_config.seeds = vec![larger.gossip_advertise().expect("gossip").to_string()];
        smaller_config.placement_quorum = 2;
        let smaller = FabricHandle::boot(smaller_config, CountingHandler::new())
            .await
            .expect("joiner");

        // 拒绝数与成员表出自同一份 membership 快照：多轮 gossip 都被拒且一个 datagram 都没接受，就无从学到成员。
        wait_until("the seed counts the mismatched gossip", || {
            larger.metrics().gossip_auth_reject.load(Ordering::Relaxed) >= 3
        })
        .await;
        for node in [&smaller, &larger] {
            assert_eq!(gossip_accepts(node), 0);
        }
        assert_eq!(smaller.live_nodes(), vec![smaller.local_id()]);
        assert_eq!(larger.live_nodes(), vec![larger.local_id()]);
        assert_eq!(smaller.session_count(), 0);
        assert_eq!(larger.session_count(), 0);

        smaller.shutdown().await;
        larger.shutdown().await;
    }
}

/// 不经 AEAD 封装的 chitchat 报文（哪怕集群名正确）在报文层被丢弃：
/// 外来方读不到任何成员状态，也就无从构造删除 `fabric_addr` 或钉高版本的 delta。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_peer_without_the_psk_learns_no_member_state_from_gossip() {
    use chitchat::transport::UdpTransport;
    use chitchat::{
        spawn_chitchat, ChitchatConfig, ChitchatId, FailureDetectorConfig, ProtocolVersion,
    };

    let cluster = "psk-packet-contract";
    let member = FabricHandle::boot(psk_config(600, cluster, ALPHA), CountingHandler::new())
        .await
        .expect("psk member");
    let listen: std::net::SocketAddr = "127.0.0.1:0".parse().unwrap();
    let outsider = spawn_chitchat(
        ChitchatConfig {
            chitchat_id: ChitchatId::new("outsider".to_owned(), 1, listen),
            cluster_id: cluster.to_owned(),
            extra_cluster_ids: Default::default(),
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

    // member 不认识 outsider，只有接受了它的报文才会回话；多轮报文都在封装层被丢弃，outsider 就无从学到状态。
    let membership = member.inner.membership.lock().clone().expect("membership");
    wait_until("the member drops the unsealed gossip", || {
        membership.foreign_datagrams() >= 3
    })
    .await;
    assert_eq!(
        membership
            .live_peers()
            .gossip_stats
            .expect("chitchat gossip stats")
            .gossip_accepts,
        [0, 0]
    );
    let known = outsider.chitchat().lock().await.node_states().len();
    assert_eq!(
        known, 1,
        "the outsider learned member state without the PSK"
    );
    assert_eq!(member.live_nodes(), vec![member.local_id()]);

    outsider.shutdown().await.unwrap();
    member.shutdown().await;
}

/// accept 侧：持不同密钥（这里是回环默认 key）的对端完成不了握手，并计入 auth_reject。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_inbound_handshake_without_the_psk_counts_an_auth_reject() {
    let handle = FabricHandle::boot(
        psk_config(300, "psk-inbound-contract", ALPHA),
        CountingHandler::new(),
    )
    .await
    .expect("psk fabric");
    let stream = TcpStream::connect(handle.cluster_advertise().expect("fabric addr"))
        .await
        .expect("inbound connection");
    let result = exchange_hello(
        stream,
        stranger_hello(999),
        &WireShapes::default(),
        &FabricKeyring::single(FabricKey::loopback()),
        HandshakeRole::Initiator,
    )
    .await;
    assert_eq!(
        result.err().map(|error| error.kind()),
        Some(std::io::ErrorKind::PermissionDenied)
    );
    wait_until("inbound auth reject was not counted", || {
        handle.metrics().auth_reject.load(Ordering::Relaxed) > 0
    })
    .await;
    handle.shutdown().await;
}

/// 没有 seeds、没显式 bind 的缺省单进程：同机进程凭公开回环 key 既进不了 gossip 也握不了手，两个缺省进程的 key 互不相同；显式 bind 的 seed 仍按回环 key 接纳加入方。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_default_standalone_process_refuses_the_public_loopback_key() {
    let defaults = [(); 2].map(|()| FabricSettings::from_vars(|_| None).expect("default config"));
    let key_ids = defaults.each_ref().map(|config| {
        let psk = config.psk.as_ref().expect("standalone key");
        FabricKey::from_secret(&psk.primary).key_id()
    });
    assert_ne!(key_ids[0], key_ids[1]);
    let [standalone, _] = defaults;
    let standalone_cluster = standalone.cluster_id.clone();
    let standalone = FabricHandle::boot(standalone, CountingHandler::new())
        .await
        .expect("standalone");
    let stream = TcpStream::connect(standalone.cluster_advertise().expect("fabric addr"))
        .await
        .expect("inbound connection");
    let handshake = exchange_hello(
        stream,
        stranger_hello(998),
        &WireShapes::default(),
        &FabricKeyring::single(FabricKey::loopback()),
        HandshakeRole::Initiator,
    )
    .await;
    assert_eq!(
        handshake.err().map(|error| error.kind()),
        Some(std::io::ErrorKind::PermissionDenied)
    );
    let mut joiner_config = controlled_config(100, &standalone_cluster);
    joiner_config.seeds = vec![standalone.gossip_advertise().expect("gossip").to_string()];
    joiner_config.placement_quorum = 2;
    let joiner = FabricHandle::boot(joiner_config, CountingHandler::new())
        .await
        .expect("joiner");
    wait_until(
        "the standalone process counts the loopback-key gossip",
        || {
            standalone
                .metrics()
                .gossip_auth_reject
                .load(Ordering::Relaxed)
                > 0
        },
    )
    .await;
    assert_eq!(standalone.live_nodes(), vec![standalone.local_id()]);
    assert_eq!(standalone.session_count(), 0);
    joiner.shutdown().await;
    standalone.shutdown().await;

    let (joiner, seed) = boot_controlled_pair("explicit-loopback-contract").await;
    joiner.shutdown().await;
    seed.shutdown().await;
}

/// dial 侧：对端持不同密钥时握手失败同样计入 `auth_reject`。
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
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("other peer");
    let other_addr = listener.local_addr().expect("other peer addr");
    let other = tokio::spawn(async move {
        let (stream, _) = listener.accept().await.expect("other accept");
        let _ = exchange_hello(
            stream,
            stranger_hello(500),
            &WireShapes::default(),
            &FabricKeyring::single(FabricKey::from_secret(&SecretString::from(BETA))),
            HandshakeRole::Responder,
        )
        .await;
    });

    let mut peer = live_peer(500, 1, ProcessCapabilities::ALL);
    peer.fabric_addr = other_addr;
    let result = dial_peer(&handle, peer).await;
    assert_eq!(
        result.unwrap_err().kind(),
        std::io::ErrorKind::PermissionDenied
    );
    assert!(handle.metrics().auth_reject.load(Ordering::Relaxed) > 0);

    other.abort();
    handle.shutdown().await;
}
