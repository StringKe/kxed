use crate::support;

use kxed_task::{
    CronCancelOutcome, CronControlError, CronOwnership, CronSchedule, TaskService, TaskSettings,
};
use std::sync::Arc;
use std::time::Duration;
use support::cron::{service_with, tombstone_evicted, FixedPlacement, PeerPlacement};
use support::{options, settle, EchoTask};

/// tombstone 容量与 `cron_schedules` 同源：两条 schedule 的进程只记得住两条
/// 取消记录，第三条取消必须逐出一条旧的。
fn settings() -> TaskSettings {
    let mut settings = TaskSettings::default();
    settings.cron_schedules = 2;
    settings.cron_occurrences = 8;
    settings.result_ttl = Duration::from_millis(1);
    settings.admission_deadline = Duration::from_millis(200);
    settings.control_deadline = Some(Duration::from_millis(200));
    settings.cron_resume_fence = Duration::from_secs(600);
    settings
}

fn hourly() -> CronSchedule {
    CronSchedule::parse("0 0 * * * * *").unwrap()
}

async fn cancel_seed(service: &TaskService, seed: u8) {
    let handle = service
        .schedule_cron(EchoTask(vec![seed]), hourly(), options(128))
        .await
        .unwrap();
    assert_eq!(handle.cancel().await.unwrap(), CronCancelOutcome::Cancelled);
}

/// 已经 settle 的 tombstone 只剩「挡住旧代次重宣告」这一个作用，还在 pending
/// 的那条却是一轮没收敛的取消的唯一凭据：逐出顺序必须先 passive 后 pending，
/// 否则容量压力会把正在重试的取消直接抹掉。
#[tokio::test(start_paused = true)]
async fn a_full_store_evicts_settled_tombstones_before_pending_ones() {
    let holder = Arc::new(service_with(
        settings(),
        FixedPlacement::new(CronOwnership::Unavailable),
    ));
    holder.register_normal::<EchoTask>().unwrap();
    let placement = PeerPlacement::new(holder.clone(), CronOwnership::Owned);
    let service = service_with(settings(), placement.clone());
    service.register_normal::<EchoTask>().unwrap();

    // 第一条取消送不到对端，留下一条 pending tombstone。
    placement.set_reachable(false);
    let pending = service
        .schedule_cron(EchoTask(vec![1]), hourly(), options(128))
        .await
        .unwrap();
    assert_eq!(
        pending.cancel().await.unwrap_err(),
        CronControlError::Unavailable
    );
    placement.set_reachable(true);
    cancel_seed(&service, 2).await;
    settle().await;
    assert_eq!(tombstone_evicted(&service.render_metrics(), "passive"), 0);
    assert_eq!(tombstone_evicted(&service.render_metrics(), "pending"), 0);

    cancel_seed(&service, 3).await;
    settle().await;
    assert_eq!(
        tombstone_evicted(&service.render_metrics(), "passive"),
        1,
        "容量满时先逐出已经 settle 的那条"
    );
    assert_eq!(
        tombstone_evicted(&service.render_metrics(), "pending"),
        0,
        "还在重试的取消不得被容量压力抹掉"
    );

    service.shutdown().await.unwrap();
    holder.as_ref().shutdown().await.unwrap();
}

/// L2：tombstone 被逐出之后，同代次的重宣告会重新落地。这是有界存量换来的
/// 已知丢失条件，不是缺陷，但必须在合同里可复现。
#[tokio::test(start_paused = true)]
async fn an_evicted_tombstone_lets_the_same_generation_land_again() {
    let placement = PeerPlacement::detached(CronOwnership::Owned);
    let service = service_with(settings(), placement.clone());
    service.register_normal::<EchoTask>().unwrap();

    let handle = service
        .schedule_cron(EchoTask(vec![4]), hourly(), options(128))
        .await
        .unwrap();
    let template = placement.last_announced();
    assert_eq!(handle.cancel().await.unwrap(), CronCancelOutcome::Cancelled);
    // 被取消的代次立刻重宣告：tombstone 还在，必须挡住。
    service.accept_cron_admit(template.clone()).await.unwrap();
    assert!(service
        .lookup_schedule::<EchoTask>(handle.id())
        .await
        .is_err());

    // 另外两条取消把这条 tombstone 挤出有界存量。
    cancel_seed(&service, 5).await;
    cancel_seed(&service, 6).await;
    settle().await;
    assert!(tombstone_evicted(&service.render_metrics(), "passive") >= 1);

    service.accept_cron_admit(template).await.unwrap();
    assert!(
        service
            .lookup_schedule::<EchoTask>(handle.id())
            .await
            .is_ok(),
        "tombstone 被逐出之后旧代次会重新落地，这是 L2"
    );

    service.shutdown().await.unwrap();
}
