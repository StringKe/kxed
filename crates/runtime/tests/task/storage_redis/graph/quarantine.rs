use super::{Fixture, GraphStore, TaskStatus, admission, child, claim, definition};
use fred::interfaces::LuaInterface;
use kxed_core::audit::Actor;
use kxed_runtime::task::storage::{TaskClaim, TaskLease, TaskStore};
use std::time::Duration;

fn child_claim() -> TaskClaim {
    let mut request = claim(2);
    request.declarations = vec![definition().child_type];
    request
}

async fn graph(fixture: &Fixture, max_in_flight: u32) -> TaskLease {
    fixture.store.admit(admission()).await.unwrap();
    let root = fixture
        .store
        .claim(claim(1))
        .await
        .unwrap()
        .pop()
        .unwrap()
        .lease
        .unwrap();
    let mut definition = definition();
    definition.max_in_flight = max_in_flight;
    fixture
        .store
        .open_graph(root, definition)
        .await
        .unwrap()
        .unwrap();
    for ordinal in 0..2 {
        fixture
            .store
            .append_graph_child(child(root, ordinal))
            .await
            .unwrap();
    }
    root
}

async fn quarantined(fixture: &Fixture, id: &str) -> bool {
    let score: Option<String> = fixture
        .client
        .eval(
            "return redis.call('ZSCORE', KEYS[1], ARGV[1])",
            vec![format!("{}:quarantine", fixture.base())],
            vec![format!("task:{id}")],
        )
        .await
        .unwrap();
    score.is_some()
}

async fn in_ready(fixture: &Fixture, id: &str) -> bool {
    let found: i64 = fixture.client.eval("for _, key in ipairs(redis.call('KEYS', ARGV[1] .. ':ready:*')) do if redis.call('ZSCORE', key, ARGV[2]) then return 1 end end; return 0", Vec::<String>::new(), vec![fixture.base(), id.to_owned()]).await.unwrap();
    found == 1
}

#[tokio::test]
#[ignore = "requires KXED_TEST_TASK_REDIS_URL"]
async fn a_mistyped_later_candidate_is_quarantined_without_dropping_earlier_leases() {
    for corruption in ["m.ordinal = nil", "m.generation = '9223372036854775807'"] {
        let fixture = Fixture::new().await;
        graph(&fixture, 2).await;
        let script = format!(
            "for _, key in ipairs(redis.call('KEYS', ARGV[1] .. ':ready:*')) do if redis.call('ZCARD', key) == 2 then local id = redis.call('ZRANGE', key, 1, 1)[1]; local task = ARGV[1] .. ':task:' .. id; local m = cjson.decode(redis.call('HGET', task, 'm')); {corruption}; redis.call('HSET', task, 'm', cjson.encode(m)); return id end end"
        );
        let corrupt: String = fixture
            .client
            .eval(script, Vec::<String>::new(), vec![fixture.base()])
            .await
            .unwrap();
        let claimed = fixture.store.claim(child_claim()).await.unwrap();
        assert_eq!(claimed.len(), 1, "{corruption}");
        assert_ne!(claimed[0].admission.id.to_string(), corrupt, "{corruption}");
        assert!(quarantined(&fixture, &corrupt).await, "{corruption}");
        assert!(!in_ready(&fixture, &corrupt).await, "{corruption}");
        assert!(fixture.store.claim(child_claim()).await.unwrap().is_empty());
        fixture.close().await;
    }
}

#[tokio::test]
#[ignore = "requires KXED_TEST_TASK_REDIS_URL"]
async fn settling_beside_a_corrupt_parked_child_commits_and_quarantines_it() {
    for operation in ["finish", "cancel", "release"] {
        let fixture = Fixture::new().await;
        let root = graph(&fixture, 1).await;
        let claimed = fixture.store.claim(child_claim()).await.unwrap();
        assert_eq!(claimed.len(), 1, "{operation}");
        let holder = claimed[0].lease.unwrap();
        let parked = vec![format!(
            "{}:graph:{}:{}:parked",
            fixture.base(),
            root.id,
            const_hex::encode(root.incarnation)
        )];
        let members: Vec<String> = fixture
            .client
            .eval(
                "return redis.call('ZRANGE', KEYS[1], 0, -1)",
                parked.clone(),
                Vec::<String>::new(),
            )
            .await
            .unwrap();
        assert_eq!(members.len(), 1, "{operation}");
        let corrupt = members[0].clone();
        let _: i64 = fixture
            .client
            .eval(
                "return redis.call('HSET', KEYS[1], 'm', '{')",
                vec![format!("{}:task:{corrupt}", fixture.base())],
                Vec::<String>::new(),
            )
            .await
            .unwrap();
        let expected = match operation {
            "finish" => {
                let result = "child-result".into();
                let retention = Duration::from_secs(1);
                let settled = fixture
                    .store
                    .finish(holder, TaskStatus::Succeeded, result, retention)
                    .await;
                assert_eq!(settled, Ok(true));
                TaskStatus::Succeeded
            }
            "cancel" => {
                let retention = Duration::from_secs(1);
                let cancelled = fixture
                    .store
                    .cancel(holder.id, "cancelled".into(), retention, Actor::system())
                    .await;
                assert_eq!(cancelled, Ok(Some(TaskStatus::Cancelled)));
                TaskStatus::Cancelled
            }
            _ => {
                assert_eq!(fixture.store.release(holder).await, Ok(true));
                TaskStatus::Queued
            }
        };
        let stored = fixture.store.get(holder.id).await.unwrap().unwrap();
        assert_eq!(stored.status, expected, "{operation}");
        assert!(quarantined(&fixture, &corrupt).await, "{operation}");
        let still: Option<String> = fixture
            .client
            .eval(
                "return redis.call('ZSCORE', KEYS[1], ARGV[1])",
                parked,
                vec![corrupt],
            )
            .await
            .unwrap();
        assert!(still.is_none(), "{operation}");
        fixture.close().await;
    }
}
