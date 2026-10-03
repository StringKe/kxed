#[tokio::test]
async fn evict_only_matching_node() {
    let f = FabricHandle::local_only(CountingHandler::new()).await;
    let uid = Uid(Bytes::from_static(b"u1"));
    f.presence().put(uid.clone(), NodeId(1), 1, 10).unwrap();
    assert!(!f.presence().evict(&uid, NodeId(2), 99));
    assert!(!f.presence().owners(&uid).is_empty());
    assert!(f.presence().evict(&uid, NodeId(1), 10));
    assert!(f.presence().owners(&uid).is_empty());
}

#[tokio::test]
async fn repeated_bind_replaces_sender_and_unbinds_cleanly() {
    let fabric = FabricHandle::local_only(CountingHandler::new()).await;
    let presence = PresenceRuntime::new(fabric.clone()).unwrap();
    let uid = Uid(Bytes::from_static(b"repeat"));
    let id = presence.conns.alloc();
    let (first_tx, mut first_rx) = mpsc::channel(1);
    presence
        .bind_user(uid.clone(), id, first_tx)
        .expect("first bind");
    let (second_tx, mut second_rx) = mpsc::channel(1);
    presence
        .bind_user(uid.clone(), id, second_tx)
        .expect("second bind");

    let frame = ClientFrame::Bytes(Bytes::from_static(&[7]));
    presence
        .deliver_local(&uid, frame.clone())
        .expect("deliver");
    assert!(first_rx.try_recv().is_err());
    assert_eq!(second_rx.try_recv().unwrap(), frame);

    presence.unbind_user(&uid, id).expect("unbind");
    assert_eq!(presence.conns.uid_count(), 0);
    assert!(fabric.presence().owners(&uid).is_empty());
}
/// 推给本机无 route 的 uid 必须直接 NoRoute，不能排在 bind/unbind 持有的 mutation 锁后面。
#[tokio::test]
async fn push_to_an_offline_uid_does_not_wait_for_a_concurrent_bind() {
    let fabric = FabricHandle::local_only(CountingHandler::new()).await;
    let presence = PresenceRuntime::managed(fabric.clone()).unwrap();
    let offline = Uid(Bytes::from_static(b"offline"));
    let (done_tx, done_rx) = std::sync::mpsc::channel();
    let pusher = presence.clone();
    *presence.after_local_bind.lock() = Some(Box::new(move || {
        std::thread::spawn(move || {
            let frame = ClientFrame::Bytes(Bytes::from_static(b"notice"));
            let _ = done_tx.send(pusher.deliver_local(&offline, frame));
        });
        let outcome = done_rx.recv_timeout(Duration::from_secs(1));
        assert_eq!(
            outcome,
            Ok(Err(Reject::NoRoute)),
            "push to an offline uid waited for the bind's mutation lock"
        );
    }));
    let (sender, _receiver) = mpsc::channel(1);
    presence
        .bind_user(
            Uid(Bytes::from_static(b"online")),
            presence.conns.alloc(),
            sender,
        )
        .expect("bind while the push runs");
}

#[tokio::test]
async fn newer_local_bind_replaces_remote_route_without_restoring_it_on_unbind() {
    let fabric = FabricHandle::local_only(CountingHandler::new()).await;
    let presence = PresenceRuntime::new(fabric.clone()).unwrap();
    let uid = Uid(Bytes::from_static(b"single-owner"));
    let remote = NodeId(fabric.local_id().0.wrapping_add(1));
    fabric.presence().put(uid.clone(), remote, 1, 7).unwrap();

    let id = presence.conns.alloc();
    let (sender, _receiver) = mpsc::channel(1);
    presence
        .bind_user(uid.clone(), id, sender)
        .expect("local bind");
    assert_eq!(fabric.presence().get(&uid).unwrap().node, fabric.local_id());
    presence.unbind_user(&uid, id).expect("local unbind");

    assert!(fabric.presence().get(&uid).is_none());
}

/// termination 窗口里的推送返回 `Closed`，本机连接与 canonical route 留给连接收尾的 unbind 摘除。
#[tokio::test]
async fn push_to_a_terminating_connection_is_closed_and_keeps_the_route() {
    let fabric = FabricHandle::local_only(CountingHandler::new()).await;
    let presence = PresenceRuntime::new(fabric.clone()).unwrap();
    let uid = Uid(Bytes::from_static(b"terminating"));
    let id = presence.conns.alloc();
    let (sender, receiver) = mpsc::channel::<ClientFrame>(1);
    presence.bind_user(uid.clone(), id, sender).expect("bind");
    drop(receiver);

    assert_eq!(presence.validate_local_delivery(&uid), Err(Reject::Closed));
    let frame = ClientFrame::Bytes(Bytes::from_static(b"late"));
    assert_eq!(presence.deliver_local(&uid, frame), Err(Reject::Closed));
    assert_eq!(presence.conns.uid_count(), 1);
    assert_eq!(fabric.presence().get(&uid).unwrap().node, fabric.local_id());

    presence.unbind_user(&uid, id).expect("unbind");
    assert_eq!(presence.conns.uid_count(), 0);
    assert!(fabric.presence().get(&uid).is_none());
    presence.shutdown().await.unwrap();
    fabric.shutdown().await;
}

#[tokio::test]
async fn uid_admission_guarantees_every_presence_control_frame_fits() {
    let fabric = FabricHandle::local_only(CountingHandler::new()).await;
    let presence = PresenceRuntime::new(fabric.clone()).unwrap();
    let rejected = Uid(Bytes::from(vec![0; MAX_UID_BYTES + 1]));
    let (rejected_tx, _rejected_rx) = mpsc::channel(1);
    assert_eq!(
        presence.bind_user(rejected.clone(), presence.conns.alloc(), rejected_tx),
        Err(Reject::TooLarge)
    );
    assert_eq!(presence.conns.uid_count(), 0);
    assert!(fabric.presence().owners(&rejected).is_empty());

    let accepted = Uid(Bytes::from(vec![0xff; MAX_UID_BYTES]));
    let connection = presence.conns.alloc();
    let (accepted_tx, _accepted_rx) = mpsc::channel(1);
    presence
        .bind_user(accepted.clone(), connection, accepted_tx)
        .expect("maximum admitted uid");
    presence
        .unbind_user(&accepted, connection)
        .expect("maximum admitted uid eviction");

    for payload in [
        postcard::to_allocvec(&Put {
            uid: accepted.clone(),
            node: u128::MAX,
            generation: u64::MAX,
            seq: u64::MAX,
        })
        .unwrap(),
        postcard::to_allocvec(&Evict {
            uid: accepted.clone(),
            node: u128::MAX,
            generation: u64::MAX,
            seq: u64::MAX,
        })
        .unwrap(),
    ] {
        assert!(payload.len() + PRESENCE_TOPIC.len() <= MAX_PAYLOAD);
    }
    let sync = postcard::to_allocvec(&SyncFrame::Entry {
        node: u128::MAX,
        generation: u64::MAX,
        revision: u64::MAX,
        uid: accepted,
        seq: u64::MAX,
    })
    .unwrap();
    assert!(sync.len() + 16 <= MAX_PAYLOAD);

    presence.shutdown().await.unwrap();
    fabric.shutdown().await;
}

/// 接收端拒收 count 超过单 owner 上限的快照，所以本进程持有的 canonical route 不能超过它。
#[tokio::test]
async fn bind_stops_admitting_new_uids_at_the_owner_snapshot_capacity() {
    let fabric = FabricHandle::local_only(CountingHandler::new()).await;
    let presence = PresenceRuntime::new(fabric.clone()).unwrap();
    let capacity = 64;
    presence.set_max_owner_routes(capacity as u64);
    let uid = |index: usize| Uid(Bytes::from(format!("owned-{index}")));
    let mut receivers = Vec::new();
    let mut bind = |uid: Uid, id: ConnId| {
        let (sender, receiver) = mpsc::channel::<ClientFrame>(1);
        receivers.push(receiver);
        presence.bind_user(uid, id, sender)
    };
    let ids: Vec<ConnId> = (0..capacity)
        .map(|index| {
            let id = presence.conns.alloc();
            bind(uid(index), id).expect("bind below capacity");
            id
        })
        .collect();
    let local = fabric.local_id();
    assert_eq!(fabric.presence().owner_count(local), capacity);

    assert_eq!(
        bind(uid(capacity), presence.conns.alloc()),
        Err(Reject::Busy)
    );
    assert!(fabric.presence().get(&uid(capacity)).is_none());
    assert_eq!(presence.conns.uid_count(), capacity);
    bind(uid(0), presence.conns.alloc()).expect("a held uid can take another connection");

    presence.unbind_user(&uid(1), ids[1]).unwrap();
    bind(uid(capacity), presence.conns.alloc()).expect("a freed slot admits a new uid");
    assert_eq!(fabric.presence().owner_count(local), capacity);

    presence.shutdown().await.unwrap();
    fabric.shutdown().await;
}

/// 对端按节点丢弃不大于已见 revision 的 seq；同一节点并发 bind 的 Put 若不按 seq 入队，
/// 较早的一帧会被静默丢弃，没有 reconcile 时对端永远看不到那个 uid。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn concurrent_binds_on_one_node_all_reach_the_peer_without_a_snapshot() {
    const THREADS: usize = 4;
    const PER_THREAD: usize = 16;
    const ROUNDS: usize = 64;
    let (a_fabric, a_presence, _) =
        boot_network_presence_without_reconcile(FabricConfig::with_ephemeral_ports().unwrap())
            .await;
    let mut b_config = FabricConfig::with_ephemeral_ports().unwrap();
    b_config.seeds = vec![a_fabric.gossip_advertise().unwrap().to_string()];
    b_config.placement_quorum = 2;
    let (b_fabric, b_presence, _) = boot_network_presence_without_reconcile(b_config).await;
    wait_pair_ready(&a_fabric, &b_fabric).await;

    let owner = a_fabric.local_id();
    let mut receivers = Vec::new();
    for round in 0..ROUNDS {
        let start = Arc::new(std::sync::Barrier::new(THREADS));
        let workers: Vec<_> = (0..THREADS)
            .map(|thread| {
                let presence = a_presence.clone();
                let start = start.clone();
                tokio::task::spawn_blocking(move || {
                    start.wait();
                    (0..PER_THREAD)
                        .map(|index| {
                            let uid = Uid(Bytes::from(format!("burst-{round}-{thread}-{index}")));
                            let (sender, receiver) = mpsc::channel::<ClientFrame>(1);
                            presence
                                .bind_user(uid, presence.conns.alloc(), sender)
                                .expect("concurrent bind");
                            receiver
                        })
                        .collect::<Vec<_>>()
                })
            })
            .collect();
        for worker in workers {
            receivers.extend(worker.await.unwrap());
        }
        let expected = receivers.len();
        tokio::time::timeout(Duration::from_secs(5), async {
            while b_fabric.presence().owner_entries(owner).len() != expected {
                tokio::time::sleep(Duration::from_millis(2)).await;
            }
        })
        .await
        .unwrap_or_else(|_| panic!("round {round}: the peer dropped a Put"));
    }

    a_presence.shutdown().await.unwrap();
    b_presence.shutdown().await.unwrap();
    a_fabric.shutdown().await;
    b_fabric.shutdown().await;
}
use super::*;
