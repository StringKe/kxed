use super::*;

/// 明文先经真实 transport 加密成 record，再由 `RecordReader` 解密切帧。
fn read_frame_from_slice(input: &[u8]) -> std::io::Result<Bytes> {
    let (sealed, receiver) = sealed_bytes(input);
    let mut reader = RecordReader::new(sealed.as_slice(), receiver);
    let future = reader.read_frame();
    futures_util::pin_mut!(future);
    future
        .now_or_never()
        .expect("slice reads must complete without yielding")
}

proptest::proptest! {
    #[test]
    fn invalid_wire_lengths_return_invalid_data(
        length in proptest::prop_oneof![
            proptest::strategy::Just(0u32),
            (MAX_FRAME_REST as u32 + 1)..=u32::MAX,
        ],
        tail in proptest::collection::vec(proptest::prelude::any::<u8>(), 0..128),
    ) {
        let mut input = length.to_le_bytes().to_vec();
        input.extend_from_slice(&tail);
        let error = read_frame_from_slice(&input).unwrap_err();
        proptest::prop_assert_eq!(error.kind(), std::io::ErrorKind::InvalidData);
        proptest::prop_assert_eq!(error.to_string(), "cluster transport frame length");
    }

    #[test]
    fn truncated_wire_header_or_body_returns_unexpected_eof(
        payload in proptest::collection::vec(proptest::prelude::any::<u8>(), 0..2048),
        cut_selector in proptest::prelude::any::<usize>(),
    ) {
        let frame = encode(&Frame::Tell(EnvelopeParts::plain(Envelope {
            id: 1,
            corr: 0,
            kind: 40,
            dest: crate::fabric::types::Dest::Node(NodeId(2)),
            payload: Bytes::from(payload),
            want_ack: false,
            source: None,
            source_generation: None,
            route_applied: false, trace: None,
        })
        .unwrap()));
        let cut = cut_selector % frame.len();
        let error = read_frame_from_slice(&frame[..cut]).unwrap_err();
        proptest::prop_assert_eq!(error.kind(), std::io::ErrorKind::UnexpectedEof);
        proptest::prop_assert_eq!(error.to_string(), "cluster transport eof");
    }

    #[test]
    fn declared_short_codec_header_is_explicitly_truncated(
        rest in proptest::collection::vec(
            proptest::prelude::any::<u8>(),
            1..crate::fabric::codec::FIXED_HEADER_REST,
        ),
    ) {
        let mut input = (rest.len() as u32).to_le_bytes().to_vec();
        input.extend_from_slice(&rest);
        let decoded = read_frame_from_slice(&input).unwrap();
        proptest::prop_assert!(matches!(
            decode_rest(decoded),
            Err(crate::fabric::codec::CodecError::Truncated)
        ));
    }
}

#[tokio::test]
async fn an_invalid_length_prefix_closes_the_session_as_a_protocol_error() {
    for length in [0_u32, MAX_FRAME_REST as u32 + 1] {
        let harness = writer_harness(usize::MAX);
        let session = harness.session.clone();
        let ask_handlers = Arc::new(Semaphore::new(crate::fabric::types::ASK_SLOTS));
        let (mut input, output) = sealed_pipe(BATCH_BYTES);
        let handler = crate::fabric::CountingHandler::new();
        let task = tokio::spawn(reader(session.clone(), output, handler, ask_handlers));
        input.write_contiguous(&length.to_le_bytes()).await.unwrap();

        tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, task)
            .await
            .expect("the reader stops on an invalid length prefix")
            .unwrap();
        assert!(session.is_closed());
        let metrics = session.metrics.render(&[]);
        assert!(
            metrics.contains("kxed_fabric_session_close_total{reason=\"protocol\"} 1"),
            "{length}"
        );
        assert!(
            metrics.contains("kxed_fabric_session_close_total{reason=\"read_error\"} 0"),
            "{length}"
        );
        drop(input);
        session.shutdown().await;
    }
}

/// 入站关闭后的 ask 与本地路径一样按 `Closed` 拒绝：`Busy` 会让对端把正在退出的节点当成过载，原地退避到它退出为止。
#[tokio::test]
async fn a_remote_ask_after_the_inbound_tracker_closes_is_rejected_as_closed() {
    let harness = writer_harness(usize::MAX);
    let session = harness.session.clone();
    session.inbound.close();
    let ask_handlers = Arc::new(Semaphore::new(crate::fabric::types::ASK_SLOTS));
    let (mut input, output) = sealed_pipe(BATCH_BYTES);
    let handler = crate::fabric::CountingHandler::new();
    let task = tokio::spawn(reader(session.clone(), output, handler, ask_handlers));
    let ask = EnvelopeParts::plain(Envelope {
        id: 7,
        corr: 7,
        kind: 40,
        dest: crate::fabric::types::Dest::Node(NodeId(1)),
        payload: Bytes::new(),
        want_ack: false,
        source: None,
        source_generation: None,
        route_applied: false,
        trace: None,
    })
    .unwrap();
    input
        .write_contiguous(&encode(&Frame::Ask(ask)))
        .await
        .unwrap();

    let queued = tokio::time::timeout(
        kxed_core::testing::EVENT_LIMIT,
        harness.reply_rx.recv_async(),
    )
    .await
    .expect("the ask was answered")
    .expect("reply queue open");
    let rest = read_frame_from_slice(queued.release().segment(0)).unwrap();
    assert!(matches!(
        decode_rest(rest),
        Ok(Frame::Reject {
            id: 7,
            ask: true,
            reason: Reject::Closed
        })
    ));
    assert!(!session.is_closed());
    drop(input);
    task.await.unwrap();
    session.shutdown().await;
}

/// 同一 peer 的前后两条 session 并存时，前一条 session 登记的 ack 不得被新 session 上回来的 AckBatch 结算，每个这样的 id 都计入 foreign_settle；同一帧里本 session 登记的 id 照常结算。
#[tokio::test]
async fn an_ack_batch_from_another_session_is_counted_and_leaves_its_ack_pending() {
    const OWN_ROUTE: u64 = 1;
    const OTHER_ROUTE: u64 = 2;
    let harness = writer_harness(usize::MAX);
    let session = harness.session.clone();
    session.set_route_token(OWN_ROUTE);
    let deadline = Duration::from_secs(30);
    let mut other = session
        .acks
        .insert(session.peer, OTHER_ROUTE, 7, deadline)
        .unwrap();
    let own = session
        .acks
        .insert(session.peer, OWN_ROUTE, 8, deadline)
        .unwrap();
    let ask_handlers = Arc::new(Semaphore::new(crate::fabric::types::ASK_SLOTS));
    let (mut input, output) = sealed_pipe(BATCH_BYTES);
    let handler = crate::fabric::CountingHandler::new();
    let task = tokio::spawn(reader(session.clone(), output, handler, ask_handlers));
    input
        .write_contiguous(&crate::fabric::codec::encode_ack_batch(&[7, 8]))
        .await
        .unwrap();

    tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, async {
        while session.metrics.foreign_settle.load(Ordering::Relaxed) == 0 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("an AckBatch id registered by another session was not counted");
    assert_eq!(own.await.unwrap(), Ok(()));
    assert!(
        other.try_recv().is_err(),
        "an AckBatch from another session settled its ack"
    );
    assert_eq!(session.metrics.foreign_settle.load(Ordering::Relaxed), 1);
    assert!(!session.is_closed());
    drop(input);
    task.await.unwrap();
    session.shutdown().await;
}

#[derive(Default)]
struct PanickingAdmission {
    told: AtomicUsize,
}

impl MailboxHandler for PanickingAdmission {
    fn admit(&self, _mode: InboundMode, envelope: &Envelope) -> Result<(), Reject> {
        if envelope.kind == 41 {
            panic!("intentional admission panic");
        }
        Ok(())
    }

    fn on_tell(&self, _envelope: Envelope) {
        self.told.fetch_add(1, Ordering::SeqCst);
    }

    fn on_ask(
        &self,
        _envelope: Envelope,
    ) -> Pin<Box<dyn Future<Output = Result<Bytes, AskHandlerError>> + Send>> {
        Box::pin(async { Ok(Bytes::new()) })
    }
}

fn plain_frame(kind: u16, ask: bool) -> Bytes {
    let parts = EnvelopeParts::plain(Envelope {
        id: 7,
        corr: if ask { 7 } else { 0 },
        kind,
        dest: crate::fabric::types::Dest::Node(NodeId(1)),
        payload: Bytes::new(),
        want_ack: false,
        source: None,
        source_generation: None,
        route_applied: false,
        trace: None,
    })
    .unwrap();
    encode(&if ask {
        Frame::Ask(parts)
    } else {
        Frame::Tell(parts)
    })
}

/// admission 是业务回调，它的 panic 只丢这一帧：Ask 收到 handler panic，session 不关闭，后续帧照常送达。
#[tokio::test]
async fn an_admission_panic_drops_only_that_frame_and_keeps_the_session() {
    let harness = writer_harness(usize::MAX);
    let session = harness.session.clone();
    let ask_handlers = Arc::new(Semaphore::new(crate::fabric::types::ASK_SLOTS));
    let (mut input, output) = sealed_pipe(BATCH_BYTES);
    let handler = Arc::new(PanickingAdmission::default());
    let task = tokio::spawn(reader(
        session.clone(),
        output,
        handler.clone(),
        ask_handlers,
    ));
    input
        .write_contiguous(&plain_frame(41, true))
        .await
        .unwrap();

    let queued = tokio::time::timeout(
        kxed_core::testing::EVENT_LIMIT,
        harness.reply_rx.recv_async(),
    )
    .await
    .expect("the ask was answered")
    .expect("reply queue open");
    let wire = queued.release();
    let frame: Vec<u8> = (0..crate::fabric::codec::WIRE_SEGMENTS)
        .flat_map(|index| wire.segment(index).to_vec())
        .collect();
    let rest = read_frame_from_slice(&Bytes::from(frame)).unwrap();
    assert!(matches!(
        decode_rest(rest),
        Ok(Frame::Reply { corr: 7, ok: false, parts })
            if parts.payload().as_ref() == HANDLER_PANIC_PAYLOAD
    ));
    input
        .write_contiguous(&plain_frame(40, false))
        .await
        .unwrap();
    tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, async {
        while handler.told.load(Ordering::SeqCst) == 0 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("the tell after the panicking admission was not delivered");
    assert!(!session.is_closed());
    assert_eq!(session.metrics.inbound_drop_count(InboundDrop::Panic), 1);
    drop(input);
    task.await.unwrap();
    session.shutdown().await;
}
