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
