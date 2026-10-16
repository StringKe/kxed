//! 框架内部 serde 类型的 postcard 字节。类型名不变而布局变化时 dispatch 与 Resident 的 WireShape 指纹不变，
//! 混版本节点只会在解码处失败（502 `dispatch_reply_undecodable`）或静默丢掉尾部字段；字节一变就必须
//! 抬升 `HELLO_VERSION`，让 Hello 握手拒绝混版本对端并触发 `KxedFabricHelloVersionMismatched` 告警。

use bytes::Bytes;
use kxed_core::{AppErr, FieldViolation, Reject, StatusCode, Uid};
use kxed_resident::{
    encode_bounded, ResidentCallFrame, ResidentCallReply, ResidentId, ResidentReleaseFrame,
    ResidentReleaseOutcome, ResidentReleaseReply, WIRE_MAX_PAYLOAD,
};
use serde::Serialize;
use std::time::Duration;

/// 每个 Hello 版本记录当时的字节（AppErr 与其余类型两段），新版本追加在末尾；最后一项必须是当前的 `HELLO_VERSION`。
/// 12 只提升了 KIND_RESERVED；13 在 AppErr 的 fields 之后加了 violations，其余类型的字节未变。
type Pinned = &'static [(&'static str, &'static str)];
const PINNED: &[(u8, Pinned, Pinned)] = &[
    (11, APP_ERR_11, OTHERS_11),
    (12, APP_ERR_11, OTHERS_11),
    (13, APP_ERR_13, OTHERS_11),
    (14, APP_ERR_13, OTHERS_11),
    (15, APP_ERR_13, OTHERS_11),
];

const APP_ERR_11: Pinned = &[
    (
        "AppErr with every element",
        concat!(
            "f703",
            "0462757379",
            "010462757379",
            "0102",
            "01056f72646572036f2d31",
            "01046e616d650574616b656e",
            "010000"
        ),
    ),
    (
        "AppErr settled",
        concat!("9903", "076d697373696e67", "00", "00", "00", "00", "010200"),
    ),
];

const APP_ERR_13: Pinned = &[
    (
        "AppErr with every element",
        concat!(
            "f703",
            "0462757379",
            "010462757379",
            "0102",
            "01056f72646572036f2d31",
            "02046e616d650574616b656e046e616d650573686f7274",
            "01046e616d650a6c656e6774685f6d696e01036d696e01330573686f7274",
            "010000"
        ),
    ),
    (
        "AppErr settled",
        concat!(
            "9903",
            "076d697373696e67",
            "00",
            "00",
            "00",
            "00",
            "00",
            "010200"
        ),
    ),
];

const OTHERS_11: Pinned = &[
    ("Uid", "027531"),
    (
        "ResidentCallFrame",
        concat!("ac02", "06726f6f6d2d31", "026869", "808004", "01", "dc0b"),
    ),
    ("ResidentCallReply::Ok", "00026f6b"),
    ("ResidentCallReply::Business", "010165"),
    ("ResidentCallReply::ActivateFailed", "0200"),
    ("ResidentCallReply::NotOwner", "03"),
    ("ResidentCallReply::NotRegistered", "04"),
    ("ResidentCallReply::Busy", "05"),
    ("ResidentCallReply::Superseded", "06"),
    ("ResidentCallReply::TooLarge", "07"),
    ("ResidentCallReply::Codec", "08"),
    ("ResidentCallReply::Panic", "09"),
    ("ResidentCallReply::Timeout", "0a"),
    ("ResidentCallReply::ReplyUndeliverable", "0b"),
    ("ResidentReleaseFrame", concat!("ac02", "06726f6f6d2d31")),
    ("ResidentReleaseReply::Released", "008101"),
    ("ResidentReleaseReply::Retained", "0100"),
    ("ResidentReleaseReply::Absent", "0200"),
    ("ResidentReleaseReply::Busy", "0300"),
];

fn hex(value: &impl Serialize) -> String {
    let bytes = encode_bounded(value, WIRE_MAX_PAYLOAD).expect("sample fits the payload limit");
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn samples() -> Vec<(String, String)> {
    let id = || ResidentId::new("room-1").expect("valid id");
    let full = AppErr::new(StatusCode::SERVICE_UNAVAILABLE, "busy")
        .with_code("busy")
        .with_retry_after(Duration::from_secs(2))
        .with_detail("order", "o-1")
        .with_field_error("name", "taken")
        .with_violation(FieldViolation::new(
            "name",
            "length_min",
            vec![("min", "3".to_owned())],
            "short",
        ))
        .with_failure(&Reject::Busy);
    let settled = AppErr::new(StatusCode::CONFLICT, "missing").with_failure(&Reject::NoRoute);
    let call = ResidentCallFrame {
        kind: 300,
        id: id(),
        call: Bytes::from_static(b"hi"),
        reply_limit: 65_536,
        hops: 1,
        budget_ms: 1_500,
    };
    let replies = [
        ("Ok", ResidentCallReply::Ok(Bytes::from_static(b"ok"))),
        (
            "Business",
            ResidentCallReply::Business(Bytes::from_static(b"e")),
        ),
        (
            "ActivateFailed",
            ResidentCallReply::ActivateFailed(Bytes::new()),
        ),
        ("NotOwner", ResidentCallReply::NotOwner),
        ("NotRegistered", ResidentCallReply::NotRegistered),
        ("Busy", ResidentCallReply::Busy),
        ("Superseded", ResidentCallReply::Superseded),
        ("TooLarge", ResidentCallReply::TooLarge),
        ("Codec", ResidentCallReply::Codec),
        ("Panic", ResidentCallReply::Panic),
        ("Timeout", ResidentCallReply::Timeout),
        ("ReplyUndeliverable", ResidentCallReply::ReplyUndeliverable),
    ];
    let outcomes = [
        ("Released", ResidentReleaseOutcome::Released, 129),
        ("Retained", ResidentReleaseOutcome::Retained, 0),
        ("Absent", ResidentReleaseOutcome::Absent, 0),
        ("Busy", ResidentReleaseOutcome::Busy, 0),
    ];
    let mut samples = vec![
        ("AppErr with every element".to_owned(), hex(&full)),
        ("AppErr settled".to_owned(), hex(&settled)),
        ("Uid".to_owned(), hex(&Uid(Bytes::from_static(b"u1")))),
        ("ResidentCallFrame".to_owned(), hex(&call)),
    ];
    samples.extend(
        replies
            .iter()
            .map(|(name, reply)| (format!("ResidentCallReply::{name}"), hex(reply))),
    );
    samples.push((
        "ResidentReleaseFrame".to_owned(),
        hex(&ResidentReleaseFrame {
            kind: 300,
            id: id(),
        }),
    ));
    samples.extend(outcomes.iter().map(|(name, outcome, fence)| {
        (
            format!("ResidentReleaseReply::{name}"),
            hex(&ResidentReleaseReply::new(*outcome, *fence)),
        )
    }));
    samples
}

#[test]
fn framework_wire_bytes_are_pinned_to_hello_version() {
    let (latest, app_err, others) = *PINNED.last().expect("at least one pinned version");
    assert!(
        PINNED.windows(2).all(|pair| pair[0].0 < pair[1].0),
        "PINNED versions must ascend"
    );
    assert_eq!(
        latest,
        kxed_fabric::HELLO_VERSION,
        "the newest PINNED entry must be the current HELLO_VERSION; append one when it is bumped"
    );
    let actual = samples();
    let names = |entries: &[(String, String)]| {
        entries
            .iter()
            .map(|(name, _)| name.clone())
            .collect::<Vec<_>>()
    };
    let expected: Vec<(String, String)> = app_err
        .iter()
        .chain(others)
        .map(|(name, bytes)| ((*name).to_owned(), (*bytes).to_owned()))
        .collect();
    assert_eq!(
        names(&actual),
        names(&expected),
        "every sample needs a pinned encoding"
    );
    for ((name, bytes), (_, pinned)) in actual.iter().zip(&expected) {
        assert_eq!(bytes, pinned, "{name} wire bytes changed: mixed-version nodes can no longer decode each other; bump kxed_fabric::HELLO_VERSION, append a PINNED entry and add a docs/UPGRADING.md section");
    }
}
