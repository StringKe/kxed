use super::super::FaultStore;
use crate::graph_service::batch::{keys, Spread};
use crate::graph_service::support::{result, single_slot, Host};
use crate::support::DatabaseFixture;
use kxed_task::storage::GRAPH_APPEND_BATCH;
use kxed_task::{InstanceTrigger, TaskOptions, TaskOutcome};
use std::sync::atomic::Ordering;

#[tokio::test]
async fn chunked_batch_retries_a_lost_reply_without_duplicate_children() {
    let count = GRAPH_APPEND_BATCH + 6;
    let fixture = DatabaseFixture::new().await;
    let store = FaultStore::new(fixture.store.clone());
    store.lose_child_reply.store(true, Ordering::Release);
    let mut settings = single_slot();
    settings.graph_per_root_children = count;
    let host = Host::new(store.clone(), 1, settings).await;
    host.service.register_map_reduce::<Spread>().unwrap();
    let task = host
        .service
        .submit(
            Spread::new(count as u8, 0),
            InstanceTrigger::Now,
            TaskOptions::default().with_max_result(1024),
        )
        .await
        .unwrap();
    assert_eq!(
        result(&task).await.as_ref(),
        &TaskOutcome::Succeeded(keys(count as u8))
    );
    assert_eq!(host.stages.maps.load(Ordering::Acquire), 1);
    assert_eq!(host.children.finished.load(Ordering::Acquire), count);
    host.service.shutdown().await.unwrap();
    assert_eq!(
        *store.graph_appends.lock().unwrap(),
        [GRAPH_APPEND_BATCH, GRAPH_APPEND_BATCH, 6]
    );
}
