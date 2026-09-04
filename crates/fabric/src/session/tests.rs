include!("write_tests.rs");
include!("read_tests.rs");

#[test]
fn hello_v4_carries_generation_capabilities_and_task_gates() {
    let hello = PeerHello {
        node: NodeId(9),
        generation: 42,
        capabilities: NodeCapabilities::PUBLIC_CONNECTIONS | NodeCapabilities::TASK_SCHEDULING,
        task_gates: TaskAdmissionGates::INTERNAL_WORK,
    };
    let encoded = encode_hello(hello);
    assert_eq!(encoded[4], 4);
    assert_eq!(&encoded[5..8], &[5, 0, 0]);
    assert_eq!(encoded[32], TaskAdmissionGates::INTERNAL_WORK.bits());
    assert_eq!(decode_hello(encoded).unwrap(), hello);
}

#[test]
fn hello_rejects_unknown_capability_bits_and_old_versions() {
    let hello = PeerHello {
        node: NodeId(9),
        generation: 42,
        capabilities: NodeCapabilities::ALL,
        task_gates: TaskAdmissionGates::OPEN,
    };
    let mut unknown = encode_hello(hello);
    unknown[6] = 1;
    assert_eq!(
        decode_hello(unknown).unwrap_err().kind(),
        std::io::ErrorKind::InvalidData
    );

    let mut old = encode_hello(hello);
    old[4] = 3;
    assert_eq!(
        decode_hello(old).unwrap_err().kind(),
        std::io::ErrorKind::InvalidData
    );

    let mut unknown_gates = encode_hello(hello);
    unknown_gates[32] = 4;
    assert_eq!(
        decode_hello(unknown_gates).unwrap_err().kind(),
        std::io::ErrorKind::InvalidData
    );
}

#[test]
fn capabilities_use_a_canonical_bounded_gossip_value() {
    let capabilities = NodeCapabilities::PUBLIC_CONNECTIONS | NodeCapabilities::TASK_SCHEDULING;
    assert_eq!(
        crate::membership::capability_gossip_value(capabilities),
        "000005"
    );
    assert_eq!(
        crate::membership::parse_capabilities("000005"),
        Some(capabilities)
    );
    assert_eq!(crate::membership::parse_capabilities("00000A"), None);
    assert_eq!(crate::membership::parse_capabilities("5"), None);
    assert_eq!(crate::membership::parse_capabilities("000008"), None);
    assert_eq!(NodeCapabilities::from_bits(1 << 23), None);
}

#[test]
fn remote_ask_registry_is_bounded_until_the_owned_work_is_dropped() {
    let metrics = Arc::new(Metrics::default());
    let registry = Arc::new(RemoteAskRegistry::new(metrics.clone()));
    let mut guards = (1..=crate::types::ASK_SLOTS as u128)
        .map(|corr| match registry.register(corr) {
            RemoteAskRegistration::Active(guard) => guard,
            _ => panic!("remote Ask registration was rejected"),
        })
        .collect::<Vec<_>>();
    assert!(matches!(
        registry.register(u128::MAX),
        RemoteAskRegistration::Rejected
    ));
    assert!(registry.cancel(1));
    assert!(matches!(
        registry.register(u128::MAX),
        RemoteAskRegistration::Rejected
    ));
    guards.swap_remove(0);
    let replacement = match registry.register(u128::MAX) {
        RemoteAskRegistration::Active(guard) => guard,
        _ => panic!("released remote Ask slot was not reused"),
    };
    assert_eq!(
        metrics.remote_ask_inflight.load(Ordering::Acquire),
        crate::types::ASK_SLOTS as u64
    );
    drop(replacement);
}

#[test]
fn cancel_tombstones_are_bounded_and_consumed_by_a_later_request() {
    let metrics = Arc::new(Metrics::default());
    let registry = Arc::new(RemoteAskRegistry::new(metrics.clone()));
    for corr in 1..=crate::types::ASK_SLOTS as u128 {
        assert!(!registry.cancel(corr));
    }
    assert_eq!(
        registry.state.lock().tombstones.len(),
        crate::types::ASK_SLOTS
    );
    assert!(!registry.cancel(u128::MAX));
    assert_eq!(
        metrics.ask_cancel_tombstone_evicted.load(Ordering::Acquire),
        1
    );
    let evicted = {
        let state = registry.state.lock();
        (1..=crate::types::ASK_SLOTS as u128)
            .find(|corr| !state.tombstones.contains(corr))
            .expect("one tombstone was evicted")
    };
    assert!(matches!(
        registry.register(u128::MAX),
        RemoteAskRegistration::Cancelled
    ));
    assert!(matches!(
        registry.register(evicted),
        RemoteAskRegistration::Active(_)
    ));
}

struct CountAskHandler(AtomicU64);

impl MailboxHandler for CountAskHandler {
    fn on_tell(&self, _envelope: Envelope) {}

    fn on_ask(
        &self,
        _envelope: Envelope,
    ) -> Pin<Box<dyn Future<Output = Result<Bytes, AskHandlerError>> + Send>> {
        self.0.fetch_add(1, Ordering::Release);
        Box::pin(async { Ok(Bytes::new()) })
    }
}

#[tokio::test]
async fn cancel_frame_before_request_frame_prevents_handler_execution() {
    let harness = writer_harness(usize::MAX);
    let session = harness.session.clone();
    let handler = Arc::new(CountAskHandler(AtomicU64::new(0)));
    let ask_handlers = Arc::new(Semaphore::new(crate::types::ASK_SLOTS));
    let (mut input, output) = tokio::io::duplex(BATCH_BYTES);
    let reader_session = session.clone();
    let reader_handler = handler.clone();
    let reader_permits = ask_handlers.clone();
    let task = tokio::spawn(async move {
        reader(reader_session, output, reader_handler, reader_permits).await;
    });
    let corr = 77;
    let cancel = encode(&Frame::CancelAsk { corr });
    let ask = encode(&Frame::Ask(
        EnvelopeParts::plain(Envelope {
            id: corr,
            corr,
            kind: 40,
            dest: crate::types::Dest::Node(NodeId(1)),
            payload: Bytes::new(),
            want_ack: false,
            source: None,
            source_generation: None,
            route_applied: false,
        })
        .unwrap(),
    ));
    input.write_all(&cancel).await.unwrap();
    input.write_all(&ask).await.unwrap();
    tokio::time::timeout(Duration::from_secs(1), async {
        while session.credit_return.pending() == 0 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("cancelled request was not consumed");
    assert_eq!(handler.0.load(Ordering::Acquire), 0);
    assert_eq!(ask_handlers.available_permits(), crate::types::ASK_SLOTS);
    assert_eq!(
        session.metrics.ask_cancel_unknown.load(Ordering::Acquire),
        1
    );
    assert!(session.remote_asks.state.lock().tombstones.is_empty());
    drop(input);
    task.await.unwrap();
    session.shutdown().await;
}

#[test]
fn presence_is_single_owner_lww_and_rejects_an_old_owner_evict() {
    let table = PresenceTable::new();
    let shared = crate::types::Uid(Bytes::from_static(b"shared"));
    let only_dead = crate::types::Uid(Bytes::from_static(b"only-dead"));
    table.put(shared.clone(), NodeId(1), 10).unwrap();
    table.put(shared.clone(), NodeId(2), 11).unwrap();
    table.put(only_dead.clone(), NodeId(1), 30).unwrap();

    assert!(!table.evict(&shared, NodeId(1), u64::MAX));
    assert_eq!(
        table.owners(&shared),
        vec![PresenceEntry {
            node: NodeId(2),
            seq: 11,
        }]
    );

    table.put(shared.clone(), NodeId(7), 20).unwrap();
    table.put(shared.clone(), NodeId(3), 20).unwrap();
    table.put(shared.clone(), NodeId(9), 20).unwrap();
    assert_eq!(table.get(&shared).unwrap().node, NodeId(3));

    table.evict_node(NodeId(1));
    assert_eq!(table.get(&shared).unwrap().node, NodeId(3));
    assert!(table.owners(&only_dead).is_empty());
    assert_eq!(table.len(), 1);
}

#[test]
fn authoritative_presence_sync_preserves_newer_and_other_owner_routes() {
    let table = PresenceTable::new();
    let owner = NodeId(1);
    let kept = crate::types::Uid(Bytes::from_static(b"kept"));
    let stale = crate::types::Uid(Bytes::from_static(b"stale"));
    let newer = crate::types::Uid(Bytes::from_static(b"newer"));
    let contested = crate::types::Uid(Bytes::from_static(b"contested"));
    let other = crate::types::Uid(Bytes::from_static(b"other"));
    table.put(kept.clone(), owner, 10).unwrap();
    table.put(stale.clone(), owner, 11).unwrap();
    table.put(newer.clone(), owner, 30).unwrap();
    table.put(contested.clone(), NodeId(2), 30).unwrap();
    table.put(other.clone(), NodeId(2), 12).unwrap();

    table.sync_owner_entry(kept.clone(), owner, 10, 20).unwrap();
    table
        .sync_owner_entry(contested.clone(), owner, 19, 20)
        .unwrap();
    table.finish_owner_sync(owner, 20);

    assert_eq!(table.get_owner(&kept, owner).unwrap().seq, 10);
    assert!(table.get_owner(&stale, owner).is_none());
    assert_eq!(table.get_owner(&newer, owner).unwrap().seq, 30);
    assert_eq!(table.get(&contested).unwrap().node, NodeId(2));
    assert_eq!(table.get(&other).unwrap().node, NodeId(2));
    assert_eq!(table.owner_entries(owner).len(), 2);
}

/// 扇出类应用帧必须给点对点控制面留地板：一次 topic/event 广播对每个活成员各占
/// 一条信用，耗尽 256 条后连 Presence 控制帧和 Resident 调用都会 Busy。
#[tokio::test]
async fn bulk_fanout_cannot_starve_point_to_point_credit() {
    let harness = writer_harness(usize::MAX);
    let session = harness.session.clone();
    // permit 必须一直持有：drop 会把信用还回去，边取边放永远走不到地板。
    let mut held = Vec::new();
    while let Ok(permit) = session.reserve_app(crate::types::KIND_BROADCAST_EVENT, 16) {
        held.push(permit);
        assert!(held.len() <= INITIAL_CREDIT as usize, "扇出必须在地板处停下");
    }
    assert_eq!(held.len(), (INITIAL_CREDIT - BULK_CREDIT_FLOOR) as usize);
    assert!(
        session
            .reserve_app(crate::types::KIND_RESIDENT_CALL, 16)
            .is_ok(),
        "点对点调用仍然拿得到地板内的信用"
    );
    drop(held);
}

/// stale sweep 必须在 entry 写锁内摘 owner 索引：先放锁会让并发 put 重建的
/// entry 被摘掉，evict_node 之后这条路由永远指向死节点。
#[test]
fn a_stale_sweep_never_orphans_a_concurrently_written_route() {
    let table = Arc::new(PresenceTable::new());
    let node = NodeId(7);
    let writer = table.clone();
    let sweeper = table.clone();
    let uids: Vec<crate::types::Uid> = (0..64u8)
        .map(|index| crate::types::Uid(Bytes::from(vec![index])))
        .collect();
    let written = uids.clone();
    let write_thread = std::thread::spawn(move || {
        for round in 1..=200u64 {
            for uid in &written {
                let _ = writer.put(uid.clone(), node, round);
            }
        }
    });
    for revision in 1..=200u64 {
        sweeper.finish_owner_sync(node, revision);
    }
    write_thread.join().expect("presence writer thread");
    let indexed: HashSet<crate::types::Uid> = table
        .owner_entries(node)
        .into_iter()
        .map(|(uid, _)| uid)
        .collect();
    for uid in &uids {
        if table.get(uid).is_some() {
            assert!(
                indexed.contains(uid),
                "活路由必须留在 owner 索引里，否则 evict_node 漏掉它"
            );
        }
    }
}

/// close_queues 的 notify_waiters 落在 outbound_drained 与 select 注册之间时，
/// writer 会永久停在无 timer 的 select 上，retire_session 的清理随之挂死。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn writer_exits_when_close_races_the_idle_park() {
    for _ in 0..200 {
        let harness = writer_harness(usize::MAX);
        let session = harness.session.clone();
        let (_session, _writes, task) = start_writer(harness);
        let closer = session.clone();
        let racer = tokio::spawn(async move {
            closer.release_credit(1);
            closer.close();
        });
        racer.await.expect("close task");
        tokio::time::timeout(Duration::from_secs(1), task)
            .await
            .expect("writer never observed close")
            .expect("writer task");
    }
}
