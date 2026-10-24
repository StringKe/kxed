//! 带租约 fenced 帧的字节：kind 0 与帧版本前缀、请求本体与租约布局。请求本体与应答的 golden 在 facade 的
//! `tests/integration/task_wire_golden.rs`，那里与 `HELLO_VERSION` 绑定；这里任何字节变化同样必须抬升它。

use super::{decode, encode};
use crate::storage::TaskLease;
use crate::{InstanceTrigger, RemoteExecuteRequest, TaskId, TaskOrigin};
use bytes::Bytes;

const FENCED_V5: &str = concat!(
    "00", "05", "ac02", "0174", "02", "05050505", "05050505", "05050505", "05050505", "01", "0000",
    "00", "00", "8020", "00", "00", "00", "00", "00", "00", "05050505", "05050505", "05050505",
    "05050505", "01010101", "01010101", "01010101", "01010101", "02020202", "02020202", "02020202",
    "02020202", "03"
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
    assert_eq!(hex(&encoded), FENCED_V5, "fenced Task frame bytes changed: mixed-version nodes can no longer decode each other; bump kxed_fabric::HELLO_VERSION, pin the new bytes and add a docs/UPGRADING.md section");
    let unfenced = encode(&request(), None).unwrap();
    assert_eq!(
        &encoded[2..encoded.len() - 49],
        &unfenced[..],
        "a fenced frame embeds the unfenced request bytes unchanged"
    );
}

#[test]
fn pinned_fenced_bytes_decode_to_the_request_and_lease() {
    let (request, lease) = decode(&unhex(FENCED_V5)).unwrap();
    assert_eq!(lease, Some(self::lease()));
    assert_eq!(hex(&encode(&request, lease).unwrap()), FENCED_V5);
}
