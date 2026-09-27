#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn late_join_and_missed_evict_converge_from_authoritative_snapshots() {
    let (a_fabric, a_presence, _) =
        boot_network_presence(FabricConfig::with_ephemeral_ports().unwrap()).await;
    let uid = Uid(Bytes::from_static(b"late-join"));
    let connection = a_presence.conns.alloc();
    let (sender, mut receiver) = mpsc::channel(4);
    a_presence
        .bind_user(uid.clone(), connection, sender)
        .expect("bind before peer joins");

    let mut c_config = FabricConfig::with_ephemeral_ports().unwrap();
    c_config.seeds = vec![a_fabric.gossip_advertise().unwrap().to_string()];
    c_config.placement_quorum = 2;
    let (c_fabric, c_presence, c_mailbox) = boot_network_presence(c_config).await;

    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            if c_fabric
                .presence()
                .get_owner(&uid, a_fabric.local_id())
                .is_some()
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("late peer did not receive the existing route");

    let pushed = ClientFrame::Bytes(Bytes::from_static(&[1, 2, 3]));
    c_presence
        .push_bytes(&uid, pushed.encode().unwrap())
        .expect("route from the late-join snapshot");
    assert_eq!(
        tokio::time::timeout(Duration::from_secs(2), receiver.recv())
            .await
            .unwrap(),
        Some(pushed)
    );

    let sync_begins = c_mailbox.sync_begins();
    let second_uid = Uid(Bytes::from_static(b"ordinary-mutation"));
    let second_connection = a_presence.conns.alloc();
    let (second_sender, _second_receiver) = mpsc::channel(1);
    a_presence
        .bind_user(second_uid.clone(), second_connection, second_sender)
        .expect("ordinary bind broadcast");
    tokio::time::timeout(Duration::from_secs(2), async {
        while c_fabric
            .presence()
            .get_owner(&second_uid, a_fabric.local_id())
            .is_none()
        {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("ordinary bind event did not arrive");
    tokio::time::sleep(Duration::from_millis(750)).await;
    assert_eq!(
        c_mailbox.sync_begins(),
        sync_begins,
        "a successful mutation triggered an immediate full snapshot"
    );
    a_presence
        .unbind_user(&second_uid, second_connection)
        .expect("ordinary unbind broadcast");
    tokio::time::timeout(Duration::from_secs(2), async {
        while c_fabric
            .presence()
            .get_owner(&second_uid, a_fabric.local_id())
            .is_some()
        {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("ordinary unbind event did not arrive");

    c_mailbox.drop_next_evict();
    a_presence
        .unbind_user(&uid, connection)
        .expect("unbind with deliberately dropped event");
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            if c_fabric
                .presence()
                .get_owner(&uid, a_fabric.local_id())
                .is_none()
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("authoritative snapshot did not remove the stale route");

    a_presence.shutdown().await.unwrap();
    c_presence.shutdown().await.unwrap();
    a_fabric.shutdown().await;
    c_fabric.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn acked_user_delivery_reports_exact_route_while_plain_tell_keeps_fallback() {
    let (a_fabric, a_presence, _) =
        boot_network_presence(FabricConfig::with_ephemeral_ports().unwrap()).await;
    let mut b_config = FabricConfig::with_ephemeral_ports().unwrap();
    b_config.seeds = vec![a_fabric.gossip_advertise().unwrap().to_string()];
    b_config.placement_quorum = 2;
    let (b_fabric, b_presence, _) = boot_network_presence(b_config).await;
    tokio::time::timeout(Duration::from_secs(3), async {
        while a_fabric.session_count() != 1 || b_fabric.session_count() != 1 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("Fabric pair did not converge");

    let uid = Uid(Bytes::from_static(b"acked-user-route"));
    let frame = ClientFrame::Bytes(Bytes::from_static(b"payload"));
    let payload = frame.encode().unwrap();
    assert_eq!(
        b_fabric.tell(
            Dest::User(uid.clone()),
            KIND_CONNECTION_PUSH,
            payload.clone()
        ),
        Ok(())
    );
    assert_eq!(
        b_fabric
            .tell_acked(
                Dest::User(uid.clone()),
                KIND_CONNECTION_PUSH,
                payload.clone(),
                Duration::from_secs(1),
            )
            .await,
        Err(AckErr::NoRoute)
    );

    let connection = a_presence.conns.alloc();
    let (sender, mut receiver) = mpsc::channel(1);
    a_presence
        .bind_user(uid.clone(), connection, sender)
        .expect("bind user");
    tokio::time::timeout(Duration::from_secs(2), async {
        while b_fabric.presence().get(&uid).is_none() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("Presence Put did not converge");
    assert_eq!(
        b_fabric
            .tell_acked(
                Dest::User(uid.clone()),
                KIND_CONNECTION_PUSH,
                payload,
                Duration::from_secs(1),
            )
            .await,
        Ok(())
    );
    assert_eq!(receiver.recv().await, Some(frame));

    a_presence.unbind_user(&uid, connection).unwrap();
    a_presence.shutdown().await.unwrap();
    b_presence.shutdown().await.unwrap();
    a_fabric.shutdown().await;
    b_fabric.shutdown().await;
}

/// 广播只漏投部分对端时 topic tell 仍返回 Ok；漏投的对端必须在下一个 reconcile tick 拿到
/// 权威快照，而不是等 5 秒周期全量；已收到增量的对端不陪着重收快照。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_put_missed_by_one_of_two_peers_is_repaired_only_for_that_peer() {
    let (a_fabric, a_presence, _) =
        boot_network_presence(FabricConfig::with_ephemeral_ports().unwrap()).await;
    let seeded = || {
        let mut config = FabricConfig::with_ephemeral_ports().unwrap();
        config.seeds = vec![a_fabric.gossip_advertise().unwrap().to_string()];
        config.placement_quorum = 2;
        config
    };
    let (b_fabric, b_presence, b_mailbox) = boot_network_presence(seeded()).await;
    let (c_fabric, c_presence, _) = boot_network_presence(seeded()).await;
    tokio::time::timeout(Duration::from_secs(10), async {
        while [&a_fabric, &b_fabric, &c_fabric]
            .iter()
            .any(|fabric| fabric.session_count() != 2)
        {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("Fabric trio did not converge");
    let owner = a_fabric.local_id();
    // 初始快照完成后再对齐到 A->B 的下一轮周期全量，之后 5 秒内 B 只可能收到 recovery 快照。
    tokio::time::sleep(Duration::from_millis(750)).await;
    let b_begins = b_mailbox.align_to_next_sync_from(owner).await;

    c_fabric.pause_peer(owner, true);
    let b_node = b_fabric.local_id();
    let mut receivers = Vec::new();
    let missed = loop {
        // B 在负载下来不及归还信用时会和 C 一起漏投，这时给 B 发 recovery 是正确行为；
        // 每次 bind 前等 A->B 信用回到半窗以上，保证只有暂停的 C 会漏投。
        tokio::time::timeout(Duration::from_secs(2), async {
            while a_fabric.outbound_credit(b_node) <= kxed_fabric::INITIAL_CREDIT / 2 {
                tokio::time::sleep(Duration::from_millis(1)).await;
            }
        })
        .await
        .expect("the running peer stopped returning credit");
        let uid = Uid(Bytes::from(format!("partial-{}", receivers.len())));
        let (sender, receiver) = mpsc::channel::<ClientFrame>(1);
        a_presence
            .bind_user(uid.clone(), a_presence.conns.alloc(), sender)
            .expect("bind while one peer is paused");
        receivers.push(receiver);
        if a_fabric
            .metrics()
            .topic_partial_busy
            .load(Ordering::Relaxed)
            > 0
        {
            break uid;
        }
        assert!(
            receivers.len() <= kxed_fabric::INITIAL_CREDIT as usize,
            "the paused peer never ran out of credit"
        );
    };
    tokio::time::timeout(Duration::from_secs(2), async {
        while b_fabric.presence().get_owner(&missed, owner).is_none() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the running peer did not accept the partially delivered Put");
    c_fabric.pause_peer(owner, false);
    tokio::time::timeout(Duration::from_secs(2), async {
        while c_fabric.presence().get_owner(&missed, owner).is_none() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the peer that missed the Put waited for the periodic full sync");
    assert_eq!(
        b_mailbox.sync_begins_from(owner),
        b_begins,
        "a peer that accepted every Put was sent a recovery snapshot"
    );

    a_presence.shutdown().await.unwrap();
    b_presence.shutdown().await.unwrap();
    c_presence.shutdown().await.unwrap();
    a_fabric.shutdown().await;
    b_fabric.shutdown().await;
    c_fabric.shutdown().await;
}

/// 接收端因快照缺 Entry 对 End 回 Busy 时，发送端不能把这个对端记成已同步：
/// 下一个 tick 必须重发整份快照，而不是等 5 秒周期全量。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_end_rejected_as_incomplete_is_resent_before_the_periodic_sync() {
    let (a_fabric, a_presence, _) =
        boot_network_presence(FabricConfig::with_ephemeral_ports().unwrap()).await;
    let mut c_config = FabricConfig::with_ephemeral_ports().unwrap();
    c_config.seeds = vec![a_fabric.gossip_advertise().unwrap().to_string()];
    c_config.placement_quorum = 2;
    let (c_fabric, c_presence, c_mailbox) = boot_network_presence(c_config).await;
    tokio::time::timeout(Duration::from_secs(10), async {
        while a_fabric.session_count() != 1 || c_fabric.session_count() != 1 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("Fabric pair did not converge");
    let owner = a_fabric.local_id();
    // 等初始权威快照完成，之后 5 秒内只有 recovery 会再向 C 发快照。
    tokio::time::sleep(Duration::from_millis(750)).await;

    c_fabric.pause_peer(owner, true);
    let mut receivers = Vec::new();
    let missed = loop {
        let uid = Uid(Bytes::from(format!("resent-{}", receivers.len())));
        let (sender, receiver) = mpsc::channel::<ClientFrame>(1);
        a_presence
            .bind_user(uid.clone(), a_presence.conns.alloc(), sender)
            .expect("bind while the peer is paused");
        receivers.push(receiver);
        if a_fabric
            .metrics()
            .topic_partial_busy
            .load(Ordering::Relaxed)
            > 0
        {
            break uid;
        }
        assert!(receivers.len() <= kxed_fabric::INITIAL_CREDIT as usize);
    };
    // 丢掉的正是 Put 没送到的那条 Entry，C 只能靠下一份完整快照拿到它。
    c_mailbox.drop_next_sync_entry_for(missed);
    c_fabric.pause_peer(owner, false);
    tokio::time::timeout(Duration::from_secs(2), async {
        while c_fabric.presence().owner_count(owner) != receivers.len() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the incomplete snapshot was treated as delivered");

    a_presence.shutdown().await.unwrap();
    c_presence.shutdown().await.unwrap();
    a_fabric.shutdown().await;
    c_fabric.shutdown().await;
}
use super::*;
