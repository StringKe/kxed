use super::service_support::{options, settings, settled, Probe, ProbeState};
use super::support::DatabaseFixture;
use kxed_core::plugin::PluginManager;
use kxed_task::storage::TaskStore;
use kxed_task::{
    CancellationToken, IdempotencyKey, InstanceTrigger, TaskOptionsError, TaskOutcome, TaskService,
    TaskSettings, TaskSubmitError,
};
use sea_orm::{ConnectionTrait, TransactionTrait};
use std::sync::Arc;
use std::time::Duration;

struct Outbox {
    service: TaskService,
    state: Arc<ProbeState>,
    _manager: PluginManager,
}

async fn outbox(fixture: &DatabaseFixture) -> Outbox {
    let mut manager = PluginManager::new();
    let state = manager.provide(ProbeState::new(1)).unwrap();
    let service =
        TaskService::with_sql_storage(settings(), manager.app_state(), fixture.store.clone())
            .await
            .unwrap();
    service.register_normal::<Probe>().unwrap();
    Outbox {
        service,
        state,
        _manager: manager,
    }
}

fn probe() -> Probe {
    Probe {
        wait: false,
        failures: 0,
    }
}

#[tokio::test]
async fn a_rolled_back_transaction_leaves_no_task_behind() {
    let fixture = DatabaseFixture::new().await;
    let host = outbox(&fixture).await;
    let transaction = fixture.database.begin().await.unwrap();
    let handle = host
        .service
        .submit_in(&transaction, probe(), InstanceTrigger::Now, options())
        .await
        .unwrap();
    transaction.rollback().await.unwrap();
    assert!(fixture.store.get(handle.id()).await.unwrap().is_none());
    tokio::time::sleep(3 * settings().storage_poll_interval()).await;
    assert!(host.state.attempts.lock().unwrap().is_empty());
    host.service.shutdown().await.unwrap();
}

#[tokio::test]
async fn a_committed_transaction_runs_the_task_once_with_the_business_write() {
    let fixture = DatabaseFixture::new().await;
    let host = outbox(&fixture).await;
    let database = &fixture.database;
    database
        .execute_unprepared(
            "CREATE TABLE IF NOT EXISTS kxed_test_outbox (id VARCHAR(64) NOT NULL PRIMARY KEY)",
        )
        .await
        .unwrap();
    let transaction = database.begin().await.unwrap();
    let keyed = options().with_idempotency_key(IdempotencyKey::new("outbox-order").unwrap());
    let handle = host
        .service
        .submit_in(&transaction, probe(), InstanceTrigger::Now, keyed.clone())
        .await
        .unwrap();
    let again = host
        .service
        .submit_in(&transaction, probe(), InstanceTrigger::Now, keyed)
        .await
        .unwrap();
    assert_eq!(again.id(), handle.id());
    let insert = format!(
        "INSERT INTO kxed_test_outbox (id) VALUES ('{}')",
        handle.id()
    );
    transaction.execute_unprepared(&insert).await.unwrap();
    transaction.commit().await.unwrap();
    let outcome = tokio::time::timeout(Duration::from_secs(5), settled(&handle))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(outcome.as_ref(), &TaskOutcome::Succeeded((1, 0)));
    assert_eq!(*host.state.attempts.lock().unwrap(), vec![0]);
    host.service.shutdown().await.unwrap();
}

#[tokio::test]
async fn transaction_submission_rejects_memory_storage_and_linked_cancellation() {
    let fixture = DatabaseFixture::new().await;
    let memory = TaskService::new(TaskSettings::default()).unwrap();
    memory.register_normal::<Probe>().unwrap();
    let result = memory
        .submit_in(&fixture.database, probe(), InstanceTrigger::Now, options())
        .await;
    assert!(matches!(
        result,
        Err(TaskSubmitError::TransactionUnsupported)
    ));
    memory.shutdown().await.unwrap();

    let host = outbox(&fixture).await;
    let linked = options().with_cancellation(CancellationToken::new());
    let result = host
        .service
        .submit_in(&fixture.database, probe(), InstanceTrigger::Now, linked)
        .await;
    assert!(matches!(
        result,
        Err(TaskSubmitError::InvalidOptions(
            TaskOptionsError::TransactionLinkedCancellation
        ))
    ));
    host.service.shutdown().await.unwrap();
}
