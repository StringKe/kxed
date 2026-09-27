async fn wait_owner(fabric: &FabricHandle, uid: &Uid, owner: Option<NodeId>, context: &str) {
    tokio::time::timeout(Duration::from_secs(10), async {
        while fabric.presence().get(uid).map(|entry| entry.node) != owner {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect(context);
}

/// 接纳远端 route 本身不产生孤儿候选：只有顶替了本机仍有活连接的 uid 才进入复查，
/// 否则任何 N>1 集群都会每个 tick 全量扫描本机连接。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn orphan_reclaim_only_rechecks_uids_displaced_from_a_live_local_connection() {
    let (a_fabric, a_presence, _) =
        boot_network_presence_without_reconcile(FabricConfig::with_ephemeral_ports().unwrap())
            .await;
    let mut b_config = FabricConfig::with_ephemeral_ports().unwrap();
    b_config.seeds = vec![a_fabric.gossip_advertise().unwrap().to_string()];
    b_config.placement_quorum = 2;
    let (b_fabric, b_presence, _) = boot_network_presence_without_reconcile(b_config).await;
    tokio::time::timeout(Duration::from_secs(10), async {
        while a_fabric.session_count() != 1 || b_fabric.session_count() != 1 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("Fabric pair did not converge");
    let (a_id, b_id) = (a_fabric.local_id(), b_fabric.local_id());

    let local_only = Uid(Bytes::from_static(b"local-only"));
    let (local_sender, _local_receiver) = mpsc::channel(4);
    a_presence
        .bind_user(local_only.clone(), a_presence.conns.alloc(), local_sender)
        .expect("local bind");
    let remote_only = Uid(Bytes::from_static(b"remote-only"));
    let (remote_sender, _remote_receiver) = mpsc::channel(4);
    b_presence
        .bind_user(remote_only.clone(), b_presence.conns.alloc(), remote_sender)
        .expect("remote bind");
    wait_owner(
        &a_fabric,
        &remote_only,
        Some(b_id),
        "remote route never arrived",
    )
    .await;
    assert_eq!(a_presence.reclaim_orphaned_routes(), 0);

    let contested = Uid(Bytes::from_static(b"contested"));
    let (stale_sender, mut stale_receiver) = mpsc::channel(4);
    a_presence
        .bind_user(contested.clone(), a_presence.conns.alloc(), stale_sender)
        .expect("old owner bind");
    wait_owner(
        &b_fabric,
        &contested,
        Some(a_id),
        "old owner never reached B",
    )
    .await;
    let fresh = b_presence.conns.alloc();
    let (fresh_sender, _fresh_receiver) = mpsc::channel(4);
    b_presence
        .bind_user(contested.clone(), fresh, fresh_sender)
        .expect("preempting bind");
    wait_owner(
        &a_fabric,
        &contested,
        Some(b_id),
        "preemption never reached A",
    )
    .await;
    // route 写入与记入候选集合在同一次 apply 内先后发生，等候选落定再复查。
    tokio::time::timeout(Duration::from_secs(10), async {
        while !a_presence.displaced.lock().contains(&contested) {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("displaced uid never became an orphan candidate");
    let candidate = || {
        a_presence
            .displaced
            .lock()
            .get(&contested)
            .map(|uid| uid.0.as_ptr())
    };
    let noted = candidate();
    assert_eq!(a_presence.reclaim_orphaned_routes(), 1);
    assert_eq!(
        candidate(),
        noted,
        "复查未收回时原样放回候选，不重新复制 uid"
    );
    assert_eq!(
        a_presence.reclaim_orphaned_routes(),
        1,
        "仍被远端持有的 uid 下一轮继续复查"
    );

    b_presence
        .unbind_user(&contested, fresh)
        .expect("preemptor leaves");
    wait_owner(&a_fabric, &contested, None, "preemptor route never evicted").await;
    assert_eq!(a_presence.reclaim_orphaned_routes(), 1);
    assert_eq!(
        a_fabric.presence().get(&contested).map(|entry| entry.node),
        Some(a_id)
    );
    assert_eq!(a_presence.reclaim_orphaned_routes(), 0);
    wait_owner(
        &b_fabric,
        &contested,
        Some(a_id),
        "reclaimed route never reached B",
    )
    .await;
    let pushed = ClientFrame::Bytes(Bytes::from_static(b"after-reclaim"));
    b_presence
        .push_bytes(&contested, pushed.encode().unwrap())
        .expect("push to the reclaimed connection");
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

use super::*;
