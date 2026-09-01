mod support;

use bytes::Bytes;
use kxed_task::{
    InstanceTrigger, RemoteExecuteFuture, RemoteExecuteReply, RetryPolicy, TaskOptions, TaskRoute,
    TaskRouteAdapter, TaskService, TaskSettings, TaskStatus,
};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use support::{wait_for, EchoTask};

/// 只捕获 execute_remote 收到的 deadline，不真正转发执行，用于断言远端超时预算的计算来源。
struct CapturingAdapter {
    captured: Arc<Mutex<Option<Duration>>>,
}

impl TaskRouteAdapter for CapturingAdapter {
    fn route(&self) -> TaskRoute {
        TaskRoute::Remote
    }

    fn execute_remote(&self, _request: Bytes, deadline: Duration) -> RemoteExecuteFuture {
        *self
            .captured
            .lock()
            .unwrap_or_else(|error| error.into_inner()) = Some(deadline);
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
    let options = TaskOptions::new(128).unwrap().with_retry(retry);
    let handle = service
        .submit(EchoTask(vec![1]), InstanceTrigger::Now, options)
        .await
        .unwrap();
    wait_for(&handle, TaskStatus::Succeeded).await;
    let deadline = captured
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .expect("execute_remote should have been called");
    assert_eq!(deadline, Duration::from_millis(100));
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
            TaskOptions::new(128).unwrap(),
        )
        .await
        .unwrap();
    wait_for(&handle, TaskStatus::Succeeded).await;
    let deadline = captured
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .expect("execute_remote should have been called");
    assert_eq!(deadline, Duration::from_secs(5));
    service.shutdown().await.unwrap();
}
