use super::*;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn tcp_tell_credit() {
    let (a, b) = tcp_pair(CountingHandler::new(), CountingHandler::new())
        .await
        .unwrap();
    let peer = b.local_id();
    for _ in 0..64 {
        a.tell(Dest::Node(peer), 40, small()).unwrap();
    }
    assert_eq!(a.session_count(), 1);
    a.shutdown().await;
    b.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn credit_coalescing_restores_the_full_window() {
    use crate::types::INITIAL_CREDIT;
    let (a, b) = tcp_pair(CountingHandler::new(), CountingHandler::new())
        .await
        .unwrap();
    let peer = b.local_id();
    // 完整 batch 加一个 tail，同时覆盖 32-item 与 1 ms flush 规则。
    for _ in 0..97 {
        a.tell(Dest::Node(peer), 40, small()).unwrap();
    }
    tokio::time::timeout(Duration::from_secs(2), async {
        while a.outbound_credit(peer) != INITIAL_CREDIT {
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
    })
    .await
    .expect("credit did not return to its initial value");
    a.shutdown().await;
    b.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn acked_tell_completes_when_remote_mailbox_accepts() {
    let (a, b) = tcp_pair(CountingHandler::new(), CountingHandler::new())
        .await
        .unwrap();
    let peer = b.local_id();
    b.pause_all_peers(true);
    let result = tokio::time::timeout(
        Duration::from_secs(1),
        a.tell_acked(
            Dest::Node(peer),
            40,
            Bytes::from_static(b"ack"),
            Duration::from_millis(500),
        ),
    )
    .await
    .expect("AckBatch was blocked by application consumption");
    assert_eq!(result, Ok(()));
    assert_eq!(
        a.metrics()
            .ack_inflight
            .load(std::sync::atomic::Ordering::Relaxed),
        0
    );
    b.pause_all_peers(false);
    a.shutdown().await;
    b.shutdown().await;
}

#[tokio::test]
async fn cancelled_acked_tell_releases_its_ack_slot_before_the_deadline() {
    use std::future::Future;
    use std::sync::atomic::Ordering;
    use std::task::{Context, Waker};
    let (a, b) = tcp_pair(CountingHandler::new(), CountingHandler::new())
        .await
        .unwrap();
    let peer = b.local_id();
    let inflight = || a.metrics().ack_inflight.load(Ordering::Relaxed);
    {
        // current_thread runtime 下 poll 与 drop 之间不让出，AckBatch 没有机会先结算槽位。
        let mut pending = std::pin::pin!(a.tell_acked(
            Dest::Node(peer),
            40,
            Bytes::from_static(b"cancel"),
            Duration::from_secs(60)
        ));
        let mut context = Context::from_waker(Waker::noop());
        assert!(pending.as_mut().poll(&mut context).is_pending());
        assert_eq!(inflight(), 1);
    }
    assert_eq!(inflight(), 0);
    a.shutdown().await;
    b.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn ack_batch_queue_completes_many_pending_tells() {
    let (a, b) = tcp_pair(CountingHandler::new(), CountingHandler::new())
        .await
        .unwrap();
    let peer = b.local_id();
    b.pause_all_peers(true);
    let mut pending = tokio::task::JoinSet::new();
    for _ in 0..96 {
        let sender = a.clone();
        pending.spawn(async move {
            sender
                .tell_acked(
                    Dest::Node(peer),
                    40,
                    Bytes::from_static(b"batched"),
                    Duration::from_secs(1),
                )
                .await
        });
    }
    while let Some(result) = pending.join_next().await {
        assert_eq!(result.unwrap(), Ok(()));
    }
    assert_eq!(
        a.metrics()
            .ack_inflight
            .load(std::sync::atomic::Ordering::Relaxed),
        0
    );
    b.pause_all_peers(false);
    a.shutdown().await;
    b.shutdown().await;
}
