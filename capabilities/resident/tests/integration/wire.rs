//! wire 帧 round-trip 合同（设计 §6.3、§6.4）：编码后解码等于原值，超限
//! 编解码被拒，畸形字节被拒且不 panic。

use bytes::Bytes;
use kxed_resident::{
    decode_bounded, encode_bounded, ResidentCallFrame, ResidentCallReply, ResidentId,
    ResidentReleaseFrame, ResidentReleaseOutcome, ResidentReleaseReply, WireError,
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
fn call_reply_variants_round_trip() {
    let variants = [
        ResidentCallReply::Ok(Bytes::from_static(b"ok")),
        ResidentCallReply::Business(Bytes::from_static(b"biz")),
        ResidentCallReply::ActivateFailed(Bytes::from_static(b"act")),
        ResidentCallReply::NotOwner,
        ResidentCallReply::NotRegistered,
        ResidentCallReply::Busy,
        ResidentCallReply::Superseded,
        ResidentCallReply::TooLarge,
        ResidentCallReply::Codec,
        ResidentCallReply::Panic,
        ResidentCallReply::Timeout,
        ResidentCallReply::ReplyUndeliverable,
    ];
    for variant in variants {
        let encoded = encode_bounded(&variant, WIRE_MAX_PAYLOAD).expect("fits");
        let decoded: ResidentCallReply = decode_bounded(&encoded).expect("decodes");
        assert_eq!(decoded, variant);
    }
}

#[test]
fn release_frame_and_reply_round_trip() {
    let frame = ResidentReleaseFrame {
        kind: 40_401,
        id: ResidentId::new("room-2").expect("valid id"),
    };
    let encoded = encode_bounded(&frame, WIRE_MAX_PAYLOAD).expect("fits");
    let decoded: ResidentReleaseFrame = decode_bounded(&encoded).expect("decodes");
    assert_eq!(decoded, frame);

    // 四种结局都必须原样带回 fence 高水位：接管方靠它保证 new_fence > old_fence。
    for outcome in [
        ResidentReleaseOutcome::Released,
        ResidentReleaseOutcome::Retained,
        ResidentReleaseOutcome::Absent,
        ResidentReleaseOutcome::Busy,
    ] {
        let reply = ResidentReleaseReply::new(outcome, 0x0000_0abc_dead_beef);
        let encoded = encode_bounded(&reply, WIRE_MAX_PAYLOAD).expect("fits");
        let decoded: ResidentReleaseReply = decode_bounded(&encoded).expect("decodes");
        assert_eq!(decoded, reply);
        assert_eq!(decoded.fence, 0x0000_0abc_dead_beef);
    }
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
