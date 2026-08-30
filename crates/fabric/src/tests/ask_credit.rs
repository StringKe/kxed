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
