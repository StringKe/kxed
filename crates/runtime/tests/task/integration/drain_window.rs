use crate::support;

use kxed_runtime::task::{RetryPolicy, TaskControlError, TaskOutcome, TaskService, TaskSettings};
use std::sync::Arc;
use std::time::Duration;
use support::{gate, settle, FlakyTask, GateTask};

/// 收紧 `control_timeout`：该配置仅约束无参 `drain` 与 `shutdown`，不截断调用方显式传入的退出窗口。
fn settings() -> TaskSettings {
    let mut settings = TaskSettings::default();
    settings.control_timeout = Some(Duration::from_millis(50));
    settings.admission_timeout = Duration::from_millis(200);
    settings
}

fn gate_task(id: u64) -> GateTask {
    GateTask {
        id,
        padding: Vec::new(),
        cooperative: false,
    }
}

/// `drain_for` 按调用方传入的退出窗口等待在途任务，不受 `control_timeout` 截断。
#[tokio::test]
async fn drain_uses_the_lifecycle_window_not_the_control_timeout() {
    let service = Arc::new(TaskService::new(settings()).unwrap());
    service.register_normal::<GateTask>().unwrap();
    let handle = service
        .submit(gate_task(9_200))
        .max_result(128)
        .await
        .unwrap();
    settle().await;
    tokio::spawn(async {
        tokio::time::sleep(Duration::from_millis(200)).await;
        gate(9_200).open();
    });

    service
        .drain_for(Duration::from_secs(3))
        .await
        .expect("drain 必须用调用方给的窗口等待在跑的 Task");

    assert_eq!(
        handle.outcome().await.unwrap().as_ref(),
        &TaskOutcome::Succeeded(0)
    );
    service.as_ref().shutdown().await.unwrap();
}

/// `drain_for` 仅取消到期时刻晚于退出窗口的定时任务，窗口内到期的定时任务照常执行。
#[tokio::test]
async fn scheduled_work_inside_the_window_still_runs_and_beyond_it_is_cancelled() {
    let service = Arc::new(TaskService::new(settings()).unwrap());
    service.register_normal::<GateTask>().unwrap();
    let soon = service
        .submit(gate_task(9_201))
        .after(Duration::from_millis(200))
        .max_result(128)
        .await
        .unwrap();
    let far = service
        .submit(gate_task(9_202))
        .after(Duration::from_secs(30))
        .max_result(128)
        .await
        .unwrap();
    settle().await;
    tokio::spawn(async {
        tokio::time::sleep(Duration::from_millis(300)).await;
        gate(9_201).open();
    });

    service.drain_for(Duration::from_secs(3)).await.unwrap();

    assert_eq!(
        soon.outcome().await.unwrap().as_ref(),
        &TaskOutcome::Succeeded(0),
        "窗口内到期的定时项必须照常执行"
    );
    assert_eq!(
        far.outcome().await.unwrap().as_ref(),
        &TaskOutcome::Cancelled,
        "越过退出窗口才到期的定时项必须在 drain 时就结算掉"
    );
    service.as_ref().shutdown().await.unwrap();
}

/// 重试属于已接纳任务的后续 attempt，窗口内到期的重试在排空期间继续执行。
#[tokio::test]
async fn a_retry_scheduled_before_drain_still_runs_during_drain() {
    let service = Arc::new(TaskService::new(settings()).unwrap());
    service.register_normal::<FlakyTask>().unwrap();
    let retry = RetryPolicy::fixed(2, Duration::from_millis(300)).idempotent();
    let handle = service
        .submit(FlakyTask { fail_before: 1 })
        .max_result(128)
        .retry(retry)
        .key("drain-retry")
        .await
        .unwrap();
    settle().await;

    service.drain_for(Duration::from_secs(3)).await.unwrap();

    assert_eq!(
        handle.outcome().await.unwrap().as_ref(),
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
    let retry = RetryPolicy::fixed(2, Duration::from_secs(30)).idempotent();
    let handle = service
        .submit(FlakyTask { fail_before: 1 })
        .max_result(128)
        .retry(retry)
        .key("drain-late-retry")
        .await
        .unwrap();
    settle().await;

    service
        .drain_for(Duration::from_secs(1))
        .await
        .expect("窗口外的 retry 不能占住 drain");

    assert_eq!(
        handle.outcome().await.unwrap().as_ref(),
        &TaskOutcome::Cancelled
    );
    service.as_ref().shutdown().await.unwrap();
}

/// drain 超时只返回无字段的 `Timeout`，在途工作的构成要能从日志读到。
#[tokio::test]
async fn a_drain_timeout_logs_the_work_still_in_flight() {
    let logs = support::logs::Logs::new("kxed_runtime::task::runtime");
    let _scope = tracing::subscriber::set_default(logs.clone());
    kxed_core::testing::pin_callsite_interest();
    let service = Arc::new(TaskService::new(settings()).unwrap());
    service.register_normal::<GateTask>().unwrap();
    service
        .submit(gate_task(9_203))
        .max_result(128)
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
    gate(9_203).open();
    let _ = service.as_ref().shutdown().await;
}
