use super::*;
use crate::fabric::handle::mesh::MESH_TICK;
use crate::fabric::handle::mesh::backoff::{
    ADMISSION_RETRY, DIAL_BACKOFF_CEILING, WarnCause, retry_delay,
};
use crate::fabric::metrics::WARN_INTERVAL;

async fn wait_until(label: &str, condition: impl Fn() -> bool) {
    tokio::time::timeout(EVENT_LIMIT, async {
        while !condition() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("{label}"));
}

/// 首次失败仍在下一个 tick 重拨，之后间隔逐次翻倍并封顶，抑制持续握手失败下的高频重拨。
#[test]
fn consecutive_dial_failures_back_off_up_to_the_ceiling() {
    let backoff = DialBackoff::default();
    let peer = live_peer(20, 1, ProcessCapabilities::ALL);
    let start = Instant::now();
    assert!(backoff.due(&peer, start));

    let mut now = start;
    let mut previous = Duration::ZERO;
    for failures in 1..=10 {
        backoff.failed(&peer, None, now);
        let delay = retry_delay(failures);
        assert!(delay >= previous, "退避间隔不得缩短");
        assert!(delay <= DIAL_BACKOFF_CEILING);
        if !delay.is_zero() {
            assert!(!backoff.due(&peer, now + delay - Duration::from_millis(1)));
        }
        assert!(backoff.due(&peer, now + delay));
        previous = delay;
        now += delay;
    }
    assert_eq!(retry_delay(1), Duration::ZERO);
    assert_eq!(retry_delay(2), MESH_TICK * 2);
    assert_eq!(previous, DIAL_BACKOFF_CEILING);
}

/// 接纳被拒是成员视图尚未收敛，随 gossip 自愈：连续被拒也至多等一个 tick 再拨，不按失败翻倍。
#[test]
fn admission_refusals_retry_within_one_mesh_tick() {
    let backoff = DialBackoff::default();
    let peer = live_peer(21, 1, ProcessCapabilities::ALL);
    let mut now = Instant::now();
    for _ in 0..10 {
        backoff.refused(&peer, now);
        assert!(backoff.due(&peer, now + ADMISSION_RETRY));
        now += ADMISSION_RETRY;
    }
    backoff.failed(&peer, None, now);
    assert!(!backoff.due(&peer, now + ADMISSION_RETRY));
}

/// 换代或 capability 变化的对端是新进程，不继承低代次的退避；session 装上后同样清零。
#[test]
fn a_new_generation_or_an_installed_session_resets_the_backoff() {
    let backoff = DialBackoff::default();
    let old = live_peer(20, 1, ProcessCapabilities::ALL);
    let now = Instant::now();
    for _ in 0..5 {
        backoff.failed(&old, None, now);
    }
    assert!(!backoff.due(&old, now));
    assert!(backoff.due(&live_peer(20, 2, ProcessCapabilities::ALL), now));

    for _ in 0..5 {
        backoff.failed(&old, None, now);
    }
    assert!(!backoff.due(&old, now));
    backoff.clear(old.id);
    assert!(backoff.due(&old, now));
}

/// 同一对端持续鉴权失败只在首次、原因变化和每 30 秒写 warn，其余降为 debug 并计入 suppressed。
#[test]
fn repeated_handshake_failures_warn_once_per_cause_and_window() {
    let backoff = DialBackoff::default();
    let peer = live_peer(20, 1, ProcessCapabilities::ALL);
    let now = Instant::now();
    assert_eq!(backoff.failed(&peer, Some(WarnCause::Auth), now), Some(0));
    for _ in 0..3 {
        assert_eq!(backoff.failed(&peer, Some(WarnCause::Auth), now), None);
    }
    assert_eq!(
        backoff.failed(&peer, Some(WarnCause::Version), now),
        Some(3),
        "原因变化必须立即 warn"
    );
    assert_eq!(backoff.failed(&peer, Some(WarnCause::Version), now), None);
    assert_eq!(
        backoff.failed(&peer, Some(WarnCause::Version), now + WARN_INTERVAL),
        Some(1)
    );
    assert_eq!(backoff.failed(&peer, None, now + WARN_INTERVAL), None);

    let inbound = InboundWarnings::default();
    assert_eq!(inbound.permit(WarnCause::Auth, now), Some(0));
    assert_eq!(inbound.permit(WarnCause::Auth, now), None);
    assert_eq!(inbound.permit(WarnCause::Version, now), Some(0));
    assert_eq!(
        inbound.permit(WarnCause::Auth, now + WARN_INTERVAL),
        Some(1)
    );
}

/// 优雅退出的对端在 phi 判死前仍在成员视图里；较小 NodeId 一侧不得为它每 tick 重拨。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_departed_peer_is_not_redialed_while_membership_still_lists_it() {
    let (smaller, larger) = boot_controlled_pair("dial-departed-contract").await;
    let leaving = larger.local_id();
    larger.shutdown().await;
    wait_until("graceful departure was not observed", || {
        smaller.has_peer_departed(leaving) && smaller.session_count() == 0
    })
    .await;
    let attempts = smaller.inner.dial_attempts.load(Ordering::Relaxed);
    let failed = smaller.metrics().dial_failures.load(Ordering::Relaxed);
    tokio::time::sleep(MESH_TICK * 8).await;
    assert_eq!(
        smaller.live_nodes().len(),
        2,
        "membership judged the peer dead inside the window, so the check proves nothing"
    );
    assert_eq!(
        smaller.inner.dial_attempts.load(Ordering::Relaxed),
        attempts
    );
    assert_eq!(
        smaller.metrics().dial_failures.load(Ordering::Relaxed),
        failed
    );
    smaller.shutdown().await;
}

/// 握手期读到的 Departing 由安装时的 hook 补记，安装不得再把它当作「重连成功」抹掉。
#[tokio::test]
async fn a_departure_read_during_the_handshake_survives_install() {
    let handle = local_with_capabilities(ProcessCapabilities::ALL, CountingHandler::new()).await;
    let peer = live_peer(20, 3, ProcessCapabilities::ALL);
    update_test_members(&handle, std::slice::from_ref(&peer));
    let (stream, _remote) = crate::fabric::session::secure_pair().await;
    let session = start_session(
        &handle.inner,
        PeerHello {
            node: peer.id,
            generation: peer.generation,
            capabilities: peer.capabilities,
            task_gates: peer.task_gates,
        },
        &WireShapes::default(),
        stream,
    );
    session.mark_peer_departed();
    assert!(install_session(&handle.inner, session));
    assert!(handle.has_peer_departed(peer.id));
    handle.shutdown().await;
}

/// 发起方在接纳确认里拒绝本机属于接纳条件不成立，计入 `accept_peer_reject`，不混进握手 I/O 失败。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_initiator_refusal_is_counted_as_a_peer_reject() {
    let handle = FabricHandle::boot(
        FabricSettings::with_ephemeral_ports().unwrap(),
        CountingHandler::new(),
    )
    .await
    .unwrap();
    let stranger = FabricHandle::local_only(CountingHandler::new()).await;
    let stream = TcpStream::connect(handle.cluster_advertise().unwrap())
        .await
        .unwrap();
    let (mut stream, _, _) = exchange_hello(
        stream,
        local_hello(&stranger.inner),
        &WireShapes::default(),
        &stranger.inner.fabric_keys,
        HandshakeRole::Initiator,
    )
    .await
    .expect("loopback handshake");
    confirm_admission(&mut stream, HandshakeRole::Initiator, false)
        .await
        .expect("the refusal is written");
    wait_until("an initiator refusal was not counted", || {
        handle
            .render_metrics()
            .contains("kxed_fabric_accept_peer_reject_total 1")
    })
    .await;
    assert!(
        handle
            .render_metrics()
            .contains("kxed_fabric_accept_handshake_failure_total 0")
    );
    drop(stream);
    handle.shutdown().await;
    stranger.shutdown().await;
}
