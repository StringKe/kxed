mod support;

use bytes::Bytes;
use kxed_task::{
    CronHandoffError, CronHandoffFuture, CronOwnership, CronPlacement, CronSchedule,
    InstalledTaskAdapter, TaskService, TaskSettings,
};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Duration;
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
    settings.control_deadline = Duration::from_secs(2);
    settings
}

fn every_second() -> CronSchedule {
    CronSchedule::parse("* * * * * * *").unwrap()
}

fn metric_value(metrics: &str, needle: &str) -> u64 {
    metrics
        .lines()
        .find_map(|line| line.strip_prefix(needle))
        .unwrap_or_else(|| panic!("missing `{needle}` line in metrics output:\n{metrics}"))
        .trim()
        .parse()
        .unwrap_or_else(|_| panic!("non-numeric value for `{needle}` in metrics output"))
}

fn migration_total(metrics: &str) -> u64 {
    metric_value(metrics, "kxed_task_cron_migration_total ")
}

fn seen_transfer_total(metrics: &str, outcome: &str) -> u64 {
    metric_value(
        metrics,
        &format!("kxed_task_cron_seen_transfer_total{{outcome=\"{outcome}\"}} "),
    )
}

/// 恒 `Foreign` 的受控 placement：peer 侧只需要被动接收 handoff，自己从不
/// 触发，`send_seen_handoff` 也不会被调用（peer 从不翻转）。
struct FixedForeign;

impl CronPlacement for FixedForeign {
    fn ownership(&self, _schedule: &[u8; 16]) -> CronOwnership {
        CronOwnership::Foreign
    }

    fn send_seen_handoff(
        &self,
        _schedule: &[u8; 16],
        _payload: Bytes,
        _deadline: Duration,
    ) -> CronHandoffFuture {
        Box::pin(async { Err(CronHandoffError::Unreachable) })
    }
}

/// 受控 `CronPlacement`：`ownership` 由测试通过 `foreign` 原子开关翻转；
/// `send_seen_handoff` 要么直接本地转发给 `peer`（模拟同一台 Fabric 上真实
/// 的对端 `TaskService`），要么在没有 `peer` 时恒失败，都不依赖真实网络。
struct TogglePlacement {
    foreign: AtomicBool,
    peer: Arc<OnceLock<TaskService>>,
}

impl TogglePlacement {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            foreign: AtomicBool::new(false),
            peer: Arc::new(OnceLock::new()),
        })
    }

    fn flip_to_foreign(&self) {
        self.foreign.store(true, Ordering::Release);
    }
}

impl CronPlacement for TogglePlacement {
    fn ownership(&self, _schedule: &[u8; 16]) -> CronOwnership {
        if self.foreign.load(Ordering::Acquire) {
            CronOwnership::Foreign
        } else {
            CronOwnership::Owned
        }
    }

    fn send_seen_handoff(
        &self,
        _schedule: &[u8; 16],
        payload: Bytes,
        _deadline: Duration,
    ) -> CronHandoffFuture {
        let peer = self.peer.clone();
        Box::pin(async move {
            let Some(service) = peer.get() else {
                return Err(CronHandoffError::Unreachable);
            };
            service
                .accept_seen_handoff(payload)
                .await
                .map_err(|_| CronHandoffError::Unreachable)
        })
    }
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
        Arc::new(FixedForeign),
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
        Arc::new(FixedForeign),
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
