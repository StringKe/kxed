use super::service_support::{settled, Host, Probe};
use super::support::DatabaseFixture;
use kxed_core::testing::EVENT_LIMIT;
use kxed_task::{TaskOutcome, TaskSubmitError};
use std::collections::HashSet;
use std::sync::Arc;

fn probes(count: usize) -> impl Iterator<Item = Probe> {
    (0..count).map(|_| Probe {
        wait: false,
        failures: 0,
    })
}

/// 一批同类型 Task 一次接纳，handle 与输入同序、各自执行完；空批返回空列表。
#[tokio::test]
async fn submit_all_admits_a_batch_that_runs_to_completion() {
    let fixture = DatabaseFixture::new().await;
    let host = Host::new(Arc::new(fixture.store.clone()), 1).await;
    let handles = host.service.submit_all(probes(3)).await.unwrap();
    let ids: HashSet<_> = handles.iter().map(|handle| handle.id()).collect();
    assert_eq!(ids.len(), 3);
    for handle in &handles {
        let outcome = tokio::time::timeout(EVENT_LIMIT, settled(handle))
            .await
            .expect("the batch runs")
            .unwrap();
        assert_eq!(outcome.as_ref(), &TaskOutcome::Succeeded((1, 0)));
    }
    let empty = host.service.submit_all(probes(0)).await.unwrap();
    assert!(empty.is_empty());
    host.service.shutdown().await.unwrap();
}

/// 超过 1000 条整批以 `TooLarge` 拒绝，存储里一条都没有。
#[tokio::test]
async fn submit_all_refuses_more_than_a_thousand_tasks_and_writes_none() {
    let fixture = DatabaseFixture::new().await;
    let host = Host::new(Arc::new(fixture.store.clone()), 1).await;
    let refused = host.service.submit_all(probes(1_001)).await;
    assert!(
        matches!(refused, Err(TaskSubmitError::TooLarge)),
        "{:?}",
        refused.err()
    );
    let backlog = host.service.backlog().await.unwrap();
    assert!(backlog.iter().all(|entry| entry.unfinished == 0), "{backlog:?}");
    host.service.shutdown().await.unwrap();
}
