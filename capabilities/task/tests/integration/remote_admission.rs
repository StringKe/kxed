use crate::support;

use bytes::Bytes;
use kxed_core::testing::{EVENT_LIMIT, UNTESTED_LEASE};
use kxed_task::{
    InstanceTrigger, RemoteExecuteFuture, RemoteExecuteReply, RemoteExecuteRequest,
    RemoteRejection, TaskAffinity, TaskFailure, TaskId, TaskOptions, TaskOrigin, TaskOutcome,
    TaskRoute, TaskRouteAdapter, TaskService, TaskSettings, TaskSpec,
};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;
use support::{gate, settle, EchoTask, GateTask};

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
        kind: T::KEY,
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
        attempt_deadline_unix_millis: None,
        trace: None,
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
    gate(9_100).open();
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

/// 额度用尽时立即拒绝而不是等到 admission_deadline，否则同一 session 的其他 kind 会被这次 ask 占着排队。
#[tokio::test]
async fn a_remote_execution_without_capacity_is_rejected_immediately() {
    let mut config = settings(1, 64 * 1024);
    config.admission_deadline = UNTESTED_LEASE;
    let service = Arc::new(
        TaskService::with_adapter_and_placement(
            config,
            kxed_task::InstalledTaskAdapter::local().inner(),
            Arc::new(kxed_task::LocalCronPlacement),
        )
        .unwrap(),
    );
    service.register_normal::<GateTask>().unwrap();
    let held = service.clone();
    let wire = request(
        &GateTask {
            id: 9_103,
            padding: Vec::new(),
            cooperative: false,
        },
        0,
    );
    let running = tokio::spawn(async move { reply(&held, wire).await });
    settle().await;

    // 占着额度的那条在 gate 打开前不会结束，admission 期限又远长于守护上限：拿到回复只能是立即拒绝。
    let second = tokio::time::timeout(
        EVENT_LIMIT,
        reply(
            &service,
            request(
                &GateTask {
                    id: 9_104,
                    padding: Vec::new(),
                    cooperative: false,
                },
                0,
            ),
        ),
    )
    .await
    .expect("rejected without waiting for capacity or the admission deadline");

    assert!(matches!(
        second,
        RemoteExecuteReply::Rejected(RemoteRejection::Busy)
    ));
    gate(9_103).open();
    assert!(matches!(
        running.await.unwrap(),
        RemoteExecuteReply::Success(_)
    ));
    service.as_ref().shutdown().await.unwrap();
}

/// 与 `TaskControlRequest` 字段顺序一致的 wire 镜像。
#[derive(serde::Serialize)]
struct ControlRequest {
    task_id: TaskId,
    kind: u64,
    identity: String,
    version: u32,
    wait_millis: u32,
}

/// 未终态 Task 的 Result long poll 有并发上限：超出的请求立即得到 `Pending`，不占满 session 的 ask 槽。
#[tokio::test]
async fn result_long_polls_beyond_the_limit_return_pending_immediately() {
    let service = TaskService::new(TaskSettings::default()).unwrap();
    service.register_normal::<GateTask>().unwrap();
    let handle = service
        .submit(
            GateTask {
                id: 9_105,
                padding: Vec::new(),
                cooperative: false,
            },
            InstanceTrigger::Now,
            support::options(128),
        )
        .await
        .unwrap();
    support::wait_for(&handle, kxed_task::TaskStatus::Running).await;
    let wire = Bytes::from(
        postcard::to_allocvec(&ControlRequest {
            task_id: handle.id(),
            kind: GateTask::KEY,
            identity: GateTask::IDENTITY.to_owned(),
            version: GateTask::VERSION,
            wait_millis: 5_000,
        })
        .unwrap(),
    );
    let polls = (0..64)
        .map(|_| {
            let service = service.clone();
            let wire = wire.clone();
            tokio::spawn(async move {
                service
                    .accept_task_control(kxed_task::TaskControlOp::Result, wire)
                    .await
            })
        })
        .collect::<Vec<_>>();
    tokio::time::sleep(Duration::from_millis(300)).await;
    let returned = polls.iter().filter(|poll| poll.is_finished()).count();
    assert!(returned >= 32, "只有 {returned} 个超限 long poll 立即返回");
    let metrics = service.render_metrics();
    let rejected = metrics
        .lines()
        .find_map(|line| {
            line.strip_prefix("kxed_task_control_rejected_total{reason=\"result_polls\"} ")
        })
        .and_then(|value| value.parse::<usize>().ok())
        .unwrap();
    assert!(rejected >= 32, "名额用尽的 long poll 只计了 {rejected} 次");
    gate(9_105).open();
    for poll in polls {
        poll.await.unwrap().unwrap();
    }
    service.shutdown().await.unwrap();
}

/// 亲和目标永远以 `Busy` 拒收，记录发送次数。
#[derive(Default)]
struct BusyAffineAdapter(AtomicUsize);

impl TaskRouteAdapter for BusyAffineAdapter {
    fn route(&self, _affinity: Option<&TaskAffinity>) -> TaskRoute {
        TaskRoute::Affine
    }

    fn execute_remote(
        &self,
        _request: Bytes,
        _deadline: Duration,
        _affinity: Option<TaskAffinity>,
    ) -> RemoteExecuteFuture {
        self.0.fetch_add(1, Ordering::AcqRel);
        let busy = RemoteExecuteReply::Rejected(RemoteRejection::Busy);
        let wire = Bytes::from(postcard::to_allocvec(&busy).unwrap());
        Box::pin(async move { Ok(wire) })
    }
}

/// 亲和目标容量不足时不回落本机：本机没有这个 key 的实体，attempt 计入 `affinity_unavailable`，按确定未执行交给 `RetryPolicy`。
#[tokio::test]
async fn an_affine_target_that_is_busy_does_not_fall_back_locally() {
    let adapter = Arc::new(BusyAffineAdapter::default());
    let service = TaskService::with_adapter(TaskSettings::default(), adapter.clone()).unwrap();
    service.register_normal::<EchoTask>().unwrap();
    let options = TaskOptions::default()
        .with_max_result(128)
        .with_affinity(TaskAffinity::new("kxed.room", b"room-7".to_vec()).unwrap());
    let handle = service
        .submit(EchoTask(vec![7]), InstanceTrigger::Now, options)
        .await
        .unwrap();

    assert_eq!(
        handle.result().await.unwrap().as_ref(),
        &TaskOutcome::Failed(TaskFailure::NotExecuted { attempt: 0 }),
    );
    assert_eq!(adapter.0.load(Ordering::Acquire), 1);
    let metrics = service.render_metrics();
    let lines = metrics.lines().collect::<Vec<_>>();
    assert!(lines.contains(&"kxed_task_remote_execute_total{outcome=\"affinity_unavailable\"} 1"));
    assert!(lines.contains(&"kxed_task_remote_execute_total{outcome=\"fallback\"} 0"));
    service.shutdown().await.unwrap();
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
        attempt_deadline_unix_millis: None,
        trace: None,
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
