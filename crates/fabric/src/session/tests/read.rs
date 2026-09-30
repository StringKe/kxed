use super::*;

fn read_frame_from_slice(input: &[u8]) -> std::io::Result<Bytes> {
    let mut reader = input;
    let mut buffer = BytesMut::new();
    let future = read_frame(&mut reader, &mut buffer);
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
        proptest::prop_assert_eq!(error.to_string(), "fabric frame length");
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
            dest: crate::types::Dest::Node(NodeId(2)),
            payload: Bytes::from(payload),
            want_ack: false,
            source: None,
            source_generation: None,
            route_applied: false,
        })
        .unwrap()));
        let cut = cut_selector % frame.len();
        let error = read_frame_from_slice(&frame[..cut]).unwrap_err();
        proptest::prop_assert_eq!(error.kind(), std::io::ErrorKind::UnexpectedEof);
        proptest::prop_assert_eq!(error.to_string(), "fabric session eof");
    }

    #[test]
    fn declared_short_codec_header_is_explicitly_truncated(
        rest in proptest::collection::vec(
            proptest::prelude::any::<u8>(),
            1..crate::codec::FIXED_HEADER_REST,
        ),
    ) {
        let mut input = (rest.len() as u32).to_le_bytes().to_vec();
        input.extend_from_slice(&rest);
        let decoded = read_frame_from_slice(&input).unwrap();
        proptest::prop_assert!(matches!(
            decode_rest(decoded),
            Err(crate::codec::CodecErr::Truncated)
        ));
    }
}

/// 入站关闭后的 ask 与本地路径一样按 `Closed` 拒绝：`Busy` 会让对端把正在退出的节点当成过载，原地退避到它退出为止。
#[tokio::test]
async fn a_remote_ask_after_the_inbound_tracker_closes_is_rejected_as_closed() {
    let harness = writer_harness(usize::MAX);
    let session = harness.session.clone();
    session.inbound.close();
    let ask_handlers = Arc::new(Semaphore::new(crate::types::ASK_SLOTS));
    let (mut input, output) = tokio::io::duplex(BATCH_BYTES);
    let handler = crate::CountingHandler::new();
    let task = tokio::spawn(reader(session.clone(), output, handler, ask_handlers));
    let ask = EnvelopeParts::plain(Envelope {
        id: 7,
        corr: 7,
        kind: 40,
        dest: crate::types::Dest::Node(NodeId(1)),
        payload: Bytes::new(),
        want_ack: false,
        source: None,
        source_generation: None,
        route_applied: false,
    })
    .unwrap();
    input.write_all(&encode(&Frame::Ask(ask))).await.unwrap();

    let queued = tokio::time::timeout(Duration::from_secs(1), harness.reply_rx.recv_async())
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
