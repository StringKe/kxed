use super::*;

/// close_queues 的 notify_waiters 落在 outbound_drained 与 select 注册之间时，
/// writer 会永久停在无 timer 的 select 上，retire_session 的清理随之挂死。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn writer_exits_when_close_races_the_idle_park() {
    for _ in 0..200 {
        let harness = writer_harness(usize::MAX);
        let session = harness.session.clone();
        let (_session, _writes, task) = start_writer(harness);
        let closer = session.clone();
        let racer = tokio::spawn(async move {
            closer.release_credit(1);
            closer.close(CloseReason::Shutdown);
        });
        racer.await.expect("close task");
        tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, task)
            .await
            .expect("writer never observed close")
            .expect("writer task");
    }
}

/// membership 更新按 gossip 里的旧值重写 accepting；对端发过 Departing 之后不能被它改回接纳。
#[tokio::test]
async fn a_departed_peer_stays_not_accepting_across_membership_updates() {
    let session = writer_harness(usize::MAX).session;
    session.set_peer_accepting(false);
    session.set_peer_accepting(true);
    assert!(session.peer_accepting());

    session.mark_peer_departed();
    assert!(!session.peer_accepting());
    session.set_peer_accepting(true);
    assert!(!session.peer_accepting());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_membership_update_racing_departure_never_leaves_the_peer_accepting() {
    for _ in 0..200 {
        let session = writer_harness(usize::MAX).session;
        let updater = session.clone();
        let update = tokio::spawn(async move { updater.set_peer_accepting(true) });
        session.mark_peer_departed();
        update.await.expect("membership update task");
        assert!(!session.peer_accepting());
    }
}
