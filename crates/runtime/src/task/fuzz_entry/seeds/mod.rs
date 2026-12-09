#[cfg(feature = "task-redis")]
mod redis;

use crate::task::codec::encode_bounded;
use crate::task::context::{ProgressReply, ProgressRequest};
use crate::task::cron::protocol::{CronCancelReply, CronCancelRequest};
use crate::task::durable::cron::template::Template;
use crate::task::durable::envelope::Envelope;
use crate::task::durable::remote;
use crate::task::entry::{StoredOutcome, StoredResult};
use crate::task::runtime::{CronAdmitRequest, CronLabel, SeenHandoffRequest};
use crate::task::service::{TaskControlRequest, TaskStatusReply};
use crate::task::storage::TaskLease;
use crate::task::{
    CronSchedule, IdempotencyKey, InstanceTrigger, RemoteExecuteReply, RemoteExecuteRequest,
    RetryPolicy, TaskId, TaskMode, TaskOptions, TaskOrigin, TaskStatus,
};
use bytes::Bytes;
use serde::Serialize;
use std::time::Duration;

fn encoded<T: Serialize>(selector: u8, value: &T) -> Vec<u8> {
    let mut seed = vec![selector];
    seed.extend_from_slice(&encode_bounded(value, usize::MAX).expect("seed encodes"));
    seed
}

fn payload<T: Serialize>(value: &T) -> Vec<u8> {
    crate::task::codec::encode_payload(value, usize::MAX)
        .expect("seed payload encodes")
        .to_vec()
}

fn request() -> RemoteExecuteRequest {
    RemoteExecuteRequest {
        kind: 7,
        name: "orders.settle".to_string(),
        version: 2,
        task_id: TaskId::from_bytes([5; 16]),
        attempt: 1,
        origin: TaskOrigin::Instance(InstanceTrigger::Now),
        context_deadline_unix_ms: Some(1_700_000_000_000),
        idempotency_key: Some(IdempotencyKey::new("order-42").expect("seed key")),
        result_limit: 4096,
        payload: Bytes::from_static(b"payload"),
        affinity: None,
        actor: None,
        attempt_deadline_unix_ms: Some(1_700_000_005_000),
        trace: Some([3; kxed_core::trace::TRACE_CONTEXT_LEN]),
        progress: Some(Bytes::from_static(b"progress")),
        request_id: Some("req-seed-1".to_owned()),
    }
}

/// 每个 target 的合法样本，`fuzz/tests/seeds.rs` 校验后写入初始语料。
pub fn seeds() -> Vec<(&'static str, Vec<u8>)> {
    let lease = TaskLease {
        id: TaskId::from_bytes([5; 16]),
        incarnation: [1; 16],
        owner: [2; 16],
        generation: 3,
    };
    let options = TaskOptions::default()
        .with_max_result(4096)
        .with_retry(RetryPolicy::fixed(3, Duration::from_secs(1)));
    let schedule = CronSchedule::parse("*/5 * * * *").expect("seed schedule");
    let envelope = Envelope::new(
        TaskMode::Normal,
        Bytes::from_static(b"payload"),
        TaskOrigin::Instance(InstanceTrigger::Now),
        None,
        &options,
    );
    let template = Template::new(
        TaskMode::Normal,
        schedule,
        Bytes::from_static(b"payload"),
        &options,
    );
    let control = TaskControlRequest {
        task_id: TaskId::from_bytes([5; 16]),
        kind: 7,
        name: "orders.settle".to_string(),
        version: 2,
        wait_ms: 500,
    };
    let admit = CronAdmitRequest {
        kind: 7,
        task: "orders.settle".to_string(),
        version: 2,
        expression: "*/5 * * * *".to_string(),
        payload: Bytes::from_static(b"payload"),
        timeout: None,
        retry: RetryPolicy::none(),
        idempotency_key: None,
        max_encoded_result_bytes: 4096,
        affinity: None,
        incarnation: 1,
        probe: false,
        label: None,
    };
    let labelled = CronAdmitRequest {
        label: Some(CronLabel {
            name: "nightly".to_string(),
            declared_unix_ms: 1_700_000_000_000,
        }),
        ..admit.clone()
    };
    let cancel = CronCancelRequest {
        schedule_id: "0123456789abcdef0123456789abcdef".parse().expect("seed id"),
        incarnation: 1,
    };
    let handoff = SeenHandoffRequest {
        schedule_id: cancel.schedule_id,
        revision: 4,
        cursor_unix_ms: 1_700_000_000_000,
        seen: Vec::new(),
        incarnation: 1,
    };
    let progress = ProgressRequest {
        task_id: TaskId::from_bytes([5; 16]),
        attempt: 2,
        progress: Bytes::from_static(b"offset=4096"),
    };
    let stored = StoredResult {
        kind: 7,
        version: 2,
        outcome: StoredOutcome::RetryExhausted {
            attempts: 3,
            last: Bytes::from_static(b"last"),
        },
    };
    let wire = |lease| {
        remote::encode(&request(), lease)
            .expect("seed request")
            .to_vec()
    };
    let mut envelope_seed = vec![0];
    envelope_seed.extend_from_slice(&envelope.encode().expect("seed envelope"));
    let mut previous_seed = vec![0];
    previous_seed.extend_from_slice(&envelope.encode_previous());
    let steps = [Duration::from_secs(1), Duration::from_secs(30)];
    let mut stepped = Envelope::new(
        TaskMode::Normal,
        Bytes::from_static(b"payload"),
        TaskOrigin::Instance(InstanceTrigger::Now),
        None,
        &options.clone().with_retry(RetryPolicy::steps(4, &steps)),
    );
    stepped.progress = Some(Bytes::from_static(b"offset=4096"));
    let mut stepped_seed = vec![0];
    stepped_seed.extend_from_slice(&stepped.encode().expect("seed envelope"));
    let mut template_seed = vec![1];
    template_seed.extend_from_slice(&template.encode().expect("seed template"));
    let zoned = Template::new(
        TaskMode::Normal,
        CronSchedule::parse("CRON_TZ=Europe/London 0 30 1 * * *").expect("seed schedule"),
        Bytes::from_static(b"payload"),
        &options,
    );
    let mut zoned_seed = vec![1];
    zoned_seed.extend_from_slice(&zoned.encode().expect("seed template"));
    let policy = Template::new(
        TaskMode::Normal,
        CronSchedule::parse("*/5 * * * *")
            .expect("seed schedule")
            .with_misfire(crate::task::CronMisfire::CatchUp)
            .with_overlap(crate::task::CronOverlap::Queue),
        Bytes::from_static(b"payload"),
        &options,
    );
    let mut policy_seed = vec![1];
    policy_seed.extend_from_slice(&policy.encode().expect("seed template"));
    let named = |name: &str, managed: bool, generation: u64| {
        let template = Template::new(
            TaskMode::Normal,
            CronSchedule::parse("*/5 * * * *").expect("seed schedule"),
            Bytes::from_static(b"payload"),
            &options,
        )
        .with_name(name)
        .managed(managed)
        .generation(generation);
        let mut seed = vec![1];
        seed.extend_from_slice(&template.encode().expect("seed template"));
        seed
    };
    let longest_name = "n".repeat(crate::task::MAX_CRON_NAME_BYTES);
    let cron_texts = [
        "*/5 * * * *",
        "0 9 * * MON-FRI",
        "0/30 * * * * *",
        "0 0 12 1 JAN-JUN * 2030",
        "CRON_TZ=Asia/Shanghai 0 9 * * 1-5",
        "0123456789abcdef0123456789ABCDEF",
        "0123456789abcdef0123456789abcdef:1700000000000:0",
        "1700000000001.1699999999000.5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a",
    ];
    let mut seeds: Vec<(&'static str, Vec<u8>)> = cron_texts
        .iter()
        .map(|text| ("task_cron_and_ids", text.as_bytes().to_vec()))
        .collect();
    seeds.extend([
        ("task_remote_request", wire(None)),
        ("task_remote_request", wire(Some(lease))),
        ("task_remote_request", {
            let mut alternate = request();
            alternate.context_deadline_unix_ms = None;
            alternate.idempotency_key = None;
            alternate.attempt_deadline_unix_ms = None;
            alternate.trace = None;
            alternate.progress = None;
            remote::encode(&alternate, None)
                .expect("alternate seed request")
                .to_vec()
        }),
        ("task_remote_request", {
            let mut alternate = request();
            alternate.affinity = Some(
                crate::task::TaskAffinity::new("tenant-a", "partition-7").expect("seed affinity"),
            );
            alternate.actor = Some(kxed_core::audit::Actor::system());
            alternate.progress = Some(Bytes::from_static(b"cursor=12"));
            remote::encode(&alternate, None)
                .expect("optional-field seed request")
                .to_vec()
        }),
        ("task_control_wire", encoded(0, &control)),
        (
            "task_control_wire",
            encoded(1, &TaskStatusReply::Found(TaskStatus::Running)),
        ),
        ("task_control_wire", encoded(4, &cancel)),
        ("task_control_wire", encoded(5, &CronCancelReply::Cancelled)),
        ("task_control_wire", encoded(6, &admit)),
        ("task_control_wire", encoded(6, &labelled)),
        ("task_control_wire", encoded(8, &handoff)),
        ("task_control_wire", encoded(10, &stored)),
        (
            "task_control_wire",
            encoded(11, &RemoteExecuteReply::Success(Bytes::from_static(b"ok"))),
        ),
        (
            "task_control_wire",
            encoded(11, &RemoteExecuteReply::Snoozed(Duration::from_secs(5))),
        ),
        ("task_control_wire", encoded(12, &progress)),
        ("task_control_wire", encoded(13, &ProgressReply::Saved)),
        ("task_stored_record", envelope_seed),
        ("task_stored_record", previous_seed),
        ("task_stored_record", stepped_seed),
        ("task_stored_record", template_seed),
        ("task_stored_record", zoned_seed),
        ("task_stored_record", policy_seed),
        ("task_stored_record", named("nightly", false, 0)),
        ("task_stored_record", named("nightly", true, 0)),
        ("task_stored_record", named("nightly", true, 7)),
        ("task_stored_record", named(&longest_name, true, 0)),
        (
            "task_payload",
            payload(&(String::from("order-42"), 3_u32, Some(true))),
        ),
        ("task_payload", payload(&Bytes::from_static(b"\x00\xff"))),
        ("task_payload", payload(&vec![1_u32, 2, 3, 5, 8])),
        (
            "task_payload",
            payload(&std::collections::BTreeMap::from([
                (String::from("name"), String::from("invoice")),
                (String::from("region"), String::from("eu-west")),
            ])),
        ),
    ]);
    #[cfg(feature = "task-redis")]
    seeds.extend(redis::seeds());
    seeds
}
