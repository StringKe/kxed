use super::super::FaultStore;
use crate::graph_service::support::{single_slot, Batch, Fold, Host};
use crate::service_support::{settled, until};
use crate::support::DatabaseFixture;
use kxed_core::testing::EVENT_LIMIT;
use kxed_runtime::task::storage::TaskStore;
use kxed_runtime::task::{TaskHandle, TaskOutcome, TaskSpec};
use std::sync::atomic::Ordering;
use std::sync::Arc;

/// 读回的 child 状态是 `Dead` 时 root 按损坏记录处理：不结算、不 panic，租约留到期满。
/// 记录恢复后下一个 owner 重读并正常结算，证明前一次没有写下终态。
async fn refused_then_repaired<T: TaskSpec>(
    fixture: &DatabaseFixture,
    store: &Arc<FaultStore>,
    host: &Host,
    task: &TaskHandle<T>,
) {
    until(|| !store.graph_reads.lock().unwrap().is_empty()).await;
    store.dead_graph_children.store(false, Ordering::Release);
    until(|| {
        host.service
            .render_metrics()
            .contains("kxed_task_storage_error_total{operation=\"record\"} 1\n")
    })
    .await;
    let held = fixture.store.get(task.id()).await.unwrap().unwrap();
    assert!(!held.status.is_terminal(), "{}", held.status);
}

async fn outcome_of<T: TaskSpec>(task: &TaskHandle<T>) -> kxed_runtime::task::TaskResult<T> {
    tokio::time::timeout(EVENT_LIMIT, settled(task))
        .await
        .expect("the root settles once the child records read back intact")
}

#[tokio::test]
async fn a_map_report_over_a_dead_child_is_a_corrupt_record_not_a_panic() {
    let fixture = DatabaseFixture::new().await;
    let store = FaultStore::new(fixture.store.clone());
    store.dead_graph_children.store(true, Ordering::Release);
    let host = Host::new(store.clone(), 1, single_slot()).await;
    let batch = Batch {
        children: 2,
        failures: 0,
        seal: true,
    };
    let task = host.service.submit(batch).max_result(512).await.unwrap();
    refused_then_repaired(&fixture, &store, &host, &task).await;
    let outcome = outcome_of(&task).await.unwrap();
    let TaskOutcome::Succeeded(report) = outcome.as_ref() else {
        panic!("{outcome:?}");
    };
    assert_eq!((report.accepted, report.succeeded, report.lost), (2, 2, 0));
    host.service.shutdown().await.unwrap();
}

#[tokio::test]
async fn a_reducer_reading_a_dead_child_is_a_corrupt_record_not_a_panic() {
    let fixture = DatabaseFixture::new().await;
    let store = FaultStore::new(fixture.store.clone());
    store.dead_graph_children.store(true, Ordering::Release);
    let host = Host::new(store.clone(), 1, single_slot()).await;
    let fold = Fold::new(2);
    let task = host.service.submit(fold).max_result(512).await.unwrap();
    refused_then_repaired(&fixture, &store, &host, &task).await;
    let outcome = outcome_of(&task).await.unwrap();
    let TaskOutcome::Succeeded(summary) = outcome.as_ref() else {
        panic!("{outcome:?}");
    };
    assert_eq!(summary.children.len(), 2);
    host.service.shutdown().await.unwrap();
}
