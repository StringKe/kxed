#[tokio::test]
async fn local_bind_is_online_until_unbind() {
    let fabric = FabricHandle::local_only(CountingHandler::new()).await;
    let presence = PresenceRuntime::new(fabric.clone()).unwrap();
    let uid = Uid(Bytes::from_static(b"query-local"));
    assert!(!presence.is_online(&uid));
    assert_eq!(presence.online_count(), 0);

    let id = presence.conns.alloc();
    let (sender, _receiver) = mpsc::channel::<ClientFrame>(1);
    presence.bind_user(uid.clone(), id, sender).expect("bind");
    assert!(presence.is_online(&uid));
    assert!(presence.is_online_local(&uid));
    assert_eq!(presence.online_count(), 1);
    assert_eq!(presence.local_online_count(), 1);

    presence.unbind_user(&uid, id).expect("unbind");
    assert!(!presence.is_online(&uid));
    assert!(!presence.is_online_local(&uid));
    assert_eq!(presence.online_count(), 0);
    assert_eq!(presence.local_online_count(), 0);
    presence.shutdown().await.unwrap();
    fabric.shutdown().await;
}

/// termination 窗口里的连接仍持有 route，但推送已返回 `Closed`，查询与推送结局一致。
#[tokio::test]
async fn terminating_connection_is_not_online() {
    let fabric = FabricHandle::local_only(CountingHandler::new()).await;
    let presence = PresenceRuntime::new(fabric.clone()).unwrap();
    let uid = Uid(Bytes::from_static(b"query-terminating"));
    let id = presence.conns.alloc();
    let (sender, receiver) = mpsc::channel::<ClientFrame>(1);
    presence.bind_user(uid.clone(), id, sender).expect("bind");
    drop(receiver);

    assert_eq!(fabric.presence().get(&uid).unwrap().node, fabric.local_id());
    assert!(!presence.is_online(&uid));
    assert!(!presence.is_online_local(&uid));
    assert_eq!(presence.local_online_count(), 0);
    assert_eq!(presence.online_count(), 1);
    presence.unbind_user(&uid, id).expect("unbind");
    presence.shutdown().await.unwrap();
    fabric.shutdown().await;
}

#[tokio::test]
async fn route_owned_by_a_non_member_is_offline() {
    let fabric = FabricHandle::local_only(CountingHandler::new()).await;
    let presence = PresenceRuntime::new(fabric.clone()).unwrap();
    let uid = Uid(Bytes::from_static(b"query-departed"));
    let departed = NodeId(fabric.local_id().0.wrapping_add(1));
    fabric.presence().put(uid.clone(), departed, 1, 7).unwrap();

    assert!(!presence.is_online(&uid));
    assert_eq!(presence.online_count(), 0);
    presence.shutdown().await.unwrap();
    fabric.shutdown().await;
}

#[tokio::test]
async fn closed_runtime_reports_nobody_online() {
    let fabric = FabricHandle::local_only(CountingHandler::new()).await;
    let presence = PresenceRuntime::new(fabric.clone()).unwrap();
    let uid = Uid(Bytes::from_static(b"query-closed"));
    let (sender, _receiver) = mpsc::channel::<ClientFrame>(1);
    presence
        .bind_user(uid.clone(), presence.conns.alloc(), sender)
        .expect("bind");
    presence.begin_shutdown();

    assert!(!presence.is_online(&uid));
    assert!(!presence.is_online_local(&uid));
    assert_eq!(presence.online_count(), 0);
    assert_eq!(presence.local_online_count(), 0);
    presence.shutdown().await.unwrap();
    fabric.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn peer_sees_a_remote_bind_and_its_unbind() {
    let (a_fabric, a_presence, _) =
        boot_network_presence(FabricSettings::with_isolated_ephemeral_ports().unwrap()).await;
    let mut b_config = FabricSettings::with_isolated_ephemeral_ports().unwrap();
    b_config.seeds = vec![a_fabric.gossip_advertise().unwrap().to_string()];
    b_config.placement_quorum = 2;
    let (b_fabric, b_presence, _) = boot_network_presence(b_config).await;
    wait_pair_ready(&a_fabric, &b_fabric).await;

    let uid = Uid(Bytes::from_static(b"query-remote"));
    let id = a_presence.conns.alloc();
    let (sender, _receiver) = mpsc::channel::<ClientFrame>(1);
    a_presence.bind_user(uid.clone(), id, sender).expect("bind");
    wait_until(|| b_presence.is_online(&uid))
        .await
        .expect("peer never saw the remote bind");
    assert!(!b_presence.is_online_local(&uid));
    assert_eq!(b_presence.online_count(), 1);
    assert_eq!(b_presence.local_online_count(), 0);

    a_presence.unbind_user(&uid, id).expect("unbind");
    wait_until(|| !b_presence.is_online(&uid))
        .await
        .expect("peer never saw the remote unbind");
    assert_eq!(b_presence.online_count(), 0);

    a_presence.shutdown().await.unwrap();
    b_presence.shutdown().await.unwrap();
    a_fabric.shutdown().await;
    b_fabric.shutdown().await;
}

async fn wait_until(condition: impl Fn() -> bool) -> Result<(), tokio::time::error::Elapsed> {
    tokio::time::timeout(EVENT_LIMIT, async {
        while !condition() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
}

use super::*;
