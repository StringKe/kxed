//! wire 帧 round-trip 合同（docs/RESIDENT.md 第 4 节）：编码后解码等于原值，超限
//! 编解码被拒，畸形字节被拒且不 panic。

use bytes::Bytes;
use kxed_resident::{
    decode_bounded, encode_bounded, ResidentCallFrame, ResidentCallReply, ResidentId, WireError,
    WIRE_MAX_PAYLOAD,
};

fn frame(call: Bytes) -> ResidentCallFrame {
    ResidentCallFrame {
        kind: 40_400,
        version: 1,
        id: ResidentId::new("room-1").expect("valid id"),
        call,
        reply_limit: 4_096,
        hops: 0,
        budget_ms: 1_500,
    }
}

#[test]
fn call_frame_round_trips() {
    let original = frame(Bytes::from_static(b"hello"));
    let encoded = encode_bounded(&original, WIRE_MAX_PAYLOAD).expect("fits");
    let decoded: ResidentCallFrame = decode_bounded(&encoded).expect("decodes");
    assert_eq!(decoded, original);
}

#[test]
fn encode_rejects_a_payload_that_does_not_fit_the_limit() {
    let original = frame(Bytes::from(vec![7u8; 4_096]));
    let result = encode_bounded(&original, 16);
    assert_eq!(result.err(), Some(WireError::TooLarge));
}

#[test]
fn decode_rejects_bytes_over_max_payload_without_allocating_a_decoder() {
    let oversized = vec![0u8; WIRE_MAX_PAYLOAD + 1];
    let result: Result<ResidentCallFrame, WireError> = decode_bounded(&oversized);
    assert_eq!(result.err(), Some(WireError::TooLarge));
}

#[test]
fn decode_rejects_malformed_bytes_without_panicking() {
    // 一段不构成任何合法 postcard 编码的随机字节；这条测试的合同就是「不 panic」。
    let garbage = [0xffu8, 0x00, 0x12, 0x34, 0xab, 0xcd, 0xef];
    let result: Result<ResidentCallFrame, WireError> = decode_bounded(&garbage);
    assert_eq!(result.err(), Some(WireError::Codec));

    let empty: [u8; 0] = [];
    let result: Result<ResidentCallReply, WireError> = decode_bounded(&empty);
    assert_eq!(result.err(), Some(WireError::Codec));
}

/// 一帧必须恰好被一个值消费完；多出的字节说明两端形状不一致，不能静默丢弃。
#[test]
fn decode_rejects_trailing_bytes_after_a_valid_frame() {
    let call = encode_bounded(&frame(Bytes::from_static(b"hi")), WIRE_MAX_PAYLOAD).unwrap();
    let mut padded = call.to_vec();
    padded.push(0);
    let result: Result<ResidentCallFrame, WireError> = decode_bounded(&padded);
    assert_eq!(result.err(), Some(WireError::Codec));

    let reply = encode_bounded(&ResidentCallReply::Busy, WIRE_MAX_PAYLOAD).unwrap();
    let mut padded = reply.to_vec();
    padded.push(0);
    let result: Result<ResidentCallReply, WireError> = decode_bounded(&padded);
    assert_eq!(result.err(), Some(WireError::Codec));
}
