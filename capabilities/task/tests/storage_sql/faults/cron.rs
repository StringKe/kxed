use super::FaultStore;
use crate::cron_service::{future_once, wait_occurrences};
use crate::service_support::{options, settled, Host, Probe};
use crate::support::DatabaseFixture;
use kxed_task::storage::{CronStore, TaskStoreError};
use kxed_task::{CronOccurrenceCursor, CronScheduleError, TaskOutcome};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;

#[tokio::test]
async fn unknown_registration_reply_is_queryable_and_repeated_registration_is_idempotent() {
    let fixture = DatabaseFixture::new().await;
    let store = FaultStore::new(fixture.store.clone());
    store
        .lose_cron_registration_reply
        .store(true, Ordering::Release);
    let host = Host::new(store, 1).await;
    let expression = future_once(&fixture).await;
    let error = host
        .service
        .schedule_cron(
            Probe {
                wait: false,
                failures: 0,
            },
            expression.clone(),
            options(),
        )
        .await
        .unwrap_err();
    let CronScheduleError::Storage(TaskStoreError::CronCommitUnknown(id)) = error else {
        panic!("{error:?}");
    };
    let queried = host.service.lookup_schedule::<Probe>(id).await.unwrap();
    let repeated = host
        .service
        .schedule_cron(
            Probe {
                wait: false,
                failures: 0,
            },
            expression,
            options(),
        )
        .await
        .unwrap();
    assert_eq!(queried.id(), repeated.id());
    let records = wait_occurrences(&queried, 1).await;
    assert_eq!(
        tokio::time::timeout(Duration::from_secs(5), settled(records[0].handle()))
            .await
            .unwrap()
            .unwrap()
            .as_ref(),
        &TaskOutcome::Succeeded((1, 0))
    );
    assert_eq!(host.state.finished.load(Ordering::Acquire), 1);
    assert_eq!(
        repeated
            .occurrences(CronOccurrenceCursor::Start, 32)
            .await
            .unwrap()
            .len(),
        1
    );
    host.service.shutdown().await.unwrap();
}

#[tokio::test]
async fn lost_occurrence_commit_reply_does_not_repeat_work_after_restart() {
    let fixture = DatabaseFixture::new().await;
    let store = FaultStore::new(fixture.store.clone());
    store.lose_cron_advance_reply.store(true, Ordering::Release);
    let host = Host::new(store.clone(), 1).await;
    let schedule = host
        .service
        .schedule_cron(
            Probe {
                wait: false,
                failures: 0,
            },
            future_once(&fixture).await,
            options(),
        )
        .await
        .unwrap();
    let records = wait_occurrences(&schedule, 1).await;
    assert_eq!(
        tokio::time::timeout(Duration::from_secs(5), settled(records[0].handle()))
            .await
            .unwrap()
            .unwrap()
            .as_ref(),
        &TaskOutcome::Succeeded((1, 0))
    );
    assert!(!store.lose_cron_advance_reply.load(Ordering::Acquire));
    assert!(host
        .service
        .render_metrics()
        .contains("kxed_task_storage_errors_total{operation=\"cron\"} 1"));
    host.service.shutdown().await.unwrap();
    let recovered = Host::new(Arc::new(fixture.reconnect().await), 2).await;
    let queried = recovered
        .service
        .lookup_schedule::<Probe>(schedule.id())
        .await
        .unwrap();
    let record = fixture.store.get_cron(queried.id()).await.unwrap().unwrap();
    assert_eq!(record.next_due_unix_millis, None);
    assert_eq!(
        queried
            .occurrences(CronOccurrenceCursor::Start, 32)
            .await
            .unwrap()
            .len(),
        1
    );
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(host.state.finished.load(Ordering::Acquire), 1);
    assert!(recovered.state.attempts.lock().unwrap().is_empty());
    recovered.service.shutdown().await.unwrap();
}
