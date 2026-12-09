//! durable 投递记录与失败结果的 CBOR 黄金字节。
//! 滚动发布期间不同构建的节点共享投递记录与死信，字段名、变体名或保留名字一变，另一构建写下的记录就无法解码或路由。CBOR map 按声明顺序写 text key。

use kxed_runtime::event::durable::testing_support::{
    DurableDeliveryError, DurableEventDelivery, AFTER_COMMIT, DURABLE_EVENT_NAME,
};
use kxed_core::CallFailure;
use kxed_runtime::event::Bytes;

const CHANGED: &str = "durable delivery bytes changed: records and dead letters written by the other release can no longer be read; keep the old layout or record in CHANGELOG.md that the durable backlog must drain before the rollout";

/// 每段是一个 CBOR 项：map 头、或 text key 连同它的值；变体是单键 map，键为变体名，值为字段 map。
macro_rules! handler_audit {
    () => {
        "6768616e646c6572656175646974"
    };
}
macro_rules! event_order_placed {
    () => {
        "656576656e746c6f726465722e706c61636564"
    };
}
macro_rules! message_boom {
    () => {
        "676d65737361676564626f6f6d"
    };
}

/// `{event: "order.placed", handler: "audit", payload: h'010203'}`。
const RECORD: &str = concat!(
    "a3",
    event_order_placed!(),
    handler_audit!(),
    "677061796c6f616443010203"
);
const HANDLER_MISSING: &str = concat!(
    "a16e48616e646c65724d697373696e67a2",
    handler_audit!(),
    event_order_placed!()
);
const EVENT_MISMATCH: &str = concat!(
    "a16d4576656e744d69736d61746368a3",
    handler_audit!(),
    "6964656c6976657265646c6f726465722e706c61636564",
    "6865787065637465646a6f726465722e70616964"
);
const REJECTED: &str = concat!(
    "a16852656a6563746564a2",
    handler_audit!(),
    event_order_placed!()
);
const FAILED: &str = concat!(
    "a1664661696c6564a3",
    handler_audit!(),
    event_order_placed!(),
    message_boom!()
);
const SETTLED: &str = concat!(
    "a167536574746c6564a3",
    handler_audit!(),
    event_order_placed!(),
    message_boom!()
);
const NOT_ACCEPTED: &str = concat!(
    "a16b4e6f744163636570746564a2",
    event_order_placed!(),
    "66726561736f6e6462757379"
);

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn unhex(text: &str) -> Vec<u8> {
    let pair = |chunk: &[u8]| u8::from_str_radix(std::str::from_utf8(chunk).unwrap(), 16).unwrap();
    text.as_bytes().chunks(2).map(pair).collect()
}

fn encode<T: serde::Serialize>(value: &T) -> String {
    let bytes = crate::serialization::payload_encode(value, usize::MAX)
        .ok()
        .expect("the value encodes");
    hex(&bytes)
}

fn decode<T: serde::de::DeserializeOwned>(pinned: &str) -> T {
    ciborium::de::from_reader(unhex(pinned).as_slice()).expect("the pinned bytes decode")
}

#[test]
fn a_delivery_record_keeps_its_bytes() {
    let record = DurableEventDelivery {
        event: "order.placed".to_owned(),
        handler: "audit".to_owned(),
        payload: Bytes::from_static(&[1, 2, 3]),
    };
    assert_eq!(encode(&record), RECORD, "{CHANGED}");
    let decoded: DurableEventDelivery = decode(RECORD);
    assert_eq!(decoded.event, "order.placed");
    assert_eq!(decoded.handler, "audit");
    assert_eq!(&decoded.payload[..], &[1, 2, 3]);
}

#[test]
fn every_failure_variant_keeps_its_bytes_and_code() {
    let handler = || "audit".to_owned();
    let event = || "order.placed".to_owned();
    let message = || "boom".to_owned();
    let cases = [
        (
            DurableDeliveryError::HandlerMissing {
                handler: handler(),
                event: event(),
            },
            HANDLER_MISSING,
            "event_durable_handler_not_registered",
        ),
        (
            DurableDeliveryError::EventMismatch {
                handler: handler(),
                delivered: event(),
                expected: "order.paid".to_owned(),
            },
            EVENT_MISMATCH,
            "event_durable_event_mismatch",
        ),
        (
            DurableDeliveryError::Rejected {
                handler: handler(),
                event: event(),
            },
            REJECTED,
            "event_durable_rejected",
        ),
        (
            DurableDeliveryError::Failed {
                handler: handler(),
                event: event(),
                message: message(),
            },
            FAILED,
            "event_durable_failed",
        ),
        (
            DurableDeliveryError::Settled {
                handler: handler(),
                event: event(),
                message: message(),
            },
            SETTLED,
            "event_durable_settled",
        ),
        (
            DurableDeliveryError::NotAccepted {
                event: event(),
                reason: "busy".to_owned(),
            },
            NOT_ACCEPTED,
            "event_committed_not_executed",
        ),
    ];
    for (error, pinned, code) in cases {
        assert_eq!(encode(&error), pinned, "{CHANGED}");
        assert_eq!(decode::<DurableDeliveryError>(pinned), error);
        assert_eq!(error.code(), code);
    }
}

/// 记录按这两个名字找回投递 Task 与提交后派发的分支，改名等于让另一版本的记录全部失配。
#[test]
fn the_reserved_names_are_stable() {
    assert_eq!(DURABLE_EVENT_NAME, "kxed.event.durable");
    assert_eq!(AFTER_COMMIT, "after commit");
}
