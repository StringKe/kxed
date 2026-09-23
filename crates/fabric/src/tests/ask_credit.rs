use super::*;

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn tcp_ask_echo() {
    let (a, b) = tcp_pair(Arc::new(EchoHandler), Arc::new(EchoHandler))
        .await
        .unwrap();
    let peer_b = b.local_id();
    let got = tokio::time::timeout(
        Duration::from_secs(2),
        a.ask(
            Dest::Node(peer_b),
            40,
            Bytes::from_static(b"ping"),
            Duration::from_secs(1),
        ),
    )
    .await
    .expect("timeout")
    .expect("ask");
    assert_eq!(&got[..], b"ping");
    a.shutdown().await;
    b.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn b4b_ask_completes_after_tell_fill() {
    use crate::types::INITIAL_CREDIT;
    let (a, b) = tcp_pair(Arc::new(EchoHandler), Arc::new(EchoHandler))
        .await
        .unwrap();
    let peer_b = b.local_id();
    b.pause_all_peers(true);
    let ask_fut = a.ask(
        Dest::Node(peer_b),
        40,
        Bytes::from_static(b"ping"),
        Duration::from_secs(5),
    );
    let fill = async {
        for _ in 0..500 {
            if a.outbound_credit(peer_b) < INITIAL_CREDIT {
                break;
            }
            tokio::task::yield_now().await;
        }
        assert!(
            a.outbound_credit(peer_b) < INITIAL_CREDIT,
            "ask did not take credit, credit={}",
            a.outbound_credit(peer_b)
        );
        loop {
            match a.tell(Dest::Node(peer_b), 40, small()) {
                Ok(()) => {}
                Err(Reject::Busy) => break,
                Err(e) => panic!("{e:?}"),
            }
        }
        b.pause_all_peers(false);
    };
    let (got, _) = tokio::time::timeout(Duration::from_secs(3), async {
        tokio::join!(ask_fut, fill)
    })
    .await
    .expect("join timeout");
    let got = got.expect("ask");
    assert_eq!(&got[..], b"ping");
    a.shutdown().await;
    b.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn thirty_two_concurrent_asks_complete_over_one_session() {
    let (a, b) = tcp_pair(Arc::new(EchoHandler), Arc::new(EchoHandler))
        .await
        .unwrap();
    let peer = b.local_id();
    let asks = (0..crate::types::BATCH_FRAMES).map(|_| {
        a.ask(
            Dest::Node(peer),
            40,
            Bytes::from_static(b"wave"),
            Duration::from_secs(1),
        )
    });
    let results = futures_util::future::join_all(asks).await;
    assert!(results.into_iter().all(|result| result.is_ok()));
    a.shutdown().await;
    b.shutdown().await;
}

/// framework 不为定向 ask 排队：本机对某个 peer 的在途出站打满时立刻 Busy，
/// 调用方必须自己限制并发扇出。无界排队会把一次扇出变成本机的内存增长。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_saturated_peer_rejects_asks_instead_of_queueing_them() {
    let (a, b) = tcp_pair(Arc::new(EchoHandler), Arc::new(EchoHandler))
        .await
        .unwrap();
    let peer = b.local_id();
    b.pause_all_peers(true);
    loop {
        match a.tell(Dest::Node(peer), 40, small()) {
            Ok(()) => {}
            Err(Reject::Busy) => break,
            Err(error) => panic!("{error:?}"),
        }
    }
    let rejected = tokio::time::timeout(
        Duration::from_secs(1),
        a.ask(
            Dest::Node(peer),
            40,
            Bytes::from_static(b"ping"),
            Duration::from_secs(30),
        ),
    )
    .await
    .expect("打满时 ask 必须立刻返回，不得排队等待信用");
    assert_eq!(rejected, Err(AskErr::Busy));
    assert!(rejected.unwrap_err().is_backpressure());
    assert_eq!(
        a.metrics()
            .ask_inflight
            .load(std::sync::atomic::Ordering::Relaxed),
        0,
        "被背压拒绝的 ask 不得占住 ask table"
    );
    b.pause_all_peers(false);
    a.shutdown().await;
    b.shutdown().await;
}
