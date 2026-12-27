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

    // Begin 到达后持有者离线，排队中的 Entry 不会把路由写入已离线的代次。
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

/// 单个慢对端触发 500ms 帧重试期间，健康对端独立完成整份快照投递，不被逐帧全局屏障拖住。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn slow_peer_does_not_block_healthy_peer_snapshot_delivery() {
    let (a_fabric, a_presence, _) = boot_network_presence_without_reconcile(
        FabricSettings::with_isolated_ephemeral_ports().unwrap(),
    )
    .await;
    let seeded = || {
        let mut config = FabricSettings::with_isolated_ephemeral_ports().unwrap();
        config.seeds = vec![a_fabric.gossip_advertise().unwrap().to_string()];
        config.placement_quorum = 2;
        config
    };
    let (slow_fabric, slow_presence, slow_mailbox) =
        boot_network_presence_without_reconcile(seeded()).await;
    let (healthy_fabric, healthy_presence, _) =
        boot_network_presence_without_reconcile(seeded()).await;

    let owner = a_fabric.local_id();
    let owner_gen = a_fabric.local_generation();
    let slow_id = slow_fabric.local_id();
    let slow_gen = slow_fabric.local_generation();
    let healthy_id = healthy_fabric.local_id();
    let healthy_gen = healthy_fabric.local_generation();

    tokio::time::timeout(EVENT_LIMIT, async {
        while [&a_fabric, &slow_fabric, &healthy_fabric]
            .iter()
            .any(|fabric| fabric.session_count() != 2)
            || a_fabric.outbound_credit(slow_id) == 0
            || a_fabric.outbound_credit(healthy_id) == 0
            || !a_fabric.is_peer_accepting(slow_id)
            || !a_fabric.is_peer_accepting(healthy_id)
            || slow_fabric.live_node_generation(owner) != Some(owner_gen)
            || healthy_fabric.live_node_generation(owner) != Some(owner_gen)
        {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("Fabric trio did not converge");

    slow_mailbox.refuse_sync_frames(Reject::Busy);

    let entries: Vec<(Uid, u64)> = (0..6)
        .map(|index| {
            (
                Uid(Bytes::from(format!("fanout-user-{index}"))),
                a_presence.next_sequence(),
            )
        })
        .collect();
    let revision = a_presence.next_sequence();
    let peers = vec![(slow_id, slow_gen), (healthy_id, healthy_gen)];

    let started = std::time::Instant::now();
    let sender = {
        let presence = a_presence.clone();
        let entries = entries.clone();
        let peers = peers.clone();
        tokio::spawn(async move { presence.send_snapshot(&peers, revision, &entries).await })
    };

    tokio::time::timeout(crate::presence::types::FRAME_RETRY_LIMIT, async {
        while entries
            .iter()
            .any(|(uid, _)| healthy_fabric.presence().get_owner(uid, owner).is_none())
        {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("healthy peer was blocked behind the slow peer's retry window");
    let healthy_elapsed = started.elapsed();
    assert!(
        healthy_elapsed < crate::presence::types::FRAME_RETRY_LIMIT,
        "healthy peer finished too late: {healthy_elapsed:?}"
    );
    assert!(
        !sender.is_finished(),
        "slow peer should still be retrying while healthy peer already finished"
    );

    let completed = sender.await.expect("send_snapshot task panicked");
    assert_eq!(completed, vec![(healthy_id, healthy_gen)]);
    for (uid, seq) in &entries {
        assert_eq!(
            healthy_fabric
                .presence()
                .get_owner(uid, owner)
                .map(|route| route.seq),
            Some(*seq)
        );
        assert!(slow_fabric.presence().get_owner(uid, owner).is_none());
    }
    assert_eq!(
        support::metric(
            &a_presence,
            "kxed_presence_sync_failure_total{reason=\"busy\"}"
        ),
        1
    );

    slow_presence.shutdown().await.unwrap();
    healthy_presence.shutdown().await.unwrap();
    a_presence.shutdown().await.unwrap();
    slow_fabric.shutdown().await;
    healthy_fabric.shutdown().await;
    a_fabric.shutdown().await;
}

use super::*;
