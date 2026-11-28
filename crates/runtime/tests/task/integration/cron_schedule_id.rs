use crate::support;

use kxed_runtime::task::{
    CronCancelOutcome, CronOccurrenceCursor, CronSchedule, TaskOutcome, TaskService, TaskSettings,
};
use std::time::Duration;
use support::{settle, EchoTask};

/// Cron occurrence 的结果上限取声明值（`EchoTask` 为 4096），结果区按它留足 8 条。
fn settings() -> TaskSettings {
    let mut settings = TaskSettings::default();
    settings.ready_items = 8;
    settings.ready_bytes = 8_192;
    settings.scheduled_items = 8;
    settings.scheduled_bytes = 8_192;
    settings.scheduled_horizon = Duration::from_secs(300);
    settings.concurrency = 2;
    settings.result_items = 8;
    settings.result_bytes = 65_536;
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

fn every_second() -> CronSchedule {
    CronSchedule::parse("* * * * * * *").unwrap()
}

/// `kxed_task_cron_schedules` 这一行的当前值，走公开 Prometheus 渲染，不读取内部计数器字段。
fn cron_schedules_gauge(metrics: &str) -> usize {
    metrics
        .lines()
        .find_map(|line| line.strip_prefix("kxed_task_cron_schedules "))
        .unwrap_or_else(|| {
            panic!("missing `kxed_task_cron_schedules` line in metrics output:\n{metrics}")
        })
        .trim()
        .parse()
        .unwrap_or_else(|_| {
            panic!("non-numeric value for `kxed_task_cron_schedules` in metrics output")
        })
}

/// 同类型、规范化表达式与负载的重复注册派生出同一个 `CronScheduleId`，仅占用一个计划槽位。
/// 两个句柄共享同一条记录，一方取消后另一方再次取消返回 `AlreadyCancelled`。
#[tokio::test(start_paused = true)]
async fn duplicate_registration_is_idempotent_and_shares_the_handle() {
    let service = TaskService::new(settings()).unwrap();
    service.register_normal::<EchoTask>().unwrap();

    let first = service
        .schedule_cron(every_second(), EchoTask(vec![1]))
        .await
        .unwrap();
    assert_eq!(cron_schedules_gauge(&service.render_metrics()), 1);

    let second = service
        .schedule_cron(every_second(), EchoTask(vec![1]))
        .await
        .unwrap();

    assert_eq!(first.id(), second.id());
    assert_eq!(
        cron_schedules_gauge(&service.render_metrics()),
        1,
        "duplicate registration must not consume a second schedule slot"
    );

    assert_eq!(first.cancel().await.unwrap(), CronCancelOutcome::Cancelled);
    assert_eq!(
        second.cancel().await.unwrap(),
        CronCancelOutcome::AlreadyCancelled,
        "the two handles must control the same underlying record"
    );
    service.shutdown().await.unwrap();
}

/// 负载参与摘要计算：同类型、同表达式但负载不同的注册生成各自独立的计划。
#[tokio::test(start_paused = true)]
async fn payload_only_difference_creates_an_independent_schedule() {
    let service = TaskService::new(settings()).unwrap();
    service.register_normal::<EchoTask>().unwrap();

    let a = service
        .schedule_cron(every_second(), EchoTask(vec![1]))
        .await
        .unwrap();
    let b = service
        .schedule_cron(every_second(), EchoTask(vec![2]))
        .await
        .unwrap();

    assert_ne!(a.id(), b.id());
    assert_eq!(cron_schedules_gauge(&service.render_metrics()), 2);

    a.cancel().await.unwrap();
    b.cancel().await.unwrap();
    service.shutdown().await.unwrap();
}

/// ID 由规范化表达式派生，5/6/7 段等价写法规范化后命中同一条计划。
#[tokio::test(start_paused = true)]
async fn equivalent_expression_spellings_derive_the_same_id() {
    let service = TaskService::new(settings()).unwrap();
    service.register_normal::<EchoTask>().unwrap();

    let five_field = CronSchedule::parse("* * * * *").unwrap();
    let seven_field = CronSchedule::parse("0 * * * * * *").unwrap();
    assert_eq!(five_field.normalized(), seven_field.normalized());

    let first = service
        .schedule_cron(five_field, EchoTask(vec![1]))
        .await
        .unwrap();
    let second = service
        .schedule_cron(seven_field, EchoTask(vec![1]))
        .await
        .unwrap();

    assert_eq!(first.id(), second.id());
    assert_eq!(cron_schedules_gauge(&service.render_metrics()), 1);

    first.cancel().await.unwrap();
    service.shutdown().await.unwrap();
}

/// 再次注册命中已取消且尚在结果保留期内的记录时直接替换，新句柄从空历史开始触发，不继承先前记录的 occurrence。
#[tokio::test(start_paused = true)]
async fn duplicate_registration_after_cancel_replaces_the_retained_record() {
    let service = TaskService::new(settings()).unwrap();
    service.register_normal::<EchoTask>().unwrap();

    let first = service
        .schedule_cron(every_second(), EchoTask(vec![1]))
        .await
        .unwrap();
    tokio::time::advance(Duration::from_secs(1)).await;
    let first_occurrence = wait_occurrence(&first).await;
    first_occurrence.outcome().await.unwrap();

    assert_eq!(first.cancel().await.unwrap(), CronCancelOutcome::Cancelled);
    assert_eq!(
        cron_schedules_gauge(&service.render_metrics()),
        1,
        "cancelled schedule is still retained until its occurrence result expires"
    );

    let second = service
        .schedule_cron(every_second(), EchoTask(vec![1]))
        .await
        .unwrap();
    assert_eq!(
        first.id(),
        second.id(),
        "content is unchanged so the id slot is reused"
    );
    assert_eq!(
        second
            .occurrences(CronOccurrenceCursor::Start, 32)
            .await
            .unwrap()
            .len(),
        0,
        "the replacement record must start with no history of its own"
    );
    assert_eq!(cron_schedules_gauge(&service.render_metrics()), 1);

    assert_eq!(
        first.cancel().await.unwrap(),
        CronCancelOutcome::AlreadyCancelled,
        "a prior handle must not cancel the replacement record"
    );
    tokio::time::advance(Duration::from_secs(2)).await;
    assert_eq!(
        wait_occurrence(&second)
            .await
            .outcome()
            .await
            .unwrap()
            .as_ref(),
        &TaskOutcome::Succeeded(vec![1])
    );
    assert_eq!(second.cancel().await.unwrap(), CronCancelOutcome::Cancelled);
    service.shutdown().await.unwrap();
}

/// 先前的记录被替换出表后仍由句柄持有，直至其保留结果的 TTL 到期。
/// 到期清理只移除该先前记录自身，不影响复用同一 ID 且正活跃的新记录。
#[tokio::test(start_paused = true)]
async fn replaced_schedule_keeps_firing_after_the_retained_records_ttl_expires() {
    let service = TaskService::new(settings()).unwrap();
    service.register_normal::<EchoTask>().unwrap();

    let first = service
        .schedule_cron(every_second(), EchoTask(vec![1]))
        .await
        .unwrap();
    tokio::time::advance(Duration::from_secs(1)).await;
    wait_occurrence(&first).await.outcome().await.unwrap();
    assert_eq!(first.cancel().await.unwrap(), CronCancelOutcome::Cancelled);

    let second = service
        .schedule_cron(every_second(), EchoTask(vec![1]))
        .await
        .unwrap();
    assert_eq!(first.id(), second.id());

    tokio::time::advance(Duration::from_secs(6)).await;
    settle().await;

    assert_eq!(
        cron_schedules_gauge(&service.render_metrics()),
        1,
        "prior retained record's TTL cleanup must not evict the replacement schedule"
    );

    let occurrence = wait_occurrence(&second).await;
    assert_eq!(
        occurrence.outcome().await.unwrap().as_ref(),
        &TaskOutcome::Succeeded(vec![1]),
        "the replacement schedule must still be scanned and fired after the prior record's cleanup"
    );

    second.cancel().await.unwrap();
    service.shutdown().await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn an_old_handle_cannot_cancel_a_recreated_schedule_without_retained_history() {
    let service = TaskService::new(settings()).unwrap();
    service.register_normal::<EchoTask>().unwrap();
    let first = service
        .schedule_cron(every_second(), EchoTask(vec![1]))
        .await
        .unwrap();
    assert_eq!(first.cancel().await.unwrap(), CronCancelOutcome::Cancelled);
    assert_eq!(cron_schedules_gauge(&service.render_metrics()), 0);

    let second = service
        .schedule_cron(every_second(), EchoTask(vec![1]))
        .await
        .unwrap();
    assert_eq!(first.id(), second.id());
    assert_eq!(
        first.cancel().await.unwrap(),
        CronCancelOutcome::AlreadyCancelled
    );
    tokio::time::advance(Duration::from_secs(1)).await;
    assert_eq!(
        wait_occurrence(&second)
            .await
            .outcome()
            .await
            .unwrap()
            .as_ref(),
        &TaskOutcome::Succeeded(vec![1])
    );
    assert_eq!(second.cancel().await.unwrap(), CronCancelOutcome::Cancelled);
    service.shutdown().await.unwrap();
}

async fn wait_occurrence<T: kxed_runtime::task::TaskSpec>(
    handle: &kxed_runtime::task::CronHandle<T>,
) -> kxed_runtime::task::TaskHandle<T> {
    for _ in 0..128 {
        if let Some(occurrence) = handle
            .occurrences(CronOccurrenceCursor::Start, 32)
            .await
            .unwrap()
            .into_iter()
            .next()
        {
            return occurrence.into_handle();
        }
        tokio::task::yield_now().await;
    }
    panic!("cron schedule did not publish an occurrence");
}
