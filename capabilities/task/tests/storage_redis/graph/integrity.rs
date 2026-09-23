use super::{child, root, Fixture, GraphChildrenQuery, GraphStore, TaskStoreError};
use fred::interfaces::LuaInterface;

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
            "ordinal" => "local m = cjson.decode(redis.call('HGET', KEYS[2], 'm')); m.ordinal = 2; redis.call('HSET', KEYS[2], 'm', cjson.encode(m)); return 1",
            "type" => "local m = cjson.decode(redis.call('HGET', KEYS[2], 'm')); m.type_hash = 'unexpected'; redis.call('HSET', KEYS[2], 'm', cjson.encode(m)); return 1",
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
