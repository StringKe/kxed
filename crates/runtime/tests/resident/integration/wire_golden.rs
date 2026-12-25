//! 框架内部 serde 类型的 postcard 黄金字节测试。类型名不变而布局变化时 `WireShape` 指纹不变，混版本节点会在解码处失败或丢弃尾部字段；因此字节布局一旦改变就必须抬升 `HELLO_VERSION`，使 Hello 握手拒绝混版本对端并触发 `KxedFabricHelloVersionMismatched` 告警。

use bytes::Bytes;
use kxed_core::{
    AppErr, FieldViolation, GuardName, Identity, Reject, StatusCode, TaskIdentity, Uid,
};
use kxed_runtime::resident::{
    ResidentCallFrame, ResidentCallReply, ResidentId, ResidentReleaseFrame, ResidentReleaseOutcome,
    ResidentReleaseReply, WIRE_MAX_PAYLOAD, decode_bounded, encode_bounded,
};
use serde::Serialize;
use std::time::Duration;

/// 每个 Hello 版本固定三段黄金字节（`AppErr`、其余框架类型与 `TaskIdentity`），新版本追加在末尾，末项必须等于当前 `HELLO_VERSION`。
/// 版本 12 抬升 `KIND_RESERVED`；版本 13 新增 `AppErr.violations`；版本 18 为 `TaskIdentity` 新增 `abilities` 字段。
type Pinned = &'static [(&'static str, &'static str)];
const PINNED: &[(u8, Pinned, Pinned, Pinned)] = &[
    (11, APP_ERR_11, OTHERS_11, &[]),
    (12, APP_ERR_11, OTHERS_11, &[]),
    (13, APP_ERR_13, OTHERS_11, &[]),
    (14, APP_ERR_13, OTHERS_11, &[]),
    (15, APP_ERR_13, OTHERS_11, &[]),
    (16, APP_ERR_13, OTHERS_11, &[]),
    (17, APP_ERR_13, OTHERS_11, &[]),
    (18, APP_ERR_13, OTHERS_11, IDENTITY_18),
    (19, APP_ERR_13, OTHERS_11, IDENTITY_18),
];

const IDENTITY_18: Pinned = &[(
    "TaskIdentity with abilities",
    concat!(
        "0475736572",
        "0137",
        "01",
        "0461636d65",
        "05746f6b656e",
        "01",
        "04706c616e",
        "0370726f",
        "0101",
        "0b6f72646572733a72656164"
    ),
)];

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
        .with_violation(FieldViolation::new("name", "length_min", "short").with_param("min", "3"))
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
    samples.push((
        "TaskIdentity with abilities".to_owned(),
        hex(&restricted_identity()),
    ));
    samples
}

fn restricted_identity() -> TaskIdentity {
    Identity::new(GuardName::new("user").expect("valid guard"), "7", "token")
        .and_then(|identity| identity.with_tenant("acme"))
        .and_then(|identity| identity.with_metadata([("plan", "pro")]))
        .and_then(|identity| identity.with_abilities(["orders:read"]))
        .expect("valid identity")
        .for_task()
}

#[test]
fn pinned_identity_bytes_decode_with_their_abilities() {
    let (_, _, _, identity) = *PINNED.last().expect("at least one pinned version");
    let bytes: Vec<u8> = identity[0]
        .1
        .as_bytes()
        .chunks(2)
        .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).unwrap(), 16).unwrap())
        .collect();
    let decoded =
        kxed_core::__private::decode_framework_payload(|| decode_bounded::<TaskIdentity>(&bytes))
            .expect("pinned identity decodes");
    assert_eq!(decoded, restricted_identity());
    assert_eq!(decoded.abilities().map(<[_]>::len), Some(1));
}

#[test]
fn framework_wire_bytes_are_pinned_to_hello_version() {
    let (latest, app_err, others, identity) = *PINNED.last().expect("at least one pinned version");
    assert!(
        PINNED.windows(2).all(|pair| pair[0].0 < pair[1].0),
        "PINNED versions must ascend"
    );
    assert_eq!(
        latest,
        kxed_runtime::fabric::HELLO_VERSION,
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
        .chain(identity)
        .map(|(name, bytes)| ((*name).to_owned(), (*bytes).to_owned()))
        .collect();
    assert_eq!(
        names(&actual),
        names(&expected),
        "every sample needs a pinned encoding"
    );
    for ((name, bytes), (_, pinned)) in actual.iter().zip(&expected) {
        assert_eq!(
            bytes, pinned,
            "{name} wire bytes changed: mixed-version nodes can no longer decode each other; bump kxed_runtime::fabric::HELLO_VERSION, append a PINNED entry and record it in CHANGELOG.md"
        );
    }
}
