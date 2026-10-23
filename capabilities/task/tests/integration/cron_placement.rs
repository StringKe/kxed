use crate::support;

use kxed_task::{
    CronHandoffError, CronHandoffFuture, CronOccurrenceCursor, CronOwnership, CronPlacement,
    InstalledTaskAdapter, TaskService, TaskSettings,
};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;
use support::cron::{every_second, FixedPlacement};
use support::{settle, EchoTask};

const BACKOFF_WINDOW: Duration = Duration::from_millis(500);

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

fn service_with(settings: TaskSettings, ownership: CronOwnership) -> TaskService {
    TaskService::with_adapter_and_placement(
        settings,
        InstalledTaskAdapter::local().inner(),
        FixedPlacement::new(ownership),
    )
    .unwrap()
}

fn occurrence_total(metrics: &str, outcome: &str) -> u64 {
    let needle = format!("kxed_task_cron_occurrence_total{{outcome=\"{outcome}\"}} ");
    metrics
        .lines()
        .find_map(|line| line.strip_prefix(needle.as_str()))
        .unwrap_or_else(|| panic!("missing `{needle}` line in metrics output:\n{metrics}"))
        .trim()
        .parse()
        .unwrap_or_else(|_| panic!("non-numeric value for `{needle}` in metrics output"))
}

fn placement_unavailable_total(metrics: &str) -> u64 {
    let needle = "kxed_task_cron_placement_unavailable_total ";
    metrics
        .lines()
        .find_map(|line| line.strip_prefix(needle))
        .unwrap_or_else(|| panic!("missing `{needle}` line in metrics output:\n{metrics}"))
        .trim()
        .parse()
        .unwrap_or_else(|_| panic!("non-numeric value for `{needle}` in metrics output"))
}

/// `LocalCronPlacement`（`TaskService::new` 的默认值）恒 `Owned`，行为必须与
/// 接入归属判定之前完全一致：正常触发、正常产出 occurrence。
#[tokio::test(start_paused = true)]
async fn local_placement_triggers_exactly_like_before() {
    let service = TaskService::new(settings()).unwrap();
    service.register_normal::<EchoTask>().unwrap();
    let cron = service
        .schedule_cron(every_second(), EchoTask(vec![1]))
        .await
        .unwrap();

    tokio::time::advance(Duration::from_secs(1)).await;
    settle().await;

    assert!(!cron
        .occurrences(CronOccurrenceCursor::Start, 32)
        .await
        .unwrap()
        .is_empty());
    service.shutdown().await.unwrap();
}

/// `Foreign`：schedule 从不触发，但 cursor 必须继续前进（不然重新变成 owner
/// 时会背上无界积压），并且每次跳过都计入 `{outcome="skipped"}`。
#[tokio::test(start_paused = true)]
async fn foreign_ownership_never_triggers_but_advances_and_counts_skipped() {
    let service = service_with(settings(), CronOwnership::Foreign);
    service.register_normal::<EchoTask>().unwrap();
    let before = occurrence_total(&service.render_metrics(), "skipped");
    let cron = service
        .schedule_cron(every_second(), EchoTask(vec![1]))
        .await
        .unwrap();

    tokio::time::advance(Duration::from_secs(3)).await;
    settle().await;

    assert!(cron
        .occurrences(CronOccurrenceCursor::Start, 32)
        .await
        .unwrap()
        .is_empty());
    assert!(occurrence_total(&service.render_metrics(), "skipped") > before);
    service.shutdown().await.unwrap();
}

/// `Foreign` 与 owner 一样合并积压：一次扫描先合并成最后一个 occurrence，再越过它，
/// 不逐个 instant 空转追赶，同一轮的合并与越过只计一次 skipped。
#[tokio::test(start_paused = true)]
async fn foreign_records_merge_a_backlog_in_one_scan() {
    let service = service_with(settings(), CronOwnership::Foreign);
    service.register_normal::<EchoTask>().unwrap();
    let before = occurrence_total(&service.render_metrics(), "skipped");
    let cron = service
        .schedule_cron(every_second(), EchoTask(vec![1]))
        .await
        .unwrap();

    tokio::time::advance(Duration::from_secs(5)).await;
    settle().await;

    assert_eq!(
        occurrence_total(&service.render_metrics(), "skipped"),
        before + 1,
        "合并积压与越过合并后的 occurrence 在同一轮只计一次"
    );
    assert!(cron
        .occurrences(CronOccurrenceCursor::Start, 32)
        .await
        .unwrap()
        .is_empty());
    service.shutdown().await.unwrap();
}

/// `Unavailable`：既不触发也不推进，只计一个独立的
/// `kxed_task_cron_placement_unavailable_total`，与 `skipped` 完全分开。
#[tokio::test(start_paused = true)]
async fn unavailable_ownership_neither_triggers_nor_advances() {
    let service = service_with(settings(), CronOwnership::Unavailable);
    service.register_normal::<EchoTask>().unwrap();
    let before_unavailable = placement_unavailable_total(&service.render_metrics());
    let before_skipped = occurrence_total(&service.render_metrics(), "skipped");
    let cron = service
        .schedule_cron(every_second(), EchoTask(vec![1]))
        .await
        .unwrap();

    tokio::time::advance(Duration::from_secs(1)).await;
    settle().await;

    assert!(cron
        .occurrences(CronOccurrenceCursor::Start, 32)
        .await
        .unwrap()
        .is_empty());
    let metrics = service.render_metrics();
    assert!(placement_unavailable_total(&metrics) > before_unavailable);
    assert_eq!(occurrence_total(&metrics, "skipped"), before_skipped);
    service.shutdown().await.unwrap();
}

/// owner 落后 2 到 32 个以上 instant 都与 `CronMisfire::Latest` 一样只触发一次：
/// 触发的是不晚于当前时刻的最后一个 occurrence，更早的积压计一次 skipped。
#[tokio::test(start_paused = true)]
async fn owner_merges_a_backlog_into_the_latest_occurrence() {
    for backlog in [3, 40] {
        let service = service_with(settings(), CronOwnership::Owned);
        service.register_normal::<EchoTask>().unwrap();
        let before = occurrence_total(&service.render_metrics(), "skipped");
        // occurrence id 里是绝对 Unix 毫秒，用注册时的真实时钟判断触发的是积压末尾而不是开头。
        let registered_at = std::time::SystemTime::now();
        let cron = service
            .schedule_cron(every_second(), EchoTask(vec![1]))
            .await
            .unwrap();

        tokio::time::advance(Duration::from_secs(backlog)).await;
        settle().await;

        assert_eq!(
            occurrence_total(&service.render_metrics(), "skipped"),
            before + 1
        );
        let occurrences = cron
            .occurrences(CronOccurrenceCursor::Start, 32)
            .await
            .unwrap();
        assert_eq!(occurrences.len(), 1, "落后 {backlog} 秒只触发一次");
        let scheduled = std::time::UNIX_EPOCH
            + Duration::from_millis(occurrences[0].occurrence_id().scheduled_unix_ms() as u64);
        assert!(
            scheduled >= registered_at + Duration::from_secs(backlog - 1),
            "触发的必须是积压里最后一个 occurrence"
        );
        service.shutdown().await.unwrap();
    }
}

/// 同一个 schedule id 在两个进程各自的 `CronPlacement` 下（一 `Owned` 一
/// `Foreign`）只有 owner 侧触发：id 完全由内容派生，`schedule_cron` 在两个
/// 独立 `TaskService` 上得到同一个 id，但只有一侧产出 occurrence。
#[tokio::test(start_paused = true)]
async fn same_schedule_id_triggers_only_on_the_owning_process() {
    let owner = service_with(settings(), CronOwnership::Owned);
    owner.register_normal::<EchoTask>().unwrap();
    let non_owner = service_with(settings(), CronOwnership::Foreign);
    non_owner.register_normal::<EchoTask>().unwrap();

    let owner_handle = owner
        .schedule_cron(every_second(), EchoTask(vec![7]))
        .await
        .unwrap();
    let non_owner_handle = non_owner
        .schedule_cron(every_second(), EchoTask(vec![7]))
        .await
        .unwrap();
    assert_eq!(owner_handle.id(), non_owner_handle.id());

    tokio::time::advance(Duration::from_secs(1)).await;
    settle().await;

    assert!(!owner_handle
        .occurrences(CronOccurrenceCursor::Start, 32)
        .await
        .unwrap()
        .is_empty());
    assert!(non_owner_handle
        .occurrences(CronOccurrenceCursor::Start, 32)
        .await
        .unwrap()
        .is_empty());
    owner.shutdown().await.unwrap();
    non_owner.shutdown().await.unwrap();
}

/// 归属判定长期 `Unavailable` 时 due 时间不能停在原地：那会让调度器主循环
/// 每一轮都立刻重新判定同一条 record，把一个 CPU 烧满而不产生任何进展。
struct CountingPlacement(Arc<AtomicUsize>);

impl CronPlacement for CountingPlacement {
    fn ownership(&self, _schedule: &[u8; 16]) -> CronOwnership {
        self.0.fetch_add(1, Ordering::AcqRel);
        CronOwnership::Unavailable
    }

    fn send_seen_handoff(
        &self,
        _schedule: &[u8; 16],
        _payload: bytes::Bytes,
        _deadline: Duration,
    ) -> CronHandoffFuture {
        Box::pin(async { Err(CronHandoffError::Unreachable) })
    }
}

#[tokio::test]
async fn unavailable_ownership_backs_off_instead_of_spinning() {
    let calls = Arc::new(AtomicUsize::new(0));
    let service = TaskService::with_adapter_and_placement(
        settings(),
        InstalledTaskAdapter::local().inner(),
        Arc::new(CountingPlacement(calls.clone())),
    )
    .unwrap();
    service.register_normal::<EchoTask>().unwrap();
    service
        .schedule_cron(every_second(), EchoTask(vec![1]))
        .await
        .unwrap();

    // 先等第一次判定发生（并行构建下调度器可能迟迟拿不到 CPU），再在一个固定
    // 窗口里量重判频率：退避成立时这个窗口里只该有个位数次重判。被测的就是 250ms 退避本身，
    // 负载只会让窗口里的重判更少，空转在任何负载下都远超 20 次。
    let deadline = tokio::time::Instant::now() + kxed_core::testing::EVENT_LIMIT;
    while calls.load(Ordering::Acquire) == 0 {
        assert!(
            tokio::time::Instant::now() < deadline,
            "退避不等于放弃：必须继续周期性重新判定归属"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let baseline = calls.load(Ordering::Acquire);
    tokio::time::sleep(BACKOFF_WINDOW).await;

    let observed = calls.load(Ordering::Acquire) - baseline;
    assert!(
        observed <= 20,
        "quorum 不成立时 {BACKOFF_WINDOW:?} 内重判 {observed} 次，说明没有退避而是在空转"
    );
    service.shutdown().await.unwrap();
}
