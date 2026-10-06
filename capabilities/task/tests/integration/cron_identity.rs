use crate::support;

use kxed_task::{
    CronCancelOutcome, CronOccurrenceCursor, CronSchedule, IdempotencyKey, TaskOutcome,
    TaskService, TaskSettings,
};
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
    settings.control_deadline = Some(Duration::from_secs(2));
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

/// 同 `(T, normalized 表达式, payload, options)` 的重复注册必须落到同一个
/// `CronScheduleId`，且只占用一个 schedule slot；`CronHandle` 因此是共享的：
/// 一方 `cancel` 后另一方看到的是 `AlreadyCancelled`，不是各自独立的生命周期。
#[tokio::test(start_paused = true)]
async fn duplicate_registration_is_idempotent_and_shares_the_handle() {
    let service = TaskService::new(settings()).unwrap();
    service.register_normal::<EchoTask>().unwrap();

    let first = service
        .schedule_cron(EchoTask(vec![1]), every_second(), options(128))
        .await
        .unwrap();
    assert_eq!(cron_schedules_gauge(&service.render_metrics()), 1);

    let second = service
        .schedule_cron(EchoTask(vec![1]), every_second(), options(128))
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

/// options 参与 digest：否则同 payload 不同 retry policy 的第二次调用会撞上第一次
/// 的 id，第二次的 options 被静默丢弃。这里断言两条 schedule 各自独立存在。
#[tokio::test(start_paused = true)]
async fn options_only_difference_creates_an_independent_schedule() {
    let service = TaskService::new(settings()).unwrap();
    service.register_normal::<EchoTask>().unwrap();

    let plain = service
        .schedule_cron(EchoTask(vec![1]), every_second(), options(128))
        .await
        .unwrap();
    let with_key = service
        .schedule_cron(
            EchoTask(vec![1]),
            every_second(),
            options(128).with_idempotency_key(IdempotencyKey::new("distinct-options").unwrap()),
        )
        .await
        .unwrap();

    assert_ne!(plain.id(), with_key.id());
    assert_eq!(cron_schedules_gauge(&service.render_metrics()), 2);

    plain.cancel().await.unwrap();
    with_key.cancel().await.unwrap();
    service.shutdown().await.unwrap();
}

/// payload 参与 digest：同类型、同表达式、同 options 但内容不同的两次注册必须
/// 各自独立，否则第二个 payload 会被第一个 payload 的既有 record 悄悄吞掉。
#[tokio::test(start_paused = true)]
async fn payload_only_difference_creates_an_independent_schedule() {
    let service = TaskService::new(settings()).unwrap();
    service.register_normal::<EchoTask>().unwrap();

    let a = service
        .schedule_cron(EchoTask(vec![1]), every_second(), options(128))
        .await
        .unwrap();
    let b = service
        .schedule_cron(EchoTask(vec![2]), every_second(), options(128))
        .await
        .unwrap();

    assert_ne!(a.id(), b.id());
    assert_eq!(cron_schedules_gauge(&service.render_metrics()), 2);

    a.cancel().await.unwrap();
    b.cancel().await.unwrap();
    service.shutdown().await.unwrap();
}

/// `CronSchedule::normalized()` 是 id 派生的输入，因此 5/6/7 field 等价写法
/// 规范化后必须命中同一条 schedule，而不是各自产生独立触发。
#[tokio::test(start_paused = true)]
async fn equivalent_expression_spellings_derive_the_same_id() {
    let service = TaskService::new(settings()).unwrap();
    service.register_normal::<EchoTask>().unwrap();

    let five_field = CronSchedule::parse("* * * * *").unwrap();
    let seven_field = CronSchedule::parse("0 * * * * * *").unwrap();
    assert_eq!(five_field.normalized(), seven_field.normalized());

    let first = service
        .schedule_cron(EchoTask(vec![1]), five_field, options(128))
        .await
        .unwrap();
    let second = service
        .schedule_cron(EchoTask(vec![1]), seven_field, options(128))
        .await
        .unwrap();

    assert_eq!(first.id(), second.id());
    assert_eq!(cron_schedules_gauge(&service.render_metrics()), 1);

    first.cancel().await.unwrap();
    service.shutdown().await.unwrap();
}

/// 命中一条已 cancel、仅为 result TTL 保留的 record 时必须被替换而不是复用：
/// 新 handle 触发的是全新的 occurrence 序列，旧 record 的历史不会渗进新 schedule。
#[tokio::test(start_paused = true)]
async fn duplicate_registration_after_cancel_replaces_the_retained_record() {
    let service = TaskService::new(settings()).unwrap();
    service.register_normal::<EchoTask>().unwrap();

    let first = service
        .schedule_cron(EchoTask(vec![1]), every_second(), options(128))
        .await
        .unwrap();
    tokio::time::advance(Duration::from_secs(1)).await;
    let first_occurrence = wait_occurrence(&first).await;
    first_occurrence.result().await.unwrap();

    assert_eq!(first.cancel().await.unwrap(), CronCancelOutcome::Cancelled);
    assert_eq!(
        cron_schedules_gauge(&service.render_metrics()),
        1,
        "cancelled schedule is still retained until its occurrence result expires"
    );

    let second = service
        .schedule_cron(EchoTask(vec![1]), every_second(), options(128))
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
        "an old handle must not cancel the replacement record"
    );
    tokio::time::advance(Duration::from_secs(2)).await;
    assert_eq!(
        wait_occurrence(&second)
            .await
            .result()
            .await
            .unwrap()
            .as_ref(),
        &TaskOutcome::Succeeded(vec![1])
    );
    assert_eq!(second.cancel().await.unwrap(), CronCancelOutcome::Cancelled);
    service.shutdown().await.unwrap();
}

/// 旧 record 被 `remove_stale` 逐出 map 后仍靠 `first` 的 `Arc` 存活到自己那条
/// 保留 occurrence 的 result TTL 到期；到期触发的清理必须只删自己，不能顺手
/// 删掉复用同一个 id、此刻正 active 的新 record，否则新 schedule 会静默停摆。
#[tokio::test(start_paused = true)]
async fn replaced_schedule_keeps_firing_after_the_retained_records_ttl_expires() {
    let service = TaskService::new(settings()).unwrap();
    service.register_normal::<EchoTask>().unwrap();

    let first = service
        .schedule_cron(EchoTask(vec![1]), every_second(), options(128))
        .await
        .unwrap();
    tokio::time::advance(Duration::from_secs(1)).await;
    wait_occurrence(&first).await.result().await.unwrap();
    assert_eq!(first.cancel().await.unwrap(), CronCancelOutcome::Cancelled);

    let second = service
        .schedule_cron(EchoTask(vec![1]), every_second(), options(128))
        .await
        .unwrap();
    assert_eq!(first.id(), second.id());

    tokio::time::advance(Duration::from_secs(6)).await;
    settle().await;

    assert_eq!(
        cron_schedules_gauge(&service.render_metrics()),
        1,
        "old retained record's TTL cleanup must not evict the replacement schedule"
    );

    let occurrence = wait_occurrence(&second).await;
    assert_eq!(
        occurrence.result().await.unwrap().as_ref(),
        &TaskOutcome::Succeeded(vec![1]),
        "the replacement schedule must still be scanned and fired after the old record's cleanup"
    );

    second.cancel().await.unwrap();
    service.shutdown().await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn an_old_handle_cannot_cancel_a_recreated_schedule_without_retained_history() {
    let service = TaskService::new(settings()).unwrap();
    service.register_normal::<EchoTask>().unwrap();
    let first = service
        .schedule_cron(EchoTask(vec![1]), every_second(), options(128))
        .await
        .unwrap();
    assert_eq!(first.cancel().await.unwrap(), CronCancelOutcome::Cancelled);
    assert_eq!(cron_schedules_gauge(&service.render_metrics()), 0);

    let second = service
        .schedule_cron(EchoTask(vec![1]), every_second(), options(128))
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
            .result()
            .await
            .unwrap()
            .as_ref(),
        &TaskOutcome::Succeeded(vec![1])
    );
    assert_eq!(second.cancel().await.unwrap(), CronCancelOutcome::Cancelled);
    service.shutdown().await.unwrap();
}

async fn wait_occurrence<T: kxed_task::TaskSpec>(
    handle: &kxed_task::CronHandle<T>,
) -> kxed_task::TaskHandle<T> {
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
