/// HLC 吸收观测到的最大 sequence；一个合法身份的对端若能把它推到 u64 上限，
/// 接收端此后的每次 Put/Evict 都分到同一个 sequence，被按节点的 revision 闸门丢弃。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_peer_cannot_push_the_presence_clock_beyond_the_admitted_lead() {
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

    let node = a_fabric.local_id().0;
    let generation = a_fabric.local_generation();
    let forged = Uid(Bytes::from_static(b"saturated-sequence"));
    let frames = [
        (
            KIND_PRESENCE_PUT,
            postcard::to_allocvec(&Put {
                uid: forged.clone(),
                node,
                generation,
                seq: u64::MAX,
            })
            .unwrap(),
        ),
        (
            KIND_PRESENCE_SYNC,
            postcard::to_allocvec(&SyncFrame::Begin {
                node,
                generation,
                revision: u64::MAX,
                count: 0,
            })
            .unwrap(),
        ),
    ];
    let b = b_fabric.local_id();
    for (kind, payload) in frames {
        assert_eq!(
            a_fabric
                .tell_acked(
                    Dest::Node(b),
                    kind,
                    Bytes::from(payload),
                    Duration::from_secs(2)
                )
                .await,
            Err(AckErr::NoRoute),
            "kind {kind}"
        );
    }
    assert!(b_fabric.presence().get(&forged).is_none());
    assert!(b_presence
        .render_metrics()
        .contains("kxed_presence_sequence_ahead_reject_total 2\n"));

    let uid = Uid(Bytes::from_static(b"after-the-forged-clock"));
    let connection = b_presence.conns.alloc();
    let (sender, _receiver) = mpsc::channel::<ClientFrame>(1);
    b_presence
        .bind_user(uid.clone(), connection, sender)
        .expect("bind after the forged frames");
    assert!(b_fabric.presence().get_owner(&uid, b).is_some());
    tokio::time::timeout(Duration::from_secs(5), async {
        while a_fabric.presence().get_owner(&uid, b).is_none() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the peer never saw the bind");
    b_presence.unbind_user(&uid, connection).unwrap();
    assert!(
        b_fabric.presence().get(&uid).is_none(),
        "the local Evict was dropped by the revision gate"
    );
    tokio::time::timeout(Duration::from_secs(5), async {
        while a_fabric.presence().get(&uid).is_some() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the peer never saw the unbind");

    a_presence.shutdown().await.unwrap();
    b_presence.shutdown().await.unwrap();
    a_fabric.shutdown().await;
    b_fabric.shutdown().await;
}

use super::*;
