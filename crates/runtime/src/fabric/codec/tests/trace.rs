use super::*;
use crate::fabric::types::TRACE_LEN;

fn trace() -> [u8; TRACE_LEN] {
    std::array::from_fn(|index| index as u8 + 1)
}

fn traced(id: u128, corr: u128, dest: Dest) -> Envelope {
    Envelope {
        trace: Some(trace()),
        ..envelope(id, corr, 40, dest, Bytes::from_static(b"hi"))
    }
}

fn joined(frame: Frame) -> Vec<u8> {
    let wire = encode_wire(frame);
    (0..WIRE_SEGMENTS)
        .flat_map(|index| wire.segment(index).to_vec())
        .collect()
}

#[test]
fn tell_and_ask_carry_the_trace_bytes_after_the_fixed_header() {
    for dest in [
        Dest::Node(NodeId(2)),
        Dest::User(Uid(Bytes::from_static(b"user"))),
        Dest::Topic(TopicId(Bytes::from_static(b"topic"))),
    ] {
        for frame in [
            Frame::Tell(plain(traced(1, 0, dest.clone()))),
            Frame::Ask(plain(traced(1, 9, dest.clone()))),
        ] {
            let bytes = encode(&frame);
            assert_eq!(bytes[4] & FLAG_HAS_TRACE, FLAG_HAS_TRACE);
            let start = 4 + FIXED_HEADER_REST;
            assert_eq!(&bytes[start..start + TRACE_LEN], &trace());
            assert_eq!(joined(frame.clone()), bytes.to_vec());
            let (Frame::Tell(decoded) | Frame::Ask(decoded)) = decode(&bytes).unwrap() else {
                panic!("expected an envelope frame");
            };
            assert_eq!(decoded.trace, Some(trace()));
            assert_eq!(decoded.dest, dest);
            assert_eq!(decoded.payload.as_ref(), b"hi");
        }
    }
}

#[test]
fn an_untraced_envelope_has_no_trace_flag_or_bytes() {
    let untraced = envelope(1, 0, 40, Dest::Node(NodeId(2)), Bytes::from_static(b"hi"));
    let bytes = encode(&Frame::Tell(plain(untraced.clone())));
    assert_eq!(bytes[4] & FLAG_HAS_TRACE, 0);
    let traced = encode(&Frame::Tell(plain(Envelope {
        trace: Some(trace()),
        ..untraced
    })));
    assert_eq!(traced.len(), bytes.len() + TRACE_LEN);
}

#[test]
fn the_largest_traced_frame_is_exactly_the_frame_limit() {
    let envelope = Envelope {
        trace: Some(trace()),
        ..envelope(
            1,
            0,
            40,
            Dest::User(Uid(Bytes::from(vec![0; MAX_DEST_LEN]))),
            Bytes::from(vec![0; MAX_PAYLOAD]),
        )
    };
    assert_eq!(encoded_envelope_len(&envelope), 4 + MAX_FRAME_REST);
    let encoded = encode(&Frame::Tell(plain(envelope)));
    assert_eq!(encoded.len() - 4, MAX_FRAME_REST);
    let Frame::Tell(decoded) = decode(&encoded).unwrap() else {
        panic!("expected Tell frame");
    };
    assert_eq!(decoded.trace, Some(trace()));
}

#[test]
fn the_trace_flag_is_rejected_on_control_frames() {
    for frame in [
        encode(&Frame::Credit(1)),
        encode(&Frame::Departing),
        encode(&Frame::CancelAsk { corr: 3 }),
        encode(&Frame::ReplyTooLarge { corr: 3 }),
        encode(&Frame::Reject {
            id: 3,
            ask: true,
            reason: Reject::Busy,
        }),
        encode_ack_batch(&[1]),
    ] {
        let mut rest = BytesMut::from(&frame[4..]);
        rest[0] |= FLAG_HAS_TRACE;
        rest.extend_from_slice(&trace());
        assert_eq!(
            decode_rest(rest.freeze()).unwrap_err(),
            CodecError::BadFlags
        );
    }
}

#[test]
fn a_truncated_trace_is_rejected() {
    let untraced = encode(&Frame::Tell(plain(envelope(
        1,
        0,
        40,
        Dest::User(Uid(Bytes::new())),
        Bytes::new(),
    ))));
    let mut rest = BytesMut::from(&untraced[4..]);
    rest[0] |= FLAG_HAS_TRACE;
    rest.extend_from_slice(&trace()[..TRACE_LEN - 1]);
    assert_eq!(
        decode_rest(rest.freeze()).unwrap_err(),
        CodecError::Truncated
    );
}
