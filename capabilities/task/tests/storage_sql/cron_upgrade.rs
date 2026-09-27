use super::service_support::{options, settings, Host, Probe};
use super::support::DatabaseFixture;
use chrono::{Datelike, Timelike};
use kxed_core::audit::Actor;
use kxed_task::storage::{CronAdmission, CronStore, StoredCronSchedule, TaskStoreError};
use kxed_task::{CronCancelOutcome, CronHandle, CronSchedule, CronScheduleError, CronScheduleId};
use std::sync::Arc;

async fn host(fixture: &DatabaseFixture) -> Host {
    let mut disabled = settings();
    disabled.scheduling_enabled = false;
    Host::with_settings(Arc::new(fixture.store.clone()), 1, disabled).await
}

async fn schedule(host: &Host, expression: &str) -> Result<CronHandle<Probe>, CronScheduleError> {
    let probe = Probe {
        wait: false,
        failures: 0,
    };
    let expression = CronSchedule::parse(expression).unwrap();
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

/// 在同一 id 上换入星期换算前版本写下的 format 2 模板：内容为 7 field 字面展开，与当前版本的 format 标记只差首字节。
pub(crate) async fn plant_pre_conversion(
    fixture: &DatabaseFixture,
    host: &Host,
    expanded: &str,
) -> StoredCronSchedule {
    let current = schedule(host, expanded).await.unwrap();
    let record = stored(fixture, current.id()).await;
    assert_eq!(
        current.cancel().await.unwrap(),
        CronCancelOutcome::Cancelled
    );
    let mut input = record.admission.input.to_vec();
    assert_eq!(input[0], 4);
    input[0] = 2;
    let admission = CronAdmission {
        fingerprint: blake3::derive_key("kxed.task.cron.template.v1", &input),
        input: input.into(),
        first_due_unix_millis: record.next_due_unix_millis.unwrap(),
        actor: Actor::system(),
        ..record.admission
    };
    fixture.store.register_cron(admission).await.unwrap()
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
    assert_eq!(
        old.cancel().await.unwrap(),
        CronCancelOutcome::AlreadyCancelled
    );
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

/// 升级前落库的记录也可能来自 7 field 调用：该调用认领记录并保留引擎星期语义，此后同 id 的 5 field 调用得到冲突。
#[tokio::test]
async fn a_seven_field_call_claims_its_pre_conversion_record() {
    let fixture = DatabaseFixture::new().await;
    let host = host(&fixture).await;
    let legacy = plant_pre_conversion(&fixture, &host, "0 0 9 * * 1-5 *").await;
    let claimed = schedule(&host, "0 0 9 * * 1-5 *").await.unwrap();
    assert_eq!(claimed.id(), legacy.admission.id);
    let after = stored(&fixture, claimed.id()).await;
    assert!(!after.cancelled);
    assert_ne!(after.incarnation, legacy.incarnation);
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
