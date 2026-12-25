//! Cron 跨进程帧（`KIND_TASK_CRON_ADMIT`、`KIND_TASK_CRON_CANCEL`、`KIND_TASK_CRON_SEEN_HANDOFF`）的 postcard 字节。
//! `task` 模块不依赖 Fabric，这里不能直接读 `HELLO_VERSION`；字节变化说明混版本节点会互相解错，必须抬升 `crate::fabric::HELLO_VERSION` 并更新这里的字节。

use super::protocol::{CronCancelReply, CronCancelRequest};
use super::{CronOccurrenceId, CronScheduleId};
use crate::task::codec::{decode_bounded, encode_bounded};
use crate::task::runtime::{
    CronAdmitReply, CronAdmitRequest, CronLabel, SeenHandoffReply, SeenHandoffRequest,
};
use crate::task::{IdempotencyKey, MAX_REMOTE_ENCODED_BYTES, RetryPolicy, TaskAffinity};
use bytes::Bytes;
use serde::Serialize;
use serde::de::DeserializeOwned;
use std::time::Duration;

const PINNED: &[(&str, &str)] = &[
    (
        "CronCancelRequest",
        concat!("09090909", "09090909", "09090909", "09090909", "ac02"),
    ),
    ("CronCancelReply::Cancelled", "00"),
    ("CronCancelReply::NotFound", "01"),
    ("CronCancelReply::StaleIncarnation", "02"),
    (
        "CronAdmitRequest",
        concat!(
            "ac02",
            "0174",
            "02",
            "0165",
            "0170",
            "010500",
            "0100000000",
            "01016b",
            "8020",
            "0104726f6f6d027231",
            "07",
            "01",
            "01016e07"
        ),
    ),
    ("CronAdmitReply::Accepted", "00"),
    ("CronAdmitReply::AlreadyPresent", "01"),
    ("CronAdmitReply::Rejected", "02"),
    ("CronAdmitReply::Present", "0307"),
    ("CronAdmitReply::Cancelled", "0407"),
    ("CronAdmitReply::Unknown", "05"),
    (
        "SeenHandoffRequest",
        concat!(
            "09090909",
            "09090909",
            "09090909",
            "09090909",
            "03",
            "80a0abfef962",
            "01",
            "09090909",
            "09090909",
            "09090909",
            "09090909",
            "80a0abfef962",
            "00",
            "07"
        ),
    ),
    ("SeenHandoffReply::Applied", "00"),
    ("SeenHandoffReply::Stale", "01"),
    ("SeenHandoffReply::Unknown", "02"),
];

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn encoded(value: &impl Serialize) -> String {
    hex(&encode_bounded(value, MAX_REMOTE_ENCODED_BYTES).expect("sample encodes"))
}

fn unhex(text: &str) -> Vec<u8> {
    let pair = |chunk: &[u8]| u8::from_str_radix(std::str::from_utf8(chunk).unwrap(), 16).unwrap();
    text.as_bytes().chunks(2).map(pair).collect()
}

fn samples() -> Vec<(String, String)> {
    let schedule_id = CronScheduleId::from_bytes([9; 16]);
    let cancel = CronCancelRequest {
        schedule_id,
        incarnation: 300,
    };
    let admit = CronAdmitRequest {
        kind: 300,
        task: "t".to_owned(),
        version: 2,
        expression: "e".to_owned(),
        payload: Bytes::from_static(b"p"),
        timeout: Some(Duration::from_secs(5)),
        retry: RetryPolicy::none(),
        idempotency_key: Some(IdempotencyKey::new("k").unwrap()),
        max_encoded_result_bytes: 4096,
        affinity: Some(TaskAffinity::new("room", &b"r1"[..]).unwrap()),
        incarnation: 7,
        probe: true,
        label: Some(CronLabel {
            name: "n".to_owned(),
            declared_unix_ms: 7,
        }),
    };
    let handoff = SeenHandoffRequest {
        schedule_id,
        revision: 3,
        cursor_unix_ms: 1_700_000_000_000,
        seen: vec![CronOccurrenceId::new(schedule_id, 1_700_000_000_000)],
        incarnation: 7,
    };
    let cancel_bytes = cancel
        .encode()
        .expect("the production encoder accepts the sample");
    let mut samples = vec![("CronCancelRequest".to_owned(), hex(&cancel_bytes))];
    let cancels = [
        ("Cancelled", CronCancelReply::Cancelled),
        ("NotFound", CronCancelReply::NotFound),
        ("StaleIncarnation", CronCancelReply::StaleIncarnation),
    ];
    samples.extend(
        cancels
            .iter()
            .map(|(name, reply)| (format!("CronCancelReply::{name}"), encoded(reply))),
    );
    samples.push(("CronAdmitRequest".to_owned(), encoded(&admit)));
    let admits = [
        ("Accepted", CronAdmitReply::Accepted),
        ("AlreadyPresent", CronAdmitReply::AlreadyPresent),
        ("Rejected", CronAdmitReply::Rejected),
        ("Present", CronAdmitReply::Present(7)),
        ("Cancelled", CronAdmitReply::Cancelled(7)),
        ("Unknown", CronAdmitReply::Unknown),
    ];
    samples.extend(
        admits
            .iter()
            .map(|(name, reply)| (format!("CronAdmitReply::{name}"), encoded(reply))),
    );
    samples.push(("SeenHandoffRequest".to_owned(), encoded(&handoff)));
    let handoffs = [
        ("Applied", SeenHandoffReply::Applied),
        ("Stale", SeenHandoffReply::Stale),
        ("Unknown", SeenHandoffReply::Unknown),
    ];
    samples.extend(
        handoffs
            .iter()
            .map(|(name, reply)| (format!("SeenHandoffReply::{name}"), encoded(reply))),
    );
    samples
}

#[test]
fn cron_wire_bytes_are_pinned() {
    let actual = samples();
    let actual_names: Vec<&str> = actual.iter().map(|(name, _)| name.as_str()).collect();
    let pinned_names: Vec<&str> = PINNED.iter().map(|(name, _)| *name).collect();
    assert_eq!(
        actual_names, pinned_names,
        "every sample needs a pinned encoding"
    );
    for ((name, bytes), (_, pinned)) in actual.iter().zip(PINNED) {
        assert_eq!(
            bytes.as_str(),
            *pinned,
            "{name} wire bytes changed: mixed-version nodes can no longer decode each other; bump crate::fabric::HELLO_VERSION, pin the new bytes and record it in CHANGELOG.md"
        );
    }
}

fn round_trips<T: Serialize + DeserializeOwned>(name: &str, bytes: &str) {
    let value: T = decode_bounded(&unhex(bytes))
        .unwrap_or_else(|_| panic!("{name} pinned bytes no longer decode"));
    assert_eq!(encoded(&value), bytes, "{name}");
}

#[test]
fn pinned_cron_bytes_decode_through_the_strict_decoder() {
    for (name, bytes) in PINNED {
        match name.split("::").next() {
            Some("CronCancelRequest") => round_trips::<CronCancelRequest>(name, bytes),
            Some("CronCancelReply") => round_trips::<CronCancelReply>(name, bytes),
            Some("CronAdmitRequest") => round_trips::<CronAdmitRequest>(name, bytes),
            Some("CronAdmitReply") => round_trips::<CronAdmitReply>(name, bytes),
            Some("SeenHandoffRequest") => round_trips::<SeenHandoffRequest>(name, bytes),
            Some("SeenHandoffReply") => round_trips::<SeenHandoffReply>(name, bytes),
            _ => panic!("{name} has no decoder"),
        }
    }
}
