use crate::support;

use bytes::Bytes;
use kxed_task::{
    CronSchedule, CronScheduleError, InstanceTrigger, RemoteExecuteReply, RemoteExecuteRequest,
    RemoteRejection, ResultReadError, TaskId, TaskOrigin, TaskOutcome, TaskService, TaskSettings,
    TaskSpec, TaskStatus, TaskSubmitError,
};
use std::future::Future;
use std::pin::Pin;
use std::task::{Context, Waker};
use std::time::Duration;
use support::{gate, options, settle, wait_for, EchoTask, GateTask};

fn settings() -> TaskSettings {
    let mut settings = TaskSettings::default();
    settings.admission_deadline = Duration::from_secs(1);
    settings.result_ttl = Duration::from_secs(5);
    settings
}

fn blocked(id: u64) -> GateTask {
    GateTask {
        id,
        padding: Vec::new(),
        cooperative: false,
    }
}

fn poll_pending<F: Future>(future: Pin<&mut F>) {
    assert!(future
        .poll(&mut Context::from_waker(Waker::noop()))
        .is_pending());
}

async fn root_deadline(scheduled: bool) {
    let mut limits = settings();
    limits.ready_items = 1;
    limits.scheduled_items = 1;
    let service = TaskService::new(limits).unwrap();
    service.register_normal::<GateTask>().unwrap();
    service.register_normal::<EchoTask>().unwrap();
    let trigger = if scheduled {
        InstanceTrigger::after(Duration::from_secs(100)).unwrap()
    } else {
        InstanceTrigger::Now
    };
    let first = service
        .submit(blocked(97_001), trigger.clone(), options(128))
        .await
        .unwrap();
    if !scheduled {
        wait_for(&first, TaskStatus::Running).await;
    }
    let mut candidate = Box::pin(service.submit(EchoTask(vec![2]), trigger.clone(), options(128)));
    poll_pending(candidate.as_mut());
    tokio::time::advance(Duration::from_secs(2)).await;
    first.cancel().await.unwrap();
    let result = candidate.await;
    let timed_out = matches!(result, Err(TaskSubmitError::AdmissionTimeout));
    if let Ok(handle) = result {
        handle.cancel().await.unwrap();
    }
    let recovery = service
        .submit(EchoTask(vec![3]), trigger, options(128))
        .await
        .unwrap();
    if scheduled {
        recovery.cancel().await.unwrap();
    } else {
        assert_eq!(
            recovery.result().await.unwrap().as_ref(),
            &TaskOutcome::Succeeded(vec![3])
        );
    }
    service.shutdown().await.unwrap();
    assert!(
        timed_out,
        "expired admission accepted a root when capacity became available"
    );
}

#[tokio::test(start_paused = true)]
async fn expired_ready_admission_cannot_accept_newly_released_capacity() {
    root_deadline(false).await;
}

#[tokio::test(start_paused = true)]
async fn expired_scheduled_admission_cannot_accept_newly_released_capacity() {
    root_deadline(true).await;
}

#[tokio::test(start_paused = true)]
async fn expired_result_reservation_cannot_accept_capacity_after_retention_expires() {
    let mut limits = settings();
    limits.result_items = 1;
    let service = TaskService::new(limits).unwrap();
    service.register_normal::<EchoTask>().unwrap();
    let first = service
        .submit(EchoTask(vec![1]), InstanceTrigger::Now, options(128))
        .await
        .unwrap();
    first.result().await.unwrap();
    let mut candidate =
        Box::pin(service.submit(EchoTask(vec![2]), InstanceTrigger::Now, options(128)));
    poll_pending(candidate.as_mut());
    tokio::time::advance(Duration::from_secs(6)).await;
    settle().await;
    assert_eq!(first.result().await, Err(ResultReadError::ResultExpired));
    let result = candidate.await;
    let timed_out = matches!(result, Err(TaskSubmitError::AdmissionTimeout));
    if let Ok(handle) = result {
        handle.result().await.unwrap();
        tokio::time::advance(Duration::from_secs(6)).await;
        settle().await;
    }
    let recovery = service
        .submit(EchoTask(vec![3]), InstanceTrigger::Now, options(128))
        .await
        .unwrap();
    assert_eq!(
        recovery.result().await.unwrap().as_ref(),
        &TaskOutcome::Succeeded(vec![3])
    );
    service.shutdown().await.unwrap();
    assert!(
        timed_out,
        "expired admission reserved a result and executed new work"
    );
}

#[tokio::test(start_paused = true)]
async fn expired_cron_admission_cannot_create_a_schedule_when_a_slot_is_released() {
    let mut limits = settings();
    limits.cron_schedules = 1;
    let service = TaskService::new(limits).unwrap();
    service.register_normal::<EchoTask>().unwrap();
    let schedule = CronSchedule::parse("0 0 0 1 1 * *").unwrap();
    let first = service
        .schedule_cron(EchoTask(vec![1]), schedule.clone(), options(128))
        .await
        .unwrap();
    let mut candidate =
        Box::pin(service.schedule_cron(EchoTask(vec![2]), schedule.clone(), options(128)));
    poll_pending(candidate.as_mut());
    tokio::time::advance(Duration::from_secs(2)).await;
    first.cancel().await.unwrap();
    let result = candidate.await;
    let timed_out = matches!(result, Err(CronScheduleError::AdmissionTimeout));
    if let Ok(handle) = result {
        handle.cancel().await.unwrap();
    }
    let recovery = service
        .schedule_cron(EchoTask(vec![2]), schedule, options(128))
        .await
        .unwrap();
    recovery.cancel().await.unwrap();
    service.shutdown().await.unwrap();
    assert!(
        timed_out,
        "expired admission created an active Cron schedule"
    );
}

fn wire<T: TaskSpec>(task: &T, id: u8) -> Bytes {
    let request = RemoteExecuteRequest {
        kind: T::KIND,
        identity: T::IDENTITY.to_owned(),
        version: T::VERSION,
        task_id: TaskId::from_bytes([id; 16]),
        attempt: 0,
        origin: TaskOrigin::Instance(InstanceTrigger::Now),
        context_deadline_unix_millis: None,
        idempotency_key: None,
        result_limit: 128,
        payload: Bytes::from(postcard::to_allocvec(task).unwrap()),
        affinity: None,
        actor: None,
        attempt_deadline_unix_millis: None,
    };
    Bytes::from(postcard::to_allocvec(&request).unwrap())
}

#[tokio::test(start_paused = true)]
async fn expired_remote_admission_cannot_execute_when_a_running_slot_is_released() {
    let mut limits = settings();
    limits.remote_running_concurrency = Some(1);
    let service = TaskService::new(limits).unwrap();
    service.register_normal::<GateTask>().unwrap();
    service.register_normal::<EchoTask>().unwrap();
    let first = tokio::spawn({
        let service = service.clone();
        async move {
            service
                .accept_remote_execution(wire(&blocked(97_002), 1))
                .await
                .unwrap()
        }
    });
    settle().await;
    assert_eq!(service.queue_depth(), 1);
    // 入站准入不排队：没有运行位时立即 Busy，之后释放的运行位不会被它拿走。
    let candidate = service
        .accept_remote_execution(wire(&EchoTask(vec![2]), 2))
        .await
        .unwrap();
    gate(97_002).notify_one();
    let first: RemoteExecuteReply = postcard::from_bytes(&first.await.unwrap()).unwrap();
    assert!(matches!(first, RemoteExecuteReply::Success(_)));
    let result: RemoteExecuteReply = postcard::from_bytes(&candidate).unwrap();
    let recovery = service
        .accept_remote_execution(wire(&EchoTask(vec![3]), 3))
        .await
        .unwrap();
    let recovery: RemoteExecuteReply = postcard::from_bytes(&recovery).unwrap();
    assert!(matches!(recovery, RemoteExecuteReply::Success(_)));
    service.shutdown().await.unwrap();
    assert!(
        matches!(result, RemoteExecuteReply::Rejected(RemoteRejection::Busy)),
        "expired inbound admission executed a Task: {result:?}"
    );
}

#[tokio::test(start_paused = true)]
async fn expired_idempotency_admission_releases_its_reservation_for_a_fresh_retry() {
    let mut limits = settings();
    limits.idempotency_items = 1;
    let service = TaskService::new(limits).unwrap();
    service.register_normal::<EchoTask>().unwrap();
    let keyed =
        |key| options(128).with_idempotency_key(kxed_task::IdempotencyKey::new(key).unwrap());
    let first = service
        .submit(EchoTask(vec![1]), InstanceTrigger::Now, keyed("held"))
        .await
        .unwrap();
    first.result().await.unwrap();
    let mut candidate =
        Box::pin(service.submit(EchoTask(vec![2]), InstanceTrigger::Now, keyed("waiting")));
    poll_pending(candidate.as_mut());
    tokio::time::advance(Duration::from_secs(6)).await;
    settle().await;
    assert_eq!(first.result().await, Err(ResultReadError::ResultExpired));
    let result = candidate.await;
    let timed_out = matches!(result, Err(TaskSubmitError::AdmissionTimeout));
    let recovery = service
        .submit(EchoTask(vec![2]), InstanceTrigger::Now, keyed("waiting"))
        .await
        .unwrap();
    assert_eq!(
        recovery.result().await.unwrap().as_ref(),
        &TaskOutcome::Succeeded(vec![2])
    );
    service.shutdown().await.unwrap();
    assert!(
        timed_out,
        "expired submission claimed an idempotency record"
    );
}
