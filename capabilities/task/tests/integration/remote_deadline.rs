use crate::support;

use bytes::Bytes;
use kxed_task::{
    InstanceTrigger, RemoteExecuteFuture, RemoteExecuteReply, RemoteExecuteRequest, RetryPolicy,
    TaskAffinity, TaskId, TaskOptions, TaskOrigin, TaskRoute, TaskRouteAdapter, TaskService,
    TaskSettings, TaskSpec, TaskStatus,
};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use support::{gate, wait_for, EchoTask, GateTask};

type Captured = Arc<Mutex<Option<(Duration, Option<u64>)>>>;

/// 只捕获 execute_remote 收到的 deadline 与请求里的 attempt 期限，不真正转发执行，用于断言远端超时预算的计算来源。
struct CapturingAdapter {
    captured: Captured,
}

impl TaskRouteAdapter for CapturingAdapter {
    fn route(&self, _affinity: Option<&TaskAffinity>) -> TaskRoute {
        TaskRoute::Remote
    }

    fn execute_remote(
        &self,
        request: Bytes,
        deadline: Duration,
        _affinity: Option<TaskAffinity>,
    ) -> RemoteExecuteFuture {
        let request = postcard::from_bytes::<RemoteExecuteRequest>(&request).unwrap();
        *self
            .captured
            .lock()
            .unwrap_or_else(|error| error.into_inner()) =
            Some((deadline, request.attempt_deadline_unix_millis));
        let reply = RemoteExecuteReply::Success(Bytes::from_static(b"ok"));
        Box::pin(async move { Ok(Bytes::from(postcard::to_allocvec(&reply).unwrap())) })
    }
}

#[tokio::test]
async fn attempt_timeout_becomes_the_remote_deadline() {
    let captured = Arc::new(Mutex::new(None));
    let service = TaskService::with_adapter(
        TaskSettings::default(),
        Arc::new(CapturingAdapter {
            captured: captured.clone(),
        }),
    )
    .unwrap();
    service.register_normal::<EchoTask>().unwrap();
    let retry = RetryPolicy::none()
        .with_attempt_timeout(Duration::from_millis(100))
        .unwrap();
    let options = TaskOptions::default()
        .with_max_result(128)
        .with_retry(retry);
    let before = unix_millis(SystemTime::now());
    let handle = service
        .submit(EchoTask(vec![1]), InstanceTrigger::Now, options)
        .await
        .unwrap();
    wait_for(&handle, TaskStatus::Succeeded).await;
    let after = unix_millis(SystemTime::now());
    let (deadline, attempt_deadline) = captured
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .expect("execute_remote should have been called");
    assert_eq!(deadline, Duration::from_millis(100));
    let attempt_deadline = attempt_deadline.expect("the frame carries the attempt deadline");
    assert!((before + 100..=after + 100).contains(&attempt_deadline));
    service.shutdown().await.unwrap();
}

#[tokio::test]
async fn undeclared_timeout_falls_back_to_settings_default() {
    let captured = Arc::new(Mutex::new(None));
    let settings = TaskSettings::default();
    assert_eq!(settings.remote_execute_deadline, Duration::from_secs(5));
    let service = TaskService::with_adapter(
        settings,
        Arc::new(CapturingAdapter {
            captured: captured.clone(),
        }),
    )
    .unwrap();
    service.register_normal::<EchoTask>().unwrap();
    let handle = service
        .submit(
            EchoTask(vec![2]),
            InstanceTrigger::Now,
            TaskOptions::default().with_max_result(128),
        )
        .await
        .unwrap();
    wait_for(&handle, TaskStatus::Succeeded).await;
    let (deadline, attempt_deadline) = captured
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .expect("execute_remote should have been called");
    assert_eq!(deadline, Duration::from_secs(5));
    assert_eq!(attempt_deadline, None);
    service.shutdown().await.unwrap();
}

fn unix_millis(time: SystemTime) -> u64 {
    time.duration_since(UNIX_EPOCH).unwrap().as_millis() as u64
}

/// 直接构造入站请求：这几条用例断言的是接收侧的寿命与预算，不需要 coordinator。
fn execute_request(
    id: u64,
    deadline_unix_millis: Option<u64>,
    attempt_deadline_unix_millis: Option<u64>,
) -> Bytes {
    let task = GateTask {
        id,
        padding: Vec::new(),
        cooperative: false,
    };
    let request = RemoteExecuteRequest {
        kind: GateTask::KEY,
        identity: GateTask::IDENTITY.to_owned(),
        version: GateTask::VERSION,
        task_id: TaskId::from_bytes([9; 16]),
        attempt: 0,
        origin: TaskOrigin::Instance(InstanceTrigger::Now),
        context_deadline_unix_millis: deadline_unix_millis,
        idempotency_key: None,
        result_limit: 128,
        payload: Bytes::from(postcard::to_allocvec(&task).unwrap()),
        affinity: None,
        actor: None,
        attempt_deadline_unix_millis,
        trace: None,
    };
    Bytes::from(postcard::to_allocvec(&request).unwrap())
}

/// 入站远端执行必须计入 drain 记账：不计入的话 `drain_for` 在 handler 仍在跑时
/// 立刻返回 Ok，进程带着正在执行的业务副作用退出。
#[tokio::test]
async fn drain_waits_for_an_inbound_remote_handler() {
    let service = Arc::new(TaskService::new(TaskSettings::default()).unwrap());
    service.register_normal::<GateTask>().unwrap();
    let executor = service.clone();
    let running = tokio::spawn(async move {
        executor
            .accept_remote_execution(execute_request(9_401, None, None))
            .await
    });
    tokio::time::sleep(Duration::from_millis(50)).await;

    let drained = service.drain_for(Duration::from_millis(200)).await;

    assert!(drained.is_err(), "handler 仍在跑时 drain 不得报告已排空");
    gate(9_401).notify_waiters();
    let reply = running.await.unwrap().unwrap();
    assert!(matches!(
        postcard::from_bytes::<RemoteExecuteReply>(&reply).unwrap(),
        RemoteExecuteReply::Success(_)
    ));
    service.as_ref().shutdown().await.unwrap();
}

/// 没有 context deadline 的入站请求由 `remote_execute_deadline` 兜底：
/// 缺了它，coordinator 失联后 handler 会 detach 并长期占住三份额度。
#[tokio::test]
async fn an_inbound_request_without_a_context_deadline_is_bounded_by_settings() {
    let mut bounded = TaskSettings::default();
    bounded.remote_execute_deadline = Duration::from_millis(100);
    let service = TaskService::new(bounded).unwrap();
    service.register_normal::<GateTask>().unwrap();

    let reply = service
        .accept_remote_execution(execute_request(9_402, None, None))
        .await
        .unwrap();

    assert!(
        matches!(
            postcard::from_bytes::<RemoteExecuteReply>(&reply).unwrap(),
            RemoteExecuteReply::Aborted
        ),
        "兜底时限到期必须回一个「已开始执行、结果未知」的结构化 reply"
    );
    gate(9_402).notify_waiters();
    service.shutdown().await.unwrap();
}

/// 带 attempt 期限的入站请求不再被 `remote_execute_deadline` 截断：handler 跑过默认兜底仍在 attempt 期限内完成。
#[tokio::test]
async fn an_inbound_attempt_deadline_replaces_the_settings_budget() {
    let mut bounded = TaskSettings::default();
    bounded.remote_execute_deadline = Duration::from_millis(100);
    let service = Arc::new(TaskService::new(bounded).unwrap());
    service.register_normal::<GateTask>().unwrap();
    let attempt = unix_millis(SystemTime::now() + Duration::from_secs(5));
    let executor = service.clone();
    let running = tokio::spawn(async move {
        executor
            .accept_remote_execution(execute_request(9_403, None, Some(attempt)))
            .await
    });
    tokio::time::sleep(Duration::from_millis(300)).await;
    gate(9_403).notify_waiters();

    let reply = running.await.unwrap().unwrap();
    assert!(matches!(
        postcard::from_bytes::<RemoteExecuteReply>(&reply).unwrap(),
        RemoteExecuteReply::Success(_)
    ));
    service.as_ref().shutdown().await.unwrap();
}

/// context deadline 早于 attempt 期限时仍以 context deadline 截断。
#[tokio::test]
async fn the_earlier_of_context_and_attempt_deadline_bounds_the_handler() {
    let service = TaskService::new(TaskSettings::default()).unwrap();
    service.register_normal::<GateTask>().unwrap();
    let now = SystemTime::now();
    let context = unix_millis(now + Duration::from_millis(100));
    let attempt = unix_millis(now + Duration::from_secs(30));

    let reply = service
        .accept_remote_execution(execute_request(9_404, Some(context), Some(attempt)))
        .await
        .unwrap();

    assert!(matches!(
        postcard::from_bytes::<RemoteExecuteReply>(&reply).unwrap(),
        RemoteExecuteReply::Aborted
    ));
    gate(9_404).notify_waiters();
    service.shutdown().await.unwrap();
}
