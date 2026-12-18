use super::super::FaultStore;
use crate::graph_service::batch::{keys, Spread};
use crate::graph_service::support::{result, single_slot, Host};
use crate::support::DatabaseFixture;
use kxed_runtime::task::storage::GRAPH_APPEND_BATCH;
use kxed_runtime::task::TaskOutcome;
use std::sync::atomic::Ordering;

#[tokio::test]
async fn chunked_batch_retries_a_lost_reply_without_duplicate_children() {
    let count = GRAPH_APPEND_BATCH + 6;
    let fixture = DatabaseFixture::new().await;
    let store = FaultStore::new(fixture.store.clone());
    store.lose_child_reply.store(true, Ordering::Release);
    let mut settings = single_slot();
    settings.map_per_root_children = count;
    let host = Host::new(store.clone(), 1, settings).await;
    host.service.register_map_reduce::<Spread>().unwrap();
    let task = host
        .service
        .submit(Spread::new(count as u8, 0))
        .max_result(1024)
        .await
        .unwrap();
    assert_eq!(
        result(&task).await.as_ref(),
        &TaskOutcome::Succeeded(keys(count as u8))
    );
    assert_eq!(host.stages.maps.load(Ordering::Acquire), 1);
    assert_eq!(host.children.finished.load(Ordering::Acquire), count);
    host.service.shutdown().await.unwrap();
    // 子任务不重复已由 `finished == count` 证明；负载下应答超时会多重试一批，所以只断言分批上界、总量与最后一批。
    let appends = store.graph_appends.lock().unwrap().clone();
    assert_eq!(store.graph_confirmed_len.load(Ordering::Acquire), count);
    assert!(
        appends.iter().all(|batch| *batch <= GRAPH_APPEND_BATCH),
        "{appends:?}"
    );
    assert!(
        appends.iter().sum::<usize>() > count,
        "the lost reply is retried: {appends:?}"
    );
    assert_eq!(appends.last(), Some(&6), "{appends:?}");
}
