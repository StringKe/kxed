use super::*;

#[test]
fn tell_frames_round_trip_with_ack_and_payload() {
    let env = Envelope {
        want_ack: true,
        ..envelope(7, 0, 99, Dest::Node(NodeId(42)), Bytes::from_static(b"hi"))
    };
    let Frame::Tell(got) = decode(&encode(&Frame::Tell(plain(env)))).unwrap() else {
        panic!("not tell");
    };
    assert_eq!(got.id, 7);
    assert_eq!(got.kind, 99);
    assert!(got.want_ack);
    assert!(got.trace.is_none());
    assert_eq!(got.payload.as_ref(), b"hi");
}

#[test]
fn topic_tells_round_trip_their_destination() {
    let env = envelope(
        3,
        0,
        crate::fabric::types::KIND_EVENT,
        Dest::Topic(TopicId(Bytes::from_static(b"Ping"))),
        Bytes::from_static(b"x"),
    );
    let Frame::Tell(got) = decode(&encode(&Frame::Tell(plain(env)))).unwrap() else {
        panic!("not tell");
    };
    assert_eq!(got.kind, crate::fabric::types::KIND_EVENT);
    match &got.dest {
        Dest::Topic(t) => assert_eq!(&t.0[..], b"Ping"),
        other => panic!("{other:?}"),
    }
}

#[test]
fn reserved_framework_kinds_round_trip_as_application_tells() {
    for kind in [
        crate::fabric::types::KIND_CONNECTION_PUSH,
        crate::fabric::types::KIND_PRESENCE_SYNC,
    ] {
        let env = envelope(
            8,
            0,
            kind,
            Dest::Node(NodeId(9)),
            Bytes::from_static(b"framework"),
        );
        let Frame::Tell(decoded) = decode(&encode(&Frame::Tell(plain(env)))).unwrap() else {
            panic!("not tell");
        };
        assert_eq!(decoded.kind, kind);
    }
}

#[test]
fn destination_and_payload_have_independent_limits() {
    let envelope = envelope(
        1,
        0,
        40,
        Dest::User(Uid(Bytes::from(vec![0; MAX_DEST_LEN]))),
        Bytes::from(vec![0; MAX_PAYLOAD]),
    );
    assert_eq!(validate_envelope(&envelope), Ok(()));
    let encoded = encode(&Frame::Tell(plain(envelope)));
    assert_eq!(
        encoded.len() - 4,
        MAX_FRAME_REST - crate::fabric::types::TRACE_LEN
    );
    let Frame::Tell(decoded) = decode(&encoded).unwrap() else {
        panic!("expected Tell frame");
    };
    assert_eq!(decoded.payload.len(), MAX_PAYLOAD);
    assert_eq!(dest_len(&decoded.dest), MAX_DEST_LEN);
}

#[test]
fn application_frames_require_nonzero_id_and_full_node_destination() {
    let frame = encode(&Frame::Tell(plain(envelope(
        1,
        0,
        40,
        Dest::Node(NodeId(2)),
        Bytes::new(),
    ))));
    let mut zero_id = BytesMut::from(&frame[4..]);
    zero_id[4..20].fill(0);
    assert_eq!(
        decode_rest(zero_id.freeze()).unwrap_err(),
        CodecError::BadControl
    );

    let mut empty_node = BytesMut::from(&frame[4..]);
    empty_node[38] = 0;
    empty_node[39] = 0;
    empty_node.truncate(FIXED_HEADER_REST);
    assert_eq!(
        decode_rest(empty_node.freeze()).unwrap_err(),
        CodecError::BadControl
    );
}

#[test]
fn tell_metadata_is_reserved_for_typed_connection_events() {
    let tagged = encode(&Frame::Tell(plain(envelope(
        1,
        77,
        crate::fabric::types::KIND_CONNECTION_EVENT,
        Dest::User(Uid(Bytes::from_static(b"user"))),
        Bytes::from(vec![3_u8; MAX_PAYLOAD]),
    ))));
    let Frame::Tell(decoded) = decode(&tagged).unwrap() else {
        panic!("expected tagged Tell frame");
    };
    assert_eq!(decoded.corr, 77);
    assert_eq!(decoded.payload.len(), MAX_PAYLOAD);

    let generic = encode(&Frame::Tell(plain(envelope(
        1,
        77,
        40,
        Dest::Node(NodeId(2)),
        Bytes::new(),
    ))));
    assert_eq!(decode(&generic).unwrap_err(), CodecError::BadControl);
}
