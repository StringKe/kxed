use crate::support;

use kxed_task::{
    CronCancelOutcome, CronOwnership, InstalledTaskAdapter, TaskService, TaskSettings,
};
use std::time::Duration;
use support::cron::scripted::TogglePlacement;
use support::cron::{every_second, metric_value, seen_transfer_total, FixedPlacement};
use support::{options, settle, EchoTask};

fn settings() -> TaskSettings {
    let mut settings = TaskSettings::default();
    settings.ready_items = 8;
    settings.ready_bytes = 8_192;
    settings.scheduled_items = 8;
    settings.scheduled_bytes = 8_192;
    settings.scheduled_horizon = Duration::from_secs(300);
    settings.running_concurrency = 2;
    settings.result_items = 8;
    settings.result_bytes = 8_192;
    settings.result_ttl = Duration::from_secs(5);
    settings.idempotency_items = 16;
    settings.idempotency_key_bytes = 4_096;
    settings.cron_schedules = 8;
    settings.cron_occurrences = 8;
    settings.graph_child_items = 16;
    settings.graph_child_payload_bytes = 16_384;
    settings.graph_child_result_items = 16;
    settings.graph_child_result_bytes = 16_384;
    settings.graph_per_root_children = 8;
    settings.graph_per_root_in_flight = 2;
    settings.graph_per_root_bytes = 8_192;
    settings.graph_total_bytes = 16_384;
    settings.graph_reorder_window = 2;
    settings.admission_deadline = Duration::from_secs(2);
    settings.control_deadline = Some(Duration::from_secs(2));
    settings
}

fn migration_total(metrics: &str) -> u64 {
    metric_value(metrics, "kxed_task_cron_migration_total ")
}

/// `Owned -> Foreign` 翻转必须：(a) `kxed_task_cron_migration_total` 真实自增，
/// (b) 经 `CronPlacement::send_seen_handoff` 把 seen window 送到对端并得到 `Applied`，双方 `seen_transfer_total` 都变化。
/// 全程走真实的 `TaskService::accept_seen_handoff` 公开 API，只用本地直连 placement 代替 Fabric 网络。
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
        .schedule_cron(EchoTask(vec![1]), every_second(), options(128))
        .await
        .unwrap();
    let handle_b = service_b
        .schedule_cron(EchoTask(vec![1]), every_second(), options(128))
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
    assert!(!handle_a
        .occurrences(kxed_task::CronOccurrenceCursor::Start, 32)
        .await
        .unwrap()
        .is_empty());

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

/// handoff 是优化：对端不可达时只落地 `{outcome="failed"}`，接管本身（cursor
/// 停止在本进程触发）不受影响，也不会阻塞或 panic。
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
        .schedule_cron(EchoTask(vec![1]), every_second(), options(128))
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
    // 接管（这里是「不再触发」）没有被 handoff 失败阻塞：本轮之后不再产生新
    // occurrence，与其它 Foreign 用例的断言一致。
    let before_count = handle
        .occurrences(kxed_task::CronOccurrenceCursor::Start, 32)
        .await
        .unwrap()
        .len();
    tokio::time::advance(Duration::from_secs(1)).await;
    settle().await;
    let after_count = handle
        .occurrences(kxed_task::CronOccurrenceCursor::Start, 32)
        .await
        .unwrap()
        .len();
    assert_eq!(before_count, after_count);

    service.shutdown().await.unwrap();
}

/// 主动退出的进程通常还是自己那些 schedule 的 HRW winner，常规的
/// `Owned -> Foreign` 翻转检测永远不会发生。退出路径必须显式交接，否则接任者
/// 会把最后一批已经触发过的 occurrence 再跑一遍。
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
        .schedule_cron(EchoTask(vec![2]), every_second(), options(128))
        .await
        .unwrap();
    service_b
        .schedule_cron(EchoTask(vec![2]), every_second(), options(128))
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

/// 同内容重建复用同一个 `CronScheduleId`，因此 seen 交接必须带代次：跨代应用
/// 会把上一代攒下的 seen window 与 cursor 盖到新一代身上，抹掉它的调度进度。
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
        .schedule_cron(EchoTask(vec![4]), every_second(), options(128))
        .await
        .unwrap();
    let handle_b = service_b
        .schedule_cron(EchoTask(vec![4]), every_second(), options(128))
        .await
        .unwrap();
    assert_eq!(handle_a.id(), handle_b.id());

    // A 以 owner 身份真正触发一次，seen window 里才有值得交接的内容。
    tokio::time::advance(Duration::from_secs(1)).await;
    settle().await;
    assert!(!handle_a
        .occurrences(kxed_task::CronOccurrenceCursor::Start, 32)
        .await
        .unwrap()
        .is_empty());

    // B 取消后按同样内容重建：id 不变，代次前进一代。
    assert_eq!(
        handle_b.cancel().await.unwrap(),
        CronCancelOutcome::Cancelled
    );
    let rebuilt = service_b
        .schedule_cron(EchoTask(vec![4]), every_second(), options(128))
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

    // 交接被丢弃之后，B 的这一代照常调度，没有被上一代的 seen window 冻住。
    holder.set(CronOwnership::Owned);
    tokio::time::advance(Duration::from_secs(2)).await;
    settle().await;
    assert!(!rebuilt
        .occurrences(kxed_task::CronOccurrenceCursor::Start, 32)
        .await
        .unwrap()
        .is_empty());

    service_a.shutdown().await.unwrap();
    service_b.shutdown().await.unwrap();
}
