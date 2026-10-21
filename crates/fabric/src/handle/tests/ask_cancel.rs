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

// yield_now 自旋会打满一个 worker 并与被测的 handler、writer 抢同一组线程；
// 通过的运行仍在毫秒级完成，长超时只在真失败时才等满。
async fn wait_for(counter: &AtomicU64, expected: u64) {
    tokio::time::timeout(EVENT_LIMIT, async {
        while counter.load(Ordering::Acquire) != expected {
            tokio::time::sleep(Duration::from_millis(5)).await;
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
    wait_for(&receiver.inner.metrics.remote_ask_in_flight, 0).await;
    assert_eq!(receiver.inner.ask_handlers.available_permits(), ASK_SLOTS);
    assert_eq!(
        sender
            .inner
            .metrics
            .ask_cancel_sends
            .load(Ordering::Acquire),
        1
    );
    assert_eq!(
        receiver
            .inner
            .metrics
            .ask_cancel_receives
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
    wait_for(&receiver.inner.metrics.remote_ask_in_flight, 1).await;
    task.abort();
    let _ = task.await;
    wait_for(&receiver.inner.metrics.remote_ask_in_flight, 0).await;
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
        sender
            .inner
            .metrics
            .ask_cancel_sends
            .load(Ordering::Acquire),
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
    assert_eq!(result, Err(AskError::Timeout));
    wait_for(handler.dropped.as_ref(), 1).await;
    wait_for(&receiver.inner.metrics.remote_ask_in_flight, 0).await;
    sender.shutdown().await;
    receiver.shutdown().await;
}

#[tokio::test]
async fn local_deadline_and_caller_drop_cancel_the_running_handler() {
    let handler = BlockingHandler::new();
    let handle = FabricHandle::local_only(handler.clone()).await;
    let asker = handle.clone();
    let timed_out = tokio::spawn(async move {
        asker
            .ask(Dest::Local, 40, Bytes::new(), Duration::from_secs(1))
            .await
    });
    wait_for(&handler.started, 1).await;
    assert_eq!(timed_out.await.unwrap(), Err(AskError::Timeout));
    wait_for(handler.dropped.as_ref(), 1).await;

    let asker = handle.clone();
    let abandoned = tokio::spawn(async move {
        asker
            .ask(Dest::Local, 40, Bytes::new(), Duration::from_secs(30))
            .await
    });
    wait_for(&handler.started, 2).await;
    abandoned.abort();
    let _ = abandoned.await;
    wait_for(handler.dropped.as_ref(), 2).await;
    tokio::time::timeout(EVENT_LIMIT, async {
        while handle.inner.ask_handlers.available_permits() != ASK_SLOTS {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("local ask handler permits were not returned");
    handle.shutdown().await;
}

/// reserve 之后入队失败时帧从未交给传输层：结局是 never-delivered，且不向对端补发 CancelAsk。
#[tokio::test]
async fn an_ask_rejected_at_enqueue_is_never_delivered_and_sends_no_cancel() {
    let handler = BlockingHandler::new();
    let (sender, receiver) = tcp_pair(CountingHandler::new(), handler.clone())
        .await
        .unwrap();
    let peer = receiver.local_id();
    let session = sender
        .inner
        .sessions
        .lock()
        .get(&peer)
        .cloned()
        .expect("peer session");
    // current_thread runtime 下 ask 首次 poll 不让出，writer 来不及把 session 关闭，reserve 通过而 enqueue 失败。
    session.close_outbound();
    assert!(!session.is_closed());

    let result = sender
        .ask(Dest::Node(peer), 40, Bytes::new(), Duration::from_secs(5))
        .await;

    assert_eq!(result, Err(AskError::Closed));
    assert!(result.unwrap_err().is_never_delivered());
    assert_eq!(
        sender
            .inner
            .metrics
            .ask_cancel_sends
            .load(Ordering::Acquire),
        0
    );
    assert_eq!(
        sender.inner.metrics.ask_in_flight.load(Ordering::Acquire),
        0
    );
    assert_eq!(handler.started.load(Ordering::Acquire), 0);
    sender.shutdown().await;
    receiver.shutdown().await;
}

/// 取消是尽力而为：cancel queue 满只能记 metric，关闭整条 session 会把
/// 全部在途 ask/ack 结算成 Interrupted，代价远大于丢一条 cancel 帧。
#[tokio::test]
async fn a_full_cancel_queue_only_counts_and_keeps_the_session() {
    let (sender, receiver) = tcp_pair(CountingHandler::new(), Arc::new(EchoHandler))
        .await
        .unwrap();
    let peer = receiver.local_id();
    let session = sender
        .inner
        .sessions
        .lock()
        .get(&peer)
        .cloned()
        .expect("peer session");
    // corr 取 u64 空间之外，避免注入的 cancel 在对端留下 tombstone 把后续真实 ask 判成已取消。
    let base = u128::from(u64::MAX) + 1;
    // 同步循环里 writer task 不会被调度，队列必然填满到 Full 分支。
    for corr in 1..=(ASK_SLOTS as u128 + 1) {
        session.queue_ask_cancel(base + corr);
    }
    assert!(
        sender
            .inner
            .metrics
            .ask_cancel_queue_reject
            .load(Ordering::Acquire)
            > 0,
        "队列满必须记 metric"
    );
    assert!(!session.is_closed(), "丢一条 cancel 帧不得关闭整条 session");

    let reply = sender
        .ask(
            Dest::Node(peer),
            40,
            Bytes::from_static(b"after"),
            Duration::from_secs(5),
        )
        .await
        .expect("session must still carry asks");
    assert_eq!(reply, Bytes::from_static(b"after"));
    sender.shutdown().await;
    receiver.shutdown().await;
}
