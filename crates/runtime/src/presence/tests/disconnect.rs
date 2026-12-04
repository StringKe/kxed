//! 按 uid 强制断开：本进程关闭自己的连接，其余存活进程经 Presence 控制 topic 收到通知后关闭各自的连接。

use crate::presence::frame::{FrameSendError, FrameSink};
use crate::presence::runtime::decode_sync;
use kxed_core::CloseReason;

#[derive(Clone, Default)]
struct Closing(Arc<parking_lot::Mutex<Vec<CloseReason>>>);

impl Closing {
    fn reasons(&self) -> Vec<CloseReason> {
        self.0.lock().clone()
    }
}

impl FrameSink for Closing {
    fn try_send(&self, _frame: ClientFrame, _wire_bytes: usize) -> Result<(), FrameSendError> {
        Ok(())
    }

    fn is_closed(&self) -> bool {
        !self.0.lock().is_empty()
    }

    fn close_with(&self, reason: CloseReason) {
        self.0.lock().push(reason);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn every_local_connection_of_the_uid_closes_with_the_reason() {
    let fabric = FabricHandle::local_only(CountingHandler::new()).await;
    let presence = PresenceRuntime::new(fabric.clone()).unwrap();
    let uid = Uid(Bytes::from_static(b"revoked"));
    let other = Uid(Bytes::from_static(b"bystander"));
    let (phone, laptop, bystander) = (Closing::default(), Closing::default(), Closing::default());
    for (owner, sink) in [(&uid, &phone), (&uid, &laptop), (&other, &bystander)] {
        presence
            .bind_user(owner.clone(), presence.conns.alloc(), sink.clone())
            .unwrap();
    }

    let closed = presence
        .disconnect_user(&uid, CloseReason::Unauthorized)
        .unwrap();

    assert_eq!(closed, 2);
    assert_eq!(phone.reasons(), vec![CloseReason::Unauthorized]);
    assert_eq!(laptop.reasons(), vec![CloseReason::Unauthorized]);
    assert!(bystander.reasons().is_empty());
    assert_eq!(
        presence.disconnect_user(
            &Uid(Bytes::from_static(b"offline")),
            CloseReason::PolicyViolation
        ),
        Ok(0)
    );
    presence.shutdown().await.unwrap();
    assert_eq!(
        presence.disconnect_user(&uid, CloseReason::Unauthorized),
        Err(Reject::Closed)
    );
    fabric.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn connections_on_a_non_owner_process_close_on_the_notice() {
    let (a_fabric, a_presence, _) =
        boot_network_presence(FabricSettings::with_isolated_ephemeral_ports().unwrap()).await;
    let mut b_config = FabricSettings::with_isolated_ephemeral_ports().unwrap();
    b_config.seeds = vec![a_fabric.gossip_advertise().unwrap().to_string()];
    b_config.placement_quorum = 2;
    let (b_fabric, b_presence, _) = boot_network_presence(b_config).await;
    wait_pair_ready(&a_fabric, &b_fabric).await;

    let uid = Uid(Bytes::from_static(b"two-devices"));
    let (on_a, on_b) = (Closing::default(), Closing::default());
    a_presence
        .bind_user(uid.clone(), a_presence.conns.alloc(), on_a.clone())
        .unwrap();
    b_presence
        .bind_user(uid.clone(), b_presence.conns.alloc(), on_b.clone())
        .unwrap();

    // B 的另一代发来的通知不执行：那一代的决定由它自己负责。
    let stale = SyncFrame::Disconnect {
        node: b_fabric.local_id().0,
        generation: b_fabric.local_generation() + 1,
        seq: 1,
        uid: uid.clone(),
        code: CloseReason::Unauthorized.code(),
    };
    a_presence.apply_sync_frame(stale).unwrap();
    assert!(on_a.reasons().is_empty());

    assert_eq!(
        b_presence.disconnect_user(&uid, CloseReason::PolicyViolation),
        Ok(1)
    );
    assert_eq!(on_b.reasons(), vec![CloseReason::PolicyViolation]);
    tokio::time::timeout(EVENT_LIMIT, async {
        while on_a.reasons().is_empty() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the other process never closed its connection");
    assert_eq!(on_a.reasons(), vec![CloseReason::PolicyViolation]);

    // 顶号原因 `CloseReason::Replaced`（4002）跨实例同步同样精确透传。
    let replaced_uid = Uid(Bytes::from_static(b"replaced-across-nodes"));
    let (replaced_a, replaced_b) = (Closing::default(), Closing::default());
    a_presence
        .bind_user(
            replaced_uid.clone(),
            a_presence.conns.alloc(),
            replaced_a.clone(),
        )
        .unwrap();
    b_presence
        .bind_user(
            replaced_uid.clone(),
            b_presence.conns.alloc(),
            replaced_b.clone(),
        )
        .unwrap();
    assert_eq!(
        b_presence.disconnect_user(&replaced_uid, CloseReason::Replaced),
        Ok(1)
    );
    assert_eq!(replaced_b.reasons(), vec![CloseReason::Replaced]);
    tokio::time::timeout(EVENT_LIMIT, async {
        while replaced_a.reasons().is_empty() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the other process never closed its replaced connection");
    assert_eq!(replaced_a.reasons(), vec![CloseReason::Replaced]);

    a_presence.shutdown().await.unwrap();
    b_presence.shutdown().await.unwrap();
    a_fabric.shutdown().await;
    b_fabric.shutdown().await;
}

/// 刚入网的进程立刻撤销时，接收方可能还没观察到它；这条通知照常执行，发送方拿到的 `Ok` 才是真的。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_notice_from_a_process_not_yet_observed_still_closes() {
    let fabric = FabricHandle::local_only(CountingHandler::new()).await;
    let presence = PresenceRuntime::new(fabric.clone()).unwrap();
    let uid = Uid(Bytes::from_static(b"early-notice"));
    let sink = Closing::default();
    presence
        .bind_user(uid.clone(), presence.conns.alloc(), sink.clone())
        .unwrap();

    let early = SyncFrame::Disconnect {
        node: 99,
        generation: 1,
        seq: 1,
        uid: uid.clone(),
        code: CloseReason::Unauthorized.code(),
    };
    presence.apply_sync_frame(early).unwrap();

    assert_eq!(sink.reasons(), vec![CloseReason::Unauthorized]);
    presence.shutdown().await.unwrap();
    fabric.shutdown().await;
}

/// 时钟越过领先上限时，这条通知到不了对端：调用方必须拿到未送达，而不是 Ok。
/// 先把墙钟拨快两天分配 route，再拨回，本机 sequence 高出对端能接纳的范围。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_disconnect_above_the_sequence_lead_is_reported_as_undelivered() {
    let fabric = FabricHandle::local_only(CountingHandler::new()).await;
    let presence = PresenceRuntime::new(fabric.clone()).unwrap();
    presence
        .wall_offset_ms
        .store(48 * 60 * 60 * 1_000, Ordering::Release);
    let uid = Uid(Bytes::from_static(b"runaway-clock"));
    let sink = Closing::default();
    presence
        .bind_user(uid.clone(), presence.conns.alloc(), sink.clone())
        .unwrap();
    presence.wall_offset_ms.store(0, Ordering::Release);

    let closed = presence.disconnect_user(&uid, CloseReason::Unauthorized);

    assert_eq!(closed, Err(Reject::Busy));
    assert_eq!(sink.reasons(), vec![CloseReason::Unauthorized]);
    presence.shutdown().await.unwrap();
    fabric.shutdown().await;
}

#[test]
fn a_notice_with_an_unknown_close_code_does_not_decode() {
    let encode = |code: u16| {
        Bytes::from(
            postcard::to_allocvec(&SyncFrame::Disconnect {
                node: 7,
                generation: 1,
                seq: 2,
                uid: Uid(Bytes::from_static(b"u1")),
                code,
            })
            .unwrap(),
        )
    };
    assert!(matches!(
        decode_sync(&encode(4001)),
        Some(SyncFrame::Disconnect { code: 4001, .. })
    ));
    assert!(matches!(
        decode_sync(&encode(4002)),
        Some(SyncFrame::Disconnect { code: 4002, .. })
    ));
    assert_eq!(decode_sync(&encode(1000)), None);
    assert_eq!(decode_sync(&encode(4003)), None);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn single_connection_preemption_closes_old_connections_with_replaced_reason() {
    let (a_fabric, a_presence, _) =
        boot_network_presence(FabricSettings::with_isolated_ephemeral_ports().unwrap()).await;
    let mut b_config = FabricSettings::with_isolated_ephemeral_ports().unwrap();
    b_config.seeds = vec![a_fabric.gossip_advertise().unwrap().to_string()];
    b_config.placement_quorum = 2;
    let (b_fabric, b_presence, _) = boot_network_presence(b_config).await;
    a_presence.set_single_connection(true);
    b_presence.set_single_connection(true);
    wait_pair_ready(&a_fabric, &b_fabric).await;

    let uid = Uid(Bytes::from_static(b"single-login-replaced-reason"));
    let first_on_a = Closing::default();
    let second_on_a = Closing::default();
    a_presence
        .bind_user(uid.clone(), a_presence.conns.alloc(), first_on_a.clone())
        .expect("first bind");
    a_presence
        .bind_user(uid.clone(), a_presence.conns.alloc(), second_on_a.clone())
        .expect("second bind on same node");
    assert_eq!(first_on_a.reasons(), vec![CloseReason::Replaced]);
    assert!(second_on_a.reasons().is_empty());

    tokio::time::timeout(EVENT_LIMIT, async {
        while b_fabric
            .presence()
            .get_owner(&uid, a_fabric.local_id())
            .is_none()
        {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("route propagated to node b");

    let third_on_b = Closing::default();
    b_presence
        .bind_user(uid.clone(), b_presence.conns.alloc(), third_on_b.clone())
        .expect("third bind on remote node");
    tokio::time::timeout(EVENT_LIMIT, async {
        while second_on_a.reasons().is_empty() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("remote preemption closes old connection");
    assert_eq!(second_on_a.reasons(), vec![CloseReason::Replaced]);
    assert!(third_on_b.reasons().is_empty());

    a_presence.shutdown().await.unwrap();
    b_presence.shutdown().await.unwrap();
    a_fabric.shutdown().await;
    b_fabric.shutdown().await;
}

use super::*;
