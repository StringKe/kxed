use super::*;
use crate::fabric::types::{AckError, InboundMode};

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn credit_coalescing_restores_the_full_window() {
    use crate::fabric::types::INITIAL_CREDIT;
    let (a, b) = tcp_pair(CountingHandler::new(), CountingHandler::new())
        .await
        .unwrap();
    let peer = b.local_id();
    // 完整 batch 加一个 tail，同时覆盖 32-item 与 1 ms flush 规则。
    for _ in 0..97 {
        a.tell(Dest::Node(peer), 40, small()).unwrap();
    }
    tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, async {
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
        kxed_core::testing::EVENT_LIMIT,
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
            .ack_in_flight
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
    let inflight = || a.metrics().ack_in_flight.load(Ordering::Relaxed);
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

struct RefuseAdmission;

impl MailboxHandler for RefuseAdmission {
    fn admit(&self, _mode: InboundMode, _env: &Envelope) -> Result<(), Reject> {
        Err(Reject::Busy)
    }

    fn on_tell(&self, _env: Envelope) {}

    fn on_ask(
        &self,
        env: Envelope,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<Bytes, AskHandlerError>> + Send>>
    {
        Box::pin(async move { Ok(env.payload) })
    }
}

/// 对端亲自回的 Busy 与本机额度耗尽的 Busy 分开：调用方据前者才能断定对端进程还在读 session。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn acked_tell_tells_a_peer_refusal_apart_from_local_credit_exhaustion() {
    let (a, b) = tcp_pair(CountingHandler::new(), Arc::new(RefuseAdmission))
        .await
        .unwrap();
    assert_eq!(
        a.tell_acked(
            Dest::Node(b.local_id()),
            40,
            Bytes::from_static(b"refused"),
            Duration::from_secs(5),
        )
        .await,
        Err(AckError::PeerBusy)
    );

    let (c, d) = tcp_pair(CountingHandler::new(), CountingHandler::new())
        .await
        .unwrap();
    d.pause_all_peers(true);
    let frozen = d.local_id();
    tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, async {
        while c.tell(Dest::Node(frozen), 40, small()).is_ok() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("credit towards the paused peer never ran out");
    assert_eq!(
        c.tell_acked(
            Dest::Node(frozen),
            40,
            Bytes::from_static(b"local"),
            Duration::from_secs(5),
        )
        .await,
        Err(AckError::Busy)
    );
    d.pause_all_peers(false);
    a.shutdown().await;
    b.shutdown().await;
    c.shutdown().await;
    d.shutdown().await;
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
            .ack_in_flight
            .load(std::sync::atomic::Ordering::Relaxed),
        0
    );
    b.pause_all_peers(false);
    a.shutdown().await;
    b.shutdown().await;
}
