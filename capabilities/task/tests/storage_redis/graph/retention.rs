use super::*;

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
    fixture
        .store
        .cancel(
            root.id,
            "root-cancelled".into(),
            Duration::from_millis(500),
            kxed_core::audit::Actor::system(),
        )
        .await
        .unwrap();
    assert!(fixture.store.claim(request).await.unwrap().is_empty());
    assert!(!fixture
        .store
        .renew(lease, Duration::from_secs(1))
        .await
        .unwrap());
    assert!(!fixture
        .store
        .finish(
            lease,
            TaskStatus::Succeeded,
            "stale".into(),
            Duration::from_secs(1)
        )
        .await
        .unwrap());
    for id in &ids {
        let task = fixture.store.get(*id).await.unwrap().unwrap();
        assert_eq!(task.status, TaskStatus::Cancelled);
        assert_eq!(task.result, Some("cancelled".into()));
    }
    tokio::time::sleep(Duration::from_millis(520)).await;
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

#[tokio::test]
#[ignore = "requires KXED_TEST_TASK_REDIS_URL"]
async fn child_results_remain_visible_until_the_root_retention_expires() {
    let fixture = Fixture::new().await;
    let root = root(&fixture).await;
    let child = child(root, 0);
    fixture
        .store
        .append_graph_child(child.clone())
        .await
        .unwrap();
    let mut request = claim(2);
    request.declarations = vec![definition().child_type];
    let child_lease = fixture
        .store
        .claim(request)
        .await
        .unwrap()
        .pop()
        .unwrap()
        .lease
        .unwrap();
    fixture
        .store
        .finish(
            child_lease,
            TaskStatus::Succeeded,
            "child-result".into(),
            Duration::from_millis(5),
        )
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(10)).await;
    fixture.store.prune(64, Duration::ZERO).await.unwrap();
    assert!(fixture.store.get(child.task.id).await.unwrap().is_some());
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
    fixture
        .store
        .finish(
            root,
            TaskStatus::Succeeded,
            "root-result".into(),
            Duration::from_millis(500),
        )
        .await
        .unwrap();
    assert!(fixture.store.get(child.task.id).await.unwrap().is_some());
    tokio::time::sleep(Duration::from_millis(600)).await;
    assert!(fixture.store.get(child.task.id).await.unwrap().is_none());
    while fixture.store.prune(4, Duration::ZERO).await.unwrap() != 0 {}
    fixture.close().await;
}
