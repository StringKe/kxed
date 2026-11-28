use super::FaultStore;
use crate::cron_upgrade::{cron, plant_format2, replant};
use crate::service_support::{settings, Host, Probe};
use crate::support::{admission, DatabaseFixture};
use jiff::Timestamp;
use kxed_core::audit::Actor;
use kxed_runtime::task::storage::{
    CronAdmission, CronAdvance, CronOccurrenceQuery, CronStore, TaskAdmission, TaskStoreError,
};
use kxed_runtime::task::{CronHandle, CronScheduleError};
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
    let expression = cron(expression);
    host.service.schedule_cron(expression, probe).await
}

/// 认领替换已提交而确认丢失时返回待确认；计划保持激活态，重试相同调用返回已提交的新代次。
#[tokio::test]
async fn a_claim_whose_reply_is_lost_reports_commit_unknown_and_a_retry_returns_the_new_incarnation(
) {
    let fixture = DatabaseFixture::new().await;
    let store = FaultStore::new(fixture.store.clone());
    let host = host(store.clone()).await;
    let format2 = plant_format2(&fixture, &host, "0 0 9 * * 1-5 *").await;
    store.lose_cron_replace_reply.store(true, Ordering::Release);
    let error = schedule(&host, "0 9 * * 1-5").await.unwrap_err();
    let CronScheduleError::Storage(TaskStoreError::CronCommitUnknown(id)) = error else {
        panic!("{error:?}");
    };
    assert_eq!(id, format2.admission.id);
    let committed = fixture.store.get_cron(id).await.unwrap().unwrap();
    assert!(!committed.cancelled);
    assert_ne!(committed.incarnation, format2.incarnation);
    let retried = schedule(&host, "0 9 * * 1-5").await.unwrap();
    assert_eq!(retried.id(), id);
    let record = fixture.store.get_cron(id).await.unwrap().unwrap();
    assert_eq!(record.incarnation, committed.incarnation);
    let next = Timestamp::from_millisecond(record.next_due_unix_ms.unwrap()).unwrap();
    assert!(
        next.to_zoned_datetime(jiff::tz::TimeZone::UTC)
            .weekday()
            .to_monday_one_offset()
            <= 5
    );
    host.service.shutdown().await.unwrap();
}

/// 两个进程以不同写法并发认领同一 format 2 记录，另一方抢先完成替换时，本方返回确定冲突而非待确认。
#[tokio::test]
async fn a_claim_losing_the_rebuild_to_a_rival_spelling_reports_the_conflict() {
    let fixture = DatabaseFixture::new().await;
    let store = FaultStore::new(fixture.store.clone());
    let host = host(store.clone()).await;
    let format2 = plant_format2(&fixture, &host, "0 0 9 * * 1-5 *").await;
    let mut input = format2.admission.input.to_vec();
    input[0] = 4;
    let rival = CronAdmission {
        fingerprint: blake3::derive_key("kxed.task.cron.template.v1", &input),
        input: input.into(),
        first_due_unix_ms: format2.next_due_unix_ms.unwrap(),
        actor: Actor::system(),
        ..format2.admission.clone()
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
        .get_cron(format2.admission.id)
        .await
        .unwrap()
        .unwrap();
    assert!(!record.cancelled);
    assert_eq!(record.admission.input, rival.input);
    host.service.shutdown().await.unwrap();
}

/// 两个进程以同一 7 field 写法并发认领带积压的 format 2 记录，另一方抢先替换后，本方重读得到沿用积压游标的新代次。
#[tokio::test]
async fn a_claim_losing_to_a_rival_of_the_same_spelling_keeps_the_format_two_backlog() {
    let fixture = DatabaseFixture::new().await;
    let store = FaultStore::new(fixture.store.clone());
    let host = host(store.clone()).await;
    let expression = "0 0 9 * * 1-5 *";
    let backlog = fixture.store.clock_unix_ms().await.unwrap() - 3 * 86_400_000;
    let format2 = replant(&fixture, &host, expression, Some(backlog), |input| {
        assert_eq!(input[0], 4);
        input[0] = 2;
    })
    .await;
    let mut input = format2.admission.input.to_vec();
    input[0] = 4;
    let rival = CronAdmission {
        fingerprint: blake3::derive_key("kxed.task.cron.template.v1", &input),
        input: input.into(),
        first_due_unix_ms: backlog,
        actor: Actor::system(),
        ..format2.admission.clone()
    };
    *store.replace_before_cron_replace.lock().unwrap() = Some(rival.clone());
    let claimed = schedule(&host, expression).await.unwrap();
    assert!(store.replace_before_cron_replace.lock().unwrap().is_none());
    assert_eq!(claimed.id(), format2.admission.id);
    let record = fixture.store.get_cron(claimed.id()).await.unwrap().unwrap();
    assert!(!record.cancelled);
    assert_ne!(record.incarnation, format2.incarnation);
    assert_eq!(record.admission.input, rival.input);
    assert_eq!(record.next_due_unix_ms, Some(backlog));
    host.service.shutdown().await.unwrap();
}

/// 认领读取既有游标后、提交替换前，另一进程已按前一代次触发该游标且对应任务已过保留期时，新代次从下一触发点起算，不重复触发。
#[tokio::test]
async fn a_claim_racing_an_advance_of_the_format_two_cursor_does_not_refire_it() {
    let fixture = DatabaseFixture::new().await;
    let store = FaultStore::new(fixture.store.clone());
    let host = host(store.clone()).await;
    let expression = "0 0 9 * * 1-5 *";
    let backlog = fixture.store.clock_unix_ms().await.unwrap() - 3 * 86_400_000;
    let format2 = replant(&fixture, &host, expression, Some(backlog), |input| {
        assert_eq!(input[0], 4);
        input[0] = 2;
    })
    .await;
    *store.advance_before_cron_replace.lock().unwrap() = Some(CronAdvance {
        id: format2.admission.id,
        incarnation: format2.incarnation,
        scheduled_unix_ms: backlog,
        next_due_unix_ms: Some(backlog + 1),
        task: TaskAdmission {
            task_type: format2.admission.task_type.clone(),
            ..admission()
        },
        retention: Duration::from_secs(60),
        admit: true,
    });
    let claimed = schedule(&host, expression).await.unwrap();
    assert!(store.advance_before_cron_replace.lock().unwrap().is_none());
    let prior = fixture
        .store
        .cron_occurrences(CronOccurrenceQuery {
            id: format2.admission.id,
            incarnation: format2.incarnation,
            after: None,
            limit: 32,
        })
        .await
        .unwrap();
    assert!(prior.is_empty(), "竞争触发的 occurrence 已过保留期");
    let record = fixture.store.get_cron(claimed.id()).await.unwrap().unwrap();
    assert_ne!(record.incarnation, format2.incarnation);
    assert!(record.next_due_unix_ms.unwrap() > backlog);
    host.service.shutdown().await.unwrap();
}

/// 认领在替换前一代次之前读完数据库时钟，替换之后的时钟故障不影响已提交的新代次。
#[tokio::test]
async fn a_claim_reads_the_database_clock_before_replacing_the_format_two_record() {
    let fixture = DatabaseFixture::new().await;
    let store = FaultStore::new(fixture.store.clone());
    let host = host(store.clone()).await;
    let format2 = plant_format2(&fixture, &host, "0 0 9 * * 1-5 *").await;
    store
        .fail_clock_after_cron_replace
        .store(true, Ordering::Release);
    let claimed = schedule(&host, "0 9 * * 1-5").await.unwrap();
    assert!(store.fail_cron_clock.swap(false, Ordering::AcqRel));
    let record = fixture.store.get_cron(claimed.id()).await.unwrap().unwrap();
    assert!(!record.cancelled);
    assert_ne!(record.incarnation, format2.incarnation);
    host.service.shutdown().await.unwrap();
}
