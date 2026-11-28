use super::{control, cron_record, graph_record};
use crate::task::storage::{
    CronAdmission, GraphDefinition, StoredCronSchedule, StoredGraph, TaskLease, TaskStoreError,
};
use bytes::Bytes;
use fred::types::Value;

/// 首字节选择 Cron、Graph 或 control 的 Redis 回包解码路径。
pub(crate) fn decode(data: &[u8]) -> bool {
    let Some((selector, rest)) = data.split_first() else {
        return false;
    };
    match selector % 3 {
        0 => decode_cron(rest),
        1 => decode_graph(rest),
        _ => decode_control(rest),
    }
}

fn decode_cron(wire: &[u8]) -> bool {
    let Some((json, rest)) = split(wire) else {
        return false;
    };
    let Some((input, audit)) = split(rest) else {
        return false;
    };
    let value = cron_value(json, input, audit);
    let decoded = cron_record::decode(value);
    let key = cron_record::key(cron_value(json, &[], &[]));
    let schedule = match decoded {
        Ok(schedule) => schedule,
        Err(error) => {
            assert_eq!(error, TaskStoreError::CorruptRecord);
            if let Err(error) = key {
                assert_eq!(error, TaskStoreError::CorruptRecord);
            }
            return false;
        }
    };
    let (key_id, key_incarnation) = key.expect("decoded Cron has a key");
    assert_eq!(key_id, schedule.admission.id);
    assert_eq!(key_incarnation, schedule.incarnation);
    let record: cron_record::CronRecord =
        serde_json::from_slice(json).expect("decoded Cron record is JSON");
    let rewritten = serde_json::to_vec(&record).expect("Cron record serializes");
    let again = cron_record::decode(cron_value(&rewritten, input, audit))
        .expect("rewritten Cron record decodes");
    assert!(same_cron(&schedule, &again));
    true
}

fn same_cron(left: &StoredCronSchedule, right: &StoredCronSchedule) -> bool {
    left.admission.id == right.admission.id
        && left.admission.task_type == right.admission.task_type
        && left.admission.input == right.admission.input
        && left.admission.fingerprint == right.admission.fingerprint
        && left.admission.first_due_unix_ms == right.admission.first_due_unix_ms
        && left.admission.actor == right.admission.actor
        && left.incarnation == right.incarnation
        && left.next_due_unix_ms == right.next_due_unix_ms
        && left.cancelled == right.cancelled
}

fn decode_graph(wire: &[u8]) -> bool {
    let Some((json, rest)) = split(wire) else {
        return false;
    };
    let Some((cancelled, mapper)) = split(rest) else {
        return false;
    };
    let value = Value::Array(vec![bytes(json), bytes(cancelled), optional_bytes(mapper)]);
    match graph_record::decode(root_lease(), value) {
        Ok(graph) => {
            let record: graph_record::GraphRecord =
                serde_json::from_slice(json).expect("decoded Graph record is JSON");
            let rewritten = serde_json::to_vec(&record).expect("Graph record serializes");
            let again = graph_record::decode(
                root_lease(),
                Value::Array(vec![
                    bytes(&rewritten),
                    bytes(cancelled),
                    optional_bytes(mapper),
                ]),
            )
            .expect("rewritten Graph record decodes");
            assert!(same_graph(&graph, &again));
            true
        }
        Err(error) => {
            assert_eq!(error, TaskStoreError::CorruptRecord);
            false
        }
    }
}

fn same_graph(left: &StoredGraph, right: &StoredGraph) -> bool {
    left.definition == right.definition
        && left.phase == right.phase
        && left.sealed == right.sealed
        && left.emitted == right.emitted
        && left.reserved_bytes == right.reserved_bytes
        && left.mapper_state == right.mapper_state
}

fn decode_control(wire: &[u8]) -> bool {
    let Ok(raw) = std::str::from_utf8(wire) else {
        return false;
    };
    match control::decode(raw) {
        Ok(Some(_)) | Ok(None) => true,
        Err(error) => {
            assert_eq!(error, TaskStoreError::CorruptRecord);
            false
        }
    }
}

pub(crate) fn cron_seed(state: u8, next_due: Option<&str>, input: &'static [u8]) -> Vec<u8> {
    let admission = CronAdmission {
        id: "0123456789abcdef0123456789abcdef"
            .parse()
            .expect("seed Cron id"),
        task_type: crate::task::storage::StoredTaskType {
            kind: 100,
            name: "orders.settle".into(),
            version: 2,
        },
        input: Bytes::from_static(input),
        fingerprint: *blake3::hash(input).as_bytes(),
        first_due_unix_ms: 1_700_000_000_000,
        actor: kxed_core::audit::Actor::system(),
    };
    let mut record =
        serde_json::to_value(cron_record::CronRecord::new(&admission)).expect("seed Cron metadata");
    record["incarnation"] = "01010101010101010101010101010101".into();
    record["state"] = state.into();
    record["next_due"] = next_due.unwrap_or_default().into();
    let json = serde_json::to_vec(&record).expect("seed Cron JSON");
    let mut seed = vec![0];
    seed.extend_from_slice(&json);
    seed.push(0);
    seed.extend_from_slice(input);
    seed.push(0);
    seed
}

pub(crate) fn graph_seed() -> Vec<u8> {
    let definition = GraphDefinition {
        mode: crate::task::TaskMode::Map,
        child_type: crate::task::storage::StoredTaskType {
            kind: 100,
            name: "orders.child".into(),
            version: 1,
        },
        child_result_bytes: crate::task::MIN_ENCODED_RESULT_BYTES.max(16),
        max_children: 8,
        max_bytes: 4096,
        max_in_flight: 2,
        reorder_window: 4,
        cancelled_child_result: Bytes::from_static(b"cancelled"),
    };
    let record =
        graph_record::GraphRecord::new(root_lease(), &definition).expect("seed Graph record");
    let json = serde_json::to_vec(&record).expect("seed Graph JSON");
    let mut seed = vec![1];
    seed.extend_from_slice(&json);
    seed.push(0);
    seed.extend_from_slice(b"cancelled");
    seed.push(0);
    seed
}

pub(crate) fn control_seed(kind: i64, state: &str, until: &str) -> Vec<u8> {
    let json = serde_json::json!({
        "kind": kind,
        "name": "reports",
        "state": state,
        "payload": "",
        "until_unix_ms": until,
    });
    let mut seed = vec![2];
    seed.extend_from_slice(json.to_string().as_bytes());
    seed
}

fn cron_value(json: &[u8], input: &[u8], audit: &[u8]) -> Value {
    Value::Array(vec![
        bytes(json),
        bytes(input),
        if audit.is_empty() {
            Value::Null
        } else {
            bytes(audit)
        },
    ])
}

fn root_lease() -> TaskLease {
    TaskLease {
        id: crate::task::TaskId::from_bytes([5; 16]),
        incarnation: [1; 16],
        owner: [2; 16],
        generation: 3,
    }
}

fn split(wire: &[u8]) -> Option<(&[u8], &[u8])> {
    let end = wire.iter().position(|byte| *byte == 0)?;
    Some((&wire[..end], &wire[end + 1..]))
}

fn bytes(value: &[u8]) -> Value {
    Value::Bytes(Bytes::copy_from_slice(value))
}

fn optional_bytes(value: &[u8]) -> Value {
    if value.is_empty() {
        Value::Null
    } else {
        bytes(value)
    }
}
