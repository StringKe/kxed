use super::super::FaultStore;
use crate::graph_service::support::Host;
use crate::service_support::{settings, settled, until, Probe};
use crate::support::DatabaseFixture;
use kxed_task::{
    ChildKey, ChildOutcomeOf, InstanceTrigger, MapContext, MapReduceTask, ReduceContext,
    TaskFuture, TaskMode, TaskOptions, TaskOutcome, TaskSpec,
};
use serde::{Deserialize, Serialize};
use std::sync::atomic::Ordering;
use std::time::Duration;

#[derive(Serialize, Deserialize)]
struct GatedGraph;

impl TaskSpec for GatedGraph {
    type Output = u32;
    type Error = String;
    const KIND: u16 = 44_320;
    const IDENTITY: &'static str = "test.graph-completion-hints";
    const VERSION: u32 = 1;
    const MODE: TaskMode = TaskMode::MapReduce;
    const MAX_ENCODED_INPUT_BYTES: usize = 64;
    const MAX_ENCODED_RESULT_BYTES: usize = 512;
}

impl MapReduceTask for GatedGraph {
    type Child = Probe;

    fn map<'a>(&'a mut self, context: MapContext<Probe>) -> TaskFuture<'a, Result<(), String>> {
        Box::pin(async move {
            for ordinal in 0..4 {
                context
                    .emit(
                        ChildKey::new(ordinal.to_string()).unwrap(),
                        Probe {
                            wait: true,
                            failures: 0,
                        },
                    )
                    .await
                    .map_err(|error| error.to_string())?;
            }
            context.seal().await.map_err(|error| error.to_string())
        })
    }

    fn reduce<'a>(
        &'a mut self,
        mut context: ReduceContext<ChildOutcomeOf<Probe>>,
    ) -> TaskFuture<'a, Result<u32, String>> {
        Box::pin(async move {
            let mut count = 0;
            while let Some(child) = context.next().await.map_err(|error| error.to_string())? {
                if child.child_key.as_str() != count.to_string()
                    || !matches!(child.outcome.as_ref(), TaskOutcome::Succeeded(_))
                {
                    return Err("unexpected child result".into());
                }
                count += 1;
            }
            Ok(count)
        })
    }
}

#[tokio::test]
async fn child_completion_starts_reduction_before_the_next_storage_poll() {
    let fixture = DatabaseFixture::new().await;
    let store = FaultStore::new(fixture.store.clone());
    let mut settings = settings();
    settings.storage_poll_interval = Duration::from_secs(5);
    settings.storage_lease_duration = Duration::from_secs(30);
    let host = Host::new(store.clone(), 1, settings).await;
    host.service.register_map_reduce::<GatedGraph>().unwrap();
    let root = host
        .service
        .submit(
            GatedGraph,
            InstanceTrigger::Now,
            TaskOptions::new(512).unwrap(),
        )
        .await
        .unwrap();
    until(|| store.graph_pending_reads.load(Ordering::Acquire) > 0).await;
    host.children.gate.add_permits(4);
    let completed = tokio::time::timeout(Duration::from_secs(2), settled(&root)).await;
    root.cancel().await.unwrap();
    host.service.shutdown().await.unwrap();
    assert_eq!(
        completed.unwrap().unwrap().as_ref(),
        &TaskOutcome::Succeeded(4)
    );
}
