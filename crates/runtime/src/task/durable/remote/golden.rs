//! 带租约围栏帧的编码字节基线：锁定 kind 0 与帧版本前缀、请求本体、租约布局及 `TaskIdentity` 的 CBOR 载荷；字节变更须同步抬升 `HELLO_VERSION`。

use super::{decode, encode};
use crate::task::storage::TaskLease;
use crate::task::{InstanceTrigger, RemoteExecuteRequest, TaskId, TaskOrigin};
use bytes::Bytes;

const FENCED_V6: &str = concat!(
    "00", "06", "ac02", "0174", "02", "05050505", "05050505", "05050505", "05050505", "01", "0000",
    "00", "00", "8020", "00", "00", "00", "00", "00", "00", "00", "05050505", "05050505",
    "05050505", "05050505", "01010101", "01010101", "01010101", "01010101", "02020202", "02020202",
    "02020202", "02020202", "03"
);

fn request() -> RemoteExecuteRequest {
    RemoteExecuteRequest {
        kind: 300,
        name: "t".to_owned(),
        version: 2,
        task_id: TaskId::from_bytes([5; 16]),
        attempt: 1,
        origin: TaskOrigin::Instance(InstanceTrigger::Now),
        context_deadline_unix_ms: None,
        idempotency_key: None,
        result_limit: 4096,
        payload: Bytes::new(),
        affinity: None,
        actor: None,
        attempt_deadline_unix_ms: None,
        trace: None,
        progress: None,
        request_id: None,
    }
}

fn lease() -> TaskLease {
    TaskLease {
        id: TaskId::from_bytes([5; 16]),
        incarnation: [1; 16],
        owner: [2; 16],
        generation: 3,
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn unhex(text: &str) -> Vec<u8> {
    let pair = |chunk: &[u8]| u8::from_str_radix(std::str::from_utf8(chunk).unwrap(), 16).unwrap();
    text.as_bytes().chunks(2).map(pair).collect()
}

#[test]
fn fenced_frame_bytes_are_pinned() {
    let encoded = encode(&request(), Some(lease())).unwrap();
    assert_eq!(
        hex(&encoded),
        FENCED_V6,
        "fenced Task frame bytes changed: mixed-version nodes can no longer decode each other; bump crate::fabric::HELLO_VERSION, pin the new bytes and record it in CHANGELOG.md"
    );
    let unfenced = encode(&request(), None).unwrap();
    assert_eq!(
        &encoded[2..encoded.len() - 49],
        &unfenced[..],
        "a fenced frame embeds the unfenced request bytes unchanged"
    );
}

/// 请求 `payload` 内的任务输入使用 CBOR 编码；`TaskIdentity` 拒绝未知字段，新增字段会导致缺少该字段定义的节点无法解码输入。
#[rustfmt::skip]
const IDENTITY_PAYLOAD_V18: &str = concat!(
    "a6", "656775617264", "6475736572", "677375626a656374", "6137", "6674656e616e74", "6461636d65",
    "66736368656d65", "65746f6b656e", "686d65746164617461", "818264706c616e6370726f",
    "696162696c6974696573", "816b6f72646572733a72656164"
);

fn restricted_identity() -> kxed_core::TaskIdentity {
    kxed_core::Identity::new(kxed_core::GuardName::new("user").unwrap(), "7", "token")
        .and_then(|identity| identity.with_tenant("acme"))
        .and_then(|identity| identity.with_metadata([("plan", "pro")]))
        .and_then(|identity| identity.with_abilities(["orders:read"]))
        .unwrap()
        .for_task()
}

#[test]
fn task_identity_payload_bytes_are_pinned() {
    let encoded = crate::task::codec::encode_payload(&restricted_identity(), 1024).unwrap();
    assert_eq!(
        hex(&encoded),
        IDENTITY_PAYLOAD_V18,
        "TaskIdentity payload bytes changed: mixed-version nodes can no longer decode each other's Task input; bump crate::fabric::HELLO_VERSION, pin the new bytes and record it in CHANGELOG.md"
    );
    let decoded: kxed_core::TaskIdentity =
        crate::task::codec::decode_payload(&unhex(IDENTITY_PAYLOAD_V18)).unwrap();
    assert_eq!(decoded, restricted_identity());
    assert_eq!(decoded.abilities().map(<[_]>::len), Some(1));
}

#[test]
fn pinned_fenced_bytes_decode_to_the_request_and_lease() {
    let (request, lease) = decode(&unhex(FENCED_V6)).unwrap();
    assert_eq!(lease, Some(self::lease()));
    assert_eq!(hex(&encode(&request, lease).unwrap()), FENCED_V6);
}
