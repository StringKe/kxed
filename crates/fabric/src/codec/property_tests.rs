use super::*;
use crate::types::{Dest, Envelope, NodeId, TopicId, Uid, ACK_BATCH_IDS};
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

fn decode(frame: &Bytes) -> Result<Frame, CodecErr> {
    decode_rest(frame.slice(4..))
}

proptest! {
    #[test]
    fn ask_envelopes_roundtrip(
        id in 1u128..,
        corr in 1u128..,
        kind in any::<u16>(),
        dest in destination(),
        payload in vec(any::<u8>(), 0..2048),
    ) {
        let payload = Bytes::from(payload);
        let envelope = Envelope { id, corr, kind, dest: dest.clone(), payload: payload.clone(), want_ack: false, source: None, source_generation: None, route_applied: false };
        let Frame::Ask(decoded) = decode(&encode(&Frame::Ask(EnvelopeParts::plain(envelope).unwrap())))? else {
            return Err(TestCaseError::fail("expected Ask frame"));
        };
        prop_assert_eq!((decoded.id, decoded.corr, decoded.kind), (id, corr, kind));
        prop_assert_eq!(&decoded.dest, &dest);
        prop_assert_eq!(&decoded.payload, &payload);
        prop_assert!(decoded.metadata().is_empty());
    }

    #[test]
    fn replies_roundtrip_with_metadata(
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
    fn control_frames_roundtrip(frame in control_frame()) {
        let decoded = decode(&encode(&frame))?;
        prop_assert_eq!(format!("{decoded:?}"), format!("{frame:?}"));
    }

    #[test]
    fn ack_batches_roundtrip(ids in vec(1u128.., 1..=ACK_BATCH_IDS)) {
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
    ) {
        let envelope = Envelope { id: 1, corr: 0, kind: 40, dest, payload: Bytes::from(payload), want_ack: true, source: None, source_generation: None, route_applied: false };
        for encoded in [encode(&frame), encode(&Frame::Tell(EnvelopeParts::plain(envelope).unwrap()))] {
            let mut rest = encoded[4..].to_vec();
            let index = position % rest.len();
            rest[index] = value;
            let _ = decode_rest(Bytes::from(rest.clone()));
            rest.truncate(cut % (rest.len() + 1));
            let _ = decode_rest(Bytes::from(rest));
        }
    }
}

impl From<CodecErr> for TestCaseError {
    fn from(error: CodecErr) -> Self {
        TestCaseError::fail(format!("{error:?}"))
    }
}
