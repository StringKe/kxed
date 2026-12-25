use super::*;
use crate::service_support::{UNTESTED_LEASE, until_async};

#[tokio::test]
#[ignore = "requires KXED_TEST_TASK_REDIS_URL"]
async fn cancellation_fences_children_and_cleanup_is_bounded_across_root_reuse() {
    let fixture = Fixture::new().await;
    let root = root(&fixture).await;
    let mut ids = Vec::new();
    for ordinal in 0..130 {
        let child = child(root, ordinal);
        ids.push(child.task.id);
        fixture.store.append_graph_child(child).await.unwrap();
    }
    let mut request = claim(2);
    request.declarations = vec![definition().child_type];
    let lease = fixture
        .store
        .claim(request.clone())
        .await
        .unwrap()
        .pop()
        .unwrap()
        .lease
        .unwrap();
    // child 跟随 root 的保留期；它要覆盖下面 130 次读取，之后轮询等它在存储时钟上到期。
    fixture
        .store
        .cancel(
            root.id,
            "root-cancelled".into(),
            Duration::from_secs(2),
            kxed_core::audit::Actor::system(),
        )
        .await
        .unwrap();
    assert!(fixture.store.claim(request).await.unwrap().is_empty());
    assert!(
        !fixture
            .store
            .renew(lease, Duration::from_secs(1))
            .await
            .unwrap()
    );
    assert!(
        !fixture
            .store
            .finish(
                lease,
                TaskStatus::Succeeded,
                "stale".into(),
                Duration::from_secs(1)
            )
            .await
            .unwrap()
    );
    for id in &ids {
        let task = fixture.store.get(*id).await.unwrap().unwrap();
        assert_eq!(task.status, TaskStatus::Cancelled);
        assert_eq!(task.result, Some("cancelled".into()));
    }
    until_async(async || fixture.store.get(root.id).await.unwrap().is_none()).await;
    let mut replacement = admission();
    replacement.id = root.id;
    fixture.store.admit(replacement).await.unwrap();
    let next = fixture
        .store
        .claim(claim(1))
        .await
        .unwrap()
        .pop()
        .unwrap()
        .lease
        .unwrap();
    assert_ne!(next.incarnation, root.incarnation);
    fixture
        .store
        .open_graph(next, definition())
        .await
        .unwrap()
        .unwrap();
    let fresh = child(next, 0);
    fixture
        .store
        .append_graph_child(fresh.clone())
        .await
        .unwrap();
    let mut removed = 0;
    loop {
        let count = fixture.store.prune(7, Duration::ZERO).await.unwrap();
        assert!(count <= 7);
        removed += count;
        if count == 0 {
            break;
        }
    }
    assert!(removed >= 131);
    assert!(fixture.store.get(fresh.task.id).await.unwrap().is_some());
    for id in ids {
        assert!(fixture.store.get(id).await.unwrap().is_none());
    }
    fixture.close().await;
}

const EXPIRED: Duration = Duration::from_millis(1);

/// 独立记录在 child 之后以同样的保留期结束；它读不到时，Redis 的 `TIME` 一定已越过 child 自己的保留期。
async fn witness_expiry(fixture: &Fixture) {
    let task = admission();
    fixture.store.admit(task.clone()).await.unwrap();
    let mut request = claim(3);
    request.lease_for = UNTESTED_LEASE;
    let lease = fixture.store.claim(request).await.unwrap()[0]
        .lease
        .unwrap();
    let finished = fixture
        .store
        .finish(lease, TaskStatus::Succeeded, "witness".into(), EXPIRED);
    assert!(finished.await.unwrap());
    until_async(async || fixture.store.get(task.id).await.unwrap().is_none()).await;
}

async fn finished_child(fixture: &Fixture, root: TaskLease) -> GraphChildAdmission {
    let child = child(root, 0);
    fixture
        .store
        .append_graph_child(child.clone())
        .await
        .unwrap();
    let mut request = claim(2);
    request.declarations = vec![definition().child_type];
    let lease = fixture.store.claim(request).await.unwrap()[0]
        .lease
        .unwrap();
    let finished =
        fixture
            .store
            .finish(lease, TaskStatus::Succeeded, "child-result".into(), EXPIRED);
    assert!(finished.await.unwrap());
    child
}

async fn finish_root(fixture: &Fixture, root: TaskLease, retention: Duration) {
    fixture.store.seal_graph(root, 1).await.unwrap();
    fixture
        .store
        .checkpoint_graph_map(GraphMapCheckpoint {
            root,
            emitted: 1,
            mapper_state: Some("state".into()),
        })
        .await
        .unwrap();
    fixture.store.begin_graph_reduce(root).await.unwrap();
    let finished =
        fixture
            .store
            .finish(root, TaskStatus::Succeeded, "root-result".into(), retention);
    assert!(finished.await.unwrap());
}

#[tokio::test]
#[ignore = "requires KXED_TEST_TASK_REDIS_URL"]
async fn child_results_remain_visible_while_the_root_is_retained() {
    let fixture = Fixture::new().await;
    let root = root(&fixture).await;
    let child = finished_child(&fixture, root).await;
    witness_expiry(&fixture).await;
    fixture.store.prune(64, Duration::ZERO).await.unwrap();
    assert!(fixture.store.get(child.task.id).await.unwrap().is_some());
    finish_root(&fixture, root, UNTESTED_LEASE).await;
    witness_expiry(&fixture).await;
    assert!(fixture.store.get(child.task.id).await.unwrap().is_some());
    fixture.close().await;
}

#[tokio::test]
#[ignore = "requires KXED_TEST_TASK_REDIS_URL"]
async fn child_results_expire_with_the_root_retention() {
    let fixture = Fixture::new().await;
    let root = root(&fixture).await;
    let child = finished_child(&fixture, root).await;
    finish_root(&fixture, root, EXPIRED).await;
    until_async(async || fixture.store.get(child.task.id).await.unwrap().is_none()).await;
    while fixture.store.prune(4, Duration::ZERO).await.unwrap() != 0 {}
    fixture.close().await;
}
