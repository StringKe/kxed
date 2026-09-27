use super::FaultStore;
use crate::cron_upgrade::{plant_pre_conversion, replant};
use crate::service_support::{options, settings, Host, Probe};
use crate::support::{admission, DatabaseFixture};
use chrono::Datelike;
use kxed_core::audit::Actor;
use kxed_task::storage::{
    CronAdmission, CronAdvance, CronOccurrenceQuery, CronStore, TaskAdmission, TaskStoreError,
};
use kxed_task::{CronHandle, CronSchedule, CronScheduleError};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;

async fn host(store: Arc<FaultStore>) -> Host {
    let mut disabled = settings();
    disabled.scheduling_enabled = false;
    Host::with_settings(store, 1, disabled).await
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

/// 认领的替换已提交而确认丢失，调用方得到待确认；计划不停在已取消状态，重试相同调用返回已提交的新代次。
#[tokio::test]
async fn a_claim_whose_reply_is_lost_reports_commit_unknown_and_a_retry_returns_the_new_incarnation(
) {
    let fixture = DatabaseFixture::new().await;
    let store = FaultStore::new(fixture.store.clone());
    let host = host(store.clone()).await;
    let legacy = plant_pre_conversion(&fixture, &host, "0 0 9 * * 1-5 *").await;
    store.lose_cron_replace_reply.store(true, Ordering::Release);
    let error = schedule(&host, "0 9 * * 1-5").await.unwrap_err();
    let CronScheduleError::Storage(TaskStoreError::CronCommitUnknown(id)) = error else {
        panic!("{error:?}");
    };
    assert_eq!(id, legacy.admission.id);
    let committed = fixture.store.get_cron(id).await.unwrap().unwrap();
    assert!(!committed.cancelled);
    assert_ne!(committed.incarnation, legacy.incarnation);
    let retried = schedule(&host, "0 9 * * 1-5").await.unwrap();
    assert_eq!(retried.id(), id);
    let record = fixture.store.get_cron(id).await.unwrap().unwrap();
    assert_eq!(record.incarnation, committed.incarnation);
    let next =
        chrono::DateTime::from_timestamp_millis(record.next_due_unix_millis.unwrap()).unwrap();
    assert!(next.weekday().number_from_monday() <= 5);
    host.service.shutdown().await.unwrap();
}

/// 两个进程以不同写法并发认领同一旧记录，另一方抢先完成替换，本方得到确定的冲突而不是待确认。
#[tokio::test]
async fn a_claim_losing_the_rebuild_to_a_rival_spelling_reports_the_conflict() {
    let fixture = DatabaseFixture::new().await;
    let store = FaultStore::new(fixture.store.clone());
    let host = host(store.clone()).await;
    let legacy = plant_pre_conversion(&fixture, &host, "0 0 9 * * 1-5 *").await;
    let mut input = legacy.admission.input.to_vec();
    input[0] = 4;
    let rival = CronAdmission {
        fingerprint: blake3::derive_key("kxed.task.cron.template.v1", &input),
        input: input.into(),
        first_due_unix_millis: legacy.next_due_unix_millis.unwrap(),
        actor: Actor::system(),
        ..legacy.admission.clone()
    };
    *store.replace_before_cron_replace.lock().unwrap() = Some(rival.clone());
    let error = schedule(&host, "0 9 * * 1-5").await.unwrap_err();
    assert!(
        matches!(
            error,
            CronScheduleError::Storage(TaskStoreError::IdempotencyConflict)
        ),
        "{error:?}"
    );
    let record = fixture
        .store
        .get_cron(legacy.admission.id)
        .await
        .unwrap()
        .unwrap();
    assert!(!record.cancelled);
    assert_eq!(record.admission.input, rival.input);
    host.service.shutdown().await.unwrap();
}

/// 两个进程以同一 7 field 写法并发认领带积压的旧记录，另一方抢先替换；本方重读得到对方沿用旧游标的新代次，积压照常补跑。
#[tokio::test]
async fn a_claim_losing_to_a_rival_of_the_same_spelling_keeps_the_legacy_backlog() {
    let fixture = DatabaseFixture::new().await;
    let store = FaultStore::new(fixture.store.clone());
    let host = host(store.clone()).await;
    let expression = "0 0 9 * * 1-5 *";
    let backlog = fixture.store.clock_unix_millis().await.unwrap() - 3 * 86_400_000;
    let legacy = replant(&fixture, &host, expression, Some(backlog), |input| {
        assert_eq!(input[0], 4);
        input[0] = 2;
    })
    .await;
    let mut input = legacy.admission.input.to_vec();
    input[0] = 4;
    let rival = CronAdmission {
        fingerprint: blake3::derive_key("kxed.task.cron.template.v1", &input),
        input: input.into(),
        first_due_unix_millis: backlog,
        actor: Actor::system(),
        ..legacy.admission.clone()
    };
    *store.replace_before_cron_replace.lock().unwrap() = Some(rival.clone());
    let claimed = schedule(&host, expression).await.unwrap();
    assert!(store.replace_before_cron_replace.lock().unwrap().is_none());
    assert_eq!(claimed.id(), legacy.admission.id);
    let record = fixture.store.get_cron(claimed.id()).await.unwrap().unwrap();
    assert!(!record.cancelled);
    assert_ne!(record.incarnation, legacy.incarnation);
    assert_eq!(record.admission.input, rival.input);
    assert_eq!(record.next_due_unix_millis, Some(backlog));
    host.service.shutdown().await.unwrap();
}

/// 认领读到旧游标之后、替换之前另一进程已按旧代次触发该游标，且这个 occurrence 的 Task 已过保留期；
/// 新代次仍从下一个触发点起算，同一 scheduled instant 只触发一次。
#[tokio::test]
async fn a_claim_racing_an_advance_of_the_legacy_cursor_does_not_refire_it() {
    let fixture = DatabaseFixture::new().await;
    let store = FaultStore::new(fixture.store.clone());
    let host = host(store.clone()).await;
    let expression = "0 0 9 * * 1-5 *";
    let backlog = fixture.store.clock_unix_millis().await.unwrap() - 3 * 86_400_000;
    let legacy = replant(&fixture, &host, expression, Some(backlog), |input| {
        assert_eq!(input[0], 4);
        input[0] = 2;
    })
    .await;
    *store.advance_before_cron_replace.lock().unwrap() = Some(CronAdvance {
        id: legacy.admission.id,
        incarnation: legacy.incarnation,
        scheduled_unix_millis: backlog,
        next_due_unix_millis: Some(backlog + 1),
        task: TaskAdmission {
            task_type: legacy.admission.task_type.clone(),
            ..admission()
        },
        retention: Duration::from_secs(60),
    });
    let claimed = schedule(&host, expression).await.unwrap();
    assert!(store.advance_before_cron_replace.lock().unwrap().is_none());
    let old = fixture
        .store
        .cron_occurrences(CronOccurrenceQuery {
            id: legacy.admission.id,
            incarnation: legacy.incarnation,
            after: None,
            limit: 32,
        })
        .await
        .unwrap();
    assert!(old.is_empty(), "竞争触发的 occurrence 已过保留期");
    let record = fixture.store.get_cron(claimed.id()).await.unwrap().unwrap();
    assert_ne!(record.incarnation, legacy.incarnation);
    assert!(record.next_due_unix_millis.unwrap() > backlog);
    host.service.shutdown().await.unwrap();
}

/// 认领在替换旧代次之前读完数据库时钟，替换之后的时钟故障不影响已提交的新代次。
#[tokio::test]
async fn a_claim_reads_the_database_clock_before_replacing_the_legacy_record() {
    let fixture = DatabaseFixture::new().await;
    let store = FaultStore::new(fixture.store.clone());
    let host = host(store.clone()).await;
    let legacy = plant_pre_conversion(&fixture, &host, "0 0 9 * * 1-5 *").await;
    store
        .fail_clock_after_cron_replace
        .store(true, Ordering::Release);
    let upgraded = schedule(&host, "0 9 * * 1-5").await.unwrap();
    assert!(store.fail_cron_clock.swap(false, Ordering::AcqRel));
    let record = fixture
        .store
        .get_cron(upgraded.id())
        .await
        .unwrap()
        .unwrap();
    assert!(!record.cancelled);
    assert_ne!(record.incarnation, legacy.incarnation);
    host.service.shutdown().await.unwrap();
}
