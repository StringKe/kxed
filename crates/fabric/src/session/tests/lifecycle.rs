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
        tokio::time::timeout(Duration::from_secs(1), task)
            .await
            .expect("writer never observed close")
            .expect("writer task");
    }
}
