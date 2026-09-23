use super::service_support::{settings, until};
use super::support::Fixture;
use kxed_task::{InstanceTrigger, RetryPolicy, TaskOptions, TaskOutcome};
use std::sync::{atomic::Ordering, Arc};
use std::time::Duration;

#[path = "../storage_sql/graph_service/support.rs"]
pub(super) mod support;
use support::{result, single_slot, Batch, Fold, Host, Pause};

#[tokio::test]
#[ignore = "requires KXED_TEST_TASK_REDIS_URL"]
async fn map_and_map_reduce_complete_with_one_slot_and_one_connection() {
    let fixture = Fixture::new().await;
    let mut config = fixture.config.clone();
    config.max_connections = 1;
    let store = kxed_task::storage::RedisTaskStore::connect(config)
        .await
        .unwrap();
    let host = Host::new(Arc::new(store.clone()), 1, single_slot()).await;
    let fold = host
        .service
        .submit(
            Fold::new(3),
            InstanceTrigger::Now,
            TaskOptions::new(512).unwrap(),
        )
        .await
        .unwrap();
    let outcome = result(&fold).await;
    let TaskOutcome::Succeeded(summary) = outcome.as_ref() else {
        panic!("{outcome:?}");
    };
    assert_eq!(summary.offset, 110);
    assert_eq!(summary.children.len(), 3);
    let batch = host
        .service
        .submit(
            Batch {
                children: 3,
                failures: 1,
                seal: true,
            },
            InstanceTrigger::Now,
            TaskOptions::new(512)
                .unwrap()
                .with_idempotency_key(kxed_task::IdempotencyKey::new("batch-retry").unwrap())
                .with_retry(RetryPolicy::fixed(2, Duration::from_millis(10)).unwrap()),
        )
        .await
        .unwrap();
    let outcome = result(&batch).await;
    let TaskOutcome::Succeeded(report) = outcome.as_ref() else {
        panic!("{outcome:?}");
    };
    assert_eq!(
        (report.accepted, report.succeeded, report.attempts),
        (3, 3, 6)
    );
    host.service.shutdown().await.unwrap();
    store.close().await.unwrap();
    fixture.close().await;
}

#[tokio::test]
#[ignore = "requires KXED_TEST_TASK_REDIS_URL"]
async fn map_seal_and_reduce_recovery_restore_children_and_mutated_mapper_state() {
    for pause in [Pause::Map, Pause::Sealed, Pause::Reduce] {
        let fixture = Fixture::new().await;
        let first = Host::new(Arc::new(fixture.store.clone()), 1, settings()).await;
        let mut input = Fold::new(4);
        input.pause = pause;
        let handle = first
            .service
            .submit(input, InstanceTrigger::Now, TaskOptions::new(512).unwrap())
            .await
            .unwrap();
        until(|| first.stages.paused.load(Ordering::Acquire) == 1).await;
        first.service.shutdown().await.unwrap();
        let second = Host::new(Arc::new(fixture.reconnect().await), 2, settings()).await;
        let recovered = second.service.lookup::<Fold>(handle.id()).await.unwrap();
        let outcome = result(&recovered).await;
        let TaskOutcome::Succeeded(summary) = outcome.as_ref() else {
            panic!("{outcome:?}");
        };
        assert_eq!(summary.offset, 110);
        assert_eq!(
            summary
                .children
                .iter()
                .map(|child| child.0.as_str())
                .collect::<Vec<_>>(),
            ["0", "1", "2", "3"]
        );
        assert_eq!(
            first.children.finished.load(Ordering::Acquire)
                + second.children.finished.load(Ordering::Acquire),
            4
        );
        if matches!(pause, Pause::Reduce) {
            assert_eq!(second.stages.maps.load(Ordering::Acquire), 0);
        }
        second.service.shutdown().await.unwrap();
        fixture.close().await;
    }
}
