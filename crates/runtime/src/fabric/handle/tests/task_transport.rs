use super::*;

struct SegmentedHandler {
    tells: Mutex<Vec<(Bytes, Bytes)>>,
}

impl SegmentedHandler {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            tells: Mutex::new(Vec::new()),
        })
    }
}

impl MailboxHandler for SegmentedHandler {
    fn admit_envelope_parts(
        &self,
        _mode: InboundMode,
        _parts: &mut EnvelopeParts,
    ) -> Result<(), Reject> {
        Ok(())
    }

    fn on_tell(&self, _envelope: Envelope) {}

    fn route_tell_parts(&self, parts: EnvelopeParts) -> Result<(), Reject> {
        let (envelope, metadata) = parts.into_parts();
        self.tells.lock().push((metadata, envelope.payload));
        Ok(())
    }

    fn on_ask(
        &self,
        _envelope: Envelope,
    ) -> std::pin::Pin<Box<dyn Future<Output = Result<Bytes, AskHandlerError>> + Send>> {
        Box::pin(async { Err(AskHandlerError::TooLarge) })
    }

    fn on_ask_parts(
        &self,
        parts: EnvelopeParts,
    ) -> std::pin::Pin<Box<dyn Future<Output = Result<ReplyParts, AskHandlerError>> + Send>> {
        let (envelope, metadata) = parts.into_parts();
        Box::pin(async move { ReplyParts::segmented(metadata, envelope.payload) })
    }
}

#[tokio::test]
async fn segmented_task_transport_has_local_and_remote_parity() {
    let local_handler = SegmentedHandler::new();
    let local = local_with_capabilities(ProcessCapabilities::ALL, local_handler.clone()).await;
    let local_reply = local
        .ask_segmented(
            Dest::Local,
            KIND_TASK_ROOT_ADMIT,
            Bytes::from_static(b"meta"),
            Bytes::from_static(b"body"),
            Duration::from_secs(1),
        )
        .await
        .unwrap();
    assert_eq!(local_reply.metadata().as_ref(), b"meta");
    assert_eq!(local_reply.payload().as_ref(), b"body");

    let sender = local_with_capabilities(ProcessCapabilities::ALL, SegmentedHandler::new()).await;
    let remote_handler = SegmentedHandler::new();
    let receiver = local_with_capabilities(ProcessCapabilities::ALL, remote_handler.clone()).await;
    connect_direct(&sender, &receiver).await.unwrap();
    let reply = sender
        .ask_segmented(
            Dest::Node(receiver.local_id()),
            KIND_TASK_ROOT_ADMIT,
            Bytes::from_static(b"remote meta"),
            Bytes::from_static(b"remote body"),
            Duration::from_secs(1),
        )
        .await
        .unwrap();
    assert_eq!(reply.metadata().as_ref(), b"remote meta");
    assert_eq!(reply.payload().as_ref(), b"remote body");
    sender
        .tell_segmented(
            Dest::Node(receiver.local_id()),
            KIND_TASK_EXECUTE,
            Bytes::from_static(b"tell meta"),
            Bytes::from_static(b"tell body"),
        )
        .unwrap();
    tokio::time::timeout(EVENT_LIMIT, async {
        while remote_handler.tells.lock().is_empty() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    assert_eq!(
        remote_handler.tells.lock().as_slice(),
        &[(
            Bytes::from_static(b"tell meta"),
            Bytes::from_static(b"tell body")
        )]
    );
    local.shutdown().await;
    sender.shutdown().await;
    receiver.shutdown().await;
}

#[tokio::test]
async fn segmented_tell_pre_send_rejects_are_counted_like_tell() {
    let handle = local_with_capabilities(ProcessCapabilities::ALL, SegmentedHandler::new()).await;
    assert_eq!(
        handle.tell_segmented(
            Dest::Node(NodeId(99)),
            KIND_TASK_EXECUTE,
            Bytes::from(vec![0; crate::fabric::types::MAX_METADATA + 1]),
            Bytes::from_static(b"body"),
        ),
        Err(Reject::TooLarge)
    );
    assert_eq!(
        handle.tell_segmented(
            Dest::Topic(TopicId(Bytes::from_static(b"room"))),
            KIND_TASK_EXECUTE,
            Bytes::new(),
            Bytes::from_static(b"body"),
        ),
        Err(Reject::NoRoute)
    );
    handle.shutdown().await;
    assert_eq!(
        handle.tell_segmented(
            Dest::Local,
            KIND_TASK_EXECUTE,
            Bytes::from_static(b"meta"),
            Bytes::from_static(b"body"),
        ),
        Err(Reject::Closed)
    );
    let metrics = handle.render_metrics();
    assert!(metrics.contains("kxed_fabric_tell_reject_total{reason=\"too_large\"} 1"));
    assert!(metrics.contains("kxed_fabric_tell_reject_total{reason=\"no_route\"} 1"));
    assert!(metrics.contains("kxed_fabric_tell_reject_total{reason=\"closed\"} 1"));
}

#[tokio::test]
async fn acked_tell_pre_send_rejects_are_counted_like_tell() {
    let handle = FabricHandle::local_only(CountingHandler::new()).await;
    let deadline = Duration::from_secs(1);
    let oversized = Bytes::from(vec![0; crate::fabric::types::MAX_PAYLOAD + 1]);
    assert_eq!(
        handle
            .tell_acked(Dest::Local, 40, oversized, deadline)
            .await,
        Err(AckError::TooLarge)
    );
    assert_eq!(
        handle
            .tell_acked(
                Dest::Node(NodeId(99)),
                40,
                Bytes::from_static(b"body"),
                Duration::ZERO
            )
            .await,
        Err(AckError::Timeout)
    );
    handle.shutdown().await;
    assert_eq!(
        handle
            .tell_acked(Dest::Local, 40, Bytes::from_static(b"body"), deadline)
            .await,
        Err(AckError::Closed)
    );
    let metrics = handle.render_metrics();
    assert!(metrics.contains("kxed_fabric_tell_reject_total{reason=\"too_large\"} 1"));
    assert!(metrics.contains("kxed_fabric_tell_busy_total{target=\"node\"} 1"));
    assert!(metrics.contains("kxed_fabric_tell_reject_total{reason=\"busy\"} 1"));
    assert!(metrics.contains("kxed_fabric_tell_reject_total{reason=\"closed\"} 1"));
}

#[tokio::test]
async fn peer_task_gates_change_without_replacing_the_session() {
    let sender = local_with_capabilities(ProcessCapabilities::ALL, SegmentedHandler::new()).await;
    let receiver = local_with_capabilities(ProcessCapabilities::ALL, SegmentedHandler::new()).await;
    connect_direct(&sender, &receiver).await.unwrap();
    let peer = receiver.local_id();
    let session = sender.inner.sessions.lock().get(&peer).cloned().unwrap();
    let credit = sender.outbound_credit(peer);

    receiver.set_task_admission_gates(TaskAdmissionGates::INTERNAL_WORK);
    session.set_peer_task_gates(TaskAdmissionGates::INTERNAL_WORK);
    assert_eq!(
        sender
            .ask_segmented(
                Dest::Node(peer),
                KIND_TASK_ROOT_ADMIT,
                Bytes::new(),
                Bytes::new(),
                Duration::from_secs(1),
            )
            .await,
        Err(AskError::Busy)
    );
    assert_eq!(sender.outbound_credit(peer), credit);
    assert!(
        sender
            .ask_segmented(
                Dest::Node(peer),
                KIND_TASK_EXECUTE,
                Bytes::new(),
                Bytes::new(),
                Duration::from_secs(1),
            )
            .await
            .is_ok()
    );

    receiver.set_task_admission_gates(TaskAdmissionGates::CLOSED);
    session.set_peer_task_gates(TaskAdmissionGates::CLOSED);
    assert!(
        sender
            .ask_segmented(
                Dest::Node(peer),
                crate::fabric::types::KIND_TASK_STATUS,
                Bytes::new(),
                Bytes::new(),
                Duration::from_secs(1),
            )
            .await
            .is_ok()
    );
    assert_eq!(session.peer_task_gates(), TaskAdmissionGates::CLOSED);
    sender.shutdown().await;
    receiver.shutdown().await;
}

/// 接收侧必须重复发送侧的整套 capability 判据：链路上没有完整性保护，注入一条本机没有 TASK_EXECUTION 的 KIND_TASK_EXECUTE 帧不能进 mailbox。
#[tokio::test]
async fn a_process_without_task_execution_drops_an_injected_execute_frame() {
    let sender = local_with_capabilities(ProcessCapabilities::ALL, CountingHandler::new()).await;
    let handler = CountingHandler::new();
    let receiver =
        local_with_capabilities(ProcessCapabilities::PUBLIC_CONNECTIONS, handler.clone()).await;
    connect_direct(&sender, &receiver).await.unwrap();
    wait_credit(&sender, receiver.local_id()).await;
    let session = sender
        .inner
        .sessions
        .lock()
        .get(&receiver.local_id())
        .cloned()
        .expect("peer session");
    let envelope = Envelope {
        id: 1,
        corr: 0,
        kind: KIND_TASK_EXECUTE,
        dest: Dest::Node(receiver.local_id()),
        payload: Bytes::from_static(b"injected"),
        want_ack: false,
        source: Some(sender.local_id()),
        source_generation: Some(1),
        route_applied: true,
        trace: None,
    };
    let parts = EnvelopeParts::plain(envelope).expect("valid injected frame");
    session
        .enqueue_wire(KIND_TASK_EXECUTE, encode_wire(Frame::Tell(parts)))
        .expect("injected frame enqueued");
    tokio::time::timeout(EVENT_LIMIT, async {
        while receiver.inner.metrics.inbound_drop_total() == 0 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("injected frame was never rejected");
    assert_eq!(
        handler.tells.load(Ordering::Relaxed),
        0,
        "没有 TASK_EXECUTION 的进程不得把注入帧交给 handler"
    );
    sender.shutdown().await;
    receiver.shutdown().await;
}

#[tokio::test]
async fn a_process_without_task_execution_rejects_local_execute_ask_like_tell() {
    let handle = local_with_capabilities(
        ProcessCapabilities::TASK_SCHEDULING,
        SegmentedHandler::new(),
    )
    .await;
    for dest in [Dest::Local, Dest::Node(handle.local_id())] {
        assert_eq!(
            handle.tell_segmented(
                dest.clone(),
                KIND_TASK_EXECUTE,
                Bytes::new(),
                Bytes::from_static(b"body")
            ),
            Err(Reject::Busy)
        );
        assert_eq!(
            handle
                .ask_segmented(
                    dest,
                    KIND_TASK_EXECUTE,
                    Bytes::new(),
                    Bytes::from_static(b"body"),
                    Duration::from_secs(1)
                )
                .await,
            Err(AskError::Busy)
        );
    }
    assert!(
        handle
            .ask_segmented(
                Dest::Local,
                KIND_TASK_ROOT_ADMIT,
                Bytes::new(),
                Bytes::new(),
                Duration::from_secs(1)
            )
            .await
            .is_ok()
    );
    handle.shutdown().await;
}
