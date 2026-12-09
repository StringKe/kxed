//! Task 远端执行请求与应答的 postcard 字节。它们不进 wire 形状表，布局一变，混版本进程只会在解码处失败或错读尾字段；
//! 字节变化必须抬升 `HELLO_VERSION`，让 Hello 握手拒绝混版本对端。`kxed-runtime::task` 不依赖 Fabric，版本绑定放在 facade。
//! 带租约 fenced 帧的前缀与租约布局由 `crates/runtime/src/task/durable/remote/golden.rs` 钉住。

use bytes::Bytes;
use kxed_core::audit::Actor;
use kxed_runtime::task::{
    decode_remote_reply, CronOccurrenceId, CronScheduleId, IdempotencyKey, InstanceTrigger,
    RemoteExecuteReply, RemoteExecuteRequest, RemoteRejection, TaskAffinity, TaskId, TaskOrigin,
};
use serde::Serialize;
use std::time::{Duration, UNIX_EPOCH};

/// 每个 Hello 版本记录当时的字节，新版本追加在末尾；最后一项必须是当前的 `HELLO_VERSION`。
/// 11 只改了业务载荷的编码，12 只提升了 KIND_RESERVED，14 与 15 只加了 Presence 的帧，这里的信封字节与 10 相同；
/// 17 在请求末尾加了内存模式的检查点进度，应答加了推迟；18 只改了载荷里 `TaskIdentity` 的字段（字节钉在 `kxed-runtime::task` 的 remote golden），信封不变；
/// 19 在请求末尾加了 `request_id` 字段以在远端执行期恢复请求作用域。
const PINNED: &[(u8, &[(&str, &str)])] = &[
    (10, ENVELOPES),
    (11, ENVELOPES),
    (12, ENVELOPES),
    (13, ENVELOPES),
    (14, ENVELOPES),
    (15, ENVELOPES),
    (16, ENVELOPES),
    (17, SINCE_17),
    (18, SINCE_17),
    (19, SINCE_19),
];

#[rustfmt::skip]
const SINCE_19: &[(&str, &str)] = &[
    ("RemoteExecuteRequest with every field", concat!(
        "ac02", "0174", "02", "05050505", "05050505", "05050505", "05050505", "01", "0000", "01", "80d095ffbc31",
        "01", "016b", "8020", "0170", "01", "04726f6f6d", "027231", "01", "0475736572", "01", "0137", "01", "88f795ffbc31",
        "01", "03030303", "03030303", "03030303", "03030303", "03030303", "03030303", "03", "01", "0163", "01", "0172"
    )),
    ("RemoteExecuteRequest minimal", concat!(
        "ac02", "0174", "02", "05050505", "05050505", "05050505", "05050505", "01", "0000",
        "00", "00", "8020", "00", "00", "00", "00", "00", "00", "00"
    )),
    ("TaskOrigin::Instance(Now)", "0000"),
    ("TaskOrigin::Instance(At)", concat!("0001", "80e2cfaa06", "05")),
    ("TaskOrigin::Instance(After)", concat!("0002", "05", "00")),
    ("TaskOrigin::Cron", concat!("01", "09090909", "09090909", "09090909", "09090909", "80a0abfef962", "00")),
    ("TaskOrigin::Failed", concat!("02", "07070707", "07070707", "07070707", "07070707")),
    ("RemoteExecuteReply::Success", "00026f6b"),
    ("RemoteExecuteReply::Business", "010165"),
    ("RemoteExecuteReply::Reduce", "020172"),
    ("RemoteExecuteReply::ResultTooLarge", "03"),
    ("RemoteExecuteReply::Codec", "04"),
    ("RemoteExecuteReply::Panic", "05"),
    ("RemoteExecuteReply::Rejected(Busy)", "0600"),
    ("RemoteExecuteReply::Rejected(Closed)", "0601"),
    ("RemoteExecuteReply::Rejected(NoExecutor)", "0602"),
    ("RemoteExecuteReply::Rejected(SchemaMismatch)", "0603"),
    ("RemoteExecuteReply::Aborted", "07"),
    ("RemoteExecuteReply::Interrupted", "08"),
    ("RemoteExecuteReply::Snoozed", "0a0500"),
];

#[rustfmt::skip]
const SINCE_17: &[(&str, &str)] = &[
    ("RemoteExecuteRequest with every field", concat!(
        "ac02", "0174", "02", "05050505", "05050505", "05050505", "05050505", "01", "0000", "01", "80d095ffbc31",
        "01", "016b", "8020", "0170", "01", "04726f6f6d", "027231", "01", "0475736572", "01", "0137", "01", "88f795ffbc31",
        "01", "03030303", "03030303", "03030303", "03030303", "03030303", "03030303", "03", "01", "0163"
    )),
    ("RemoteExecuteRequest minimal", concat!(
        "ac02", "0174", "02", "05050505", "05050505", "05050505", "05050505", "01", "0000",
        "00", "00", "8020", "00", "00", "00", "00", "00", "00"
    )),
    ("TaskOrigin::Instance(Now)", "0000"),
    ("TaskOrigin::Instance(At)", concat!("0001", "80e2cfaa06", "05")),
    ("TaskOrigin::Instance(After)", concat!("0002", "05", "00")),
    ("TaskOrigin::Cron", concat!("01", "09090909", "09090909", "09090909", "09090909", "80a0abfef962", "00")),
    ("TaskOrigin::Failed", concat!("02", "07070707", "07070707", "07070707", "07070707")),
    ("RemoteExecuteReply::Success", "00026f6b"),
    ("RemoteExecuteReply::Business", "010165"),
    ("RemoteExecuteReply::Reduce", "020172"),
    ("RemoteExecuteReply::ResultTooLarge", "03"),
    ("RemoteExecuteReply::Codec", "04"),
    ("RemoteExecuteReply::Panic", "05"),
    ("RemoteExecuteReply::Rejected(Busy)", "0600"),
    ("RemoteExecuteReply::Rejected(Closed)", "0601"),
    ("RemoteExecuteReply::Rejected(NoExecutor)", "0602"),
    ("RemoteExecuteReply::Rejected(SchemaMismatch)", "0603"),
    ("RemoteExecuteReply::Aborted", "07"),
    ("RemoteExecuteReply::Interrupted", "08"),
    ("RemoteExecuteReply::Snoozed", "0a0500"),
];

const ENVELOPES: &[(&str, &str)] = &[
    (
        "RemoteExecuteRequest with every field",
        concat!(
            "ac02",
            "0174",
            "02",
            "05050505",
            "05050505",
            "05050505",
            "05050505",
            "01",
            "0000",
            "01",
            "80d095ffbc31",
            "01",
            "016b",
            "8020",
            "0170",
            "01",
            "04726f6f6d",
            "027231",
            "01",
            "0475736572",
            "01",
            "0137",
            "01",
            "88f795ffbc31",
            "01",
            "03030303",
            "03030303",
            "03030303",
            "03030303",
            "03030303",
            "03030303",
            "03"
        ),
    ),
    (
        "RemoteExecuteRequest minimal",
        concat!(
            "ac02", "0174", "02", "05050505", "05050505", "05050505", "05050505", "01", "0000",
            "00", "00", "8020", "00", "00", "00", "00", "00"
        ),
    ),
    ("TaskOrigin::Instance(Now)", "0000"),
    (
        "TaskOrigin::Instance(At)",
        concat!("0001", "80e2cfaa06", "05"),
    ),
    ("TaskOrigin::Instance(After)", concat!("0002", "05", "00")),
    (
        "TaskOrigin::Cron",
        concat!(
            "01",
            "09090909",
            "09090909",
            "09090909",
            "09090909",
            "80a0abfef962",
            "00"
        ),
    ),
    (
        "TaskOrigin::Failed",
        concat!("02", "07070707", "07070707", "07070707", "07070707"),
    ),
    ("RemoteExecuteReply::Success", "00026f6b"),
    ("RemoteExecuteReply::Business", "010165"),
    ("RemoteExecuteReply::Reduce", "020172"),
    ("RemoteExecuteReply::ResultTooLarge", "03"),
    ("RemoteExecuteReply::Codec", "04"),
    ("RemoteExecuteReply::Panic", "05"),
    ("RemoteExecuteReply::Rejected(Busy)", "0600"),
    ("RemoteExecuteReply::Rejected(Closed)", "0601"),
    ("RemoteExecuteReply::Rejected(NoExecutor)", "0602"),
    ("RemoteExecuteReply::Rejected(SchemaMismatch)", "0603"),
    ("RemoteExecuteReply::Aborted", "07"),
    ("RemoteExecuteReply::Interrupted", "08"),
];

fn hex(value: &impl Serialize) -> String {
    let bytes = postcard::to_allocvec(value).expect("sample encodes");
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn unhex(text: &str) -> Vec<u8> {
    let pair = |chunk: &[u8]| u8::from_str_radix(std::str::from_utf8(chunk).unwrap(), 16).unwrap();
    text.as_bytes().chunks(2).map(pair).collect()
}

fn request(full: bool) -> RemoteExecuteRequest {
    RemoteExecuteRequest {
        kind: 300,
        name: "t".to_owned(),
        version: 2,
        task_id: TaskId::from_bytes([5; 16]),
        attempt: 1,
        origin: TaskOrigin::Instance(InstanceTrigger::Now),
        context_deadline_unix_ms: full.then_some(1_700_000_000_000),
        idempotency_key: full.then(|| IdempotencyKey::new("k").unwrap()),
        result_limit: 4096,
        payload: if full {
            Bytes::from_static(b"p")
        } else {
            Bytes::new()
        },
        affinity: full.then(|| TaskAffinity::new("room", &b"r1"[..]).unwrap()),
        actor: full.then(|| Actor::new("user", "7").unwrap()),
        attempt_deadline_unix_ms: full.then_some(1_700_000_005_000),
        trace: full.then_some([3; kxed_core::trace::TRACE_CONTEXT_LEN]),
        progress: full.then(|| Bytes::from_static(b"c")),
        request_id: full.then(|| "r".to_owned()),
    }
}

fn replies() -> Vec<(&'static str, RemoteExecuteReply)> {
    vec![
        (
            "Success",
            RemoteExecuteReply::Success(Bytes::from_static(b"ok")),
        ),
        (
            "Business",
            RemoteExecuteReply::Business(Bytes::from_static(b"e")),
        ),
        (
            "Reduce",
            RemoteExecuteReply::Reduce(Bytes::from_static(b"r")),
        ),
        ("ResultTooLarge", RemoteExecuteReply::ResultTooLarge),
        ("Codec", RemoteExecuteReply::Codec),
        ("Panic", RemoteExecuteReply::Panic),
        (
            "Rejected(Busy)",
            RemoteExecuteReply::Rejected(RemoteRejection::Busy),
        ),
        (
            "Rejected(Closed)",
            RemoteExecuteReply::Rejected(RemoteRejection::Closed),
        ),
        (
            "Rejected(NoExecutor)",
            RemoteExecuteReply::Rejected(RemoteRejection::NoExecutor),
        ),
        (
            "Rejected(SchemaMismatch)",
            RemoteExecuteReply::Rejected(RemoteRejection::SchemaMismatch),
        ),
        ("Aborted", RemoteExecuteReply::Aborted),
        ("Interrupted", RemoteExecuteReply::Interrupted),
        (
            "Snoozed",
            RemoteExecuteReply::Snoozed(Duration::from_secs(5)),
        ),
    ]
}

fn samples() -> Vec<(String, String)> {
    let at = UNIX_EPOCH + Duration::new(1_700_000_000, 5);
    let occurrence = CronOccurrenceId::new(CronScheduleId::from_bytes([9; 16]), 1_700_000_000_000);
    let origins = [
        ("Instance(Now)", TaskOrigin::Instance(InstanceTrigger::Now)),
        (
            "Instance(At)",
            TaskOrigin::Instance(InstanceTrigger::at(at)),
        ),
        (
            "Instance(After)",
            TaskOrigin::Instance(InstanceTrigger::after(Duration::from_secs(5)).unwrap()),
        ),
        ("Cron", TaskOrigin::Cron(occurrence)),
        ("Failed", TaskOrigin::Failed(TaskId::from_bytes([7; 16]))),
    ];
    let mut samples = vec![
        (
            "RemoteExecuteRequest with every field".to_owned(),
            hex(&request(true)),
        ),
        (
            "RemoteExecuteRequest minimal".to_owned(),
            hex(&request(false)),
        ),
    ];
    samples.extend(
        origins
            .iter()
            .map(|(name, origin)| (format!("TaskOrigin::{name}"), hex(origin))),
    );
    samples.extend(
        replies()
            .iter()
            .map(|(name, reply)| (format!("RemoteExecuteReply::{name}"), hex(reply))),
    );
    samples
}

#[test]
fn task_remote_wire_bytes_are_pinned_to_hello_version() {
    let (latest, pinned) = *PINNED.last().expect("at least one pinned version");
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
    let actual_names: Vec<&str> = actual.iter().map(|(name, _)| name.as_str()).collect();
    let pinned_names: Vec<&str> = pinned.iter().map(|(name, _)| *name).collect();
    assert_eq!(
        actual_names, pinned_names,
        "every sample needs a pinned encoding"
    );
    for ((name, bytes), (_, pinned)) in actual.iter().zip(pinned) {
        assert_eq!(bytes.as_str(), *pinned, "{name} wire bytes changed: mixed-version nodes can no longer decode each other; bump kxed_runtime::fabric::HELLO_VERSION, append a PINNED entry and record it in CHANGELOG.md");
    }
}

#[test]
fn pinned_reply_bytes_decode_through_the_public_reply_decoder() {
    let (_, pinned) = *PINNED.last().expect("at least one pinned version");
    for (name, bytes) in pinned
        .iter()
        .filter(|(name, _)| name.starts_with("RemoteExecuteReply::"))
    {
        let reply = decode_remote_reply(&unhex(bytes))
            .unwrap_or_else(|| panic!("{name} pinned bytes no longer decode"));
        assert_eq!(hex(&reply), *bytes, "{name}");
    }
}
