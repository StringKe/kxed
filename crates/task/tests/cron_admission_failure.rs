mod support;

use kxed_task::{CronCancelOutcome, CronOccurrenceCursor, CronSchedule, TaskService, TaskSettings};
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

fn schedule() -> CronSchedule {
    CronSchedule::parse("* * * * * * *").unwrap()
}

/// `kxed_task_cron_occurrence_total{outcome="..."}` 一行的当前值。断言必须走
/// Prometheus 文本渲染这一公开输出，不读取任何内部计数器字段。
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

/// 瞬时 admission 失败：`scheduled_items` 只放一个名额，用远期 `submit_after` 占住它，
/// cron 第一次 occurrence 因此在 `admission_deadline` 内 `AdmissionTimeout`。断言 schedule
/// 保持 active、`outcome="skipped"` 从 0 变 1（cursor 推进 vs 原地重试的区分见 cron.rs 内单测）。
#[tokio::test(start_paused = true)]
async fn transient_admission_failure_skips_and_advances_next_due() {
    let mut limits = settings();
    limits.scheduled_items = 1;
    limits.admission_deadline = Duration::from_millis(50);
    let service = TaskService::new(limits).unwrap();
    service.register_normal::<EchoTask>().unwrap();

    assert_eq!(occurrence_total(&service.render_metrics(), "skipped"), 0);

    let blocker = service
        .submit_after(EchoTask(vec![9]), Duration::from_secs(60), options(128))
        .await
        .unwrap();
    let cron = service
        .schedule_cron(EchoTask(vec![1]), schedule(), options(128))
        .await
        .unwrap();

    tokio::time::advance(Duration::from_secs(1)).await;
    settle().await;
    tokio::time::advance(Duration::from_millis(100)).await;
    settle().await;

    assert_eq!(occurrence_total(&service.render_metrics(), "skipped"), 1);
    assert!(
        cron.occurrences(CronOccurrenceCursor::Start, 32)
            .await
            .unwrap()
            .is_empty(),
        "the timed-out occurrence must not be recorded as accepted"
    );

    // schedule 仍 active：cancel 现在必须返回 Cancelled 而不是 AlreadyCancelled，
    // 证明 reject_admission 从未被走到。
    assert_eq!(cron.cancel().await.unwrap(), CronCancelOutcome::Cancelled);
    blocker.cancel().await.unwrap();
    service.shutdown().await.unwrap();
}

/// 永久 admission 失败：cron 声明的 `max_encoded_result_bytes` 通过 `validate_cron_for` 校验，
/// 但高于进程级 `result_bytes` 容量，每次 occurrence admission 必然撞上不可自愈的 `TooLarge`。
/// 断言 schedule 变 inactive、从未产生任何 occurrence、`outcome="cancelled"` 自增。
#[tokio::test(start_paused = true)]
async fn permanent_admission_failure_deactivates_schedule() {
    let mut limits = settings();
    limits.result_bytes = 128;
    let service = TaskService::new(limits).unwrap();
    service.register_normal::<EchoTask>().unwrap();

    let before = occurrence_total(&service.render_metrics(), "cancelled");
    let cron = service
        .schedule_cron(EchoTask(vec![1]), schedule(), options(4_096))
        .await
        .unwrap();

    tokio::time::advance(Duration::from_secs(1)).await;
    settle().await;

    assert_eq!(
        occurrence_total(&service.render_metrics(), "cancelled"),
        before + 1
    );
    assert!(cron
        .occurrences(CronOccurrenceCursor::Start, 32)
        .await
        .unwrap()
        .is_empty());
    assert_eq!(
        cron.cancel().await.unwrap(),
        CronCancelOutcome::AlreadyCancelled
    );
    service.shutdown().await.unwrap();
}
