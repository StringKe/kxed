//! Task 控制帧（`KIND_TASK_STATUS`、`KIND_TASK_RESULT`、`KIND_TASK_CANCEL`）的 postcard 字节。`task` 模块不依赖 Fabric，这里不能直接读 `HELLO_VERSION`；字节变化说明混版本节点会互相解错，必须抬升 `crate::fabric::HELLO_VERSION` 并更新这里的字节。

use super::wire::{
    TaskCancelReply, TaskControlMismatch, TaskControlRequest, TaskResultReply, TaskStatusReply,
};
use crate::task::codec::{decode_bounded, encode_bounded};
use crate::task::{MAX_REMOTE_ENCODED_BYTES, TaskId, TaskStatus};
use bytes::Bytes;
use serde::Serialize;
use serde::de::DeserializeOwned;

const PINNED: &[(&str, &str)] = &[
    (
        "TaskControlRequest",
        concat!(
            "05050505", "05050505", "05050505", "05050505", "ac02", "0174", "02", "ee05"
        ),
    ),
    ("TaskStatusReply::Found(Scheduled)", "0000"),
    ("TaskStatusReply::Found(Queued)", "0001"),
    ("TaskStatusReply::Found(Running)", "0002"),
    ("TaskStatusReply::Found(Mapping)", "0003"),
    ("TaskStatusReply::Found(WaitingChildren)", "0004"),
    ("TaskStatusReply::Found(Reducing)", "0005"),
    ("TaskStatusReply::Found(Succeeded)", "0006"),
    ("TaskStatusReply::Found(Failed)", "0007"),
    ("TaskStatusReply::Found(Cancelled)", "0008"),
    ("TaskStatusReply::Found(DeadlineExceeded)", "0009"),
    ("TaskStatusReply::Found(Lost)", "000a"),
    ("TaskStatusReply::Found(Dead)", "000b"),
    ("TaskStatusReply::NotFound", "01"),
    ("TaskStatusReply::Mismatch", concat!("02", "ad020103")),
    ("TaskResultReply::Pending", "00"),
    ("TaskResultReply::Stored", "01026f6b"),
    ("TaskResultReply::Expired", "02"),
    ("TaskResultReply::NotFound", "03"),
    ("TaskResultReply::Mismatch", concat!("04", "ad020103")),
    ("TaskCancelReply::Cancelled", "00"),
    ("TaskCancelReply::TooLate(Succeeded)", "0106"),
    ("TaskCancelReply::Timeout", "02"),
    ("TaskCancelReply::NotFound", "03"),
    ("TaskCancelReply::Mismatch", concat!("04", "ad020103")),
];

const STATUSES: [(&str, TaskStatus); 12] = [
    ("Scheduled", TaskStatus::Scheduled),
    ("Queued", TaskStatus::Queued),
    ("Running", TaskStatus::Running),
    ("Mapping", TaskStatus::Mapping),
    ("WaitingChildren", TaskStatus::WaitingChildren),
    ("Reducing", TaskStatus::Reducing),
    ("Succeeded", TaskStatus::Succeeded),
    ("Failed", TaskStatus::Failed),
    ("Cancelled", TaskStatus::Cancelled),
    ("DeadlineExceeded", TaskStatus::DeadlineExceeded),
    ("Lost", TaskStatus::Lost),
    ("Dead", TaskStatus::Dead),
];

fn hex(value: &impl Serialize) -> String {
    let bytes = encode_bounded(value, MAX_REMOTE_ENCODED_BYTES).expect("sample encodes");
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn unhex(text: &str) -> Vec<u8> {
    let pair = |chunk: &[u8]| u8::from_str_radix(std::str::from_utf8(chunk).unwrap(), 16).unwrap();
    text.as_bytes().chunks(2).map(pair).collect()
}

fn mismatch() -> TaskControlMismatch {
    TaskControlMismatch {
        actual_kind: 301,
        name_differs: true,
        actual_version: 3,
    }
}

fn samples() -> Vec<(String, String)> {
    let request = TaskControlRequest {
        task_id: TaskId::from_bytes([5; 16]),
        kind: 300,
        name: "t".to_owned(),
        version: 2,
        wait_ms: 750,
    };
    let mut samples = vec![("TaskControlRequest".to_owned(), hex(&request))];
    for (name, status) in STATUSES {
        let reply = TaskStatusReply::Found(status);
        samples.push((format!("TaskStatusReply::Found({name})"), hex(&reply)));
    }
    let statuses = [
        ("NotFound", TaskStatusReply::NotFound),
        ("Mismatch", TaskStatusReply::Mismatch(mismatch())),
    ];
    let results = [
        ("Pending", TaskResultReply::Pending),
        ("Stored", TaskResultReply::Stored(Bytes::from_static(b"ok"))),
        ("Expired", TaskResultReply::Expired),
        ("NotFound", TaskResultReply::NotFound),
        ("Mismatch", TaskResultReply::Mismatch(mismatch())),
    ];
    let cancels = [
        ("Cancelled", TaskCancelReply::Cancelled),
        (
            "TooLate(Succeeded)",
            TaskCancelReply::TooLate(TaskStatus::Succeeded),
        ),
        ("Timeout", TaskCancelReply::Timeout),
        ("NotFound", TaskCancelReply::NotFound),
        ("Mismatch", TaskCancelReply::Mismatch(mismatch())),
    ];
    let named = |prefix: &str, name: &str, bytes: String| (format!("{prefix}::{name}"), bytes);
    samples.extend(
        statuses
            .iter()
            .map(|(name, reply)| named("TaskStatusReply", name, hex(reply))),
    );
    samples.extend(
        results
            .iter()
            .map(|(name, reply)| named("TaskResultReply", name, hex(reply))),
    );
    samples.extend(
        cancels
            .iter()
            .map(|(name, reply)| named("TaskCancelReply", name, hex(reply))),
    );
    samples
}

#[test]
fn task_control_wire_bytes_are_pinned() {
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
    assert_eq!(hex(&value), bytes, "{name}");
}

#[test]
fn pinned_control_bytes_decode_through_the_strict_decoder() {
    for (name, bytes) in PINNED {
        match name.split("::").next() {
            Some("TaskControlRequest") => round_trips::<TaskControlRequest>(name, bytes),
            Some("TaskStatusReply") => round_trips::<TaskStatusReply>(name, bytes),
            Some("TaskResultReply") => round_trips::<TaskResultReply>(name, bytes),
            Some("TaskCancelReply") => round_trips::<TaskCancelReply>(name, bytes),
            _ => panic!("{name} has no decoder"),
        }
    }
}
