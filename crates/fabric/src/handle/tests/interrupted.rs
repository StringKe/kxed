mod interrupted {
    use super::*;
    use std::pin::Pin;

    struct NeverReplies {
        started: AtomicU64,
    }

    impl MailboxHandler for NeverReplies {
        fn on_tell(&self, _envelope: Envelope) {}

        fn on_ask(
            &self,
            _envelope: Envelope,
        ) -> Pin<Box<dyn Future<Output = Result<Bytes, AskHandlerError>> + Send>> {
            self.started.fetch_add(1, Ordering::Release);
            Box::pin(std::future::pending())
        }
    }

    /// handler 已经开始执行、应答还没回来时对端关闭：调用方必须拿到
    /// `Interrupted` 而不是 `PeerDead`：后者承诺「请求从未离开本机」。
    #[tokio::test]
    async fn peer_closing_mid_flight_reports_interrupted() {
        let handler = Arc::new(NeverReplies {
            started: AtomicU64::new(0),
        });
        let (sender, receiver) = tcp_pair(CountingHandler::new(), handler.clone())
            .await
            .unwrap();
        let peer = receiver.local_id();
        let ask_sender = sender.clone();
        let task = tokio::spawn(async move {
            ask_sender
                .ask(Dest::Node(peer), 40, Bytes::new(), Duration::from_secs(30))
                .await
        });
        tokio::time::timeout(Duration::from_secs(2), async {
            while handler.started.load(Ordering::Acquire) != 1 {
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("handler never started");
        receiver.shutdown().await;
        let result = tokio::time::timeout(Duration::from_secs(5), task)
            .await
            .expect("ask did not settle after the peer closed")
            .expect("ask task panicked");
        assert_eq!(result, Err(AskErr::Interrupted));
        sender.shutdown().await;
    }

    /// 没有 session 的目标在发送前就被拒绝：这条路径保留 `PeerDead`，调用方可以安全重发。
    #[tokio::test]
    async fn unknown_peer_is_rejected_before_send_as_peer_dead() {
        let handle = FabricHandle::local_only(CountingHandler::new()).await;
        let result = handle
            .ask(
                Dest::Node(NodeId(0xdead)),
                40,
                Bytes::new(),
                Duration::from_secs(1),
            )
            .await;
        assert_eq!(result, Err(AskErr::PeerDead));
        handle.shutdown().await;
    }
}
