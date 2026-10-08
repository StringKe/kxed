mod cancellation;
mod probe;

use bytes::Bytes;
use kxed_task::{
    InstanceTrigger, RemoteExecuteReply, RemoteExecuteRequest, TaskId, TaskOptions, TaskOrigin,
    TaskOutcome, TaskService, TaskSettings, TaskSpec,
};
use probe::{observed, GraphProbe, Probe, Stage};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

fn options() -> TaskOptions {
    TaskOptions::default()
        .with_max_result(128)
        .with_timeout(Duration::from_secs(1))
}

fn wire(id: u64, wait: bool, deadline: SystemTime) -> Bytes {
    Bytes::from(
        postcard::to_allocvec(&RemoteExecuteRequest {
            kind: Probe::KEY,
            identity: Probe::IDENTITY.to_owned(),
            version: Probe::VERSION,
            task_id: TaskId::from_bytes([7; 16]),
            attempt: 0,
            origin: TaskOrigin::Instance(InstanceTrigger::Now),
            context_deadline_unix_millis: Some(
                deadline.duration_since(UNIX_EPOCH).unwrap().as_millis() as u64,
            ),
            idempotency_key: None,
            result_limit: 128,
            payload: Bytes::from(
                postcard::to_allocvec(&Probe {
                    id,
                    wait,
                    record: true,
                })
                .unwrap(),
            ),
            affinity: None,
            actor: None,
            attempt_deadline_unix_millis: None,
            trace: None,
        })
        .unwrap(),
    )
}

#[tokio::test]
async fn an_expired_inbound_request_never_starts_an_immediately_ready_handler() {
    let service = TaskService::new(TaskSettings::default()).unwrap();
    service.register_normal::<Probe>().unwrap();
    let id = 15_001;
    let reply = service
        .accept_remote_execution(wire(id, false, UNIX_EPOCH))
        .await
        .unwrap();
    let reply: RemoteExecuteReply = postcard::from_bytes(&reply).unwrap();
    let expired_effects = observed(id).effects.load(Ordering::Relaxed);
    let live = service
        .accept_remote_execution(wire(id, false, SystemTime::now() + Duration::from_secs(2)))
        .await
        .unwrap();
    service.shutdown().await.unwrap();

    assert!(matches!(reply, RemoteExecuteReply::Aborted), "{reply:?}");
    assert_eq!(expired_effects, 0);
    assert!(matches!(
        postcard::from_bytes::<RemoteExecuteReply>(&live).unwrap(),
        RemoteExecuteReply::Success(_)
    ));
    assert_eq!(observed(id).effects.load(Ordering::Relaxed), 1);
}

async fn wake_after_deadline(id: u64) {
    let observed = observed(id);
    tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, observed.started.notified())
        .await
        .unwrap();
    // 先使业务 future 可恢复，再推进到期时间，两者在 executor 下一次 poll 时同时就绪。
    observed.release.notify_one();
    tokio::time::advance(Duration::from_secs(2)).await;
}

#[tokio::test(start_paused = true)]
async fn normal_work_is_not_resumed_after_its_deadline() {
    let service = TaskService::new(TaskSettings::default()).unwrap();
    service.register_normal::<Probe>().unwrap();
    let id = 15_002;
    let handle = service
        .submit(
            Probe {
                id,
                wait: true,
                record: true,
            },
            InstanceTrigger::Now,
            options(),
        )
        .await
        .unwrap();
    wake_after_deadline(id).await;
    let outcome = handle.result().await.unwrap();
    service.shutdown().await.unwrap();
    assert_eq!(observed(id).effects.load(Ordering::Relaxed), 0);
    assert!(
        matches!(outcome.as_ref(), TaskOutcome::DeadlineExceeded),
        "{outcome:?}"
    );
}

async fn graph_stops_before_resuming(id: u64, stage: Stage) {
    let service = TaskService::new(TaskSettings::default()).unwrap();
    service.register_normal::<Probe>().unwrap();
    service.register_map_reduce::<GraphProbe>().unwrap();
    let handle = service
        .submit(GraphProbe { id, stage }, InstanceTrigger::Now, options())
        .await
        .unwrap();
    wake_after_deadline(id).await;
    let outcome = handle.result().await.unwrap();
    service.shutdown().await.unwrap();
    assert_eq!(observed(id).effects.load(Ordering::Relaxed), 0);
    assert!(
        matches!(outcome.as_ref(), TaskOutcome::DeadlineExceeded),
        "{outcome:?}"
    );
}

#[tokio::test(start_paused = true)]
async fn mapper_is_not_resumed_after_its_deadline() {
    graph_stops_before_resuming(15_003, Stage::Mapper).await;
}

#[tokio::test(start_paused = true)]
async fn child_is_not_resumed_after_its_deadline() {
    graph_stops_before_resuming(15_004, Stage::Child).await;
}

#[tokio::test(start_paused = true)]
async fn reducer_is_not_resumed_after_its_deadline() {
    graph_stops_before_resuming(15_005, Stage::Reducer).await;
}

#[tokio::test(start_paused = true)]
async fn inbound_work_is_not_resumed_after_its_deadline() {
    let service = Arc::new(TaskService::new(TaskSettings::default()).unwrap());
    service.register_normal::<Probe>().unwrap();
    let id = 15_006;
    let request = wire(id, true, SystemTime::now() + Duration::from_secs(1));
    let executor = service.clone();
    let running = tokio::spawn(async move { executor.accept_remote_execution(request).await });
    wake_after_deadline(id).await;
    let reply = running.await.unwrap().unwrap();
    service.shutdown().await.unwrap();
    assert_eq!(observed(id).effects.load(Ordering::Relaxed), 0);
    assert!(matches!(
        postcard::from_bytes::<RemoteExecuteReply>(&reply).unwrap(),
        RemoteExecuteReply::Aborted
    ));
}
