//! 停机时的最终 Empty snapshot 对还在 membership 里、窗口内没亲自回过 Busy 拒收的对端到期放弃，对回过拒收的活对端到期仍报错。这些对端都没宣告离开，也都没被 membership 判死。

async fn pair() -> (
    (FabricHandle, Arc<PresenceRuntime>),
    (
        FabricHandle,
        Arc<PresenceRuntime>,
        Arc<support::NetworkMailbox>,
    ),
) {
    let (a_fabric, a_presence, _) =
        boot_network_presence(FabricSettings::with_isolated_ephemeral_ports().unwrap()).await;
    let mut config = FabricSettings::with_isolated_ephemeral_ports().unwrap();
    config.seeds = vec![a_fabric.gossip_advertise().unwrap().to_string()];
    config.placement_quorum = 2;
    let (b_fabric, b_presence, b_mailbox) = boot_network_presence(config).await;
    wait_pair_ready(&a_fabric, &b_fabric).await;
    ((a_fabric, a_presence), (b_fabric, b_presence, b_mailbox))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_crashed_peer_still_in_membership_does_not_fail_the_shutdown() {
    let ((a_fabric, a_presence), (b_fabric, b_presence, _)) = pair().await;
    let (b_node, b_generation) = (b_fabric.local_id(), b_fabric.local_generation());

    // emergency_stop 不发 Departing 也不发最终 Empty，A 只看到 session 断开。
    b_fabric.emergency_stop();
    let shutdown = a_presence.shutdown().await;
    assert_eq!(
        a_fabric.live_node_generation(b_node),
        Some(b_generation),
        "membership judged the crashed peer dead during the drain, so the abandon path was not exercised"
    );
    assert!(!a_fabric.has_peer_departed(b_node));
    assert!(shutdown.is_ok(), "{shutdown:?}");
    assert_eq!(
        support::metric(&a_presence, "kxed_presence_final_snapshot_abandon_total"),
        1
    );
    a_fabric.shutdown().await;
    drop(b_presence);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_live_peer_that_keeps_refusing_the_final_snapshot_still_fails_the_shutdown() {
    let ((a_fabric, a_presence), (b_fabric, b_presence, b_mailbox)) = pair().await;

    b_mailbox.refuse_sync_frames(Reject::Busy);
    let shutdown = a_presence.shutdown().await;
    assert!(
        matches!(&shutdown, Err(crate::presence::PresenceShutdownError::FinalSnapshot(reason)) if reason.contains("shutdown deadline elapsed")),
        "{shutdown:?}"
    );
    // A 的 runtime 已关闭，B 发给它的最终 Empty 是否被接纳不在本用例的断言范围内。
    let _ = b_presence.shutdown().await;
    a_fabric.shutdown().await;
    b_fabric.shutdown().await;
}

/// 窗口里回过 Busy 的对端随后断开，最后一次失败是 `PeerDead`，它仍算应答过的活对端，到期报错而不是放弃。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_peer_that_refused_once_in_the_window_is_not_abandoned_after_it_goes_silent() {
    let ((a_fabric, a_presence), (b_fabric, b_presence, b_mailbox)) = pair().await;
    let b_node = b_fabric.local_id();

    b_mailbox.refuse_sync_frames(Reject::Busy);
    let shutdown = tokio::spawn({
        let presence = a_presence.clone();
        async move { presence.shutdown().await }
    });
    tokio::time::timeout(EVENT_LIMIT, async {
        while b_mailbox.empty_refusals() == 0 {
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
    })
    .await
    .expect("the peer never refused the final Empty");
    b_fabric.emergency_stop();
    let shutdown = shutdown.await.expect("shutdown task");
    assert!(
        a_fabric.live_node_generation(b_node).is_some(),
        "membership judged the peer dead during the drain"
    );
    assert!(
        matches!(&shutdown, Err(crate::presence::PresenceShutdownError::FinalSnapshot(reason)) if reason.contains("shutdown deadline elapsed")),
        "{shutdown:?}"
    );
    a_fabric.shutdown().await;
    drop(b_presence);
}

/// 对端只回 `Closed` 又一直不宣告离开：`Closed` 不证明对端活着（本机 session 随崩溃对端关闭时同样得到它），到期放弃。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_peer_that_only_answers_closed_is_abandoned_at_the_deadline() {
    let ((a_fabric, a_presence), (b_fabric, b_presence, b_mailbox)) = pair().await;
    let b_node = b_fabric.local_id();

    b_mailbox.refuse_sync_frames(Reject::Closed);
    let shutdown = a_presence.shutdown().await;
    assert!(
        b_mailbox.empty_refusals() > 0,
        "the peer never saw the final Empty"
    );
    assert!(!a_fabric.has_peer_departed(b_node));
    assert!(shutdown.is_ok(), "{shutdown:?}");
    let _ = b_presence.shutdown().await;
    a_fabric.shutdown().await;
    b_fabric.shutdown().await;
}

/// 对端停止读取而 session 未断（断电、SIGSTOP 的形态）：本机出站额度耗尽后只得到本机产生的 Busy，它不证明对端活着，到期放弃而不是报错。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_frozen_peer_that_exhausted_local_credit_is_abandoned_at_the_deadline() {
    let ((a_fabric, a_presence), (b_fabric, b_presence, _)) = pair().await;
    let (b_node, b_generation) = (b_fabric.local_id(), b_fabric.local_generation());

    b_fabric.pause_peer(a_fabric.local_id(), true);
    tokio::time::timeout(EVENT_LIMIT, async {
        while a_fabric
            .tell(Dest::Node(b_node), 40, Bytes::from_static(b"fill"))
            .is_ok()
        {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("the outbound credit towards the frozen peer never ran out");
    assert_eq!(
        a_fabric
            .tell_acked(
                Dest::Node(b_node),
                KIND_PRESENCE_SYNC,
                Bytes::from_static(b"probe"),
                Duration::from_millis(100),
            )
            .await,
        Err(AckError::Busy)
    );

    let shutdown = a_presence.shutdown().await;
    assert_eq!(a_fabric.live_node_generation(b_node), Some(b_generation));
    assert!(!a_fabric.has_peer_departed(b_node));
    assert!(shutdown.is_ok(), "{shutdown:?}");
    b_fabric.pause_peer(a_fabric.local_id(), false);
    let _ = b_presence.shutdown().await;
    a_fabric.shutdown().await;
    b_fabric.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_acknowledged_final_snapshot_does_not_increment_abandonment() {
    let ((a_fabric, a_presence), (b_fabric, b_presence, _)) = pair().await;
    a_presence.drain().await.unwrap();
    a_presence.drain().await.unwrap();
    assert_eq!(
        support::metric(&a_presence, "kxed_presence_final_snapshot_abandon_total"),
        0
    );
    a_presence.shutdown().await.unwrap();
    b_presence.shutdown().await.unwrap();
    a_fabric.shutdown().await;
    b_fabric.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_permanent_final_snapshot_refusal_does_not_count_as_abandonment() {
    for reject in [Reject::NoRoute, Reject::TooLarge] {
        let ((a_fabric, a_presence), (b_fabric, b_presence, b_mailbox)) = pair().await;
        b_mailbox.refuse_sync_frames(reject);
        let result = a_presence.drain_for(UNTESTED_DEADLINE).await;
        assert!(
            matches!(
                result,
                Err(crate::presence::PresenceShutdownError::FinalSnapshot(_))
            ),
            "{result:?}"
        );
        assert_eq!(
            support::metric(&a_presence, "kxed_presence_final_snapshot_abandon_total"),
            0
        );
        assert!(b_mailbox.empty_refusals() > 0);
        b_mailbox.refuse_sync_frames(Reject::Closed);
        a_fabric.emergency_stop();
        b_fabric.emergency_stop();
        drop(a_presence);
        drop(b_presence);
    }
}

use super::*;
use crate::fabric::{AckError, KIND_PRESENCE_SYNC};
use kxed_core::testing::UNTESTED_DEADLINE;
