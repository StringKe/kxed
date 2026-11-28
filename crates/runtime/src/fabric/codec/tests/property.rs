use super::super::*;
use crate::fabric::types::{Dest, Envelope, NodeId, TopicId, Uid, ACK_BATCH_IDS, TRACE_LEN};
use proptest::collection::vec;
use proptest::prelude::*;

fn destination() -> impl Strategy<Value = Dest> {
    prop_oneof![
        any::<u128>().prop_map(|node| Dest::Node(NodeId(node))),
        vec(any::<u8>(), 0..128).prop_map(|key| Dest::User(Uid(Bytes::from(key)))),
        vec(any::<u8>(), 0..128).prop_map(|key| Dest::Topic(TopicId(Bytes::from(key)))),
    ]
}

fn reject_reason() -> impl Strategy<Value = Reject> {
    prop_oneof![
        Just(Reject::Busy),
        Just(Reject::Closed),
        Just(Reject::NoRoute),
        Just(Reject::TooLarge),
    ]
}

fn control_frame() -> impl Strategy<Value = Frame> {
    prop_oneof![
        (1u128.., any::<bool>(), reject_reason()).prop_map(|(id, ask, reason)| Frame::Reject {
            id,
            ask,
            reason
        }),
        (1u32..).prop_map(Frame::Credit),
        (1u128..).prop_map(|corr| Frame::CancelAsk { corr }),
        (1u128..).prop_map(|corr| Frame::ReplyTooLarge { corr }),
        Just(Frame::Departing),
    ]
}

fn decode(frame: &Bytes) -> Result<Frame, CodecError> {
    decode_rest(frame.slice(4..))
}

fn envelope(
    id: u128,
    corr: u128,
    kind: u16,
    dest: Dest,
    payload: Bytes,
    want_ack: bool,
    trace: Option<[u8; TRACE_LEN]>,
) -> Envelope {
    Envelope {
        id,
        corr,
        kind,
        dest,
        payload,
        want_ack,
        trace,
        source: None,
        source_generation: None,
        route_applied: false,
    }
}

proptest! {
    #[test]
    fn arbitrary_frame_rest_never_panics(rest in vec(any::<u8>(), 0..4096)) {
        let _ = decode_rest(Bytes::from(rest));
    }

    #[test]
    fn tell_envelopes_round_trip_with_and_without_trace(
        id in 1u128..,
        kind in any::<u16>(),
        dest in destination(),
        payload in vec(any::<u8>(), 0..2048),
        want_ack in any::<bool>(),
        trace in proptest::option::of(any::<[u8; TRACE_LEN]>()),
    ) {
        let payload = Bytes::from(payload);
        let sent = envelope(id, 0, kind, dest.clone(), payload.clone(), want_ack, trace);
        prop_assert_eq!(encoded_envelope_len(&sent), encode(&Frame::Tell(EnvelopeParts::plain(sent.clone()).unwrap())).len());
        let Frame::Tell(decoded) = decode(&encode(&Frame::Tell(EnvelopeParts::plain(sent).unwrap())))? else {
            return Err(TestCaseError::fail("expected Tell frame"));
        };
        prop_assert_eq!((decoded.id, decoded.kind, decoded.want_ack), (id, kind, want_ack));
        prop_assert_eq!(&decoded.dest, &dest);
        prop_assert_eq!(&decoded.payload, &payload);
        prop_assert_eq!(decoded.trace, trace);
    }

    #[test]
    fn ask_envelopes_round_trip_with_and_without_trace(
        id in 1u128..,
        corr in 1u128..,
        kind in any::<u16>(),
        dest in destination(),
        payload in vec(any::<u8>(), 0..2048),
        trace in proptest::option::of(any::<[u8; TRACE_LEN]>()),
    ) {
        let payload = Bytes::from(payload);
        let sent = envelope(id, corr, kind, dest.clone(), payload.clone(), false, trace);
        let Frame::Ask(decoded) = decode(&encode(&Frame::Ask(EnvelopeParts::plain(sent).unwrap())))? else {
            return Err(TestCaseError::fail("expected Ask frame"));
        };
        prop_assert_eq!((decoded.id, decoded.corr, decoded.kind), (id, corr, kind));
        prop_assert_eq!(&decoded.dest, &dest);
        prop_assert_eq!(&decoded.payload, &payload);
        prop_assert_eq!(decoded.trace, trace);
        prop_assert!(decoded.metadata().is_empty());
    }

    #[test]
    fn oversized_payload_is_always_rejected(extra in 1usize..1024) {
        let oversized = envelope(1, 0, 40, Dest::Node(NodeId(2)), Bytes::from(vec![0; MAX_PAYLOAD + extra]), false, None);
        prop_assert_eq!(validate_envelope(&oversized), Err(CodecError::TooLarge));
    }

    #[test]
    fn replies_round_trip_with_metadata(
        corr in 1u128..,
        ok in any::<bool>(),
        metadata in vec(any::<u8>(), 0..=MAX_METADATA),
        payload in vec(any::<u8>(), 0..2048),
    ) {
        let parts = ReplyParts::segmented(Bytes::from(metadata), Bytes::from(payload)).unwrap();
        let Frame::Reply { corr: got, ok: got_ok, parts: got_parts } = decode(&encode(&Frame::Reply { corr, ok, parts: parts.clone() }))? else {
            return Err(TestCaseError::fail("expected Reply frame"));
        };
        prop_assert_eq!((got, got_ok), (corr, ok));
        prop_assert_eq!(got_parts, parts);
    }

    #[test]
    fn control_frames_round_trip(frame in control_frame()) {
        let decoded = decode(&encode(&frame))?;
        prop_assert_eq!(format!("{decoded:?}"), format!("{frame:?}"));
    }

    #[test]
    fn ack_batches_round_trip(ids in vec(1u128.., 1..=ACK_BATCH_IDS)) {
        let Frame::AckBatch(batch) = decode(&encode_ack_batch(&ids))? else {
            return Err(TestCaseError::fail("expected AckBatch frame"));
        };
        prop_assert_eq!(batch.iter().collect::<Vec<_>>(), ids);
    }

    #[test]
    fn corrupting_or_truncating_a_valid_frame_never_panics(
        frame in control_frame(),
        dest in destination(),
        payload in vec(any::<u8>(), 0..512),
        position in any::<usize>(),
        value in any::<u8>(),
        cut in any::<usize>(),
        trace in proptest::option::of(any::<[u8; TRACE_LEN]>()),
    ) {
        let tell = envelope(1, 0, 40, dest, Bytes::from(payload), true, trace);
        for encoded in [encode(&frame), encode(&Frame::Tell(EnvelopeParts::plain(tell).unwrap()))] {
            let mut rest = encoded[4..].to_vec();
            let index = position % rest.len();
            rest[index] = value;
            let _ = decode_rest(Bytes::from(rest.clone()));
            rest.truncate(cut % (rest.len() + 1));
            let _ = decode_rest(Bytes::from(rest));
        }
    }
}

impl From<CodecError> for TestCaseError {
    fn from(error: CodecError) -> Self {
        TestCaseError::fail(format!("{error:?}"))
    }
}
