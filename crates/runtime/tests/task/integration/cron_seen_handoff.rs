use crate::support;

use kxed_runtime::task::{
    CronCancelOutcome, CronOwnership, InstalledTaskAdapter, TaskService, TaskSettings,
};
use std::time::Duration;
use support::cron::scripted::TogglePlacement;
use support::cron::{FixedPlacement, every_second, metric_value, seen_transfer_total};
use support::{EchoTask, settle};

fn settings() -> TaskSettings {
    let mut settings = TaskSettings::default();
    settings.ready_items = 8;
    settings.ready_bytes = 8_192;
    settings.scheduled_items = 8;
    settings.scheduled_bytes = 8_192;
    settings.scheduled_horizon = Duration::from_secs(300);
    settings.concurrency = 2;
    settings.result_items = 8;
    settings.result_bytes = 8_192;
    settings.result_ttl = Duration::from_secs(5);
    settings.idempotency_items = 16;
    settings.idempotency_key_bytes = 4_096;
    settings.cron_schedules = 8;
    settings.cron_occurrences = 8;
    settings.map_child_items = 16;
    settings.map_child_payload_bytes = 16_384;
    settings.map_child_result_items = 16;
    settings.map_child_result_bytes = 16_384;
    settings.map_per_root_children = 8;
    settings.map_per_root_in_flight = 2;
    settings.map_per_root_bytes = 8_192;
    settings.map_total_bytes = 16_384;
    settings.map_reorder_window = 2;
    settings.admission_timeout = Duration::from_secs(2);
    settings.control_timeout = Some(Duration::from_secs(2));
    settings
}

fn migration_total(metrics: &str) -> u64 {
    metric_value(metrics, "kxed_task_cron_migration_total ")
}

/// `Owned -> Foreign` 归属翻转时递增 `kxed_task_cron_migration_total`，并经 `send_seen_handoff` 将 seen window 交接给对端。
/// 对端通过公开入口 `accept_seen_handoff` 应用窗口，收发双方的 `seen_transfer_total{outcome="applied"}` 同步递增。
#[tokio::test(start_paused = true)]
async fn owner_to_foreign_migration_hands_off_the_seen_window_to_the_peer() {
    let placement_a = TogglePlacement::new();
    let service_a = TaskService::with_adapter_and_placement(
        settings(),
        InstalledTaskAdapter::local().inner(),
        placement_a.clone(),
    )
    .unwrap();
    service_a.register_normal::<EchoTask>().unwrap();

    let service_b = TaskService::with_adapter_and_placement(
        settings(),
        InstalledTaskAdapter::local().inner(),
        FixedPlacement::new(CronOwnership::Foreign),
    )
    .unwrap();
    service_b.register_normal::<EchoTask>().unwrap();
    placement_a
        .peer
        .set(service_b.clone())
        .unwrap_or_else(|_| panic!("peer already set"));

    let handle_a = service_a
        .schedule_cron(every_second(), EchoTask(vec![1]))
        .await
        .unwrap();
    let handle_b = service_b
        .schedule_cron(every_second(), EchoTask(vec![1]))
        .await
        .unwrap();
    assert_eq!(
        handle_a.id(),
        handle_b.id(),
        "content-derived id must match across processes"
    );

    // A 先作为 owner 真正触发一次，让它的 record 攒出 revision > 0。
    tokio::time::advance(Duration::from_secs(1)).await;
    settle().await;
    assert!(
        !handle_a
            .occurrences(kxed_runtime::task::CronOccurrenceCursor::Start, 32)
            .await
            .unwrap()
            .is_empty()
    );

    let migration_before = migration_total(&service_a.render_metrics());
    let applied_before_a = seen_transfer_total(&service_a.render_metrics(), "applied");
    let applied_before_b = seen_transfer_total(&service_b.render_metrics(), "applied");

    placement_a.flip_to_foreign();
    tokio::time::advance(Duration::from_secs(1)).await;
    settle().await;

    let metrics_a = service_a.render_metrics();
    assert_eq!(
        migration_total(&metrics_a),
        migration_before + 1,
        "exactly one Owned -> Foreign flip must be observed"
    );
    assert!(
        seen_transfer_total(&metrics_a, "applied") > applied_before_a,
        "sender must see the peer's Applied reply"
    );
    assert!(
        seen_transfer_total(&service_b.render_metrics(), "applied") > applied_before_b,
        "receiver must independently record its own Applied outcome"
    );

    service_a.shutdown().await.unwrap();
    service_b.shutdown().await.unwrap();
}

/// 对端不可达时交接记入 `{outcome="failed"}`，本进程立即停止触发且不阻塞扫描循环。
#[tokio::test(start_paused = true)]
async fn unreachable_peer_marks_the_handoff_failed_without_blocking_takeover() {
    let placement = TogglePlacement::new();
    let service = TaskService::with_adapter_and_placement(
        settings(),
        InstalledTaskAdapter::local().inner(),
        placement.clone(),
    )
    .unwrap();
    service.register_normal::<EchoTask>().unwrap();
    let handle = service
        .schedule_cron(every_second(), EchoTask(vec![1]))
        .await
        .unwrap();

    tokio::time::advance(Duration::from_secs(1)).await;
    settle().await;

    let failed_before = seen_transfer_total(&service.render_metrics(), "failed");
    placement.flip_to_foreign();
    tokio::time::advance(Duration::from_secs(1)).await;
    settle().await;

    let metrics = service.render_metrics();
    assert!(
        seen_transfer_total(&metrics, "failed") > failed_before,
        "an unreachable peer must be recorded as a failed handoff"
    );
    // 交接失败不阻塞归属切换：本进程转为 Foreign 后停止产出新 occurrence。
    let before_count = handle
        .occurrences(kxed_runtime::task::CronOccurrenceCursor::Start, 32)
        .await
        .unwrap()
        .len();
    tokio::time::advance(Duration::from_secs(1)).await;
    settle().await;
    let after_count = handle
        .occurrences(kxed_runtime::task::CronOccurrenceCursor::Start, 32)
        .await
        .unwrap()
        .len();
    assert_eq!(before_count, after_count);

    service.shutdown().await.unwrap();
}

/// 主动停机时持有者在退出路径向接任者显式交接 seen window，防止接任者重复触发最后一批已执行的 occurrence。
#[tokio::test(start_paused = true)]
async fn shutdown_hands_the_seen_window_to_the_successor() {
    let placement_a = TogglePlacement::new();
    let service_a = TaskService::with_adapter_and_placement(
        settings(),
        InstalledTaskAdapter::local().inner(),
        placement_a.clone(),
    )
    .unwrap();
    service_a.register_normal::<EchoTask>().unwrap();
    let service_b = TaskService::with_adapter_and_placement(
        settings(),
        InstalledTaskAdapter::local().inner(),
        FixedPlacement::new(CronOwnership::Foreign),
    )
    .unwrap();
    service_b.register_normal::<EchoTask>().unwrap();
    placement_a
        .peer
        .set(service_b.clone())
        .unwrap_or_else(|_| panic!("peer already set"));
    service_a
        .schedule_cron(every_second(), EchoTask(vec![2]))
        .await
        .unwrap();
    service_b
        .schedule_cron(every_second(), EchoTask(vec![2]))
        .await
        .unwrap();

    // A 作为 owner 真正触发一次，seen window 里才有值得交接的内容。
    tokio::time::advance(Duration::from_secs(1)).await;
    settle().await;
    let applied_before = seen_transfer_total(&service_b.render_metrics(), "applied");
    let migration_before = migration_total(&service_a.render_metrics());

    service_a.shutdown().await.unwrap();

    assert!(
        seen_transfer_total(&service_b.render_metrics(), "applied") > applied_before,
        "退出路径必须把 seen window 送到接任者"
    );
    assert_eq!(
        migration_total(&service_a.render_metrics()),
        migration_before,
        "退出交接不是一次归属翻转，不得计入 migration"
    );
    service_b.shutdown().await.unwrap();
}

/// 同内容重建复用 `CronScheduleId`，seen 交接携带代次以拒绝低代次窗口覆盖新代次的调度游标。
#[tokio::test(start_paused = true)]
async fn seen_handoff_from_another_incarnation_is_stale() {
    let placement_a = TogglePlacement::new();
    let service_a = TaskService::with_adapter_and_placement(
        settings(),
        InstalledTaskAdapter::local().inner(),
        placement_a.clone(),
    )
    .unwrap();
    service_a.register_normal::<EchoTask>().unwrap();
    let holder = FixedPlacement::new(CronOwnership::Unavailable);
    let service_b = TaskService::with_adapter_and_placement(
        settings(),
        InstalledTaskAdapter::local().inner(),
        holder.clone(),
    )
    .unwrap();
    service_b.register_normal::<EchoTask>().unwrap();
    placement_a
        .peer
        .set(service_b.clone())
        .unwrap_or_else(|_| panic!("peer already set"));

    let handle_a = service_a
        .schedule_cron(every_second(), EchoTask(vec![4]))
        .await
        .unwrap();
    let handle_b = service_b
        .schedule_cron(every_second(), EchoTask(vec![4]))
        .await
        .unwrap();
    assert_eq!(handle_a.id(), handle_b.id());

    // A 以 owner 身份真正触发一次，seen window 里才有值得交接的内容。
    tokio::time::advance(Duration::from_secs(1)).await;
    settle().await;
    assert!(
        !handle_a
            .occurrences(kxed_runtime::task::CronOccurrenceCursor::Start, 32)
            .await
            .unwrap()
            .is_empty()
    );

    // B 取消后按同样内容重建：id 不变，代次前进一代。
    assert_eq!(
        handle_b.cancel().await.unwrap(),
        CronCancelOutcome::Cancelled
    );
    let rebuilt = service_b
        .schedule_cron(every_second(), EchoTask(vec![4]))
        .await
        .unwrap();
    assert_eq!(rebuilt.id(), handle_b.id());

    let stale_a = seen_transfer_total(&service_a.render_metrics(), "stale");
    let stale_b = seen_transfer_total(&service_b.render_metrics(), "stale");
    placement_a.flip_to_foreign();
    tokio::time::advance(Duration::from_secs(1)).await;
    settle().await;

    assert!(
        seen_transfer_total(&service_a.render_metrics(), "stale") > stale_a,
        "发送方必须看到对端把跨代交接判成 Stale"
    );
    assert!(
        seen_transfer_total(&service_b.render_metrics(), "stale") > stale_b,
        "接收方必须独立记下自己算出的 Stale"
    );

    // 低代次交接被拒后，B 的当前代次照常按期触发，不受前一代次的 seen window 影响。
    holder.set(CronOwnership::Owned);
    tokio::time::advance(Duration::from_secs(2)).await;
    settle().await;
    assert!(
        !rebuilt
            .occurrences(kxed_runtime::task::CronOccurrenceCursor::Start, 32)
            .await
            .unwrap()
            .is_empty()
    );

    service_a.shutdown().await.unwrap();
    service_b.shutdown().await.unwrap();
}
