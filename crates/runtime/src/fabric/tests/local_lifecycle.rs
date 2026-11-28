use super::*;

#[tokio::test]
async fn local_tell_and_busy() {
    let h = FabricHandle::local_only(CountingHandler::new()).await;
    for _ in 0..100 {
        h.tell(Dest::Local, 40, small()).unwrap();
    }
    let big = vec![0u8; MAX_PAYLOAD + 1];
    assert_eq!(
        h.tell(Dest::Local, 40, Bytes::from(big)).unwrap_err(),
        Reject::TooLarge
    );
}

#[tokio::test]
async fn local_ask_echo() {
    let h = FabricHandle::local_only(Arc::new(EchoHandler)).await;
    let got = h
        .ask(
            Dest::Local,
            40,
            Bytes::from_static(b"xyz"),
            Duration::from_secs(1),
        )
        .await
        .unwrap();
    assert_eq!(&got[..], b"xyz");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn local_pending_ask_handler_is_dropped_before_shutdown_returns() {
    let (handler, started, dropped) = PendingHandler::new();
    let handle = FabricHandle::local_only(handler).await;
    let asker = handle.clone();
    let ask = tokio::spawn(async move {
        asker
            .ask(Dest::Local, 40, Bytes::new(), Duration::from_secs(30))
            .await
    });
    tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, started.notified())
        .await
        .expect("local handler did not start");

    handle.shutdown().await;
    assert!(dropped.load(std::sync::atomic::Ordering::Acquire));
    assert_eq!(ask.await.unwrap(), Err(AskError::Interrupted));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn remote_pending_ask_handler_is_dropped_before_shutdown_returns() {
    let (handler, started, dropped) = PendingHandler::new();
    let (sender, receiver) = tcp_pair(CountingHandler::new(), handler).await.unwrap();
    let peer = receiver.local_id();
    let asker = sender.clone();
    let ask = tokio::spawn(async move {
        asker
            .ask(Dest::Node(peer), 40, Bytes::new(), Duration::from_secs(30))
            .await
    });
    tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, started.notified())
        .await
        .expect("remote handler did not start");

    receiver.shutdown().await;
    assert!(dropped.load(std::sync::atomic::Ordering::Acquire));
    let result = tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, ask)
        .await
        .expect("remote ask did not finish")
        .unwrap();
    assert_eq!(result, Err(AskError::Interrupted));
    sender.shutdown().await;
}
