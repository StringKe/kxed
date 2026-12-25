/// HLC 吸收观测到的最大 sequence；一个合法身份的对端若能把它推到 u64 上限，接收端此后的每次 Put/Evict 都分到同一个 sequence，被按节点的 revision 闸门丢弃。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_peer_cannot_push_the_presence_clock_beyond_the_admitted_lead() {
    let (a_fabric, a_presence, _) =
        boot_network_presence(FabricSettings::with_isolated_ephemeral_ports().unwrap()).await;
    let mut b_config = FabricSettings::with_isolated_ephemeral_ports().unwrap();
    b_config.seeds = vec![a_fabric.gossip_advertise().unwrap().to_string()];
    b_config.placement_quorum = 2;
    let (b_fabric, b_presence, _) = boot_network_presence(b_config).await;
    wait_pair_ready(&a_fabric, &b_fabric).await;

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
            Err(AckError::NoRoute),
            "kind {kind}"
        );
    }
    assert!(b_fabric.presence().get(&forged).is_none());
    assert!(
        b_presence
            .render_metrics()
            .contains("kxed_presence_sequence_ahead_reject_total 2\n")
    );

    let uid = Uid(Bytes::from_static(b"after-the-forged-clock"));
    let connection = b_presence.conns.alloc();
    let (sender, _receiver) = mpsc::channel::<ClientFrame>(1);
    b_presence
        .bind_user(uid.clone(), connection, sender)
        .expect("bind after the forged frames");
    assert!(b_fabric.presence().get_owner(&uid, b).is_some());
    tokio::time::timeout(EVENT_LIMIT, async {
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
    tokio::time::timeout(EVENT_LIMIT, async {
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

const DAYS_2: u64 = 48 * 60 * 60 * 1_000;

async fn eventually(what: &str, mut ready: impl FnMut() -> bool) {
    tokio::time::timeout(EVENT_LIMIT, async {
        while !ready() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("{what}"));
}

/// A 的墙钟偏移在 B 加入之前设好，B 一出现在视图里 A 的首轮快照就带着这个时钟。
async fn pair(
    a_wall_offset_ms: u64,
) -> (
    FabricHandle,
    Arc<PresenceRuntime>,
    FabricHandle,
    Arc<PresenceRuntime>,
) {
    let (a_fabric, a_presence, _) =
        boot_network_presence(FabricSettings::with_isolated_ephemeral_ports().unwrap()).await;
    a_presence
        .wall_offset_ms
        .store(a_wall_offset_ms, Ordering::Release);
    let mut config = FabricSettings::with_isolated_ephemeral_ports().unwrap();
    config.seeds = vec![a_fabric.gossip_advertise().unwrap().to_string()];
    config.placement_quorum = 2;
    let (b_fabric, b_presence, _) = boot_network_presence(config).await;
    wait_pair_ready(&a_fabric, &b_fabric).await;
    (a_fabric, a_presence, b_fabric, b_presence)
}

/// 墙钟被拨快两天又拨回：拨快期间的帧全被对端拒收，拨回后本机在一个 reconcile 周期内重新编号，拨快期间建立的 route 送达对端，之后的 unbind 仍按 LWW 删除它，不必等时钟追平或重启进程。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_corrected_wall_clock_recovers_without_a_restart() {
    let (a_fabric, a_presence, b_fabric, b_presence) = pair(DAYS_2).await;
    let a = a_fabric.local_id();
    let uid = Uid(Bytes::from_static(b"bound-while-the-clock-ran-ahead"));
    let connection = a_presence.conns.alloc();
    let (sender, _receiver) = mpsc::channel::<ClientFrame>(1);
    a_presence
        .bind_user(uid.clone(), connection, sender)
        .expect("bind while the clock runs ahead");
    eventually("the peer never refused the leading clock", || {
        metric(&b_presence, "kxed_presence_sequence_ahead_reject_total") > 0
    })
    .await;
    assert!(b_fabric.presence().get_owner(&uid, a).is_none());

    a_presence.wall_offset_ms.store(0, Ordering::Release);
    eventually(
        "the route bound under the runaway clock never reached the peer",
        || b_fabric.presence().get_owner(&uid, a).is_some(),
    )
    .await;
    assert!(metric(&a_presence, "kxed_presence_clock_rebase_total") >= 1);
    a_presence.unbind_user(&uid, connection).unwrap();
    assert!(a_fabric.presence().get(&uid).is_none());
    eventually(
        "the unbind after the renumbering never reached the peer",
        || b_fabric.presence().get(&uid).is_none(),
    )
    .await;

    a_presence.shutdown().await.unwrap();
    b_presence.shutdown().await.unwrap();
    a_fabric.shutdown().await;
    b_fabric.shutdown().await;
}

/// 对端持续拒收时，整份快照不能每 250ms 重发一次：失败按对端指数退避，第 n 次失败后至少等 250ms×(2^(n-1)-1)。
/// 观察到第 k 次失败时第 k+1 次尚未发生，第 k+1 到 k+5 次之间按退避至少隔 250ms×(1+3+7+15)，每 tick 重发只要 4 个 tick。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_peer_that_keeps_refusing_snapshots_is_retried_with_backoff() {
    let (a_fabric, a_presence, b_fabric, b_presence) = pair(DAYS_2).await;
    let refused = || {
        metric(
            &a_presence,
            "kxed_presence_sync_failure_total{reason=\"no_route\"}",
        )
    };
    eventually("the owner never saw the refusal", || refused() > 0).await;
    let first = refused();
    let observed = Instant::now();
    eventually("the owner stopped retrying the refusing peer", || {
        refused() >= first + 5
    })
    .await;
    let spread = observed.elapsed();

    let _ = a_presence.shutdown().await;
    b_presence.shutdown().await.unwrap();
    a_fabric.shutdown().await;
    b_fabric.shutdown().await;
    let every_tick = RECONCILE_INTERVAL * 4;
    let backoff = RECONCILE_INTERVAL * (1 + 3 + 7 + 15);
    assert!(
        spread >= geometric_midpoint(every_tick, backoff),
        "five snapshot rounds were sent to a refusing peer within {spread:?}"
    );
}

use super::support::metric;
use super::*;
use crate::presence::types::RECONCILE_INTERVAL;
use kxed_core::testing::geometric_midpoint;
use std::time::Instant;
