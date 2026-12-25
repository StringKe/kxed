use super::{Fixture, GraphChildrenQuery, GraphStore, TaskStoreError, child, definition, root};
use fred::interfaces::LuaInterface;
use kxed_runtime::task::TaskId;
use kxed_runtime::task::storage::TaskStore;

#[tokio::test]
#[ignore = "requires KXED_TEST_TASK_REDIS_URL"]
async fn a_missing_ready_entry_is_quarantined_while_earlier_pages_stay_claimed() {
    let fixture = Fixture::new().await;
    let root = root(&fixture).await;
    for ordinal in 0..192 {
        fixture
            .store
            .append_graph_child(child(root, ordinal))
            .await
            .unwrap();
    }
    let mut ready = super::super::support::admission();
    ready.id = TaskId::from_bytes([0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1]);
    ready.task_type = definition().child_type;
    fixture.store.admit(ready.clone()).await.unwrap();
    let _: i64 = fixture
        .client
        .eval(
            "for _, key in ipairs(redis.call('KEYS', ARGV[1])) do if redis.call('ZSCORE', key, ARGV[2]) then redis.call('ZADD', key, 0, ARGV[3]) end end; return 1",
            Vec::<String>::new(),
            vec![
                format!("{}:ready:*", fixture.base()),
                ready.id.to_string(),
                "f".repeat(32),
            ],
        )
        .await
        .unwrap();
    let mut request = super::super::support::claim(2);
    request.declarations = vec![definition().child_type];
    request.limit = 8;
    let claimed = fixture.store.claim(request.clone()).await.unwrap();
    assert!(claimed.iter().any(|task| task.admission.id == ready.id));
    let missing = format!("task:{}", "f".repeat(32));
    let mut claims = 0;
    loop {
        let quarantined: Option<String> = fixture
            .client
            .eval(
                "return redis.call('ZSCORE', KEYS[1], ARGV[1])",
                vec![format!("{}:quarantine", fixture.base())],
                vec![missing.clone()],
            )
            .await
            .unwrap();
        if quarantined.is_some() {
            break;
        }
        fixture.store.claim(request.clone()).await.unwrap();
        claims += 1;
        assert!(claims < 64, "missing ready entry was never quarantined");
    }
    fixture.close().await;
}

#[tokio::test]
#[ignore = "requires KXED_TEST_TASK_REDIS_URL"]
async fn incomplete_or_misordered_child_pages_fail_closed() {
    for corruption in ["missing", "ordinal", "type", "result"] {
        let fixture = Fixture::new().await;
        let root = root(&fixture).await;
        let mut children = Vec::new();
        for ordinal in 0..3 {
            let child = child(root, ordinal);
            fixture
                .store
                .append_graph_child(child.clone())
                .await
                .unwrap();
            children.push(child.task.id);
        }
        let query = GraphChildrenQuery {
            root,
            after: Some(0),
            limit: 2,
        };
        assert_eq!(
            fixture
                .store
                .graph_children(query)
                .await
                .unwrap()
                .unwrap()
                .len(),
            2
        );
        let graph = format!(
            "{}:graph:{}:{}:children",
            fixture.base(),
            root.id,
            const_hex::encode(root.incarnation)
        );
        let task = format!("{}:task:{}", fixture.base(), children[1]);
        let script = match corruption {
            "missing" => "redis.call('ZREM', KEYS[1], ARGV[1]); return 1",
            "ordinal" => {
                "local m = cjson.decode(redis.call('HGET', KEYS[2], 'm')); m.ordinal = 2; redis.call('HSET', KEYS[2], 'm', cjson.encode(m)); return 1"
            }
            "type" => {
                "local m = cjson.decode(redis.call('HGET', KEYS[2], 'm')); m.type_hash = 'unexpected'; redis.call('HSET', KEYS[2], 'm', cjson.encode(m)); return 1"
            }
            "result" => "redis.call('HSET', KEYS[2], 'r', string.rep('x', 65)); return 1",
            _ => unreachable!(),
        };
        let _: i64 = fixture
            .client
            .eval(script, vec![graph, task], vec![children[1].to_string()])
            .await
            .unwrap();
        assert!(
            matches!(
                fixture.store.graph_children(query).await,
                Err(TaskStoreError::CorruptRecord)
            ),
            "{corruption}"
        );
        fixture.close().await;
    }
}
