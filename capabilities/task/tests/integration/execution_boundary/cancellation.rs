use super::probe::{observed, GraphProbe, Probe, Stage};
use kxed_task::{
    CancellationToken, InstanceTrigger, TaskHandle, TaskOptions, TaskOutcome, TaskService,
    TaskSettings, TaskSpec,
};
use std::sync::atomic::Ordering;

async fn cancel_with_ready_work<T: TaskSpec<Output = u64, Error = String>>(
    id: u64,
    handle: TaskHandle<T>,
    cancellation: CancellationToken,
) {
    let observed = observed(id);
    tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, observed.started.notified())
        .await
        .unwrap();
    observed.release.notify_one();
    cancellation.cancel();
    let outcome = handle.result().await.unwrap();
    assert!(
        matches!(outcome.as_ref(), TaskOutcome::Cancelled),
        "{outcome:?}"
    );
}

#[tokio::test]
async fn normal_cancellation_wins_over_a_ready_business_continuation() {
    let service = TaskService::new(TaskSettings::default()).unwrap();
    service.register_normal::<Probe>().unwrap();
    let ids = 16_000..16_064;
    for id in ids.clone() {
        let cancellation = CancellationToken::new();
        let options = TaskOptions::default()
            .with_max_result(128)
            .with_cancellation(cancellation.clone());
        let handle = service
            .submit(
                Probe {
                    id,
                    wait: true,
                    record: true,
                },
                InstanceTrigger::Now,
                options,
            )
            .await
            .unwrap();
        cancel_with_ready_work(id, handle, cancellation).await;
    }
    service.shutdown().await.unwrap();
    let effects: usize = ids
        .map(|id| observed(id).effects.load(Ordering::Relaxed))
        .sum();
    assert_eq!(
        effects, 0,
        "cancelled futures must not resume business side effects"
    );
}

async fn graph_cancellation(stage: Stage, first: u64) {
    let service = TaskService::new(TaskSettings::default()).unwrap();
    service.register_normal::<Probe>().unwrap();
    service.register_map_reduce::<GraphProbe>().unwrap();
    let ids = first..first + 64;
    for id in ids.clone() {
        let cancellation = CancellationToken::new();
        let options = TaskOptions::default()
            .with_max_result(128)
            .with_cancellation(cancellation.clone());
        let handle = service
            .submit(GraphProbe { id, stage }, InstanceTrigger::Now, options)
            .await
            .unwrap();
        cancel_with_ready_work(id, handle, cancellation).await;
    }
    service.shutdown().await.unwrap();
    let effects: usize = ids
        .map(|id| observed(id).effects.load(Ordering::Relaxed))
        .sum();
    assert_eq!(
        effects, 0,
        "cancelled graph stages must not resume business side effects"
    );
}

#[tokio::test]
async fn mapper_cancellation_wins_over_a_ready_business_continuation() {
    graph_cancellation(Stage::Mapper, 16_100).await;
}

#[tokio::test]
async fn child_cancellation_wins_over_a_ready_business_continuation() {
    graph_cancellation(Stage::Child, 16_200).await;
}

#[tokio::test]
async fn reducer_cancellation_wins_over_a_ready_business_continuation() {
    graph_cancellation(Stage::Reducer, 16_300).await;
}
