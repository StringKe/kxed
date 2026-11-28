use super::*;
use crate::fabric::types::{Dest, Envelope, NodeId, TopicId, Uid};
use bytes::BytesMut;

mod control;
mod envelope;
mod property;
mod segmented;
mod trace;

fn plain(envelope: Envelope) -> EnvelopeParts {
    EnvelopeParts::plain(envelope).unwrap()
}

fn envelope(id: u128, corr: u128, kind: u16, dest: Dest, payload: Bytes) -> Envelope {
    Envelope {
        id,
        corr,
        kind,
        dest,
        payload,
        want_ack: false,
        trace: None,
        source: None,
        source_generation: None,
        route_applied: false,
    }
}

fn decode(frame: &Bytes) -> Result<Frame, CodecError> {
    decode_rest(frame.slice(4..))
}
