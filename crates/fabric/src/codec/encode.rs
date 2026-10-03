use super::{
    Frame, WireFrame, DEST_NODE, DEST_TOPIC, DEST_USER, FIXED_HEADER_REST, FLAG_ACK_BATCH,
    FLAG_ASK, FLAG_CANCEL_ASK, FLAG_CREDIT, FLAG_DEPARTING, FLAG_REJECT, FLAG_REPLY, FLAG_TELL,
    FLAG_WANT_ACK, MAX_DEST_LEN, MAX_FRAME_REST,
};
use crate::types::{Dest, EnvelopeParts, Reject, ACK_BATCH_IDS, MAX_METADATA, MAX_PAYLOAD};
use bytes::{BufMut, Bytes, BytesMut};

pub fn encode(frame: &Frame) -> Bytes {
    match frame {
        Frame::Tell(envelope) => {
            let flags = FLAG_TELL | (u8::from(envelope.want_ack) * FLAG_WANT_ACK);
            encode_envelope(envelope, flags)
        }
        Frame::Ask(envelope) => encode_envelope(envelope, FLAG_ASK),
        Frame::Reply { corr, ok, parts } => encode_parts(
            FLAG_REPLY,
            u16::from(!ok),
            0,
            *corr,
            DEST_NODE,
            &[],
            parts.metadata(),
            parts.payload(),
        ),
        Frame::ReplyTooLarge { corr } => {
            encode_parts(FLAG_REPLY, 2, 0, *corr, DEST_NODE, &[], &[], &[])
        }
        Frame::AckBatch(ids) => encode_ack_batch_values(ids.len(), ids.iter()),
        Frame::Reject { id, ask, reason } => encode_reject(*id, *ask, *reason),
        Frame::Credit(count) => encode_credit(*count),
        Frame::CancelAsk { corr } => encode_cancel_ask(*corr),
        Frame::Departing => encode_parts(FLAG_DEPARTING, 0, 0, 0, DEST_NODE, &[], &[], &[]),
    }
}

pub(crate) fn encode_wire(frame: Frame) -> WireFrame {
    match frame {
        Frame::Tell(envelope) => {
            let flags = FLAG_TELL | (u8::from(envelope.want_ack) * FLAG_WANT_ACK);
            encode_envelope_wire(envelope, flags)
        }
        Frame::Ask(envelope) => encode_envelope_wire(envelope, FLAG_ASK),
        Frame::Reply { corr, ok, parts } => {
            let (metadata, payload) = parts.into_parts();
            encode_parts_wire(
                FLAG_REPLY,
                u16::from(!ok),
                0,
                corr,
                DEST_NODE,
                WireDest::Shared(Bytes::new()),
                metadata,
                payload,
            )
        }
        frame => WireFrame::contiguous(encode(&frame)),
    }
}

/// 节点地址定长 16 字节，写进 header 同一块分配；User/Topic 变长且已是共享 `Bytes`，作为独立段零拷贝发送。
enum WireDest {
    Inline([u8; 16]),
    Shared(Bytes),
}

fn encode_envelope_wire(parts: EnvelopeParts, flags: u8) -> WireFrame {
    let (envelope, metadata) = parts.into_parts();
    let (destination_type, destination) = match envelope.dest {
        Dest::Local => (DEST_NODE, WireDest::Inline([0; 16])),
        Dest::Node(node) => (DEST_NODE, WireDest::Inline(node.to_le_bytes())),
        Dest::User(uid) => (DEST_USER, WireDest::Shared(uid.0)),
        Dest::Topic(topic) => (DEST_TOPIC, WireDest::Shared(topic.0)),
    };
    encode_parts_wire(
        flags,
        envelope.kind,
        envelope.id,
        envelope.corr,
        destination_type,
        destination,
        metadata,
        envelope.payload,
    )
}

#[allow(clippy::too_many_arguments)]
fn encode_parts_wire(
    flags: u8,
    kind: u16,
    id: u128,
    corr: u128,
    destination_type: u16,
    destination: WireDest,
    metadata: Bytes,
    payload: Bytes,
) -> WireFrame {
    let node;
    let (inline, shared): (&[u8], Bytes) = match destination {
        WireDest::Inline(bytes) => {
            node = bytes;
            (&node, Bytes::new())
        }
        WireDest::Shared(bytes) => (&[], bytes),
    };
    let mut header = begin_frame_with_capacity(
        4 + FIXED_HEADER_REST + inline.len(),
        flags,
        kind,
        id,
        corr,
        destination_type,
        inline.len() + shared.len(),
        metadata.len(),
        payload.len(),
    );
    header.extend_from_slice(inline);
    WireFrame::segmented(header.freeze(), shared, metadata, payload)
}

pub(crate) fn encode_ack_batch(ids: &[u128]) -> Bytes {
    assert!(!ids.is_empty() && ids.len() <= ACK_BATCH_IDS && ids.iter().all(|id| *id != 0));
    encode_ack_batch_values(ids.len(), ids.iter().copied())
}

fn encode_ack_batch_values(count: usize, ids: impl Iterator<Item = u128>) -> Bytes {
    assert!(count > 0 && count <= ACK_BATCH_IDS);
    let payload_len = 2 + count * 16;
    let mut buffer = begin_frame(FLAG_ACK_BATCH, 0, 0, 0, DEST_NODE, 0, 0, payload_len);
    buffer.put_u16_le(count as u16);
    for id in ids {
        assert!(id != 0);
        buffer.put_u128_le(id);
    }
    buffer.freeze()
}

fn encode_envelope(parts: &EnvelopeParts, flags: u8) -> Bytes {
    let envelope = parts.envelope();
    match &envelope.dest {
        Dest::Local => encode_parts(
            flags,
            envelope.kind,
            envelope.id,
            envelope.corr,
            DEST_NODE,
            &[0; 16],
            parts.metadata(),
            &envelope.payload,
        ),
        Dest::Node(node) => {
            let destination = node.to_le_bytes();
            encode_parts(
                flags,
                envelope.kind,
                envelope.id,
                envelope.corr,
                DEST_NODE,
                &destination,
                parts.metadata(),
                &envelope.payload,
            )
        }
        Dest::User(uid) => encode_parts(
            flags,
            envelope.kind,
            envelope.id,
            envelope.corr,
            DEST_USER,
            &uid.0,
            parts.metadata(),
            &envelope.payload,
        ),
        Dest::Topic(topic) => encode_parts(
            flags,
            envelope.kind,
            envelope.id,
            envelope.corr,
            DEST_TOPIC,
            &topic.0,
            parts.metadata(),
            &envelope.payload,
        ),
    }
}

#[allow(clippy::too_many_arguments)]
fn encode_parts(
    flags: u8,
    kind: u16,
    id: u128,
    corr: u128,
    destination_type: u16,
    destination: &[u8],
    metadata: &[u8],
    payload: &[u8],
) -> Bytes {
    let mut buffer = begin_frame(
        flags,
        kind,
        id,
        corr,
        destination_type,
        destination.len(),
        metadata.len(),
        payload.len(),
    );
    buffer.extend_from_slice(destination);
    buffer.extend_from_slice(metadata);
    buffer.extend_from_slice(payload);
    buffer.freeze()
}

fn encode_reject(id: u128, ask: bool, reason: Reject) -> Bytes {
    assert!(id != 0);
    let kind = match reason {
        Reject::Busy => 0,
        Reject::Closed => 1,
        Reject::NoRoute => 2,
        Reject::TooLarge => 3,
        _ => panic!("{reason:?} is local-only"),
    };
    encode_parts(
        FLAG_REJECT,
        kind,
        if ask { 0 } else { id },
        if ask { id } else { 0 },
        DEST_NODE,
        &[],
        &[],
        &[],
    )
}

fn encode_credit(count: u32) -> Bytes {
    let mut buffer = begin_frame(FLAG_CREDIT, 0, 0, 0, DEST_NODE, 0, 0, 4);
    buffer.put_u32_le(count);
    buffer.freeze()
}

fn encode_cancel_ask(corr: u128) -> Bytes {
    assert!(corr != 0);
    encode_parts(FLAG_CANCEL_ASK, 0, 0, corr, DEST_NODE, &[], &[], &[])
}

#[allow(clippy::too_many_arguments)]
fn begin_frame(
    flags: u8,
    kind: u16,
    id: u128,
    corr: u128,
    destination_type: u16,
    destination_len: usize,
    metadata_len: usize,
    payload_len: usize,
) -> BytesMut {
    let capacity = 4 + FIXED_HEADER_REST + destination_len + metadata_len + payload_len;
    begin_frame_with_capacity(
        capacity,
        flags,
        kind,
        id,
        corr,
        destination_type,
        destination_len,
        metadata_len,
        payload_len,
    )
}

#[allow(clippy::too_many_arguments)]
fn begin_frame_with_capacity(
    capacity: usize,
    flags: u8,
    kind: u16,
    id: u128,
    corr: u128,
    destination_type: u16,
    destination_len: usize,
    metadata_len: usize,
    payload_len: usize,
) -> BytesMut {
    assert!(destination_len <= MAX_DEST_LEN);
    assert!(metadata_len <= MAX_METADATA);
    assert!(payload_len <= MAX_PAYLOAD);
    let rest = FIXED_HEADER_REST + destination_len + metadata_len + payload_len;
    assert!(rest <= MAX_FRAME_REST);
    let mut buffer = BytesMut::with_capacity(capacity);
    buffer.put_u32_le(rest as u32);
    buffer.put_u8(flags);
    buffer.put_u8(0);
    buffer.put_u16_le(kind);
    buffer.put_u128_le(id);
    buffer.put_u128_le(corr);
    buffer.put_u16_le(destination_type);
    buffer.put_u16_le(destination_len as u16);
    buffer.put_u16_le(metadata_len as u16);
    buffer
}
