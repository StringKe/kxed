use crate::types::{Dest, Envelope, NodeId, TopicId, Uid};
use bytes::BytesMut;

fn plain(envelope: Envelope) -> EnvelopeParts {
    EnvelopeParts::plain(envelope).unwrap()
}

#[test]
fn roundtrip_tell() {
    let env = Envelope {
        id: 7,
        corr: 0,
        kind: 99,
        dest: Dest::Node(NodeId(42)),
        payload: Bytes::from_static(b"hi"),
        want_ack: true,
        source: None,
        source_generation: None,
        route_applied: false,
    };
    let bytes = encode(&Frame::Tell(plain(env.clone())));
    let rest = bytes.slice(4..);
    let Frame::Tell(got) = decode_rest(rest).unwrap() else {
        panic!("not tell");
    };
    assert_eq!(got.id, 7);
    assert_eq!(got.kind, 99);
    assert!(got.want_ack);
    assert_eq!(got.payload.as_ref(), b"hi");
}

#[test]
fn roundtrip_topic() {
    let env = Envelope {
        id: 3,
        corr: 0,
        kind: crate::types::KIND_EVENT,
        dest: Dest::Topic(TopicId(Bytes::from_static(b"Ping"))),
        payload: Bytes::from_static(b"x"),
        want_ack: false,
        source: None,
        source_generation: None,
        route_applied: false,
    };
    let bytes = encode(&Frame::Tell(plain(env)));
    let rest = bytes.slice(4..);
    let Frame::Tell(got) = decode_rest(rest).unwrap() else {
        panic!("not tell");
    };
    assert_eq!(got.kind, crate::types::KIND_EVENT);
    match &got.dest {
        Dest::Topic(t) => assert_eq!(&t.0[..], b"Ping"),
        other => panic!("{other:?}"),
    }
}

#[test]
fn credit_frame() {
    let bytes = encode(&Frame::Credit(256));
    let rest = bytes.slice(4..);
    match decode_rest(rest).unwrap() {
        Frame::Credit(n) => assert_eq!(n, 256),
        _ => panic!("not credit"),
    }
}

#[test]
fn cancel_ask_requires_a_nonzero_correlation_and_empty_control_body() {
    let bytes = encode(&Frame::CancelAsk { corr: 9 });
    assert!(matches!(
        decode_rest(bytes.slice(4..)).unwrap(),
        Frame::CancelAsk { corr: 9 }
    ));

    let mut zero = BytesMut::from(&bytes[4..]);
    zero[20..36].fill(0);
    assert!(matches!(
        decode_rest(zero.freeze()),
        Err(CodecErr::BadControl)
    ));

    let mut payload = BytesMut::from(&bytes[4..]);
    payload.extend_from_slice(b"x");
    assert!(matches!(
        decode_rest(payload.freeze()),
        Err(CodecErr::BadControl)
    ));
}

#[test]
fn reserved_framework_kinds_roundtrip_as_application_tells() {
    for kind in [
        crate::types::KIND_CONNECTION_PUSH,
        crate::types::KIND_PRESENCE_SYNC,
    ] {
        let bytes = encode(&Frame::Tell(plain(Envelope {
            id: 8,
            corr: 0,
            kind,
            dest: Dest::Node(NodeId(9)),
            payload: Bytes::from_static(b"framework"),
            want_ack: false,
            source: None,
            source_generation: None,
            route_applied: false,
        })));
        let Frame::Tell(decoded) = decode_rest(bytes.slice(4..)).unwrap() else {
            panic!("not tell");
        };
        assert_eq!(decoded.kind, kind);
    }
}

#[test]
fn rejects_reserved_byte_and_unknown_flag_bits() {
    let frame = encode(&Frame::Credit(1));
    let mut reserved = BytesMut::from(&frame[4..]);
    reserved[1] = 1;
    assert_eq!(
        decode_rest(reserved.freeze()).unwrap_err(),
        CodecErr::BadFlags
    );

    let mut flags = BytesMut::from(&frame[4..]);
    flags[0] |= 0x80;
    assert_eq!(decode_rest(flags.freeze()).unwrap_err(), CodecErr::BadFlags);
}

#[test]
fn rejects_non_exact_control_payloads_and_headers() {
    let frame = encode(&Frame::Credit(1));
    let mut too_long = BytesMut::from(&frame[4..]);
    too_long.extend_from_slice(&[0]);
    assert_eq!(
        decode_rest(too_long.freeze()).unwrap_err(),
        CodecErr::BadControl
    );

    let mut nonempty_dest = BytesMut::from(&frame[4..]);
    // dest_len 是 40-byte 固定 header 中最后一个 u16。
    nonempty_dest[38] = 1;
    assert_eq!(
        decode_rest(nonempty_dest.freeze()).unwrap_err(),
        CodecErr::BadControl
    );

    let zero = encode(&Frame::Credit(0));
    assert_eq!(
        decode_rest(zero.slice(4..)).unwrap_err(),
        CodecErr::BadControl
    );
}

#[test]
fn ack_batch_length_is_exact() {
    let frame = encode_ack_batch(&[1, 2]);
    let mut truncated = BytesMut::from(&frame[4..]);
    truncated.truncate(truncated.len() - 1);
    assert_eq!(
        decode_rest(truncated.freeze()).unwrap_err(),
        CodecErr::BadControl
    );
}

#[test]
fn too_large_reply_status_has_no_payload() {
    let frame = encode(&Frame::ReplyTooLarge { corr: 9 });
    assert!(matches!(
        decode_rest(frame.slice(4..)).unwrap(),
        Frame::ReplyTooLarge { corr: 9 }
    ));
    let mut invalid = BytesMut::from(&frame[4..]);
    invalid.extend_from_slice(b"x");
    assert_eq!(
        decode_rest(invalid.freeze()).unwrap_err(),
        CodecErr::BadControl
    );
}

#[test]
fn destination_and_payload_have_independent_limits() {
    let envelope = Envelope {
        id: 1,
        corr: 0,
        kind: 40,
        dest: Dest::User(Uid(Bytes::from(vec![0; MAX_DEST_LEN]))),
        payload: Bytes::from(vec![0; MAX_PAYLOAD]),
        want_ack: false,
        source: None,
        source_generation: None,
        route_applied: false,
    };
    assert_eq!(validate_envelope(&envelope), Ok(()));
    let encoded = encode(&Frame::Tell(plain(envelope)));
    assert_eq!(encoded.len() - 4, MAX_FRAME_REST);
    let Frame::Tell(decoded) = decode_rest(encoded.slice(4..)).unwrap() else {
        panic!("expected Tell frame");
    };
    assert_eq!(decoded.payload.len(), MAX_PAYLOAD);
    assert_eq!(dest_len(&decoded.dest), MAX_DEST_LEN);
}

#[test]
fn application_frames_require_nonzero_id_and_full_node_destination() {
    let frame = encode(&Frame::Tell(plain(Envelope {
        id: 1,
        corr: 0,
        kind: 40,
        dest: Dest::Node(NodeId(2)),
        payload: Bytes::new(),
        want_ack: false,
        source: None,
        source_generation: None,
        route_applied: false,
    })));
    let mut zero_id = BytesMut::from(&frame[4..]);
    zero_id[4..20].fill(0);
    assert_eq!(
        decode_rest(zero_id.freeze()).unwrap_err(),
        CodecErr::BadControl
    );

    let mut empty_node = BytesMut::from(&frame[4..]);
    empty_node[38] = 0;
    empty_node[39] = 0;
    empty_node.truncate(FIXED_HEADER_REST);
    assert_eq!(
        decode_rest(empty_node.freeze()).unwrap_err(),
        CodecErr::BadControl
    );
}

#[test]
fn tell_metadata_is_reserved_for_typed_connection_events() {
    let tagged = encode(&Frame::Tell(plain(Envelope {
        id: 1,
        corr: 77,
        kind: crate::types::KIND_CONNECTION_EVENT,
        dest: Dest::User(Uid(Bytes::from_static(b"user"))),
        payload: Bytes::from(vec![3_u8; MAX_PAYLOAD]),
        want_ack: false,
        source: None,
        source_generation: None,
        route_applied: false,
    })));
    let Frame::Tell(decoded) = decode_rest(tagged.slice(4..)).unwrap() else {
        panic!("expected tagged Tell frame");
    };
    assert_eq!(decoded.corr, 77);
    assert_eq!(decoded.payload.len(), MAX_PAYLOAD);

    let generic = encode(&Frame::Tell(plain(Envelope {
        id: 1,
        corr: 77,
        kind: 40,
        dest: Dest::Node(NodeId(2)),
        payload: Bytes::new(),
        want_ack: false,
        source: None,
        source_generation: None,
        route_applied: false,
    })));
    assert_eq!(
        decode_rest(generic.slice(4..)).unwrap_err(),
        CodecErr::BadControl
    );
}

#[test]
fn departing_control_frame_roundtrips_and_rejects_extra_fields() {
    let frame = encode(&Frame::Departing);
    assert!(matches!(
        decode_rest(frame.slice(4..)).unwrap(),
        Frame::Departing
    ));
    let mut extra = BytesMut::from(&frame[4..]);
    extra.extend_from_slice(b"x");
    let mut kind = BytesMut::from(&frame[4..]);
    kind[2] = 1;
    for invalid in [extra, kind] {
        assert_eq!(
            decode_rest(invalid.freeze()).unwrap_err(),
            CodecErr::BadControl
        );
    }
}

proptest::proptest! {
    #[test]
    fn arbitrary_frame_rest_never_panics(
        rest in proptest::collection::vec(proptest::prelude::any::<u8>(), 0..4096)
    ) {
        let _ = decode_rest(Bytes::from(rest));
    }

    #[test]
    fn valid_tell_envelopes_roundtrip(
        id in 1u128..=u128::MAX,
        kind in proptest::prelude::any::<u16>(),
        destination in 0u8..3,
        key in proptest::collection::vec(proptest::prelude::any::<u8>(), 0..128),
        payload in proptest::collection::vec(proptest::prelude::any::<u8>(), 0..2048),
        want_ack in proptest::prelude::any::<bool>(),
    ) {
        let dest = match destination {
            0 => Dest::Node(NodeId(9)),
            1 => Dest::User(Uid(Bytes::from(key))),
            _ => Dest::Topic(TopicId(Bytes::from(key))),
        };
        let expected_dest = dest.clone();
        let expected_payload = Bytes::from(payload);
        let frame = encode(&Frame::Tell(plain(Envelope {
            id,
            corr: 0,
            kind,
            dest,
            payload: expected_payload.clone(),
            want_ack,
            source: None,
            source_generation: None,
            route_applied: false,
        })));
        let Frame::Tell(decoded) = decode_rest(frame.slice(4..)).unwrap() else {
            proptest::prop_assert!(false, "expected Tell frame");
            return Ok(());
        };
        proptest::prop_assert_eq!(decoded.id, id);
        proptest::prop_assert_eq!(decoded.kind, kind);
        proptest::prop_assert_eq!(&decoded.dest, &expected_dest);
        proptest::prop_assert_eq!(&decoded.payload, &expected_payload);
        proptest::prop_assert_eq!(decoded.want_ack, want_ack);
    }

    #[test]
    fn oversized_payload_is_always_rejected(extra in 1usize..1024) {
        let envelope = Envelope {
            id: 1,
            corr: 0,
            kind: 40,
            dest: Dest::Node(NodeId(2)),
            payload: Bytes::from(vec![0; MAX_PAYLOAD + extra]),
            want_ack: false,
            source: None,
            source_generation: None,
            route_applied: false,
        };
        proptest::prop_assert_eq!(validate_envelope(&envelope), Err(CodecErr::TooLarge));
    }
}
use super::*;
