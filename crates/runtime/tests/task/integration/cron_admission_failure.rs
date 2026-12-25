use crate::support;

use kxed_runtime::task::{
    CronCancelOutcome, CronOccurrenceCursor, CronSchedule, TaskOutcome, TaskService, TaskSettings,
};
use std::time::Duration;
use support::{EchoTask, GateTask, gate, settle};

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

fn schedule() -> CronSchedule {
    CronSchedule::parse("* * * * * * *").unwrap()
}

/// 从公开的 Prometheus 文本输出读取 `kxed_task_cron_occurrence_total` 指定标签的当前值。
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

/// 容量类准入超时：`scheduled_items` 仅留一个名额并由远期提交占住，首次触发在 `admission_timeout` 内超时。
/// 计划保持活跃，`outcome="deferred"` 递增而 `skipped` 不变，容量满时不丢弃本次触发。
#[tokio::test(start_paused = true)]
async fn admission_timeout_defers_the_occurrence() {
    let mut limits = settings();
    limits.scheduled_items = 1;
    limits.admission_timeout = Duration::from_millis(50);
    let service = TaskService::new(limits).unwrap();
    service.register_normal::<EchoTask>().unwrap();

    assert_eq!(occurrence_total(&service.render_metrics(), "deferred"), 0);

    let blocker = service
        .submit(EchoTask(vec![9]))
        .max_result(128)
        .after(Duration::from_secs(60))
        .await
        .unwrap();
    let cron = service
        .schedule_cron(schedule(), EchoTask(vec![1]))
        .await
        .unwrap();

    tokio::time::advance(Duration::from_secs(1)).await;
    settle().await;
    tokio::time::advance(Duration::from_millis(100)).await;
    settle().await;

    assert!(
        occurrence_total(&service.render_metrics(), "deferred") >= 1,
        "an admission timeout must defer the occurrence, not drop it"
    );
    assert_eq!(
        occurrence_total(&service.render_metrics(), "skipped"),
        0,
        "capacity pressure must not advance the cursor past the occurrence"
    );
    assert!(
        cron.occurrences(CronOccurrenceCursor::Start, 32)
            .await
            .unwrap()
            .is_empty(),
        "the timed-out occurrence must not be recorded as accepted"
    );

    // 计划仍活跃：取消返回 Cancelled 而非 AlreadyCancelled，说明未进入永久拒绝分支。
    assert_eq!(cron.cancel().await.unwrap(), CronCancelOutcome::Cancelled);
    blocker.cancel().await.unwrap();
    service.shutdown().await.unwrap();
}

/// 永久准入失败：声明的结果上限高于进程级 `result_bytes` 容量，每次触发准入都命中不可自愈的 `TooLarge`。
/// 计划转为停用且无已接纳触发，`outcome="cancelled"` 递增。
#[tokio::test(start_paused = true)]
async fn permanent_admission_failure_deactivates_schedule() {
    let mut limits = settings();
    limits.result_bytes = 128;
    let service = TaskService::new(limits).unwrap();
    service.register_normal::<EchoTask>().unwrap();

    let before = occurrence_total(&service.render_metrics(), "cancelled");
    let cron = service
        .schedule_cron(schedule(), EchoTask(vec![1]))
        .await
        .unwrap();

    tokio::time::advance(Duration::from_secs(1)).await;
    settle().await;

    assert_eq!(
        occurrence_total(&service.render_metrics(), "cancelled"),
        before + 1
    );
    assert!(
        cron.occurrences(CronOccurrenceCursor::Start, 32)
            .await
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        cron.cancel().await.unwrap(),
        CronCancelOutcome::AlreadyCancelled
    );
    service.shutdown().await.unwrap();
}

/// occurrence 槽位耗尽时退避重试，既不在槽位上挂起阻塞全局扫描，也不丢弃本次触发。
/// 槽位释放后按 `CronMisfire::Latest` 触发不早于受阻时刻的最后一个 occurrence。
#[tokio::test(start_paused = true)]
async fn a_saturated_occurrence_slot_defers_instead_of_dropping_or_freezing() {
    let mut limits = settings();
    limits.cron_occurrences = 1;
    let service = TaskService::new(limits).unwrap();
    service.register_normal::<GateTask>().unwrap();
    service.register_normal::<EchoTask>().unwrap();
    let blocking = service
        .schedule_cron(
            schedule(),
            GateTask {
                id: 9_300,
                padding: Vec::new(),
                cooperative: false,
            },
        )
        .await
        .unwrap();

    tokio::time::advance(Duration::from_secs(1)).await;
    settle().await;
    let admitted = blocking
        .occurrences(CronOccurrenceCursor::Start, 32)
        .await
        .unwrap();
    assert_eq!(
        admitted.len(),
        1,
        "第一次触发必须拿到唯一的 occurrence 槽位并挂在 handler 里"
    );
    let held_ms = admitted[0].occurrence_id().scheduled_unix_ms() + 1_000;

    let before = occurrence_total(&service.render_metrics(), "deferred");
    for _ in 0..2 {
        tokio::time::advance(Duration::from_secs(1)).await;
        settle().await;
    }

    assert!(
        occurrence_total(&service.render_metrics(), "deferred") >= before + 2,
        "槽位被占满时必须退避重试，而不是挂在槽位上"
    );
    let echo = service
        .submit(EchoTask(vec![5]))
        .max_result(128)
        .await
        .unwrap();
    settle().await;
    assert_eq!(
        echo.outcome().await.unwrap().as_ref(),
        &TaskOutcome::Succeeded(vec![5]),
        "cron 侧的槽位争用不得阻塞调度器主循环"
    );

    // occurrence 槽位随结果 TTL 一起释放，所以要先放行 handler 再把虚拟时钟推过 result_ttl。
    gate(9_300).open();
    let mut resumed = None;
    for _ in 0..12 {
        tokio::time::advance(Duration::from_secs(1)).await;
        settle().await;
        resumed = blocking
            .occurrences(CronOccurrenceCursor::Start, 32)
            .await
            .unwrap()
            .into_iter()
            .find(|occurrence| occurrence.occurrence_id().scheduled_unix_ms() >= held_ms);
        if resumed.is_some() {
            break;
        }
    }
    assert!(
        resumed.is_some(),
        "槽位释放后必须触发被 hold 的那一次或合并它的更晚 occurrence"
    );

    service.shutdown().await.unwrap();
}
