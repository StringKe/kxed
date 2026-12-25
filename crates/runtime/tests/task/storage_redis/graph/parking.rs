use super::*;
use fred::interfaces::LuaInterface;

async fn count(fixture: &Fixture, script: &str) -> i64 {
    fixture
        .client
        .eval(script, Vec::<String>::new(), vec![fixture.base()])
        .await
        .unwrap()
}

async fn parked(fixture: &Fixture) -> i64 {
    count(fixture, "local n = 0; for _, key in ipairs(redis.call('KEYS', ARGV[1] .. ':graph:*:parked')) do n = n + redis.call('ZCARD', key) end; return n").await
}

async fn due_in_ready(fixture: &Fixture) -> i64 {
    count(fixture, "local t = redis.call('TIME'); local now = tonumber(t[1]) * 1000; local n = 0; for _, key in ipairs(redis.call('KEYS', ARGV[1] .. ':ready:*')) do n = n + redis.call('ZCOUNT', key, '-inf', now) end; return n").await
}

#[tokio::test]
#[ignore = "requires KXED_TEST_TASK_REDIS_URL"]
async fn blocked_children_leave_the_ready_queue_until_capacity_frees() {
    let fixture = Fixture::new().await;
    let root = root(&fixture).await;
    for ordinal in 0..200 {
        fixture
            .store
            .append_graph_child(child(root, ordinal))
            .await
            .unwrap();
    }
    let children = fixture
        .store
        .graph_children(GraphChildrenQuery {
            root,
            after: None,
            limit: 4,
        })
        .await
        .unwrap()
        .unwrap();
    let ordinal_of = |id| {
        children
            .iter()
            .position(|child| child.task.admission.id == id)
            .unwrap()
    };
    let mut request = claim(2);
    request.declarations = vec![definition().child_type];

    let first = fixture.store.claim(request.clone()).await.unwrap();
    let mut ordinals: Vec<_> = first
        .iter()
        .map(|task| ordinal_of(task.admission.id))
        .collect();
    ordinals.sort_unstable();
    assert_eq!(ordinals, [0, 1]);
    assert_eq!(parked(&fixture).await, 198);
    assert_eq!(due_in_ready(&fixture).await, 0);

    assert!(
        fixture
            .store
            .claim(request.clone())
            .await
            .unwrap()
            .is_empty()
    );
    assert_eq!(parked(&fixture).await, 198);

    let mut standalone = admission();
    standalone.task_type = definition().child_type;
    fixture.store.admit(standalone.clone()).await.unwrap();
    let claimed = fixture.store.claim(request.clone()).await.unwrap();
    assert_eq!(claimed.len(), 1);
    assert_eq!(claimed[0].admission.id, standalone.id);

    let head = first
        .iter()
        .find(|task| ordinal_of(task.admission.id) == 0)
        .unwrap()
        .lease
        .unwrap();
    fixture
        .store
        .finish(
            head,
            TaskStatus::Succeeded,
            "child-result".into(),
            Duration::from_secs(1),
        )
        .await
        .unwrap();
    assert_eq!(parked(&fixture).await, 197);
    let next = fixture.store.claim(request.clone()).await.unwrap();
    assert_eq!(next.len(), 1);
    assert_eq!(ordinal_of(next[0].admission.id), 2);

    let second = first
        .iter()
        .find(|task| ordinal_of(task.admission.id) == 1)
        .unwrap()
        .lease
        .unwrap();
    assert!(fixture.store.release(second).await.unwrap());
    let retried = fixture.store.claim(request).await.unwrap();
    assert_eq!(retried.len(), 1);
    assert_eq!(ordinal_of(retried[0].admission.id), 1);
    assert_eq!(parked(&fixture).await, 197);
    fixture.close().await;
}
