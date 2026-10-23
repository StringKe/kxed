#[tokio::test]
async fn incomplete_or_stale_snapshots_never_delete_newer_routes() {
    let fabric = FabricHandle::local_only(CountingHandler::new()).await;
    let presence = PresenceRuntime::new(fabric.clone()).unwrap();
    let node = fabric.local_id();
    let generation = fabric.local_generation();
    let existing = Uid(Bytes::from_static(b"existing"));
    let newer = Uid(Bytes::from_static(b"newer"));

    let initial = presence.next_sequence();
    presence
        .apply_put_value(Put {
            uid: existing.clone(),
            node: node.0,
            generation,
            seq: initial,
        })
        .unwrap();

    let incomplete = presence.next_sequence();
    presence
        .apply_sync_frame(SyncFrame::Begin {
            node: node.0,
            generation,
            revision: incomplete,
            count: 1,
        })
        .unwrap();
    // 缺少 Entry 会让 End 不具权威性，因此必须保留现有状态。
    assert_eq!(
        presence.apply_sync_frame(SyncFrame::End {
            node: node.0,
            generation,
            revision: incomplete,
            count: 1,
        }),
        Err(Reject::NoRoute)
    );
    assert!(fabric.presence().get_owner(&existing, node).is_some());

    let stale_snapshot = presence.next_sequence();
    presence
        .apply_sync_frame(SyncFrame::Begin {
            node: node.0,
            generation,
            revision: stale_snapshot,
            count: 0,
        })
        .unwrap();
    let newer_put = presence.next_sequence();
    presence
        .apply_put_value(Put {
            uid: newer.clone(),
            node: node.0,
            generation,
            seq: newer_put,
        })
        .unwrap();
    // 与较旧空 snapshot 并发的 Put 会阻止旧 End 删除它。
    presence
        .apply_sync_frame(SyncFrame::End {
            node: node.0,
            generation,
            revision: stale_snapshot,
            count: 0,
        })
        .unwrap();
    presence.sweep_owner_routes().await;
    assert_eq!(
        fabric.presence().get_owner(&newer, node).unwrap().seq,
        newer_put
    );

    let pre_evict_snapshot = presence.next_sequence();
    presence
        .apply_sync_frame(SyncFrame::Begin {
            node: node.0,
            generation,
            revision: pre_evict_snapshot,
            count: 1,
        })
        .unwrap();
    presence
        .apply_sync_frame(SyncFrame::Entry {
            node: node.0,
            generation,
            revision: pre_evict_snapshot,
            uid: newer.clone(),
            seq: newer_put,
        })
        .unwrap();
    let newer_evict = presence.next_sequence();
    presence
        .apply_evict_value(Evict {
            uid: newer.clone(),
            node: node.0,
            generation,
            seq: newer_evict,
        })
        .unwrap();
    presence
        .apply_sync_frame(SyncFrame::End {
            node: node.0,
            generation,
            revision: pre_evict_snapshot,
            count: 1,
        })
        .unwrap();
    presence.sweep_owner_routes().await;
    assert!(fabric.presence().get_owner(&newer, node).is_none());

    presence.shutdown().await.unwrap();
    fabric.shutdown().await;
}

#[tokio::test]
async fn sync_entry_from_a_departed_owner_never_restores_its_route() {
    let fabric = FabricHandle::local_only(CountingHandler::new()).await;
    let presence = PresenceRuntime::new(fabric.clone()).unwrap();
    let departed = NodeId(u128::from(u64::MAX));
    let generation = 7;
    let revision = presence.next_sequence();
    let uid = Uid(Bytes::from_static(b"owned-by-a-dead-node"));
    presence.seed_pending_sync(departed, generation, revision);

    // Begin 之后 owner 才消失，排队中的 Entry 不得把路由重建回一个不再存活的 generation。
    presence
        .apply_sync_frame(SyncFrame::Entry {
            node: departed.0,
            generation,
            revision,
            uid: uid.clone(),
            seq: revision,
        })
        .unwrap();
    assert!(fabric.presence().get(&uid).is_none());

    // 同一 snapshot 的 End 也早退，因此不会累积 recovery 请求。
    presence
        .apply_sync_frame(SyncFrame::End {
            node: departed.0,
            generation,
            revision,
            count: 1,
        })
        .unwrap();
    assert!(fabric.presence().get(&uid).is_none());

    presence.shutdown().await.unwrap();
    fabric.shutdown().await;
}

/// 慢而未死的对端让一轮快照持续很久；这期间登记的 stale route 清扫仍要在一个 tick 左右完成。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_long_snapshot_round_does_not_hold_back_the_stale_route_sweep() {
    const OWNED: usize = 4096;
    let (a_fabric, a_presence, _) =
        boot_network_presence(FabricSettings::with_isolated_ephemeral_ports().unwrap()).await;
    let mut c_config = FabricSettings::with_isolated_ephemeral_ports().unwrap();
    c_config.seeds = vec![a_fabric.gossip_advertise().unwrap().to_string()];
    c_config.placement_quorum = 2;
    let (c_fabric, c_presence, c_mailbox) = boot_network_presence(c_config).await;
    let owner = a_fabric.local_id();
    tokio::time::timeout(EVENT_LIMIT, async {
        while c_fabric.session_count() != 1 || c_mailbox.sync_begins() == 0 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("Fabric pair did not converge");
    wait_initial_snapshots(&[&a_presence, &c_presence]).await;
    let initial_begins = c_mailbox.sync_begins();

    // 每次暂停都短于单帧 500ms 的 Busy 重试上限，A 不会把 C 踢出本轮，一轮因此持续数秒。
    let pacing = Arc::new(AtomicBool::new(true));
    let pacer = tokio::spawn({
        let (c_fabric, pacing) = (c_fabric.clone(), pacing.clone());
        async move {
            while pacing.load(Ordering::Acquire) {
                c_fabric.pause_peer(owner, true);
                tokio::time::sleep(Duration::from_millis(400)).await;
                c_fabric.pause_peer(owner, false);
                tokio::time::sleep(Duration::from_millis(2)).await;
            }
        }
    });
    // 限速中的 C 很快耗尽信用，Put 整体 Busy 触发 recovery，A 的下一轮快照要带上全部 route。
    let mut receivers = Vec::new();
    for index in 0..OWNED {
        let (sender, receiver) = mpsc::channel::<ClientFrame>(1);
        a_presence
            .bind_user(
                Uid(Bytes::from(format!("owned-{index}"))),
                a_presence.conns.alloc(),
                sender,
            )
            .expect("bind while the peer is slow");
        receivers.push(receiver);
    }
    tokio::time::timeout(EVENT_LIMIT, async {
        while c_mailbox.sync_begins() == initial_begins {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the recovery snapshot never reached the slow peer");

    let stale = Uid(Bytes::from_static(b"stale-remote-route"));
    let peer = c_fabric.local_id();
    a_fabric
        .presence()
        .put(stale.clone(), peer, c_fabric.local_generation(), 1)
        .unwrap();
    a_fabric
        .presence()
        .defer_owner_sync(peer, a_presence.next_sequence());
    tokio::time::timeout(EVENT_LIMIT, async {
        while a_fabric.presence().get(&stale).is_some() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the sweep waited for the whole snapshot round");
    assert!(
        c_fabric.presence().owner_entries(owner).len() < OWNED,
        "the snapshot round finished before the sweep was checked"
    );

    pacing.store(false, Ordering::Release);
    pacer.await.unwrap();
    c_fabric.pause_peer(owner, false);
    a_presence.shutdown().await.unwrap();
    c_presence.shutdown().await.unwrap();
    a_fabric.shutdown().await;
    c_fabric.shutdown().await;
}

/// owner 持续 bind/unbind 时，快照 revision 之后的增量 Put/Evict 不得作废本轮快照。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn mutations_newer_than_a_snapshot_do_not_void_it() {
    let (a_fabric, a_presence, _) = boot_network_presence_without_reconcile(
        FabricSettings::with_isolated_ephemeral_ports().unwrap(),
    )
    .await;
    let mut c_config = FabricSettings::with_isolated_ephemeral_ports().unwrap();
    c_config.seeds = vec![a_fabric.gossip_advertise().unwrap().to_string()];
    c_config.placement_quorum = 2;
    let (c_fabric, c_presence, _) = boot_network_presence_without_reconcile(c_config).await;
    let owner = a_fabric.local_id();
    let generation = a_fabric.local_generation();
    tokio::time::timeout(EVENT_LIMIT, async {
        while c_fabric.live_node_generation(owner) != Some(generation) {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("Fabric pair did not converge");

    let uid = |name: &'static [u8]| Uid(Bytes::from_static(name));
    let (stale, first, evicted, last, churn) = (
        uid(b"stale"),
        uid(b"first"),
        uid(b"evicted"),
        uid(b"last"),
        uid(b"churn"),
    );
    let put = |uid: &Uid, seq: u64| {
        c_presence
            .apply_put_value(Put {
                uid: uid.clone(),
                node: owner.0,
                generation,
                seq,
            })
            .unwrap()
    };
    let sync = |frame: SyncFrame| c_presence.apply_sync_frame(frame);
    put(&stale, c_presence.next_sequence());
    let (first_seq, evicted_seq, last_seq) = (
        c_presence.next_sequence(),
        c_presence.next_sequence(),
        c_presence.next_sequence(),
    );
    let revision = c_presence.next_sequence();
    // revision 在 owner 的 mutation 锁内分配，之后的 Put 可以先于 Begin 到达。
    put(&churn, c_presence.next_sequence());
    sync(SyncFrame::Begin {
        node: owner.0,
        generation,
        revision,
        count: 3,
    })
    .unwrap();
    let entry = |uid: &Uid, seq: u64| SyncFrame::Entry {
        node: owner.0,
        generation,
        revision,
        uid: uid.clone(),
        seq,
    };
    sync(entry(&first, first_seq)).unwrap();
    c_presence
        .apply_evict_value(Evict {
            uid: evicted.clone(),
            node: owner.0,
            generation,
            seq: c_presence.next_sequence(),
        })
        .unwrap();
    sync(entry(&evicted, evicted_seq)).unwrap();
    sync(entry(&last, last_seq)).unwrap();
    sync(SyncFrame::End {
        node: owner.0,
        generation,
        revision,
        count: 3,
    })
    .expect("a complete snapshot is acknowledged");
    c_presence.sweep_owner_routes().await;

    let routes = c_fabric.presence();
    for present in [&first, &last, &churn] {
        assert!(routes.get_owner(present, owner).is_some());
    }
    assert!(
        routes.get(&evicted).is_none(),
        "a late Entry revived an evicted uid"
    );
    assert!(
        routes.get(&stale).is_none(),
        "the snapshot sweep did not run"
    );

    a_presence.shutdown().await.unwrap();
    c_presence.shutdown().await.unwrap();
    a_fabric.shutdown().await;
    c_fabric.shutdown().await;
}

use super::support::wait_initial_snapshots;
use super::*;
