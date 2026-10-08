use super::cron_service::wait_occurrences;
use super::service_support::{options, settings, Host, Probe};
use super::support::DatabaseFixture;
use chrono::{Datelike, Timelike};
use kxed_core::audit::Actor;
use kxed_task::storage::{CronAdmission, CronStore, StoredCronSchedule, TaskStoreError};
use kxed_task::{CronCancelOutcome, CronHandle, CronScheduleError, CronScheduleId};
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
    host.service
        .schedule_cron(probe, expression, options())
        .await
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

/// 取消当前版本注册的模板，在同一 id 上换入按 `edit` 改写的旧版本字节；模板首字节是 format 标记。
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
        first_due_unix_millis: first_due.unwrap_or(record.next_due_unix_millis.unwrap()),
        actor: Actor::system(),
        ..record.admission
    };
    fixture.store.register_cron(admission).await.unwrap()
}

/// 星期换算前版本写下的 format 2 模板：内容为 7 field 字面展开，与当前版本的 format 标记只差首字节。
pub(crate) async fn plant_pre_conversion(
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

/// 按字符串判定换算的版本对触发集合相同的星期写法写下 format 3 的 5 field 原文或 format 4 标记，这类记录照常触发，两种写法重复注册都复用原代次。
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
        let now = fixture.store.clock_unix_millis().await.unwrap();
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
            .lookup_schedule::<Probe>(planted.admission.id)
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

/// 升级前落库的 5 field 计划在同一 id 上被同一调用迁移为 crontab 星期语义，不留下按旧语义触发的第二条计划。
#[tokio::test]
async fn a_five_field_call_migrates_its_pre_conversion_record_in_place() {
    let fixture = DatabaseFixture::new().await;
    let host = host(&fixture).await;
    let legacy = plant_pre_conversion(&fixture, &host, "0 0 9 * * 1-5 *").await;
    let old = host
        .service
        .lookup_schedule::<Probe>(legacy.admission.id)
        .await
        .unwrap();
    let upgraded = schedule(&host, "0 9 * * 1-5").await.unwrap();
    assert_eq!(upgraded.id(), legacy.admission.id);
    let after = stored(&fixture, upgraded.id()).await;
    assert!(!after.cancelled);
    assert_ne!(after.incarnation, legacy.incarnation);
    let next =
        chrono::DateTime::from_timestamp_millis(after.next_due_unix_millis.unwrap()).unwrap();
    assert!(next.weekday().number_from_monday() <= 5);
    assert_eq!((next.hour(), next.minute(), next.second()), (9, 0, 0));
    assert_eq!(old.cancel().await.unwrap(), CronCancelOutcome::Superseded);
    assert!(!stored(&fixture, upgraded.id()).await.cancelled);
    schedule(&host, "0 9 * * 1-5").await.unwrap();
    assert_eq!(
        stored(&fixture, upgraded.id()).await.incarnation,
        after.incarnation
    );
    assert!(conflicts(&schedule(&host, "0 0 9 * * 1-5 *").await));
    assert_eq!(
        upgraded.cancel().await.unwrap(),
        CronCancelOutcome::Cancelled
    );
    host.service.shutdown().await.unwrap();
}

/// 当前版本注册的 5 field 计划与其字面 7 field 展开共享 id，语义不同时后注册者得到冲突，先注册者保持生效。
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

/// 星期写法不同但换算前后触发集合相同的 5 field 与 7 field 调用是同一计划，任一顺序都复用先注册的代次。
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

/// 7 field 调用认领触发集合相同的旧记录时沿用停机前的游标，积压的 occurrence 不被跳过。
#[tokio::test]
async fn a_seven_field_claim_keeps_the_backlog_cursor() {
    let fixture = DatabaseFixture::new().await;
    let host = host(&fixture).await;
    let expression = "0 0 9 * * 1-5 *";
    let backlog = fixture.store.clock_unix_millis().await.unwrap() - 3 * 3_600_000;
    let legacy = replant(&fixture, &host, expression, Some(backlog), |input| {
        assert_eq!(input[0], 4);
        input[0] = 2;
    })
    .await;
    let claimed = schedule(&host, expression).await.unwrap();
    let after = stored(&fixture, claimed.id()).await;
    assert_ne!(after.incarnation, legacy.incarnation);
    assert_eq!(after.next_due_unix_millis, Some(backlog));
    assert_eq!(
        claimed.cancel().await.unwrap(),
        CronCancelOutcome::Cancelled
    );
    host.service.shutdown().await.unwrap();
}

/// 无法解释的计划游标停在过去，数量超过一页扫描时，其后的健康计划仍须照常触发。
#[tokio::test]
async fn uninterpretable_schedules_filling_a_scan_page_do_not_starve_healthy_ones() {
    let fixture = DatabaseFixture::new().await;
    let host = host(&fixture).await;
    let mut scanning = settings();
    scanning.cron_scan_limit = 4;
    let now = fixture.store.clock_unix_millis().await.unwrap();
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
        .lookup_schedule::<Probe>(healthy.id())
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

/// 两个进程在同一旧记录上认领、取消、重建与推进，全部可达交错都按 STORAGE.md 的状态机线性化。
#[tokio::test]
async fn every_interleaving_of_legacy_claims_matches_the_schedule_state_machine() {
    let fixture = DatabaseFixture::new().await;
    crate::cron_model::check_legacy_claims(Arc::new(fixture.store.clone())).await;
}

/// 升级前落库的记录也可能来自 7 field 调用：该调用认领记录并保留引擎星期语义，此后同 id 的 5 field 调用得到冲突。
#[tokio::test]
async fn a_seven_field_call_claims_its_pre_conversion_record() {
    let fixture = DatabaseFixture::new().await;
    let host = host(&fixture).await;
    let legacy = plant_pre_conversion(&fixture, &host, "0 0 9 * * 1-5 *").await;
    let old = host
        .service
        .lookup_schedule::<Probe>(legacy.admission.id)
        .await
        .unwrap();
    let claimed = schedule(&host, "0 0 9 * * 1-5 *").await.unwrap();
    assert_eq!(claimed.id(), legacy.admission.id);
    let after = stored(&fixture, claimed.id()).await;
    assert!(!after.cancelled);
    assert_ne!(after.incarnation, legacy.incarnation);
    assert_eq!(old.cancel().await.unwrap(), CronCancelOutcome::Superseded);
    assert!(!stored(&fixture, claimed.id()).await.cancelled);
    let next =
        chrono::DateTime::from_timestamp_millis(after.next_due_unix_millis.unwrap()).unwrap();
    assert!(next.weekday().number_from_sunday() <= 5);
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
