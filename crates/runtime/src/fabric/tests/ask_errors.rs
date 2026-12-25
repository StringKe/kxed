use super::*;

struct SlowEcho;

impl MailboxHandler for SlowEcho {
    fn on_tell(&self, _env: Envelope) {}

    fn on_ask(
        &self,
        env: Envelope,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<Bytes, AskHandlerError>> + Send>>
    {
        Box::pin(async move {
            tokio::time::sleep(Duration::from_millis(100)).await;
            Ok(env.payload)
        })
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn local_ask_uses_the_shared_deadline_table() {
    let h = FabricHandle::local_only(Arc::new(SlowEcho)).await;
    let result = h
        .ask(
            Dest::Local,
            40,
            Bytes::from_static(b"slow"),
            Duration::from_millis(10),
        )
        .await;
    assert_eq!(result, Err(crate::fabric::AskError::Timeout));
    assert_eq!(
        h.metrics()
            .ask_in_flight
            .load(std::sync::atomic::Ordering::Relaxed),
        0
    );
    h.shutdown().await;
}

/// 被拒的 ask 按 reason 计数；超时不是拒绝，不进入这组序列。
#[tokio::test]
async fn rejected_asks_are_counted_by_reason() {
    let h = FabricHandle::local_only(Arc::new(SlowEcho)).await;
    let deadline = Duration::from_secs(1);
    assert_eq!(
        h.ask(
            Dest::Topic(crate::fabric::types::TopicId(Bytes::new())),
            40,
            Bytes::new(),
            deadline,
        )
        .await,
        Err(crate::fabric::AskError::NoRoute)
    );
    assert_eq!(
        h.ask(Dest::Local, 40, Bytes::new(), Duration::from_millis(1))
            .await,
        Err(crate::fabric::AskError::Timeout)
    );
    let metrics = h.metrics();
    assert_eq!(
        metrics.ask_reject_count(&crate::fabric::AskError::NoRoute),
        1
    );
    assert_eq!(metrics.ask_reject_count(&crate::fabric::AskError::Busy), 0);
    assert!(
        h.render_metrics()
            .contains("kxed_fabric_ask_reject_total{reason=\"no_route\"} 1")
    );
    h.shutdown().await;
}

#[derive(Default)]
struct OversizedReply(Arc<std::sync::atomic::AtomicUsize>);

impl MailboxHandler for OversizedReply {
    fn on_tell(&self, _env: Envelope) {}

    fn on_ask(
        &self,
        _env: Envelope,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<Bytes, AskHandlerError>> + Send>>
    {
        let calls = self.0.clone();
        Box::pin(async move {
            calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Ok(Bytes::from(vec![0; MAX_PAYLOAD + 1]))
        })
    }
}

struct PanicReply;

impl MailboxHandler for PanicReply {
    fn on_tell(&self, _env: Envelope) {}

    fn on_ask(
        &self,
        _env: Envelope,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<Bytes, AskHandlerError>> + Send>>
    {
        Box::pin(async move { panic!("intentional ask handler panic") })
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn panicking_handler_is_reported_locally_and_remotely() {
    let expected = crate::fabric::AskError::Handler(Bytes::from_static(b"handler panic"));
    let local = FabricHandle::local_only(Arc::new(PanicReply)).await;
    assert_eq!(
        local
            .ask(Dest::Local, 40, Bytes::new(), Duration::from_secs(1))
            .await,
        Err(expected.clone())
    );
    assert_eq!(
        local
            .metrics()
            .ask_in_flight
            .load(std::sync::atomic::Ordering::Relaxed),
        0
    );
    local.shutdown().await;

    let (a, b) = tcp_pair(Arc::new(EchoHandler), Arc::new(PanicReply))
        .await
        .unwrap();
    assert_eq!(
        a.ask(
            Dest::Node(b.local_id()),
            40,
            Bytes::new(),
            Duration::from_secs(1)
        )
        .await,
        Err(expected)
    );
    assert_eq!(
        a.session_count(),
        1,
        "handler panic must not panic or close the session task"
    );
    assert_eq!(
        a.metrics()
            .ask_in_flight
            .load(std::sync::atomic::Ordering::Relaxed),
        0
    );
    a.shutdown().await;
    b.shutdown().await;
}

#[derive(Default)]
struct PanicOnAbandon(Arc<std::sync::atomic::AtomicBool>);

struct PanicsOnDrop(Arc<std::sync::atomic::AtomicBool>);

impl Drop for PanicsOnDrop {
    fn drop(&mut self) {
        self.0.store(true, std::sync::atomic::Ordering::Release);
        panic!("abandoned handler state");
    }
}

impl MailboxHandler for PanicOnAbandon {
    fn on_tell(&self, _env: Envelope) {}

    fn on_ask(
        &self,
        _env: Envelope,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<Bytes, AskHandlerError>> + Send>>
    {
        let state = PanicsOnDrop(self.0.clone());
        Box::pin(async move {
            let _state = state;
            std::future::pending::<Result<Bytes, AskHandlerError>>().await
        })
    }
}

async fn wait_dropped(dropped: &std::sync::atomic::AtomicBool) {
    tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, async {
        while !dropped.load(std::sync::atomic::Ordering::Acquire) {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("abandoned handler future was never dropped");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_handler_future_panicking_when_abandoned_is_not_a_task_failure() {
    let handler = Arc::new(PanicOnAbandon::default());
    let local = FabricHandle::local_only(handler.clone()).await;
    assert_eq!(
        local
            .ask(Dest::Local, 40, Bytes::new(), Duration::from_millis(20))
            .await,
        Err(crate::fabric::AskError::Timeout)
    );
    wait_dropped(&handler.0).await;
    local.shutdown().await;
    assert_eq!(local.task_failures(), Vec::<String>::new());

    let handler = Arc::new(PanicOnAbandon::default());
    let (a, b) = tcp_pair(Arc::new(EchoHandler), handler.clone())
        .await
        .unwrap();
    assert_eq!(
        a.ask(
            Dest::Node(b.local_id()),
            40,
            Bytes::new(),
            Duration::from_millis(50)
        )
        .await,
        Err(crate::fabric::AskError::Timeout)
    );
    wait_dropped(&handler.0).await;
    assert_eq!(
        a.ask(
            Dest::Node(b.local_id()),
            40,
            Bytes::new(),
            Duration::from_millis(50)
        )
        .await,
        Err(crate::fabric::AskError::Timeout),
        "the session survives the abandoned handler"
    );
    a.shutdown().await;
    b.shutdown().await;
    assert_eq!(b.task_failures(), Vec::<String>::new());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn oversized_handler_reply_is_too_large_locally_and_remotely() {
    let handler = Arc::new(OversizedReply::default());
    let local = FabricHandle::local_only(handler.clone()).await;
    let error = local
        .ask(Dest::Local, 40, Bytes::new(), Duration::from_secs(1))
        .await
        .unwrap_err();
    assert_eq!(error, crate::fabric::AskError::TooLarge);
    assert!(!error.is_never_delivered());
    assert!(error.may_have_executed());
    assert_eq!(handler.0.load(std::sync::atomic::Ordering::SeqCst), 1);
    local.shutdown().await;

    let (a, b) = tcp_pair(Arc::new(EchoHandler), handler.clone())
        .await
        .unwrap();
    let error = a
        .ask(
            Dest::Node(b.local_id()),
            40,
            Bytes::new(),
            Duration::from_secs(1),
        )
        .await
        .unwrap_err();
    assert_eq!(error, crate::fabric::AskError::TooLarge);
    assert!(!error.is_never_delivered());
    assert!(error.may_have_executed());
    assert_eq!(handler.0.load(std::sync::atomic::Ordering::SeqCst), 2);
    assert_eq!(
        a.session_count(),
        1,
        "oversized reply must not panic the session task"
    );
    a.shutdown().await;
    b.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn maximum_payload_is_valid_on_local_and_remote_node_paths() {
    let local = FabricHandle::local_only(Arc::new(EchoHandler)).await;
    let maximum = Bytes::from(vec![0; MAX_PAYLOAD]);
    assert_eq!(local.tell(Dest::Local, 40, maximum.clone()), Ok(()));
    assert_eq!(
        local
            .ask(Dest::Local, 40, maximum.clone(), Duration::from_secs(1))
            .await
            .map(|payload| payload.len()),
        Ok(MAX_PAYLOAD)
    );
    local.shutdown().await;

    let (a, b) = tcp_pair(Arc::new(EchoHandler), Arc::new(EchoHandler))
        .await
        .unwrap();
    assert_eq!(
        a.ask(
            Dest::Node(b.local_id()),
            40,
            maximum.clone(),
            Duration::from_secs(1)
        )
        .await
        .map(|payload| payload.len()),
        Ok(MAX_PAYLOAD)
    );
    assert_eq!(a.tell(Dest::Node(b.local_id()), 40, maximum), Ok(()));
    a.shutdown().await;
    b.shutdown().await;
}
