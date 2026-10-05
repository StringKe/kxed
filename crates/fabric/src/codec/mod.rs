use crate::types::{EnvelopeParts, Reject, ReplyParts, MAX_METADATA, MAX_PAYLOAD, TRACE_LEN};
use bytes::Bytes;

pub const FLAG_TELL: u8 = 0;
pub const FLAG_ASK: u8 = 1;
pub const FLAG_REPLY: u8 = 2;
pub const FLAG_ACK_BATCH: u8 = 3;
pub const FLAG_REJECT: u8 = 4;
pub const FLAG_CREDIT: u8 = 5;
pub const FLAG_CANCEL_ASK: u8 = 6;
pub const FLAG_DEPARTING: u8 = 7;
pub const FLAG_WANT_ACK: u8 = 1 << 3;
/// 定长 header 之后紧跟 `TRACE_LEN` 字节 trace context，只允许出现在 Tell 与 Ask 上。
pub const FLAG_HAS_TRACE: u8 = 1 << 4;
pub const FLAG_TYPE_MASK: u8 = 0b111;

pub const DEST_NODE: u16 = 0;
pub const DEST_USER: u16 = 1;
pub const DEST_TOPIC: u16 = 2;
pub const FIXED_HEADER_REST: usize = 1 + 1 + 2 + 16 + 16 + 2 + 2 + 2;
pub const MAX_DEST_LEN: usize = u16::MAX as usize;
pub const MAX_FRAME_REST: usize = FIXED_HEADER_REST + TRACE_LEN + MAX_DEST_LEN + MAX_PAYLOAD;
pub(crate) const MAX_REPLY_FRAME: usize = 4 + FIXED_HEADER_REST + MAX_METADATA + MAX_PAYLOAD;

#[derive(Debug, Clone)]
pub struct AckBatch {
    ids: Bytes,
}

impl AckBatch {
    pub fn len(&self) -> usize {
        self.ids.len() / 16
    }

    pub fn iter(&self) -> impl Iterator<Item = u128> + '_ {
        self.ids
            .as_chunks::<16>()
            .0
            .iter()
            .map(|bytes| u128::from_le_bytes(*bytes))
    }
}
pub(crate) const WIRE_SEGMENTS: usize = 4;

#[derive(Debug, Clone)]
pub(crate) struct WireFrame {
    segments: [Bytes; WIRE_SEGMENTS],
    len: usize,
}

impl WireFrame {
    pub(crate) fn contiguous(frame: Bytes) -> Self {
        let len = frame.len();
        Self {
            segments: [frame, Bytes::new(), Bytes::new(), Bytes::new()],
            len,
        }
    }

    fn segmented(header: Bytes, destination: Bytes, metadata: Bytes, payload: Bytes) -> Self {
        let len = header.len() + destination.len() + metadata.len() + payload.len();
        Self {
            segments: [header, destination, metadata, payload],
            len,
        }
    }

    pub(crate) fn len(&self) -> usize {
        self.len
    }

    pub(crate) fn is_ask(&self) -> bool {
        self.segments[0]
            .get(4)
            .is_some_and(|flags| *flags & FLAG_TYPE_MASK == FLAG_ASK)
    }

    pub(crate) fn segment(&self, index: usize) -> &Bytes {
        &self.segments[index]
    }
}

#[derive(Debug, Clone)]
pub enum Frame {
    Tell(EnvelopeParts),
    Ask(EnvelopeParts),
    Reply {
        corr: u128,
        ok: bool,
        parts: ReplyParts,
    },
    ReplyTooLarge {
        corr: u128,
    },
    AckBatch(AckBatch),
    Reject {
        id: u128,
        ask: bool,
        reason: Reject,
    },
    Credit(u32),
    CancelAsk {
        corr: u128,
    },
    /// 优雅退出信号，在关闭 session 之前发一次：链路上只有 EOF 时，对端分不出
    /// TCP 断线与对端主动离开，只能把只对活对端有意义的清理帧重试到期限用完。
    Departing,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CodecErr {
    Truncated,
    TooLarge,
    BadDest,
    BadFlags,
    BadControl,
    BadMetadata,
}

mod decode;
mod encode;
mod validation;

pub use decode::decode_rest;
pub use encode::encode;
pub(crate) use encode::{encode_ack_batch, encode_wire};
pub(crate) use validation::{encoded_envelope_len, encoded_envelope_parts_len};
pub use validation::{validate_envelope, validate_envelope_parts};

#[cfg(test)]
use validation::dest_len;

#[cfg(test)]
mod tests;

#[cfg(test)]
mod segmented_tests;

#[cfg(test)]
mod property_tests;
