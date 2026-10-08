use super::super::service_support::until;
use super::super::support::DatabaseFixture;
use super::support::{result, single_slot, Fold, Host, Pause};
use kxed_task::{CancellationToken, InstanceTrigger, TaskOptions, TaskOutcome};
use std::sync::atomic::Ordering;
use std::sync::Arc;

#[tokio::test]
async fn linked_cancellation_settles_each_persisted_graph_stage() {
    for pause in [Pause::Map, Pause::Sealed, Pause::Reduce] {
        let fixture = DatabaseFixture::new().await;
        let host = Host::new(Arc::new(fixture.store.clone()), 1, single_slot()).await;
        let token = CancellationToken::new();
        let mut fold = Fold::new(2);
        fold.pause = pause;
        let handle = host
            .service
            .submit(
                fold,
                InstanceTrigger::Now,
                TaskOptions::default()
                    .with_max_result(512)
                    .with_cancellation(token.clone()),
            )
            .await
            .unwrap();
        until(|| host.stages.paused.load(Ordering::Acquire) == 1).await;
        token.cancel();
        assert_eq!(result(&handle).await.as_ref(), &TaskOutcome::Cancelled);
        let next = host
            .service
            .submit(
                Fold::new(1),
                InstanceTrigger::Now,
                TaskOptions::default()
                    .with_max_result(512)
                    .with_cancellation(CancellationToken::new()),
            )
            .await
            .unwrap();
        assert!(matches!(
            result(&next).await.as_ref(),
            TaskOutcome::Succeeded(_)
        ));
        host.service.shutdown().await.unwrap();
    }
}
