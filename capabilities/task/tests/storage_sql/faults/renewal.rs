use super::super::service_support::{options, settled, until, Host, Probe};
use super::super::support::DatabaseFixture;
use super::FaultStore;
use kxed_task::storage::TaskStore;
use kxed_task::{InstanceTrigger, TaskOutcome, TaskStatus};
use std::sync::atomic::Ordering;
use std::time::Duration;

#[tokio::test]
async fn transient_renewal_failures_are_retried_without_abandoning_the_attempt() {
    let fixture = DatabaseFixture::new().await;
    let store = FaultStore::new(fixture.store.clone());
    store.fail_renewals.store(3, Ordering::Release);
    let host = Host::new(store.clone(), 1).await;
    let task = host
        .service
        .submit(
            Probe {
                wait: true,
                failures: 0,
            },
            InstanceTrigger::Now,
            options(),
        )
        .await
        .unwrap();
    until(|| store.fail_renewals.load(Ordering::Acquire) == 0).await;
    tokio::time::sleep(Duration::from_millis(1600)).await;
    assert_eq!(host.state.attempts.lock().unwrap().len(), 1);
    assert_eq!(host.state.dropped.load(Ordering::Acquire), 0);
    let record = fixture.store.inspect(task.id()).await.unwrap().unwrap();
    assert_eq!(record.status, TaskStatus::Running);
    assert!(record.lease.is_some());
    host.state.gate.add_permits(1);
    let outcome = tokio::time::timeout(Duration::from_secs(5), settled(&task))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(outcome.as_ref(), &TaskOutcome::Succeeded((1, 0)));
    assert_eq!(host.state.attempts.lock().unwrap().len(), 1);
    host.service.shutdown().await.unwrap();
}
