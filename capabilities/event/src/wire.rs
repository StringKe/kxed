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

/// 按 postcard varint 规则算出的整帧字节数，超过 `MAX_PAYLOAD` 时为 `None`；
/// emit 靠它在不构造帧的前提下判定 `TooLarge`。
pub(crate) fn event_frame_len(
    identity_len: usize,
    version: u32,
    payload_len: usize,
) -> Option<usize> {
    [
        varint_len(u64::from(EVENT_FRAME_MAGIC)),
        varint_len(identity_len as u64),
        identity_len,
        varint_len(u64::from(version)),
        payload_len,
    ]
    .into_iter()
    .try_fold(0_usize, usize::checked_add)
    .filter(|total| *total <= MAX_PAYLOAD)
}

fn varint_len(value: u64) -> usize {
    (u64::BITS - value.leading_zeros()).div_ceil(7).max(1) as usize
}

/// payload 以 tail 形式附在头后面，不再套一层长度前缀：帧尾即 payload 尾，
/// 解码方直接切片，省掉一次拷贝。
#[doc(hidden)]
pub fn encode_event_frame(identity: &str, version: u32, payload: &Bytes) -> Result<Bytes, Reject> {
    let total = event_frame_len(identity.len(), version, payload.len()).ok_or(Reject::TooLarge)?;
    let head = EventFrameHead {
        magic: EVENT_FRAME_MAGIC,
        identity,
        version,
    };
    let head = postcard::to_allocvec(&head).map_err(|_| Reject::TooLarge)?;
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

#[cfg(test)]
mod tests {
    use super::*;

    /// 信封布局一变，混版本进程就互相解不开 Event 帧；字节变化必须抬升 `HELLO_VERSION`，
    /// 让 Hello 握手拒绝混版本对端。每个版本追加一项，最后一项必须是当前版本。
    const PINNED: &[(u8, &[(&str, &str)])] = &[(
        10,
        &[
            (
                "EventFrame with payload",
                concat!("f4ec95bb0e", "026576", "ac02", "6869"),
            ),
            (
                "EventFrame without payload",
                concat!("f4ec95bb0e", "026576", "01"),
            ),
        ],
    )];

    fn hex(bytes: &[u8]) -> String {
        bytes.iter().map(|byte| format!("{byte:02x}")).collect()
    }

    fn unhex(text: &str) -> Bytes {
        let digits = text.as_bytes().chunks(2);
        Bytes::from(
            digits
                .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).unwrap(), 16).unwrap())
                .collect::<Vec<_>>(),
        )
    }

    #[test]
    fn event_frame_bytes_are_pinned_to_hello_version() {
        let samples = [
            ("EventFrame with payload", 300, Bytes::from_static(b"hi")),
            ("EventFrame without payload", 1, Bytes::new()),
        ];
        let (latest, pinned) = *PINNED.last().expect("at least one pinned version");
        assert!(
            PINNED.windows(2).all(|pair| pair[0].0 < pair[1].0),
            "PINNED versions must ascend"
        );
        assert_eq!(latest, kxed_fabric::HELLO_VERSION, "the newest PINNED entry must be the current HELLO_VERSION; append one when it is bumped");
        let names: Vec<&str> = pinned.iter().map(|(name, _)| *name).collect();
        assert_eq!(
            names,
            samples.iter().map(|(name, ..)| *name).collect::<Vec<_>>(),
            "every sample needs a pinned encoding"
        );
        for ((name, version, payload), (_, bytes)) in samples.iter().zip(pinned) {
            let encoded = encode_event_frame("ev", *version, payload).unwrap();
            assert_eq!(hex(&encoded), *bytes, "{name} wire bytes changed: mixed-version nodes can no longer decode each other; bump kxed_fabric::HELLO_VERSION, append a PINNED entry and add a docs/UPGRADING.md section");
            let frame = unhex(bytes);
            let decoded = decode_event_frame(&frame).unwrap();
            assert_eq!(
                decoded,
                EventFrame {
                    identity: "ev",
                    version: *version,
                    payload: payload.clone()
                },
                "{name}"
            );
        }
    }

    #[test]
    fn arithmetic_frame_length_matches_the_encoded_frame_at_varint_boundaries() {
        for identity_len in [1, 127, 128, 16_383, 16_384, 40_000] {
            let identity = "i".repeat(identity_len);
            for version in [0, 127, 128, 16_384, 1 << 21, 1 << 28, u32::MAX] {
                let fits = MAX_PAYLOAD - event_frame_len(identity_len, version, 0).unwrap();
                for payload_len in [0, fits, fits + 1] {
                    let payload = Bytes::from(vec![0_u8; payload_len]);
                    let encoded = encode_event_frame(&identity, version, &payload).ok();
                    let computed = event_frame_len(identity_len, version, payload_len);
                    assert_eq!(computed, encoded.map(|frame| frame.len()));
                }
            }
        }
    }

    proptest::proptest! {
        #[test]
        fn encoded_frames_decode_to_the_same_identity_version_and_payload(
            identity in "\\PC{1,64}",
            version in proptest::prelude::any::<u32>(),
            payload in proptest::collection::vec(proptest::prelude::any::<u8>(), 0..2048),
        ) {
            let payload = Bytes::from(payload);
            let frame = encode_event_frame(&identity, version, &payload).unwrap();
            let decoded = decode_event_frame(&frame).unwrap();
            proptest::prop_assert_eq!(decoded, EventFrame { identity: &identity, version, payload });
        }

        #[test]
        fn arbitrary_bytes_never_panic_and_a_decoded_payload_is_the_frame_tail(
            with_magic in proptest::prelude::any::<bool>(),
            bytes in proptest::collection::vec(proptest::prelude::any::<u8>(), 0..4096),
        ) {
            let mut frame = if with_magic { postcard::to_allocvec(&EVENT_FRAME_MAGIC).unwrap() } else { Vec::new() };
            frame.extend_from_slice(&bytes);
            let frame = Bytes::from(frame);
            if let Ok(decoded) = decode_event_frame(&frame) {
                proptest::prop_assert!(!decoded.identity.is_empty());
                proptest::prop_assert!(frame.ends_with(&decoded.payload));
            }
        }
    }
}
