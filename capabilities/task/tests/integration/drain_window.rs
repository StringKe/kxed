use crate::support;

use kxed_task::{
    IdempotencyKey, InstanceTrigger, RetryPolicy, TaskOutcome, TaskService, TaskSettings,
};
use std::sync::Arc;
use std::time::Duration;
use support::{gate, options, settle, FlakyTask, GateTask};

/// `control_deadline` 故意收得很紧：它只该约束无参 `drain` / `shutdown`，
/// 不该二次截断 lifecycle 传进来的退出窗口。
fn settings() -> TaskSettings {
    let mut settings = TaskSettings::default();
    settings.control_deadline = Duration::from_millis(50);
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
    let retry = RetryPolicy::fixed(2, Duration::from_millis(300)).unwrap();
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
