//! `fuzz_entry::redis_meta` 走的生产解码路径：task hash 的元数据 JSON（`m`）、输入与结果三个字段，与 `get`、`claim` 读回时相同。

#[cfg(feature = "task-redis")]
pub(crate) use super::fuzz_cron::{control_seed, cron_seed, decode as decode_cron, graph_seed};

use super::record::{self, Record};
use crate::task::storage::{StoredTask, TaskAdmission, TaskStoreError};
use bytes::Bytes;
use fred::types::Value;
use kxed_core::audit::ActorIdKind;

fn fields(metadata: &[u8], input: Option<&[u8]>, result: Option<&[u8]>) -> Value {
    let field = |bytes: Option<&[u8]>| {
        bytes.map_or(Value::Null, |bytes| {
            Value::Bytes(Bytes::copy_from_slice(bytes))
        })
    };
    Value::Array(vec![field(Some(metadata)), field(input), field(result)])
}

fn same(left: &StoredTask, right: &StoredTask) -> bool {
    left.admission.id == right.admission.id
        && left.admission.task_type == right.admission.task_type
        && left.admission.input == right.admission.input
        && left.admission.due_unix_ms == right.admission.due_unix_ms
        && left.admission.idempotency == right.admission.idempotency
        && left.admission.fingerprint == right.admission.fingerprint
        && left.status == right.status
        && left.result == right.result
        && left.lease == right.lease
}

/// 只接受 `CorruptRecord` 一种失败；能解出的记录，快照读出同一状态与租约，元数据经 serde 写回后解出同一条记录。
pub(crate) fn decode(metadata: &[u8], input: Option<&[u8]>, result: Option<&[u8]>) -> bool {
    let decoded = record::decode(fields(metadata, input, result));
    let snapshot = record::snapshot(fields(metadata, input, result));
    let task = match decoded {
        Ok(task) => task,
        Err(error) => {
            assert_eq!(error, TaskStoreError::CorruptRecord);
            if let Err(error) = snapshot {
                assert_eq!(error, TaskStoreError::CorruptRecord);
            }
            return false;
        }
    };
    let snapshot = snapshot.expect("a decodable record has a snapshot");
    assert_eq!(snapshot.task_type, task.admission.task_type);
    assert_eq!(snapshot.status, task.status);
    assert_eq!(snapshot.lease, task.lease);
    assert_eq!(snapshot.result, task.result);
    let parsed: Record = serde_json::from_slice(metadata).expect("decoded metadata is JSON");
    let written = serde_json::to_vec(&parsed).expect("a record serializes");
    let again =
        record::decode(fields(&written, input, result)).expect("rewritten metadata decodes");
    assert!(
        same(&task, &again),
        "rewriting the metadata changed the record"
    );
    true
}

/// 种子：`admit` 写下的一条排队记录。
pub(crate) fn seed(admission: &TaskAdmission) -> Vec<u8> {
    let record = Record::new(admission, ActorIdKind::BigInt).expect("seed record");
    serde_json::to_vec(&record).expect("seed record serializes")
}
