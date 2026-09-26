use crate::{Bytes, Reject};
use kxed_fabric::MAX_PAYLOAD;
use serde::{Deserialize, Serialize};

/// 跨进程 Event 帧的判别式。5 字节 varint 常量前缀让接收侧把没有信封的裸
/// payload 一眼判成坏帧而不是错解；反方向只能靠这段前缀在旧 schema 上大概率
/// 解不出来，早于本格式的 binary 里没有判别逻辑可言。
const EVENT_FRAME_MAGIC: u32 = 0xE765_7674;

/// 信封头的最大字节数（不含 identity 本体）：magic 的 u32 varint 5 字节、
/// identity 长度前缀在 `identity.len() <= u16::MAX` 时至多 3 字节、
/// version 的 u32 varint 5 字节。
#[doc(hidden)]
pub const EVENT_FRAME_OVERHEAD: usize = 13;

#[doc(hidden)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum EventWireError {
    #[error("event frame exceeds the payload limit")]
    TooLarge,
    #[error("event frame could not be decoded")]
    Codec,
}

/// 解码后的跨进程 Event 帧；`payload` 是原帧的零拷贝切片，`identity` 借用原帧字节。
#[doc(hidden)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EventFrame<'a> {
    pub identity: &'a str,
    pub version: u32,
    pub payload: Bytes,
}

#[derive(Serialize, Deserialize)]
struct EventFrameHead<'a> {
    magic: u32,
    identity: &'a str,
    version: u32,
}

/// 单个 event payload 在套上信封后仍能装进 `MAX_PAYLOAD` 的上限。
#[doc(hidden)]
pub fn event_payload_limit(identity_len: usize) -> usize {
    MAX_PAYLOAD.saturating_sub(EVENT_FRAME_OVERHEAD.saturating_add(identity_len))
}

/// payload 以 tail 形式附在头后面，不再套一层长度前缀：帧尾即 payload 尾，
/// 解码方直接切片，省掉一次拷贝。
#[doc(hidden)]
pub fn encode_event_frame(identity: &str, version: u32, payload: &Bytes) -> Result<Bytes, Reject> {
    let head = EventFrameHead {
        magic: EVENT_FRAME_MAGIC,
        identity,
        version,
    };
    let head = postcard::to_allocvec(&head).map_err(|_| Reject::TooLarge)?;
    let total = head
        .len()
        .checked_add(payload.len())
        .filter(|total| *total <= MAX_PAYLOAD)
        .ok_or(Reject::TooLarge)?;
    let mut frame = Vec::with_capacity(total);
    frame.extend_from_slice(&head);
    frame.extend_from_slice(payload);
    Ok(Bytes::from(frame))
}

#[doc(hidden)]
pub fn decode_event_frame(frame: &Bytes) -> Result<EventFrame<'_>, EventWireError> {
    if frame.len() > MAX_PAYLOAD {
        return Err(EventWireError::TooLarge);
    }
    let (head, rest) = postcard::take_from_bytes::<EventFrameHead<'_>>(frame)
        .map_err(|_| EventWireError::Codec)?;
    if head.magic != EVENT_FRAME_MAGIC || head.identity.is_empty() {
        return Err(EventWireError::Codec);
    }
    let offset = frame.len() - rest.len();
    Ok(EventFrame {
        identity: head.identity,
        version: head.version,
        payload: frame.slice(offset..),
    })
}
