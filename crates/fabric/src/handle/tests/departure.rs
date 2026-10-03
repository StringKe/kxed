use super::*;

async fn wait_until_departure(label: &str, condition: impl Fn() -> bool) {
    tokio::time::timeout(Duration::from_secs(10), async {
        while !condition() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("{label}"));
}

/// 优雅退出必须在链路上留下痕迹。membership 没有 leave，靠 phi 判死要几秒；
/// 这段窗口里对端只能看到 EOF，分不出「断线要重试」与「已离开不必重试」。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_graceful_peer_shutdown_is_visible_before_membership_declares_it_dead() {
    let (smaller, larger) = boot_controlled_pair("session-departure-contract").await;
    let leaving = larger.local_id();
    assert!(!smaller.peer_departed(leaving));

    larger.shutdown().await;
    wait_until_departure("graceful peer departure was not observed", || {
        smaller.peer_departed(leaving)
    })
    .await;
    let peak = || smaller.metrics().peak_live_nodes.load(Ordering::Relaxed);
    wait_until_departure("the peak did not follow the graceful departure", || {
        peak() == 1
    })
    .await;
    assert_eq!(
        smaller.live_nodes().len(),
        2,
        "membership judged the peer dead before the departure and the lowered peak were observed"
    );
    smaller.shutdown().await;
}

/// crash 与 emergency stop 不发这一帧，对端仍然只能靠 membership 判死，
/// 因此在原来的错误分类里继续重试。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_emergency_stop_never_claims_the_peer_has_departed() {
    let (smaller, larger) = boot_controlled_pair("session-crash-contract").await;
    let crashed = larger.local_id();

    larger.emergency_stop();
    wait_until_departure("the crashed session was not torn down", || {
        smaller.session_count() == 0
    })
    .await;
    assert!(!smaller.peer_departed(crashed));
    assert_eq!(smaller.metrics().peak_live_nodes.load(Ordering::Relaxed), 2);
    smaller.shutdown().await;
}
