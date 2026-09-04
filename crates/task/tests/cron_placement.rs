mod support;

use kxed_task::{
    CronHandoffError, CronHandoffFuture, CronOccurrenceCursor, CronOwnership, CronPlacement,
    CronSchedule, InstalledTaskAdapter, TaskService, TaskSettings,
};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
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

/// 恒定判定结果的受控 `CronPlacement`，用来在集成测试里精确控制 owner 判定，
/// 不需要真实 Fabric。
struct FixedPlacement(CronOwnership);

impl CronPlacement for FixedPlacement {
    fn ownership(&self, _schedule: &[u8; 16]) -> CronOwnership {
        self.0
    }

    fn send_seen_handoff(
        &self,
        _schedule: &[u8; 16],
        _payload: bytes::Bytes,
        _deadline: Duration,
    ) -> CronHandoffFuture {
        // 归属恒定的受控 placement 从不翻转，也就永远不会被调用；仍然给出一个
        // 真实的失败实现，不用 `unimplemented!`，避免万一被调用时 panic 掉整个
        // 测试进程而不是产生一条可诊断的 metrics 结局。
        Box::pin(async { Err(CronHandoffError::Unreachable) })
    }
}

fn service_with(settings: TaskSettings, ownership: CronOwnership) -> TaskService {
    TaskService::with_adapter_and_placement(
        settings,
        InstalledTaskAdapter::local().inner(),
        Arc::new(FixedPlacement(ownership)),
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
        .schedule_cron(EchoTask(vec![1]), every_second(), options(128))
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
        .schedule_cron(EchoTask(vec![1]), every_second(), options(128))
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

/// `Foreign` 分支同样受 `cron_catch_up_limit` 约束：积压超限时一次跳到
/// `next_after(now)`，而不是逐个 instant 空转追赶。
#[tokio::test(start_paused = true)]
async fn foreign_records_jump_past_a_backlog_in_one_scan() {
    let mut limited = settings();
    limited.cron_catch_up_limit = 2;
    let service = service_with(limited, CronOwnership::Foreign);
    service.register_normal::<EchoTask>().unwrap();
    let before = occurrence_total(&service.render_metrics(), "skipped");
    let cron = service
        .schedule_cron(EchoTask(vec![1]), every_second(), options(128))
        .await
        .unwrap();

    tokio::time::advance(Duration::from_secs(5)).await;
    settle().await;

    assert_eq!(
        occurrence_total(&service.render_metrics(), "skipped"),
        before + 3,
        "积压超过 limit 时只记一次封顶在 limit + 1 的批量跳过，不是逐个补跑"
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
        .schedule_cron(EchoTask(vec![1]), every_second(), options(128))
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

/// owner 侧落后超过 `cron_catch_up_limit` 个 instant：直接跳到 `next_after(now)`
/// 而不是逐个补跑，第一次真正触发的 occurrence 必须锚定在跳跃之后，而不是
/// 积压开始的那个最早 instant。
#[tokio::test(start_paused = true)]
async fn owner_catch_up_jumps_instead_of_replaying_every_backlogged_instant() {
    let mut limited = settings();
    limited.cron_catch_up_limit = 2;
    let service = service_with(limited, CronOwnership::Owned);
    service.register_normal::<EchoTask>().unwrap();
    let before = occurrence_total(&service.render_metrics(), "skipped");
    // `scheduled_unix_millis` 是绝对 Unix epoch 毫秒；用注册时刻的真实
    // `SystemTime` 作参照，判断第一次真正触发是不是落在跳跃之后而不是积压开
    // 头（后者会非常接近 `registered_at`，前者应该在 4 秒之后）。
    let registered_at = std::time::SystemTime::now();
    let cron = service
        .schedule_cron(EchoTask(vec![1]), every_second(), options(128))
        .await
        .unwrap();

    // 一次跳到 5s 之后：调度器从未运行过，第一次评估就已经落后 ~5 个 instant，
    // 远超 `cron_catch_up_limit = 2`，必须触发跳跃分支而不是逐个补跑。
    tokio::time::advance(Duration::from_secs(5)).await;
    settle().await;

    // 跳跃只计一次「批量跳过」，数量被封顶在 `limit + 1 = 3`，不是逐个补跑
    // 会产生的更大数字。
    assert_eq!(
        occurrence_total(&service.render_metrics(), "skipped"),
        before + 3
    );
    assert!(cron
        .occurrences(CronOccurrenceCursor::Start, 32)
        .await
        .unwrap()
        .is_empty());

    // 只再推进 1 秒（而不是 2 秒）：跳跃后的下一个真实 occurrence 与它间隔恰好
    // 1 秒，多推 2 秒在边界情况下会把两个都算作 due，让断言变得不确定。
    tokio::time::advance(Duration::from_secs(1)).await;
    settle().await;

    let occurrences = cron
        .occurrences(CronOccurrenceCursor::Start, 32)
        .await
        .unwrap();
    assert_eq!(occurrences.len(), 1, "must not replay the skipped backlog");
    let scheduled = std::time::UNIX_EPOCH
        + Duration::from_millis(occurrences[0].occurrence_id().scheduled_unix_millis() as u64);
    assert!(
        scheduled >= registered_at + Duration::from_secs(4),
        "the first real trigger must be anchored after the jump, not the original backlog start"
    );
    service.shutdown().await.unwrap();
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
        .schedule_cron(EchoTask(vec![7]), every_second(), options(128))
        .await
        .unwrap();
    let non_owner_handle = non_owner
        .schedule_cron(EchoTask(vec![7]), every_second(), options(128))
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
        .schedule_cron(EchoTask(vec![1]), every_second(), options(128))
        .await
        .unwrap();

    // 先等第一次判定发生（并行构建下调度器可能迟迟拿不到 CPU），再在一个固定
    // 窗口里量重判频率：退避成立时这个窗口里只该有个位数次重判。
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    while calls.load(Ordering::Acquire) == 0 {
        assert!(
            tokio::time::Instant::now() < deadline,
            "退避不等于放弃：必须继续周期性重新判定归属"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let baseline = calls.load(Ordering::Acquire);
    tokio::time::sleep(Duration::from_millis(500)).await;

    let observed = calls.load(Ordering::Acquire) - baseline;
    assert!(
        observed <= 20,
        "quorum 不成立时 500ms 内重判 {observed} 次，说明没有退避而是在空转"
    );
    service.shutdown().await.unwrap();
}
