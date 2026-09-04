mod support;

use kxed_task::{
    CronCancelOutcome, CronOccurrenceCursor, CronSchedule, InstanceTrigger, TaskOutcome,
    TaskService, TaskSettings,
};
use std::time::Duration;
use support::{gate, options, settle, EchoTask, GateTask};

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

/// occurrence 槽位耗尽只能跳过这一次触发。在槽位上挂起会顶死 engine 里唯一的
/// in-flight cron admission，把所有 schedule 的触发、cursor 推进与归属翻转检测
/// 一起冻住，而占住槽位的那个 occurrence 可能要跑很久。
#[tokio::test(start_paused = true)]
async fn a_saturated_occurrence_slot_skips_instead_of_freezing_the_cron_loop() {
    let mut limits = settings();
    limits.cron_occurrences = 1;
    let service = TaskService::new(limits).unwrap();
    service.register_normal::<GateTask>().unwrap();
    service.register_normal::<EchoTask>().unwrap();
    let blocking = service
        .schedule_cron(
            GateTask {
                id: 9_300,
                padding: Vec::new(),
                cooperative: false,
            },
            schedule(),
            options(128),
        )
        .await
        .unwrap();

    tokio::time::advance(Duration::from_secs(1)).await;
    settle().await;
    assert_eq!(
        blocking
            .occurrences(CronOccurrenceCursor::Start, 32)
            .await
            .unwrap()
            .len(),
        1,
        "第一次触发必须拿到唯一的 occurrence 槽位并挂在 handler 里"
    );

    let before = occurrence_total(&service.render_metrics(), "skipped");
    for _ in 0..2 {
        tokio::time::advance(Duration::from_secs(1)).await;
        settle().await;
    }

    assert!(
        occurrence_total(&service.render_metrics(), "skipped") >= before + 2,
        "槽位被占满时每个 due instant 都要跳过，而不是停在原地等槽位"
    );
    let echo = service
        .submit(EchoTask(vec![5]), InstanceTrigger::Now, options(128))
        .await
        .unwrap();
    settle().await;
    assert_eq!(
        echo.result().await.unwrap().as_ref(),
        &TaskOutcome::Succeeded(vec![5]),
        "cron 侧的槽位争用不得阻塞调度器主循环"
    );

    gate(9_300).notify_waiters();
    service.shutdown().await.unwrap();
}
