use crate::support;

use kxed_runtime::task::{
    CronCancelOutcome, CronControlError, CronOwnership, CronSchedule, TaskService, TaskSettings,
};
use std::sync::Arc;
use std::time::Duration;
use support::cron::{service_with, tombstone_evictions, FixedPlacement, PeerPlacement};
use support::{settle, EchoTask};

/// 取消墓碑容量与 `cron_schedules` 一致：上限为 2 时，第 3 次取消会逐出一条先前的墓碑。
fn settings() -> TaskSettings {
    let mut settings = TaskSettings::default();
    settings.cron_schedules = 2;
    settings.cron_occurrences = 8;
    settings.result_ttl = Duration::from_millis(1);
    settings.admission_timeout = Duration::from_millis(200);
    settings.control_timeout = Some(Duration::from_millis(200));
    settings.cron_resume_fence = Duration::from_secs(600);
    settings
}

fn hourly() -> CronSchedule {
    CronSchedule::parse("0 0 * * * * *").unwrap()
}

async fn cancel_seed(service: &TaskService, seed: u8) {
    let handle = service
        .schedule_cron(hourly(), EchoTask(vec![seed]))
        .await
        .unwrap();
    assert_eq!(handle.cancel().await.unwrap(), CronCancelOutcome::Cancelled);
}

/// 已收敛的 passive 墓碑仅用于拦截低代次重宣告，而 pending 墓碑承载尚未完成跨进程确认的取消。
/// 容量满时优先逐出 passive 墓碑，保留仍在后台重试的 pending 取消。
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
        .schedule_cron(hourly(), EchoTask(vec![1]))
        .await
        .unwrap();
    assert_eq!(
        pending.cancel().await.unwrap_err(),
        CronControlError::Unavailable
    );
    placement.set_reachable(true);
    cancel_seed(&service, 2).await;
    settle().await;
    assert_eq!(tombstone_evictions(&service.render_metrics(), "passive"), 0);
    assert_eq!(tombstone_evictions(&service.render_metrics(), "pending"), 0);

    cancel_seed(&service, 3).await;
    settle().await;
    assert_eq!(
        tombstone_evictions(&service.render_metrics(), "passive"),
        1,
        "容量满时先逐出已经 settle 的那条"
    );
    assert_eq!(
        tombstone_evictions(&service.render_metrics(), "pending"),
        0,
        "还在重试的取消不得被容量压力抹掉"
    );

    service.shutdown().await.unwrap();
    holder.as_ref().shutdown().await.unwrap();
}

/// 墓碑因容量上限被逐出后，同一代次的重宣告可重新落地，验证有界墓碑存量的边界契约。
#[tokio::test(start_paused = true)]
async fn an_evicted_tombstone_lets_the_same_generation_land_again() {
    let placement = PeerPlacement::detached(CronOwnership::Owned);
    let service = service_with(settings(), placement.clone());
    service.register_normal::<EchoTask>().unwrap();

    let handle = service
        .schedule_cron(hourly(), EchoTask(vec![4]))
        .await
        .unwrap();
    let template = placement.last_announced();
    assert_eq!(handle.cancel().await.unwrap(), CronCancelOutcome::Cancelled);
    // 被取消的代次立刻重宣告：tombstone 还在，必须挡住。
    service.accept_cron_admit(template.clone()).await.unwrap();
    assert!(service.lookup_cron::<EchoTask>(handle.id()).await.is_err());

    // 另外两条取消把这条 tombstone 挤出有界存量。
    cancel_seed(&service, 5).await;
    cancel_seed(&service, 6).await;
    settle().await;
    assert!(tombstone_evictions(&service.render_metrics(), "passive") >= 1);

    service.accept_cron_admit(template).await.unwrap();
    assert!(
        service.lookup_cron::<EchoTask>(handle.id()).await.is_ok(),
        "墓碑被逐出后同代次重宣告会重新落地"
    );

    service.shutdown().await.unwrap();
}
