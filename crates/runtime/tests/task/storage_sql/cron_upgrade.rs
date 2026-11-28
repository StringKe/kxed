use super::cron_service::wait_occurrences;
use super::service_support::{settings, Host, Probe};
use super::support::DatabaseFixture;
use jiff::Timestamp;
use kxed_core::audit::Actor;
use kxed_runtime::task::storage::{CronAdmission, CronStore, StoredCronSchedule, TaskStoreError};
use kxed_runtime::task::{CronCancelOutcome, CronHandle, CronScheduleError, CronScheduleId};
use std::sync::Arc;

async fn host(fixture: &DatabaseFixture) -> Host {
    let mut disabled = settings();
    disabled.scheduling_enabled = false;
    Host::with_settings(Arc::new(fixture.store.clone()), 1, disabled).await
}

pub(crate) use crate::cron_model::cron;

async fn schedule(host: &Host, expression: &str) -> Result<CronHandle<Probe>, CronScheduleError> {
    let probe = Probe {
        wait: false,
        failures: 0,
    };
    let expression = cron(expression);
    host.service.schedule_cron(expression, probe).await
}

async fn stored(fixture: &DatabaseFixture, id: CronScheduleId) -> StoredCronSchedule {
    fixture.store.get_cron(id).await.unwrap().unwrap()
}

fn conflicts(result: &Result<CronHandle<Probe>, CronScheduleError>) -> bool {
    matches!(
        result,
        Err(CronScheduleError::Storage(
            TaskStoreError::IdempotencyConflict
        ))
    )
}

/// 取消当前注册的模板，在同一 id 上换入按 `edit` 改写的模板字节；首字节为 format 标记。
pub(crate) async fn replant(
    fixture: &DatabaseFixture,
    host: &Host,
    expression: &str,
    first_due: Option<i64>,
    edit: impl FnOnce(&mut Vec<u8>),
) -> StoredCronSchedule {
    let current = schedule(host, expression).await.unwrap();
    let record = stored(fixture, current.id()).await;
    assert_eq!(
        current.cancel().await.unwrap(),
        CronCancelOutcome::Cancelled
    );
    let mut input = record.admission.input.to_vec();
    edit(&mut input);
    let admission = CronAdmission {
        fingerprint: blake3::derive_key("kxed.task.cron.template.v1", &input),
        input: input.into(),
        first_due_unix_ms: first_due.unwrap_or(record.next_due_unix_ms.unwrap()),
        actor: Actor::system(),
        ..record.admission
    };
    fixture.store.register_cron(admission).await.unwrap()
}

/// 待认领的 format 2 模板：内容为 7 field 字面展开，与 format 4 标记仅差首字节。
pub(crate) async fn plant_format2(
    fixture: &DatabaseFixture,
    host: &Host,
    expanded: &str,
) -> StoredCronSchedule {
    replant(fixture, host, expanded, None, |input| {
        assert_eq!(input[0], 4);
        input[0] = 2;
    })
    .await
}

/// format 3（5 field 原文）与 format 4（7 field 展开）记录在触发集合相同时照常触发，两种写法重复注册均复用当前代次。
#[tokio::test]
async fn string_compared_format_three_and_four_records_keep_firing_and_accept_both_spellings() {
    let fixture = DatabaseFixture::new().await;
    let host = host(&fixture).await;
    let running = Host::with_settings(Arc::new(fixture.store.clone()), 2, settings()).await;
    for (hour, weekdays, format) in [
        (9, "*/2", 3),
        (10, "*/2", 4),
        (11, "1-7", 3),
        (12, "1-7", 4),
    ] {
        let crontab = format!("0 {hour} * * {weekdays}");
        let expanded = format!("0 0 {hour} * * {weekdays} *");
        let written = if format == 3 { &crontab } else { &expanded };
        let now = fixture.store.clock_unix_ms().await.unwrap();
        let planted = replant(&fixture, &host, &expanded, Some(now), |input| {
            assert_eq!(input[0], 2);
            input[0] = format;
            let prefixed = |text: &str| [&[text.len() as u8][..], text.as_bytes()].concat();
            let (from, to) = (prefixed(&expanded), prefixed(written));
            let at = input
                .windows(from.len())
                .position(|window| window == from)
                .unwrap();
            *input = [&input[..at], &to[..], &input[at + from.len()..]].concat();
        })
        .await;
        let handle = running
            .service
            .lookup_cron::<Probe>(planted.admission.id)
            .await
            .unwrap();
        wait_occurrences(&handle, 1).await;
        for spelling in [&crontab, &expanded] {
            let repeated = schedule(&host, spelling).await.unwrap();
            assert_eq!(
                repeated.id(),
                planted.admission.id,
                "{written} <- {spelling}"
            );
            let after = stored(&fixture, planted.admission.id).await;
            assert!(!after.cancelled, "{written} <- {spelling}");
            assert_eq!(
                after.incarnation, planted.incarnation,
                "{written} <- {spelling}"
            );
            assert_eq!(after.admission.input, planted.admission.input);
        }
        assert_eq!(handle.cancel().await.unwrap(), CronCancelOutcome::Cancelled);
    }
    running.service.shutdown().await.unwrap();
    host.service.shutdown().await.unwrap();
}

/// 待认领的 format 2 计划在同一 id 上由 5 field 调用认领为 crontab 星期语义，仅保留单条计划。
#[tokio::test]
async fn a_five_field_call_claims_a_format_two_record_in_place() {
    let fixture = DatabaseFixture::new().await;
    let host = host(&fixture).await;
    let format2 = plant_format2(&fixture, &host, "0 0 9 * * 1-5 *").await;
    let prior = host
        .service
        .lookup_cron::<Probe>(format2.admission.id)
        .await
        .unwrap();
    let claimed = schedule(&host, "0 9 * * 1-5").await.unwrap();
    assert_eq!(claimed.id(), format2.admission.id);
    let after = stored(&fixture, claimed.id()).await;
    assert!(!after.cancelled);
    assert_ne!(after.incarnation, format2.incarnation);
    let next = Timestamp::from_millisecond(after.next_due_unix_ms.unwrap()).unwrap();
    let next = next.to_zoned_datetime(jiff::tz::TimeZone::UTC);
    assert!(next.weekday().to_monday_one_offset() <= 5);
    assert_eq!((next.hour(), next.minute(), next.second()), (9, 0, 0));
    assert_eq!(prior.cancel().await.unwrap(), CronCancelOutcome::Superseded);
    assert!(!stored(&fixture, claimed.id()).await.cancelled);
    schedule(&host, "0 9 * * 1-5").await.unwrap();
    assert_eq!(
        stored(&fixture, claimed.id()).await.incarnation,
        after.incarnation
    );
    assert!(conflicts(&schedule(&host, "0 0 9 * * 1-5 *").await));
    assert_eq!(
        claimed.cancel().await.unwrap(),
        CronCancelOutcome::Cancelled
    );
    host.service.shutdown().await.unwrap();
}

/// 5 field 计划与其字面 7 field 展开共享 id，星期语义不同时后注册者返回冲突，先注册者保持生效。
#[tokio::test]
async fn a_five_field_schedule_and_its_literal_expansion_conflict_in_either_order() {
    let fixture = DatabaseFixture::new().await;
    let host = host(&fixture).await;
    let engine = schedule(&host, "0 0 9 * * 1-5 *").await.unwrap();
    let before = stored(&fixture, engine.id()).await;
    assert!(conflicts(&schedule(&host, "0 9 * * 1-5").await));
    let after = stored(&fixture, engine.id()).await;
    assert!(!after.cancelled);
    assert_eq!(after.incarnation, before.incarnation);
    assert_eq!(after.admission.input, before.admission.input);
    schedule(&host, "0 0 9 * * 1-5 *").await.unwrap();
    assert_eq!(engine.cancel().await.unwrap(), CronCancelOutcome::Cancelled);

    let crontab = schedule(&host, "0 10 * * 1-5").await.unwrap();
    let before = stored(&fixture, crontab.id()).await;
    assert!(conflicts(&schedule(&host, "0 0 10 * * 1-5 *").await));
    assert_eq!(
        stored(&fixture, crontab.id()).await.incarnation,
        before.incarnation
    );
    assert_eq!(
        crontab.cancel().await.unwrap(),
        CronCancelOutcome::Cancelled
    );
    host.service.shutdown().await.unwrap();
}

/// 星期写法不同但触发集合相同的 5 field 与 7 field 调用共享同一计划，任一顺序均复用先注册的代次。
#[tokio::test]
async fn equivalent_five_and_seven_field_weekdays_share_one_record() {
    let fixture = DatabaseFixture::new().await;
    let host = host(&fixture).await;
    for (crontab, expanded) in [
        ("0 9 * * */2", "0 0 9 * * */2 *"),
        ("0 10 * * 1-7", "0 0 10 * * 1-7 *"),
    ] {
        for (first, second) in [(crontab, expanded), (expanded, crontab)] {
            let registered = schedule(&host, first).await.unwrap();
            let before = stored(&fixture, registered.id()).await;
            let repeated = schedule(&host, second).await.unwrap();
            assert_eq!(repeated.id(), registered.id(), "{first} -> {second}");
            let after = stored(&fixture, registered.id()).await;
            assert!(!after.cancelled, "{first} -> {second}");
            assert_eq!(after.incarnation, before.incarnation, "{first} -> {second}");
            assert_eq!(after.admission.input, before.admission.input);
            assert_eq!(
                registered.cancel().await.unwrap(),
                CronCancelOutcome::Cancelled
            );
        }
    }
    host.service.shutdown().await.unwrap();
}

/// 7 field 调用认领触发集合相同的 format 2 记录时沿用既有游标，积压的 occurrence 照常保留。
#[tokio::test]
async fn a_seven_field_claim_keeps_the_backlog_cursor() {
    let fixture = DatabaseFixture::new().await;
    let host = host(&fixture).await;
    let expression = "0 0 9 * * 1-5 *";
    let backlog = fixture.store.clock_unix_ms().await.unwrap() - 3 * 3_600_000;
    let format2 = replant(&fixture, &host, expression, Some(backlog), |input| {
        assert_eq!(input[0], 4);
        input[0] = 2;
    })
    .await;
    let claimed = schedule(&host, expression).await.unwrap();
    let after = stored(&fixture, claimed.id()).await;
    assert_ne!(after.incarnation, format2.incarnation);
    assert_eq!(after.next_due_unix_ms, Some(backlog));
    assert_eq!(
        claimed.cancel().await.unwrap(),
        CronCancelOutcome::Cancelled
    );
    host.service.shutdown().await.unwrap();
}

/// 无法解释的计划游标早于当前时刻且数量超过单页扫描上限时，后续健康计划仍照常触发。
#[tokio::test]
async fn uninterpretable_schedules_filling_a_scan_page_do_not_starve_healthy_ones() {
    let fixture = DatabaseFixture::new().await;
    let host = host(&fixture).await;
    let mut scanning = settings();
    scanning.cron_scan_limit = 4;
    let now = fixture.store.clock_unix_ms().await.unwrap();
    for hour in 0..=scanning.cron_scan_limit {
        let expression = format!("0 0 {hour} * * * *");
        replant(&fixture, &host, &expression, Some(now - 60_000), |input| {
            input[0] = 99;
        })
        .await;
    }
    let healthy = schedule(&host, "* * * * * * *").await.unwrap();
    let running = Host::with_settings(Arc::new(fixture.store.clone()), 2, scanning).await;
    let handle = running
        .service
        .lookup_cron::<Probe>(healthy.id())
        .await
        .unwrap();
    wait_occurrences(&handle, 1).await;
    assert_eq!(
        healthy.cancel().await.unwrap(),
        CronCancelOutcome::Cancelled
    );
    running.service.shutdown().await.unwrap();
    host.service.shutdown().await.unwrap();
}

/// 两个进程在同一 format 2 记录上认领、取消、重建与推进，全部可达交错均符合计划记录状态机。
#[tokio::test]
async fn every_interleaving_of_format_two_claims_matches_the_schedule_state_machine() {
    let fixture = DatabaseFixture::new().await;
    crate::cron_model::check_legacy_claims(Arc::new(fixture.store.clone())).await;
}

/// 7 field 调用认领 format 2 记录并保留引擎星期语义，此后同 id 的 5 field 调用返回冲突。
#[tokio::test]
async fn a_seven_field_call_claims_its_format_two_record() {
    let fixture = DatabaseFixture::new().await;
    let host = host(&fixture).await;
    let format2 = plant_format2(&fixture, &host, "0 0 9 * * 1-5 *").await;
    let prior = host
        .service
        .lookup_cron::<Probe>(format2.admission.id)
        .await
        .unwrap();
    let claimed = schedule(&host, "0 0 9 * * 1-5 *").await.unwrap();
    assert_eq!(claimed.id(), format2.admission.id);
    let after = stored(&fixture, claimed.id()).await;
    assert!(!after.cancelled);
    assert_ne!(after.incarnation, format2.incarnation);
    assert_eq!(prior.cancel().await.unwrap(), CronCancelOutcome::Superseded);
    assert!(!stored(&fixture, claimed.id()).await.cancelled);
    let next = Timestamp::from_millisecond(after.next_due_unix_ms.unwrap()).unwrap();
    assert!(
        next.to_zoned_datetime(jiff::tz::TimeZone::UTC)
            .weekday()
            .to_sunday_one_offset()
            <= 5
    );
    assert!(conflicts(&schedule(&host, "0 9 * * 1-5").await));
    assert_eq!(
        stored(&fixture, claimed.id()).await.incarnation,
        after.incarnation
    );
    assert_eq!(
        claimed.cancel().await.unwrap(),
        CronCancelOutcome::Cancelled
    );
    host.service.shutdown().await.unwrap();
}
