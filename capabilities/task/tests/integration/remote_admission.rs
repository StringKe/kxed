use crate::support;

use bytes::Bytes;
use kxed_task::{
    InstanceTrigger, RemoteExecuteReply, RemoteExecuteRequest, RemoteRejection, TaskId, TaskOrigin,
    TaskService, TaskSettings, TaskSpec,
};
use std::sync::Arc;
use std::time::Duration;
use support::{gate, settle, GateTask};

fn settings(concurrency: usize, ready_bytes: usize) -> TaskSettings {
    let mut settings = TaskSettings::default();
    settings.running_concurrency = concurrency;
    settings.graph_per_root_in_flight = concurrency.min(settings.graph_per_root_in_flight);
    settings.ready_bytes = ready_bytes;
    settings.admission_deadline = Duration::from_millis(100);
    settings
}

fn request<T: TaskSpec>(task: &T, payload_padding: usize) -> Bytes {
    let mut payload = postcard::to_allocvec(task).unwrap();
    payload.extend(std::iter::repeat_n(0_u8, payload_padding));
    let request = RemoteExecuteRequest {
        kind: T::KIND,
        identity: T::IDENTITY.to_owned(),
        version: T::VERSION,
        task_id: TaskId::from_bytes([3; 16]),
        attempt: 0,
        origin: TaskOrigin::Instance(InstanceTrigger::Now),
        context_deadline_unix_millis: None,
        idempotency_key: None,
        result_limit: 256,
        payload: Bytes::from(payload),
        affinity: None,
        actor: None,
    };
    Bytes::from(postcard::to_allocvec(&request).unwrap())
}

async fn reply(service: &TaskService, wire: Bytes) -> RemoteExecuteReply {
    let bytes = service.accept_remote_execution(wire).await.unwrap();
    postcard::from_bytes(&bytes).unwrap()
}

#[tokio::test]
async fn a_remote_execution_occupies_a_running_slot() {
    let service = Arc::new(
        TaskService::with_adapter_and_placement(
            settings(1, 64 * 1024),
            kxed_task::InstalledTaskAdapter::local().inner(),
            Arc::new(kxed_task::LocalCronPlacement),
        )
        .unwrap(),
    );
    service.register_normal::<GateTask>().unwrap();
    let blocking = GateTask {
        id: 9_100,
        padding: Vec::new(),
        cooperative: false,
    };
    let held = service.clone();
    let wire = request(&blocking, 0);
    let running = tokio::spawn(async move { reply(&held, wire).await });
    settle().await;
    let depth_while_running = service.queue_depth();
    let metrics_while_running = service.render_metrics();

    let second = reply(
        &service,
        request(
            &GateTask {
                id: 9_101,
                padding: Vec::new(),
                cooperative: false,
            },
            0,
        ),
    )
    .await;

    assert!(
        matches!(second, RemoteExecuteReply::Rejected(RemoteRejection::Busy)),
        "running_concurrency 用尽时远端必须拒绝而不是无界并发执行，实际 {second:?}"
    );
    gate(9_100).notify_waiters();
    let first = running.await.unwrap();
    assert!(matches!(first, RemoteExecuteReply::Success(_)));
    service.as_ref().shutdown().await.unwrap();
    assert_eq!(
        depth_while_running, 1,
        "an occupied remote executor must publish its load"
    );
    assert!(metrics_while_running
        .lines()
        .any(|line| line == "kxed_task_running 1"));
    assert_eq!(service.queue_depth(), 0);
    assert!(service
        .render_metrics()
        .lines()
        .any(|line| line == "kxed_task_running 0"));
}

#[tokio::test]
async fn a_remote_payload_over_the_local_budget_is_rejected_before_execution() {
    let service = TaskService::new(settings(4, 1_024)).unwrap();
    service.register_normal::<GateTask>().unwrap();
    let oversized = request(
        &GateTask {
            id: 9_102,
            padding: vec![0; 2_048],
            cooperative: false,
        },
        0,
    );

    let reply = reply(&service, oversized).await;

    assert!(
        matches!(reply, RemoteExecuteReply::Rejected(RemoteRejection::Busy)),
        "超出本机 ready 预算的远端 payload 必须在 handler 之前拒绝，实际 {reply:?}"
    );
    service.shutdown().await.unwrap();
}

#[tokio::test]
async fn an_unregistered_kind_is_rejected_without_a_handler() {
    let service = TaskService::new(TaskSettings::default()).unwrap();
    let unknown = RemoteExecuteRequest {
        kind: 55_555,
        identity: "test.absent".to_owned(),
        version: 1,
        task_id: TaskId::from_bytes([1; 16]),
        attempt: 0,
        origin: TaskOrigin::Instance(InstanceTrigger::Now),
        context_deadline_unix_millis: None,
        idempotency_key: None,
        result_limit: 64,
        payload: Bytes::new(),
        affinity: None,
        actor: None,
    };

    let reply = reply(
        &service,
        Bytes::from(postcard::to_allocvec(&unknown).unwrap()),
    )
    .await;

    assert!(matches!(
        reply,
        RemoteExecuteReply::Rejected(RemoteRejection::NoExecutor)
    ));
    service.shutdown().await.unwrap();
}
