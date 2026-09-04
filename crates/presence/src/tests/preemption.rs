#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn newer_bind_preempts_a_canonical_owner_whose_clock_runs_ahead() {
    let (a_fabric, a_presence, _) =
        boot_network_presence(FabricConfig::with_ephemeral_ports().unwrap()).await;
    let mut b_config = FabricConfig::with_ephemeral_ports().unwrap();
    b_config.seeds = vec![a_fabric.gossip_advertise().unwrap().to_string()];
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

fn sequence_one_hour_ahead() -> u64 {
    use std::time::{SystemTime, UNIX_EPOCH};
    let millis = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64;
    (millis + 60 * 60 * 1000) << 16
}
use super::*;
