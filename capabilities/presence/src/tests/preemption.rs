#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn newer_bind_preempts_a_canonical_owner_whose_clock_runs_ahead() {
    let (a_fabric, a_presence, _) =
        boot_network_presence(FabricConfig::with_ephemeral_ports().unwrap()).await;
    let mut b_config = FabricConfig::with_ephemeral_ports().unwrap();
    b_config.seeds = vec![a_fabric.gossip_advertise().unwrap().to_string()];
    b_config.placement_quorum = 2;
    let (b_fabric, b_presence, _) = boot_network_presence(b_config).await;
    tokio::time::timeout(Duration::from_secs(10), async {
        while a_fabric.session_count() != 1 || b_fabric.session_count() != 1 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("Fabric pair did not converge");

    let uid = Uid(Bytes::from_static(b"preempted-owner"));
    let stale = a_presence.conns.alloc();
    let (stale_sender, mut stale_receiver) = mpsc::channel(4);
    a_presence
        .bind_user(uid.clone(), stale, stale_sender)
        .expect("old owner bind");
    tokio::time::timeout(Duration::from_secs(10), async {
        while b_fabric
            .presence()
            .get_owner(&uid, a_fabric.local_id())
            .is_none()
        {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("old owner never became canonical on the new node");

    // 旧 owner 的 sequence 领先一小时，等于 2.36e11 个槽。
    let ahead = sequence_one_hour_ahead();
    let put = Put {
        uid: uid.clone(),
        node: a_fabric.local_id().0,
        generation: a_fabric.local_generation(),
        seq: ahead,
    };
    a_presence.apply_put_value(put.clone()).unwrap();
    b_presence.apply_put_value(put).unwrap();
    assert_eq!(b_fabric.presence().get(&uid).unwrap().seq, ahead);

    let fresh = b_presence.conns.alloc();
    let (fresh_sender, mut fresh_receiver) = mpsc::channel(4);
    b_presence
        .bind_user(uid.clone(), fresh, fresh_sender)
        .expect("new owner bind");
    assert_eq!(
        b_fabric.presence().get(&uid).map(|entry| entry.node),
        Some(b_fabric.local_id())
    );
    tokio::time::timeout(Duration::from_secs(10), async {
        while a_fabric
            .presence()
            .get_owner(&uid, b_fabric.local_id())
            .is_none()
        {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("old owner never accepted the preemption");

    let pushed = ClientFrame::Bytes(Bytes::from_static(b"after-preemption"));
    a_presence
        .push_bytes(&uid, pushed.encode().unwrap())
        .expect("push from the process that used to own the uid");
    assert_eq!(
        tokio::time::timeout(Duration::from_secs(2), fresh_receiver.recv())
            .await
            .unwrap(),
        Some(pushed)
    );
    assert!(stale_receiver.try_recv().is_err());

    a_presence.shutdown().await.unwrap();
    b_presence.shutdown().await.unwrap();
    a_fabric.shutdown().await;
    b_fabric.shutdown().await;
}

/// 抢占者断开后，旧 owner 进程上仍在线的连接必须重新可达：N=1 下同一 uid 只要还有连接就可达。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_preempted_connection_is_reachable_again_after_the_preemptor_leaves() {
    let (a_fabric, a_presence, _) =
        boot_network_presence(FabricConfig::with_ephemeral_ports().unwrap()).await;
    let mut b_config = FabricConfig::with_ephemeral_ports().unwrap();
    b_config.seeds = vec![a_fabric.gossip_advertise().unwrap().to_string()];
    b_config.placement_quorum = 2;
    let (b_fabric, b_presence, _) = boot_network_presence(b_config).await;
    tokio::time::timeout(Duration::from_secs(10), async {
        while a_fabric.session_count() != 1 || b_fabric.session_count() != 1 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("Fabric pair did not converge");
    let owner_on = |fabric: &FabricHandle, uid: &Uid, node: NodeId| {
        fabric.presence().get_owner(uid, node).is_some()
    };

    let uid = Uid(Bytes::from_static(b"orphaned-owner"));
    let stale = a_presence.conns.alloc();
    let (stale_sender, mut stale_receiver) = mpsc::channel(4);
    a_presence
        .bind_user(uid.clone(), stale, stale_sender)
        .expect("old owner bind");
    tokio::time::timeout(Duration::from_secs(10), async {
        while !owner_on(&b_fabric, &uid, a_fabric.local_id()) {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("old owner never became canonical on the new node");
    let fresh = b_presence.conns.alloc();
    let (fresh_sender, _fresh_receiver) = mpsc::channel(4);
    b_presence
        .bind_user(uid.clone(), fresh, fresh_sender)
        .expect("preempting bind");
    tokio::time::timeout(Duration::from_secs(10), async {
        while !owner_on(&a_fabric, &uid, b_fabric.local_id()) {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("old owner never accepted the preemption");

    b_presence
        .unbind_user(&uid, fresh)
        .expect("preemptor leaves");
    tokio::time::timeout(Duration::from_secs(10), async {
        while !owner_on(&b_fabric, &uid, a_fabric.local_id()) {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the remaining connection never became reachable again");
    let pushed = ClientFrame::Bytes(Bytes::from_static(b"after-the-preemptor-left"));
    b_presence
        .push_bytes(&uid, pushed.encode().unwrap())
        .expect("push to the remaining connection");
    assert_eq!(
        tokio::time::timeout(Duration::from_secs(2), stale_receiver.recv())
            .await
            .unwrap(),
        Some(pushed)
    );

    a_presence.shutdown().await.unwrap();
    b_presence.shutdown().await.unwrap();
    a_fabric.shutdown().await;
    b_fabric.shutdown().await;
}

fn sequence_one_hour_ahead() -> u64 {
    use std::time::{SystemTime, UNIX_EPOCH};
    let millis = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64;
    (millis + 60 * 60 * 1000) << 16
}

#[tokio::test]
async fn single_connection_gate_closes_the_superseded_connection_in_the_same_process() {
    let fabric = FabricHandle::local_only(CountingHandler::new()).await;
    let presence = PresenceRuntime::new(fabric.clone()).unwrap();
    presence.set_single_connection(true);
    let uid = Uid(Bytes::from_static(b"single-login-local"));

    let first = presence.conns.alloc();
    let (first_sender, mut first_receiver) = mpsc::channel(4);
    presence
        .bind_user(uid.clone(), first, first_sender)
        .expect("first bind");
    let second = presence.conns.alloc();
    let (second_sender, mut second_receiver) = mpsc::channel(4);
    presence
        .bind_user(uid.clone(), second, second_sender)
        .expect("second bind");

    // 被抢占的连接必须真的关闭，而不是留着一条静默的 sink。
    assert_eq!(first_receiver.recv().await, None);
    assert_eq!(presence.conns.uid_count(), 1);
    let pushed = ClientFrame::Bytes(Bytes::from_static(b"only-the-newest"));
    presence.deliver_local(&uid, pushed.clone()).unwrap();
    assert_eq!(second_receiver.recv().await, Some(pushed));

    presence.shutdown().await.unwrap();
    fabric.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn single_connection_gate_closes_the_older_connection_on_another_process() {
    let (a_fabric, a_presence, _) =
        boot_network_presence(FabricConfig::with_ephemeral_ports().unwrap()).await;
    let mut b_config = FabricConfig::with_ephemeral_ports().unwrap();
    b_config.seeds = vec![a_fabric.gossip_advertise().unwrap().to_string()];
    b_config.placement_quorum = 2;
    let (b_fabric, b_presence, _) = boot_network_presence(b_config).await;
    a_presence.set_single_connection(true);
    b_presence.set_single_connection(true);
    tokio::time::timeout(Duration::from_secs(10), async {
        while a_fabric.session_count() != 1 || b_fabric.session_count() != 1 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("Fabric pair did not converge");

    let uid = Uid(Bytes::from_static(b"single-login-cluster"));
    let old = a_presence.conns.alloc();
    let (old_sender, mut old_receiver) = mpsc::channel(4);
    a_presence
        .bind_user(uid.clone(), old, old_sender)
        .expect("old connection bind");
    tokio::time::timeout(Duration::from_secs(10), async {
        while b_fabric
            .presence()
            .get_owner(&uid, a_fabric.local_id())
            .is_none()
        {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("old connection never became canonical on the new node");

    let fresh = b_presence.conns.alloc();
    let (fresh_sender, mut fresh_receiver) = mpsc::channel(4);
    b_presence
        .bind_user(uid.clone(), fresh, fresh_sender)
        .expect("new connection bind");

    // 抢占指令走既有 KIND_PRESENCE_PUT 广播，旧连接所在进程收到后主动关闭它。
    assert_eq!(
        tokio::time::timeout(Duration::from_secs(10), old_receiver.recv())
            .await
            .expect("old connection was never closed"),
        None
    );
    assert_eq!(a_presence.conns.uid_count(), 0);

    let pushed = ClientFrame::Bytes(Bytes::from_static(b"after-single-login"));
    b_presence
        .push_bytes(&uid, pushed.encode().unwrap())
        .expect("push to the surviving connection");
    assert_eq!(
        tokio::time::timeout(Duration::from_secs(2), fresh_receiver.recv())
            .await
            .unwrap(),
        Some(pushed)
    );

    a_presence.shutdown().await.unwrap();
    b_presence.shutdown().await.unwrap();
    a_fabric.shutdown().await;
    b_fabric.shutdown().await;
}

/// 单登录下新 bind 的 route 写入因全局预算被拒时，本机旧连接不能被一起摘下并关闭。
#[tokio::test]
async fn a_rejected_single_login_bind_keeps_the_existing_connection() {
    let fabric = FabricHandle::local_only(CountingHandler::new()).await;
    let presence = PresenceRuntime::new(fabric.clone()).unwrap();
    presence.set_single_connection(true);
    let uid = Uid(Bytes::from_static(b"single-login-rejected-rebind"));
    let (old_sender, mut old_receiver) = mpsc::channel(4);
    presence
        .bind_user(uid.clone(), presence.conns.alloc(), old_sender)
        .unwrap();
    // 孤儿连接：canonical route 已不在，而旧连接仍在本机。
    assert!(fabric.presence().evict(&uid, fabric.local_id(), u64::MAX));
    let filler = NodeId(u128::MAX);
    let mut index = 0u64;
    for size in [60_000, 4096, 64, 9] {
        loop {
            let mut bytes = vec![0u8; size];
            bytes[..8].copy_from_slice(&index.to_le_bytes());
            index += 1;
            if fabric
                .presence()
                .put(Uid(Bytes::from(bytes)), filler, 1)
                .is_err()
            {
                break;
            }
        }
    }

    let (new_sender, _new_receiver) = mpsc::channel(4);
    assert_eq!(
        presence.bind_user(uid.clone(), presence.conns.alloc(), new_sender),
        Err(Reject::Busy)
    );
    assert!(
        presence.conns.has_live(&uid),
        "the old connection was unbound"
    );
    assert!(
        matches!(
            old_receiver.try_recv(),
            Err(tokio::sync::mpsc::error::TryRecvError::Empty)
        ),
        "the old connection was closed"
    );
    presence.shutdown().await.unwrap();
    fabric.shutdown().await;
}

use super::*;
