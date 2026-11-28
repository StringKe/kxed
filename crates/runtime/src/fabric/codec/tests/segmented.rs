use super::super::*;
use crate::fabric::types::{Dest, Envelope, NodeId, Uid};
use bytes::BytesMut;

fn envelope(kind: u16, dest: Dest, payload: Bytes) -> Envelope {
    Envelope {
        id: 7,
        corr: 0,
        kind,
        dest,
        payload,
        want_ack: false,
        source: None,
        source_generation: None,
        route_applied: false,
        trace: None,
    }
}

fn wire_bytes(wire: &WireFrame) -> Bytes {
    let mut bytes = BytesMut::with_capacity(wire.len());
    for index in 0..WIRE_SEGMENTS {
        bytes.extend_from_slice(wire.segment(index));
    }
    bytes.freeze()
}

#[test]
fn segmented_constructor_fails_closed_before_encoding() {
    let payload = Bytes::from_static(b"body");
    let metadata = Bytes::from_static(b"task");
    assert_eq!(
        EnvelopeParts::segmented(
            envelope(40, Dest::Node(NodeId(2)), payload.clone()),
            metadata.clone(),
        )
        .unwrap_err(),
        Reject::NoRoute
    );
    assert_eq!(
        EnvelopeParts::segmented(
            envelope(
                crate::fabric::types::KIND_TASK_EXECUTE,
                Dest::User(Uid(Bytes::from_static(b"user"))),
                payload.clone(),
            ),
            metadata,
        )
        .unwrap_err(),
        Reject::NoRoute
    );
    assert_eq!(
        EnvelopeParts::segmented(
            envelope(
                crate::fabric::types::KIND_TASK_EXECUTE,
                Dest::Local,
                payload
            ),
            Bytes::from(vec![0; MAX_METADATA + 1]),
        )
        .unwrap_err(),
        Reject::TooLarge
    );
    assert_eq!(
        ReplyParts::segmented(Bytes::from(vec![0; MAX_METADATA + 1]), Bytes::new()).unwrap_err(),
        crate::fabric::types::AskHandlerError::TooLarge
    );
    assert_eq!(
        ReplyParts::plain(Bytes::from(vec![0; MAX_PAYLOAD + 1])).unwrap_err(),
        crate::fabric::types::AskHandlerError::TooLarge
    );
}

#[test]
fn task_tell_keeps_metadata_and_body_as_distinct_wire_segments() {
    let metadata = Bytes::from_static(b"metadata");
    let payload = Bytes::from_static(b"payload");
    let parts = EnvelopeParts::segmented(
        envelope(
            crate::fabric::types::KIND_TASK_EXECUTE,
            Dest::Node(NodeId(2)),
            payload.clone(),
        ),
        metadata.clone(),
    )
    .unwrap();
    let wire = encode_wire(Frame::Tell(parts.clone()));
    assert!(!wire.is_ask());
    assert!(wire.segment(1).is_empty());
    assert_eq!(wire.segment(2).as_ptr(), metadata.as_ptr());
    assert_eq!(wire.segment(3).as_ptr(), payload.as_ptr());
    assert_eq!(wire.len(), encoded_envelope_parts_len(&parts));

    let encoded = encode(&Frame::Tell(parts));
    assert_eq!(wire_bytes(&wire), encoded);
    let Frame::Tell(decoded) = decode_rest(encoded.slice(4..)).unwrap() else {
        panic!("expected Tell");
    };
    assert_eq!(decoded.metadata(), &metadata);
    assert_eq!(&decoded.payload, &payload);
}

#[test]
fn segmented_ask_and_reply_round_trip() {
    let mut envelope = envelope(
        crate::fabric::types::KIND_TASK_ROOT_ADMIT,
        Dest::Node(NodeId(2)),
        Bytes::from_static(b"request"),
    );
    envelope.corr = 9;
    let request =
        EnvelopeParts::segmented(envelope, Bytes::from_static(b"request metadata")).unwrap();
    let wire = encode_wire(Frame::Ask(request.clone()));
    assert!(wire.is_ask());
    assert!(WireFrame::contiguous(encode(&Frame::Ask(request.clone()))).is_ask());
    assert!(wire.segment(1).is_empty());
    assert_eq!(wire.segment(2).as_ptr(), request.metadata().as_ptr());
    assert_eq!(wire.segment(3).as_ptr(), request.payload.as_ptr());
    let encoded = encode(&Frame::Ask(request));
    assert_eq!(wire_bytes(&wire), encoded);
    let Frame::Ask(decoded) = decode_rest(encoded.slice(4..)).unwrap() else {
        panic!("expected Ask");
    };
    assert_eq!(decoded.metadata().as_ref(), b"request metadata");
    assert_eq!(decoded.payload.as_ref(), b"request");

    let metadata = Bytes::from_static(b"reply metadata");
    let payload = Bytes::from_static(b"reply");
    let reply = ReplyParts::segmented(metadata.clone(), payload.clone()).unwrap();
    let wire = encode_wire(Frame::Reply {
        corr: 9,
        ok: true,
        parts: reply.clone(),
    });
    assert_eq!(wire.segment(2).as_ptr(), metadata.as_ptr());
    assert_eq!(wire.segment(3).as_ptr(), payload.as_ptr());
    let encoded = encode(&Frame::Reply {
        corr: 9,
        ok: true,
        parts: reply,
    });
    let Frame::Reply { parts, .. } = decode_rest(encoded.slice(4..)).unwrap() else {
        panic!("expected Reply");
    };
    assert_eq!(parts.metadata(), &metadata);
    assert_eq!(parts.payload(), &payload);
}

#[test]
fn decoder_rejects_metadata_on_non_task_transport() {
    let parts = EnvelopeParts::plain(envelope(40, Dest::Node(NodeId(2)), Bytes::new())).unwrap();
    let encoded = encode(&Frame::Tell(parts));
    let mut rest = encoded.slice(4..).to_vec();
    rest[40..42].copy_from_slice(&1u16.to_le_bytes());
    rest.insert(FIXED_HEADER_REST + 16, b'x');
    assert_eq!(
        decode_rest(Bytes::from(rest)).unwrap_err(),
        CodecError::BadMetadata
    );
}
