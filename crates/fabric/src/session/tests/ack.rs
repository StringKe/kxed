use super::*;

/// ack 队列满时 reader 停在 `queue_ack` 上；暂停切换共用 `close_notify` 唤醒，不能被当成 session 关闭。
#[tokio::test]
async fn a_pause_toggle_while_the_ack_queue_is_full_keeps_the_ack_pending() {
    let harness = writer_harness(usize::MAX);
    let session = harness.session.clone();
    let ack_rx = harness.ack_rx.clone();
    for id in 0..(CTRL_Q * ACK_BATCH_IDS) as u128 {
        session.queue_ack(id).await.expect("the ack queue has room");
    }
    let blocked = {
        let session = session.clone();
        tokio::spawn(async move { session.queue_ack(u128::MAX).await })
    };
    tokio::task::yield_now().await;
    for pause in [true, false, true, false] {
        session.pause_app(pause);
        tokio::task::yield_now().await;
    }
    assert!(
        !blocked.is_finished(),
        "a pause toggle settled the pending ack"
    );

    ack_rx.recv_async().await.expect("drain one ack");
    blocked
        .await
        .unwrap()
        .expect("the ack is queued once room frees up");
    assert!(!session.is_closed());
}

#[tokio::test]
async fn closing_the_session_releases_a_reader_blocked_on_the_ack_queue() {
    let harness = writer_harness(usize::MAX);
    let session = harness.session.clone();
    let _ack_rx = harness.ack_rx.clone();
    for id in 0..(CTRL_Q * ACK_BATCH_IDS) as u128 {
        session.queue_ack(id).await.expect("the ack queue has room");
    }
    let blocked = {
        let session = session.clone();
        tokio::spawn(async move { session.queue_ack(u128::MAX).await })
    };
    tokio::task::yield_now().await;
    session.close(CloseReason::Shutdown);
    let result = tokio::time::timeout(Duration::from_secs(1), blocked)
        .await
        .expect("close woke the blocked ack");
    assert_eq!(result.unwrap(), Err(()));
}
