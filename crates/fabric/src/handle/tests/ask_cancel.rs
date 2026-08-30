mod ask_cancel {
    use super::*;
    use std::pin::Pin;
    use std::task::{Context, Poll};

    struct TrackedFuture {
        dropped: Arc<AtomicU64>,
    }

    impl Future for TrackedFuture {
        type Output = Result<Bytes, AskHandlerError>;

        fn poll(self: Pin<&mut Self>, _context: &mut Context<'_>) -> Poll<Self::Output> {
            Poll::Pending
        }
    }

    impl Drop for TrackedFuture {
        fn drop(&mut self) {
            self.dropped.fetch_add(1, Ordering::Release);
        }
    }

    struct BlockingHandler {
        started: AtomicU64,
        dropped: Arc<AtomicU64>,
    }

    impl BlockingHandler {
        fn new() -> Arc<Self> {
            Arc::new(Self {
                started: AtomicU64::new(0),
                dropped: Arc::new(AtomicU64::new(0)),
            })
        }
    }

    impl MailboxHandler for BlockingHandler {
        fn on_tell(&self, _envelope: Envelope) {}

        fn on_ask(
            &self,
            _envelope: Envelope,
        ) -> Pin<Box<dyn Future<Output = Result<Bytes, AskHandlerError>> + Send>> {
            self.started.fetch_add(1, Ordering::Release);
            Box::pin(TrackedFuture {
                dropped: self.dropped.clone(),
            })
        }
    }

    async fn wait_for(counter: &AtomicU64, expected: u64) {
        tokio::time::timeout(Duration::from_secs(2), async {
            while counter.load(Ordering::Acquire) != expected {
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("counter did not reach expected value");
    }

    #[tokio::test]
    async fn dropping_remote_ask_drops_a_running_handler_and_releases_capacity() {
        let handler = BlockingHandler::new();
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
        wait_for(&handler.started, 1).await;
        task.abort();
        let _ = task.await;
        wait_for(handler.dropped.as_ref(), 1).await;
        wait_for(&receiver.inner.metrics.remote_ask_inflight, 0).await;
        assert_eq!(receiver.inner.ask_handlers.available_permits(), ASK_SLOTS);
        assert_eq!(
            sender.inner.metrics.ask_cancel_sent.load(Ordering::Acquire),
            1
        );
        assert_eq!(
            receiver
                .inner
                .metrics
                .ask_cancel_received
                .load(Ordering::Acquire),
            1
        );
        sender.shutdown().await;
        receiver.shutdown().await;
    }

    #[tokio::test]
    async fn cancel_before_handler_prevents_execution_and_releases_registry_slot() {
        let handler = BlockingHandler::new();
        let (sender, receiver) = tcp_pair(CountingHandler::new(), handler.clone())
            .await
            .unwrap();
        let permits = receiver
            .inner
            .ask_handlers
            .clone()
            .acquire_many_owned(ASK_SLOTS as u32)
            .await
            .unwrap();
        let peer = receiver.local_id();
        let ask_sender = sender.clone();
        let task = tokio::spawn(async move {
            ask_sender
                .ask(Dest::Node(peer), 40, Bytes::new(), Duration::from_secs(30))
                .await
        });
        wait_for(&receiver.inner.metrics.remote_ask_inflight, 1).await;
        task.abort();
        let _ = task.await;
        wait_for(&receiver.inner.metrics.remote_ask_inflight, 0).await;
        assert_eq!(handler.started.load(Ordering::Acquire), 0);
        drop(permits);
        assert_eq!(receiver.inner.ask_handlers.available_permits(), ASK_SLOTS);
        sender.shutdown().await;
        receiver.shutdown().await;
    }

    #[tokio::test]
    async fn completed_ask_does_not_send_cancel_and_unknown_cancel_is_counted() {
        let (sender, receiver) = tcp_pair(CountingHandler::new(), Arc::new(EchoHandler))
            .await
            .unwrap();
        let peer = receiver.local_id();
        let payload = sender
            .ask(
                Dest::Node(peer),
                40,
                Bytes::from_static(b"ok"),
                Duration::from_secs(1),
            )
            .await
            .unwrap();
        assert_eq!(payload, Bytes::from_static(b"ok"));
        assert_eq!(
            sender.inner.metrics.ask_cancel_sent.load(Ordering::Acquire),
            0
        );
        sender
            .inner
            .sessions
            .lock()
            .get(&peer)
            .unwrap()
            .queue_ask_cancel(u128::MAX);
        wait_for(&receiver.inner.metrics.ask_cancel_unknown, 1).await;
        sender.shutdown().await;
        receiver.shutdown().await;
    }

    #[tokio::test]
    async fn remote_deadline_cancels_and_drops_the_running_handler() {
        let handler = BlockingHandler::new();
        let (sender, receiver) = tcp_pair(CountingHandler::new(), handler.clone())
            .await
            .unwrap();
        let result = sender
            .ask(
                Dest::Node(receiver.local_id()),
                40,
                Bytes::new(),
                Duration::from_millis(5),
            )
            .await;
        assert_eq!(result, Err(AskErr::Timeout));
        wait_for(handler.dropped.as_ref(), 1).await;
        wait_for(&receiver.inner.metrics.remote_ask_inflight, 0).await;
        sender.shutdown().await;
        receiver.shutdown().await;
    }
}
