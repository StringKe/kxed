use crate::support;

use kxed_task::{
    IdempotencyKey, InstanceTrigger, RetryPolicy, TaskControlError, TaskOutcome, TaskService,
    TaskSettings,
};
use std::sync::Arc;
use std::time::Duration;
use support::{gate, options, settle, FlakyTask, GateTask};

/// `control_deadline` 故意收得很紧：它只该约束无参 `drain` / `shutdown`，
/// 不该二次截断 lifecycle 传进来的退出窗口。
fn settings() -> TaskSettings {
    let mut settings = TaskSettings::default();
    settings.control_deadline = Some(Duration::from_millis(50));
    settings.admission_deadline = Duration::from_millis(200);
    settings
}

fn gate_task(id: u64) -> GateTask {
    GateTask {
        id,
        padding: Vec::new(),
        cooperative: false,
    }
}

/// drain 的预算是 lifecycle 给的绝对窗口。用 `control_deadline` 截断它，
/// 会让滚动重启在窗口还剩十几秒时就把在跑的 Task 判成超时。
#[tokio::test]
async fn drain_uses_the_lifecycle_window_not_the_control_timeout() {
    let service = Arc::new(TaskService::new(settings()).unwrap());
    service.register_normal::<GateTask>().unwrap();
    let handle = service
        .submit(gate_task(9_200), InstanceTrigger::Now, options(128))
        .await
        .unwrap();
    settle().await;
    tokio::spawn(async {
        tokio::time::sleep(Duration::from_millis(200)).await;
        gate(9_200).notify_waiters();
    });

    service
        .drain_for(Duration::from_secs(3))
        .await
        .expect("drain 必须用调用方给的窗口等待在跑的 Task");

    assert_eq!(
        handle.result().await.unwrap().as_ref(),
        &TaskOutcome::Succeeded(0)
    );
    service.as_ref().shutdown().await.unwrap();
}

/// drain 只结算「到期时刻已经越过本次退出窗口」的定时项。窗口内到期的仍然
/// 照常执行，否则一次滚动重启会把所有近期定时任务连坐取消。
#[tokio::test]
async fn scheduled_work_inside_the_window_still_runs_and_beyond_it_is_cancelled() {
    let service = Arc::new(TaskService::new(settings()).unwrap());
    service.register_normal::<GateTask>().unwrap();
    let soon = service
        .submit(
            gate_task(9_201),
            InstanceTrigger::after(Duration::from_millis(200)).unwrap(),
            options(128),
        )
        .await
        .unwrap();
    let far = service
        .submit(
            gate_task(9_202),
            InstanceTrigger::after(Duration::from_secs(30)).unwrap(),
            options(128),
        )
        .await
        .unwrap();
    settle().await;
    tokio::spawn(async {
        tokio::time::sleep(Duration::from_millis(300)).await;
        gate(9_201).notify_waiters();
    });

    service.drain_for(Duration::from_secs(3)).await.unwrap();

    assert_eq!(
        soon.result().await.unwrap().as_ref(),
        &TaskOutcome::Succeeded(0),
        "窗口内到期的定时项必须照常执行"
    );
    assert_eq!(
        far.result().await.unwrap().as_ref(),
        &TaskOutcome::Cancelled,
        "越过退出窗口才到期的定时项必须在 drain 时就结算掉"
    );
    service.as_ref().shutdown().await.unwrap();
}

/// retry 是同一个 Task 的后续 attempt，不是新提交。drain 期间拒绝它，会让
/// 每次滚动重启都把带 retry 的 Task 判成不可重试而落成失败。
#[tokio::test]
async fn a_retry_scheduled_before_drain_still_runs_during_drain() {
    let service = Arc::new(TaskService::new(settings()).unwrap());
    service.register_normal::<FlakyTask>().unwrap();
    let retry = RetryPolicy::fixed(2, Duration::from_millis(300))
        .unwrap()
        .with_retryable_failures(&[kxed_task::RetryableFailure::Business])
        .unwrap();
    let handle = service
        .submit(
            FlakyTask { fail_before: 1 },
            InstanceTrigger::Now,
            options(128)
                .with_retry(retry)
                .with_idempotency_key(IdempotencyKey::new("drain-retry").unwrap()),
        )
        .await
        .unwrap();
    settle().await;

    service.drain_for(Duration::from_secs(3)).await.unwrap();

    assert_eq!(
        handle.result().await.unwrap().as_ref(),
        &TaskOutcome::Succeeded(1),
        "drain 期间 retry 必须继续被接纳并执行"
    );
    service.as_ref().shutdown().await.unwrap();
}

/// 下一次 attempt 晚于退出窗口的 retry 在这个进程上不会再执行，drain 开始时就结算，不把 drain 拖到超时。
#[tokio::test]
async fn a_retry_due_after_the_window_is_cancelled_when_the_drain_starts() {
    let service = Arc::new(TaskService::new(settings()).unwrap());
    service.register_normal::<FlakyTask>().unwrap();
    let retry = RetryPolicy::fixed(2, Duration::from_secs(30))
        .unwrap()
        .with_retryable_failures(&[kxed_task::RetryableFailure::Business])
        .unwrap();
    let handle = service
        .submit(
            FlakyTask { fail_before: 1 },
            InstanceTrigger::Now,
            options(128)
                .with_retry(retry)
                .with_idempotency_key(IdempotencyKey::new("drain-late-retry").unwrap()),
        )
        .await
        .unwrap();
    settle().await;

    service
        .drain_for(Duration::from_secs(1))
        .await
        .expect("窗口外的 retry 不能占住 drain");

    assert_eq!(
        handle.result().await.unwrap().as_ref(),
        &TaskOutcome::Cancelled
    );
    service.as_ref().shutdown().await.unwrap();
}

/// drain 超时只返回无字段的 `Timeout`，在途工作的构成要能从日志读到。
#[tokio::test]
async fn a_drain_timeout_logs_the_work_still_in_flight() {
    let logs = support::logs::Logs::new("kxed_task::runtime");
    let _scope = tracing::subscriber::set_default(logs.clone());
    kxed_core::testing::pin_callsite_interest();
    let service = Arc::new(TaskService::new(settings()).unwrap());
    service.register_normal::<GateTask>().unwrap();
    service
        .submit(gate_task(9_203), InstanceTrigger::Now, options(128))
        .await
        .unwrap();
    settle().await;

    assert_eq!(
        service.drain_for(Duration::from_millis(100)).await,
        Err(TaskControlError::Timeout)
    );

    let entries = logs.take();
    let (_, fields) = entries
        .iter()
        .find(|(_, fields)| {
            fields
                .get("message")
                .is_some_and(|message| message == "Task drain timed out with work still in flight")
        })
        .expect("drain timeout must be logged");
    assert_eq!(fields["running"], "1");
    gate(9_203).notify_waiters();
    let _ = service.as_ref().shutdown().await;
}
