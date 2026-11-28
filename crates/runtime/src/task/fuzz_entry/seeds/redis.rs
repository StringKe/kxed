use crate::task::storage::redis_fuzz;
use crate::task::TaskId;
use bytes::Bytes;

pub(super) fn seeds() -> Vec<(&'static str, Vec<u8>)> {
    let mut seeds = vec![
        ("task_redis_meta", metadata(None, 1)),
        ("task_redis_meta", metadata(Some([9; 32]), 1)),
        ("task_redis_meta", metadata(None, 0)),
        ("task_redis_meta", metadata(Some([8; 32]), 6)),
        ("task_redis_meta", metadata(None, 7)),
    ];
    let mut active = redis_fuzz::cron_seed(0, Some("1700000001000"), b"active");
    active.extend_from_slice(br#"{"cb":["42","user"]}"#);
    seeds.extend([
        ("task_redis_cron", active),
        (
            "task_redis_cron",
            redis_fuzz::cron_seed(1, None, b"cancelled"),
        ),
        (
            "task_redis_cron",
            redis_fuzz::cron_seed(2, None, b"exhausted"),
        ),
        ("task_redis_cron", redis_fuzz::graph_seed()),
        (
            "task_redis_cron",
            redis_fuzz::control_seed(1, "1", "1700000000000"),
        ),
        ("task_redis_cron", redis_fuzz::control_seed(2, "4", "0")),
        ("task_redis_cron", redis_fuzz::control_seed(9, "0", "0")),
    ]);
    seeds
}

fn metadata(idempotency: Option<[u8; 32]>, state: u8) -> Vec<u8> {
    let input = Bytes::from_static(b"payload");
    let admission = crate::task::storage::TaskAdmission {
        id: TaskId::from_bytes([5; 16]),
        task_type: crate::task::storage::StoredTaskType {
            kind: 100,
            name: "orders.settle".into(),
            version: 2,
        },
        fingerprint: *blake3::hash(&input).as_bytes(),
        input: input.clone(),
        due_unix_ms: 1_700_000_000_000,
        scheduled: state == 0,
        idempotency,
        actor: kxed_core::audit::Actor::system(),
        priority: crate::task::TaskPriority::Normal,
        trace: None,
        exclusive: None,
        unique: None,
    };
    let mut record: serde_json::Value =
        serde_json::from_slice(&redis_fuzz::seed(&admission)).expect("seed task metadata");
    record["incarnation"] = "01010101010101010101010101010101".into();
    record["state"] = state.into();
    let terminal = state >= 6;
    let mut seed = vec![if terminal { 3 } else { 1 }, input.len() as u8];
    seed.extend_from_slice(&input);
    seed.extend(serde_json::to_vec(&record).expect("seed metadata serializes"));
    if terminal {
        seed.push(0);
        seed.extend_from_slice(if state == 6 { b"success" } else { b"failure" });
    }
    seed
}
