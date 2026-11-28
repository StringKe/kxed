use super::{
    Frame, WireFrame, DEST_NODE, DEST_TOPIC, DEST_USER, FIXED_HEADER_REST, FLAG_ACK_BATCH,
    FLAG_ASK, FLAG_CANCEL_ASK, FLAG_CREDIT, FLAG_DEPARTING, FLAG_HAS_TRACE, FLAG_REJECT,
    FLAG_REPLY, FLAG_TELL, FLAG_WANT_ACK, MAX_DEST_LEN, MAX_FRAME_REST,
};
use crate::fabric::types::{
    Dest, EnvelopeParts, Reject, ACK_BATCH_IDS, MAX_METADATA, MAX_PAYLOAD, TRACE_LEN,
};
use bytes::{BufMut, Bytes, BytesMut};

type Trace = Option<[u8; TRACE_LEN]>;

pub fn encode(frame: &Frame) -> Bytes {
    match frame {
        Frame::Tell(envelope) => {
            let flags = FLAG_TELL | (u8::from(envelope.want_ack) * FLAG_WANT_ACK);
            encode_envelope(envelope, flags)
        }
        Frame::Ask(envelope) => encode_envelope(envelope, FLAG_ASK),
        Frame::Reply { corr, ok, parts } => encode_parts(
            Head::control(FLAG_REPLY, u16::from(!ok), 0, *corr),
            &[],
            parts.metadata(),
            parts.payload(),
        ),
        Frame::ReplyTooLarge { corr } => {
            encode_parts(Head::control(FLAG_REPLY, 2, 0, *corr), &[], &[], &[])
        }
        Frame::AckBatch(ids) => encode_ack_batch_values(ids.len(), ids.iter()),
        Frame::Reject { id, ask, reason } => encode_reject(*id, *ask, *reason),
        Frame::Credit(count) => encode_credit(*count),
        Frame::CancelAsk { corr } => encode_cancel_ask(*corr),
        Frame::Departing => encode_parts(Head::control(FLAG_DEPARTING, 0, 0, 0), &[], &[], &[]),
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
                Head::control(FLAG_REPLY, u16::from(!ok), 0, corr),
                WireDest::Shared(Bytes::new()),
                metadata,
                payload,
            )
        }
        frame => WireFrame::contiguous(encode(&frame)),
    }
}

/// 定长 header 字段；trace 存在时由 `begin_frame` 置 `FLAG_HAS_TRACE` 并紧跟在定长 header 之后写入。
struct Head {
    flags: u8,
    kind: u16,
    id: u128,
    corr: u128,
    destination_type: u16,
    trace: Trace,
}

impl Head {
    fn control(flags: u8, kind: u16, id: u128, corr: u128) -> Self {
        Self {
            flags,
            kind,
            id,
            corr,
            destination_type: DEST_NODE,
            trace: None,
        }
    }

    fn trace_len(&self) -> usize {
        if self.trace.is_some() {
            TRACE_LEN
        } else {
            0
        }
    }
}

/// 节点地址定长 16 字节，写进 header 同一块分配；User/Topic 变长且已是共享 `Bytes`，作为独立段零拷贝发送。
enum WireDest {
    Inline([u8; 16]),
    Shared(Bytes),
}

fn envelope_head(parts: &EnvelopeParts, flags: u8, destination_type: u16) -> Head {
    let envelope = parts.envelope();
    Head {
        flags,
        kind: envelope.kind,
        id: envelope.id,
        corr: envelope.corr,
        destination_type,
        trace: envelope.trace,
    }
}

fn destination_type(dest: &Dest) -> u16 {
    match dest {
        Dest::Local | Dest::Node(_) => DEST_NODE,
        Dest::User(_) => DEST_USER,
        Dest::Topic(_) => DEST_TOPIC,
    }
}

fn encode_envelope_wire(parts: EnvelopeParts, flags: u8) -> WireFrame {
    let head = envelope_head(&parts, flags, destination_type(&parts.dest));
    let (envelope, metadata) = parts.into_parts();
    let destination = match envelope.dest {
        Dest::Local => WireDest::Inline([0; 16]),
        Dest::Node(node) => WireDest::Inline(node.to_le_bytes()),
        Dest::User(uid) => WireDest::Shared(uid.0),
        Dest::Topic(topic) => WireDest::Shared(topic.0),
    };
    encode_parts_wire(head, destination, metadata, envelope.payload)
}

fn encode_parts_wire(
    head: Head,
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
    let capacity = 4 + FIXED_HEADER_REST + head.trace_len() + inline.len();
    let mut header = begin_frame_with_capacity(
        capacity,
        head,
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
    let mut buffer = begin_frame(Head::control(FLAG_ACK_BATCH, 0, 0, 0), 0, 0, payload_len);
    buffer.put_u16_le(count as u16);
    for id in ids {
        assert!(id != 0);
        buffer.put_u128_le(id);
    }
    buffer.freeze()
}

fn encode_envelope(parts: &EnvelopeParts, flags: u8) -> Bytes {
    let envelope = parts.envelope();
    let head = envelope_head(parts, flags, destination_type(&envelope.dest));
    let node;
    let destination: &[u8] = match &envelope.dest {
        Dest::Local => &[0; 16],
        Dest::Node(id) => {
            node = id.to_le_bytes();
            &node
        }
        Dest::User(uid) => &uid.0,
        Dest::Topic(topic) => &topic.0,
    };
    encode_parts(head, destination, parts.metadata(), &envelope.payload)
}

fn encode_parts(head: Head, destination: &[u8], metadata: &[u8], payload: &[u8]) -> Bytes {
    let mut buffer = begin_frame(head, destination.len(), metadata.len(), payload.len());
    buffer.extend_from_slice(destination);
    buffer.extend_from_slice(metadata);
    buffer.extend_from_slice(payload);
    buffer.freeze()
}

fn encode_reject(id: u128, ask: bool, reason: Reject) -> Bytes {
    assert!(id != 0);
    let kind = match reason {
        Reject::Busy => 0,
        Reject::Closed | Reject::PeerDead | Reject::Encode => 1,
        Reject::NoRoute => 2,
        Reject::TooLarge => 3,
        _ => 1,
    };
    let (id, corr) = if ask { (0, id) } else { (id, 0) };
    encode_parts(Head::control(FLAG_REJECT, kind, id, corr), &[], &[], &[])
}

fn encode_credit(count: u32) -> Bytes {
    let mut buffer = begin_frame(Head::control(FLAG_CREDIT, 0, 0, 0), 0, 0, 4);
    buffer.put_u32_le(count);
    buffer.freeze()
}

fn encode_cancel_ask(corr: u128) -> Bytes {
    assert!(corr != 0);
    encode_parts(Head::control(FLAG_CANCEL_ASK, 0, 0, corr), &[], &[], &[])
}

fn begin_frame(
    head: Head,
    destination_len: usize,
    metadata_len: usize,
    payload_len: usize,
) -> BytesMut {
    let capacity =
        4 + FIXED_HEADER_REST + head.trace_len() + destination_len + metadata_len + payload_len;
    begin_frame_with_capacity(capacity, head, destination_len, metadata_len, payload_len)
}

fn begin_frame_with_capacity(
    capacity: usize,
    head: Head,
    destination_len: usize,
    metadata_len: usize,
    payload_len: usize,
) -> BytesMut {
    assert!(destination_len <= MAX_DEST_LEN);
    assert!(metadata_len <= MAX_METADATA);
    assert!(payload_len <= MAX_PAYLOAD);
    let rest = FIXED_HEADER_REST + head.trace_len() + destination_len + metadata_len + payload_len;
    assert!(rest <= MAX_FRAME_REST);
    let trace_flag = if head.trace.is_some() {
        FLAG_HAS_TRACE
    } else {
        0
    };
    let mut buffer = BytesMut::with_capacity(capacity);
    buffer.put_u32_le(rest as u32);
    buffer.put_u8(head.flags | trace_flag);
    buffer.put_u8(0);
    buffer.put_u16_le(head.kind);
    buffer.put_u128_le(head.id);
    buffer.put_u128_le(head.corr);
    buffer.put_u16_le(head.destination_type);
    buffer.put_u16_le(destination_len as u16);
    buffer.put_u16_le(metadata_len as u16);
    if let Some(trace) = head.trace {
        buffer.extend_from_slice(&trace);
    }
    buffer
}
