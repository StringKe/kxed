//! `#[dispatch]` 跨进程帧的字节：8 字节小端键、identity 与 version 信封、操作者，以及 `DispatchReply` 应答。
//! 信封不匹配时接收侧 fail-closed，应答却没有信封，布局一变混版本进程会把字节错解成业务结果；
//! 字节变化必须抬升 `HELLO_VERSION`，让 Hello 握手拒绝混版本对端。

use bytes::Bytes;
use kxed::__private::{
    dispatch_reply_bytes, dispatch_request_bytes, DispatchReply, DispatchRequest,
};
use kxed_core::audit::{within_actor, Actor};
use kxed_core::{AppErr, Reject, StatusCode};
use serde::Serialize;

const IDENTITY: &str = "svc::echo";

const REQUEST: (&str, &str) = (
    "DispatchRequest",
    concat!(
        "0807060504030201",
        "09",
        "7376633a3a6563686f",
        "03",
        "0129",
        "01",
        "0475736572",
        "01",
        "0137"
    ),
);

/// 每个 Hello 版本记录当时的字节，新版本追加在末尾；最后一项必须是当前的 `HELLO_VERSION`。
/// 信封仍是 postcard，应答从 11 起是 CBOR。
const PINNED: &[(u8, &[(&str, &str)])] = &[
    (
        10,
        &[
            REQUEST,
            ("DispatchReply::Ok", "002a"),
            (
                "DispatchReply::BusinessErr",
                concat!("01", "9903", "076d697373696e67", "00000000", "010200"),
            ),
        ],
    ),
    (11, CBOR_REPLIES),
    // 12 只把 KIND_RESERVED 提到 32，dispatch 帧本身的字节不变。
    (12, CBOR_REPLIES),
    // 13 的 AppErr 在 fields 之后多一个 violations 数组。
    (13, VIOLATIONS_REPLIES),
    // 14 只加了 Presence 的 Disconnect 帧，dispatch 帧的字节不变。
    (14, VIOLATIONS_REPLIES),
    // 15 只加了 Presence 成员跟踪的 SyncFrame::Topic，dispatch 帧的字节不变。
    (15, VIOLATIONS_REPLIES),
    (16, VIOLATIONS_REPLIES),
    // 17 只改了 Task 远端执行帧并启用进度回送 kind，dispatch 帧的字节不变。
    (17, VIOLATIONS_REPLIES),
];

const VIOLATIONS_REPLIES: &[(&str, &str)] = &[
    REQUEST,
    ("DispatchReply::Ok", concat!("a1", "624f6b", "182a")),
    (
        "DispatchReply::BusinessErr",
        concat!(
            "a1",
            "6b427573696e657373457272",
            "88",
            "190199",
            "676d697373696e67",
            "f6f6808080",
            "82",
            "67736574746c6564",
            "f4"
        ),
    ),
];

const CBOR_REPLIES: &[(&str, &str)] = &[
    REQUEST,
    ("DispatchReply::Ok", concat!("a1", "624f6b", "182a")),
    (
        "DispatchReply::BusinessErr",
        concat!(
            "a1",
            "6b427573696e657373457272",
            "87",
            "190199",
            "676d697373696e67",
            "f6f68080",
            "82",
            "67736574746c6564",
            "f4"
        ),
    ),
];

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn unhex(text: &str) -> Vec<u8> {
    let pair = |chunk: &[u8]| u8::from_str_radix(std::str::from_utf8(chunk).unwrap(), 16).unwrap();
    text.as_bytes().chunks(2).map(pair).collect()
}

fn business_error() -> AppErr {
    AppErr::new(StatusCode::CONFLICT, "missing").with_failure(&Reject::NoRoute)
}

fn reply_hex<E: Serialize>(reply: &DispatchReply<u32, E>) -> String {
    let bytes =
        dispatch_reply_bytes(IDENTITY, reply).unwrap_or_else(|_| panic!("reply sample encodes"));
    hex(&bytes)
}

async fn samples() -> Vec<(&'static str, String)> {
    let actor = Actor::new("user", "7").unwrap();
    let payload = Bytes::from_static(&[0x29]);
    let request = within_actor(actor, async move {
        dispatch_request_bytes(0x0102_0304_0506_0708, IDENTITY, 3, payload)
    })
    .await
    .unwrap_or_else(|_| panic!("request sample encodes"));
    vec![
        ("DispatchRequest", hex(&request)),
        (
            "DispatchReply::Ok",
            reply_hex::<AppErr>(&DispatchReply::Ok(42)),
        ),
        (
            "DispatchReply::BusinessErr",
            reply_hex(&DispatchReply::BusinessErr(business_error())),
        ),
    ]
}

#[tokio::test]
async fn dispatch_wire_bytes_are_pinned_to_hello_version() {
    let (latest, pinned) = *PINNED.last().expect("at least one pinned version");
    assert!(
        PINNED.windows(2).all(|pair| pair[0].0 < pair[1].0),
        "PINNED versions must ascend"
    );
    assert_eq!(
        latest,
        kxed_fabric::HELLO_VERSION,
        "the newest PINNED entry must be the current HELLO_VERSION; append one when it is bumped"
    );
    let actual = samples().await;
    let actual_names: Vec<&str> = actual.iter().map(|(name, _)| *name).collect();
    let pinned_names: Vec<&str> = pinned.iter().map(|(name, _)| *name).collect();
    assert_eq!(
        actual_names, pinned_names,
        "every sample needs a pinned encoding"
    );
    for ((name, bytes), (_, pinned)) in actual.iter().zip(pinned) {
        assert_eq!(bytes.as_str(), *pinned, "{name} wire bytes changed: mixed-version nodes can no longer decode each other; bump kxed_fabric::HELLO_VERSION, append a PINNED entry and add a docs/UPGRADING.md section");
    }
}

#[test]
fn pinned_dispatch_bytes_decode_to_the_sampled_values() {
    let (_, pinned) = *PINNED.last().expect("at least one pinned version");
    let bytes = |name: &str| {
        unhex(
            pinned
                .iter()
                .find(|(pinned, _)| *pinned == name)
                .expect("pinned sample")
                .1,
        )
    };

    let frame = bytes("DispatchRequest");
    assert_eq!(&frame[..8], &0x0102_0304_0506_0708_u64.to_le_bytes());
    let request = kxed::__private::postcard_from::<DispatchRequest>(&frame[8..])
        .expect("pinned request decodes");
    assert_eq!((request.identity.as_str(), request.version), (IDENTITY, 3));
    assert_eq!(request.payload.as_ref(), &[0x29_u8][..]);
    let actor = request
        .actor
        .expect("the caller's actor travels with the call");
    assert_eq!((actor.actor_type(), actor.id()), ("user", Some("7")));

    let ok =
        kxed::__private::decode_payload::<DispatchReply<u32, AppErr>>(&bytes("DispatchReply::Ok"));
    assert!(matches!(ok, Some(DispatchReply::Ok(42))));
    let business = bytes("DispatchReply::BusinessErr");
    match kxed::__private::decode_payload::<DispatchReply<u32, AppErr>>(&business) {
        Some(DispatchReply::BusinessErr(error)) => assert_eq!(
            reply_hex::<AppErr>(&DispatchReply::BusinessErr(error)),
            hex(&business)
        ),
        _ => panic!("pinned business error no longer decodes"),
    }
}
