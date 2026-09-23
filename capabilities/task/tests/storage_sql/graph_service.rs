use super::service_support::until;
use super::support::DatabaseFixture;
use kxed_task::{
    CancelOutcome, InstanceTrigger, RetryPolicy, TaskFailure, TaskOptions, TaskOutcome,
};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;
use support::{result, single_slot, Batch, Fold, Host, Pause, Summary};

mod capacity;
pub(super) mod support;
mod triggers;

fn options() -> TaskOptions {
    TaskOptions::new(512).unwrap()
}

#[tokio::test]
async fn one_execution_ready_and_result_slot_completes_map_and_map_reduce() {
    let fixture = DatabaseFixture::new().await;
    let host = Host::new(Arc::new(fixture.store.clone()), 1, single_slot()).await;
    let fold = host
        .service
        .submit(Fold::new(3), InstanceTrigger::Now, options())
        .await
        .unwrap();
    assert_eq!(
        result(&fold).await.as_ref(),
        &TaskOutcome::Succeeded(Summary {
            offset: 110,
            children: vec![("0".into(), 1, 1), ("1".into(), 1, 1), ("2".into(), 1, 1)],
        })
    );
    let map = host
        .service
        .submit(
            Batch {
                children: 3,
                failures: 1,
                seal: true,
            },
            InstanceTrigger::Now,
            options()
                .with_idempotency_key(kxed_task::IdempotencyKey::new("batch-retry").unwrap())
                .with_retry(RetryPolicy::fixed(2, Duration::from_millis(10)).unwrap()),
        )
        .await
        .unwrap();
    let outcome = result(&map).await;
    let TaskOutcome::Succeeded(report) = outcome.as_ref() else {
        panic!("{outcome:?}")
    };
    assert_eq!(
        (report.accepted, report.succeeded, report.attempts),
        (3, 3, 6)
    );
    assert_eq!(host.children.finished.load(Ordering::Acquire), 6);
    host.service.shutdown().await.unwrap();
}

#[tokio::test]
async fn mapper_replay_reuses_children_before_and_after_seal() {
    for pause in [Pause::Map, Pause::Sealed] {
        let fixture = DatabaseFixture::new().await;
        let first = Host::new(Arc::new(fixture.store.clone()), 1, single_slot()).await;
        let mut task = Fold::new(3);
        task.pause = pause;
        let handle = first
            .service
            .submit(task, InstanceTrigger::Now, options())
            .await
            .unwrap();
        until(|| first.stages.paused.load(Ordering::Acquire) == 1).await;
        first.service.shutdown().await.unwrap();
        let second = Host::new(Arc::new(fixture.reconnect().await), 2, single_slot()).await;
        let handle = second.service.lookup::<Fold>(handle.id()).await.unwrap();
        let outcome = result(&handle).await;
        let TaskOutcome::Succeeded(summary) = outcome.as_ref() else {
            panic!("{outcome:?}")
        };
        assert_eq!(summary.offset, 110);
        assert_eq!(
            summary
                .children
                .iter()
                .map(|child| child.0.as_str())
                .collect::<Vec<_>>(),
            vec!["0", "1", "2"]
        );
        assert_eq!(second.stages.maps.load(Ordering::Acquire), 1);
        assert_eq!(
            first.children.finished.load(Ordering::Acquire)
                + second.children.finished.load(Ordering::Acquire),
            3
        );
        second.service.shutdown().await.unwrap();
    }
}

#[tokio::test]
async fn reducer_restart_restores_post_map_state_and_replays_already_read_children() {
    let fixture = DatabaseFixture::new().await;
    let first = Host::new(Arc::new(fixture.store.clone()), 1, single_slot()).await;
    let mut task = Fold::new(3);
    task.pause = Pause::Reduce;
    let handle = first
        .service
        .submit(task, InstanceTrigger::Now, options())
        .await
        .unwrap();
    until(|| first.stages.paused.load(Ordering::Acquire) == 1).await;
    first.service.shutdown().await.unwrap();
    let second = Host::new(Arc::new(fixture.reconnect().await), 2, single_slot()).await;
    let handle = second.service.lookup::<Fold>(handle.id()).await.unwrap();
    assert_eq!(
        result(&handle).await.as_ref(),
        &TaskOutcome::Succeeded(Summary {
            offset: 110,
            children: vec![("0".into(), 1, 1), ("1".into(), 1, 1), ("2".into(), 1, 1)],
        })
    );
    assert_eq!(second.stages.maps.load(Ordering::Acquire), 0);
    assert_eq!(second.children.finished.load(Ordering::Acquire), 0);
    assert_eq!(second.stages.reducers.load(Ordering::Acquire), 1);
    second.service.shutdown().await.unwrap();
}

#[tokio::test]
async fn unsealed_and_oversized_mapper_states_have_distinct_terminal_failures() {
    let fixture = DatabaseFixture::new().await;
    let host = Host::new(Arc::new(fixture.store.clone()), 1, single_slot()).await;
    let unsealed = host
        .service
        .submit(
            Batch {
                children: 2,
                failures: 0,
                seal: false,
            },
            InstanceTrigger::Now,
            options(),
        )
        .await
        .unwrap();
    assert_eq!(
        result(&unsealed).await.as_ref(),
        &TaskOutcome::Failed(TaskFailure::MapNotSealed)
    );
    let mut growing = Fold::new(2);
    growing.grow = true;
    let growing = host
        .service
        .submit(growing, InstanceTrigger::Now, options())
        .await
        .unwrap();
    assert_eq!(
        result(&growing).await.as_ref(),
        &TaskOutcome::Failed(TaskFailure::MapperStateTooLarge { limit: 256 })
    );
    assert_eq!(host.stages.reducers.load(Ordering::Acquire), 0);
    host.service.shutdown().await.unwrap();
}

#[tokio::test]
async fn another_instance_cancels_a_mapping_root_and_its_pending_children() {
    let fixture = DatabaseFixture::new().await;
    let first = Host::new(Arc::new(fixture.store.clone()), 1, single_slot()).await;
    let mut task = Fold::new(3);
    task.pause = Pause::Sealed;
    let handle = first
        .service
        .submit(task, InstanceTrigger::Now, options())
        .await
        .unwrap();
    until(|| first.stages.paused.load(Ordering::Acquire) == 1).await;
    let second = Host::new(Arc::new(fixture.reconnect().await), 2, single_slot()).await;
    let remote = second.service.lookup::<Fold>(handle.id()).await.unwrap();
    assert_eq!(remote.cancel().await.unwrap(), CancelOutcome::Cancelled);
    assert_eq!(result(&handle).await.as_ref(), &TaskOutcome::Cancelled);
    first.service.shutdown().await.unwrap();
    second.service.shutdown().await.unwrap();
}
