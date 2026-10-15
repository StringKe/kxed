//! 引擎过载与单个索引不可达：按条或整批 `Unavailable` 都不消耗 attempts，退避按索引计数，
//! 整批不可达后同索引余下的批次不再发送。

use crate::sync::engine::{BatchFault, KeyFault};
use crate::sync::poison::{self, Poison};
use crate::sync::support::{settings, Fixture, Item};
use kxed_plugin_seaorm::sea_orm::{ConnectionTrait, Statement};
use kxed_plugin_search::sync::{SyncRegistry, SyncRelay, SyncSettings, OUTBOX_TABLE};
use kxed_plugin_search::Searchable;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// bulk 里只有部分条目过载（Elasticsearch 的单条 429）：该条按不可达退避，超过 `max_attempts` 轮也不进 dead letter。
pub async fn overloaded_items_do_not_consume_attempts(fixture: &Fixture) {
    let rounds = settings().max_attempts + 2;
    fixture.engine.fail_key("1", KeyFault::Unavailable, rounds);
    fixture.insert(1, "one").await;
    fixture.insert(2, "two").await;
    let relay = fixture.relay();
    for round in 0..rounds {
        let report = relay.run_once().await.unwrap();
        assert_eq!(
            (report.unavailable, report.dead_lettered),
            (1, 0),
            "round {round}"
        );
        assert_eq!(fixture.attempts().await, [0], "round {round}");
        tokio::time::sleep(Duration::from_millis(60)).await;
    }
    assert_eq!(relay.run_once().await.unwrap().applied, 1);
    assert_eq!(fixture.keys().await, ["1", "2"]);
    let status = fixture.search.sync_status(Item::INDEX).await.unwrap();
    assert_eq!((status.pending, status.dead_letters), (0, 0));
}

/// 一批整批不可达后，同索引本轮余下的批次不再发送，全部按不可达退避、不计 attempts。
pub async fn an_unreachable_batch_holds_back_the_rest_of_its_index(fixture: &Fixture) {
    fixture.engine.limit_batch_docs(2);
    fixture.engine.fail_batches(BatchFault::Unavailable, 1);
    for id in 1..=6 {
        fixture.insert(id, "item").await;
    }
    let relay = fixture.relay();
    let report = relay.run_once().await.unwrap();
    assert_eq!(
        (report.applied, report.written, report.unavailable),
        (0, 0, 6)
    );
    assert!(fixture.engine.batch_sizes().is_empty());
    assert_eq!(fixture.attempts().await, [0; 6]);

    tokio::time::sleep(Duration::from_millis(60)).await;
    let healed = relay.run_once().await.unwrap();
    assert_eq!((healed.applied, healed.written), (6, 3));
    assert_eq!(fixture.engine.batch_sizes(), [2, 2, 2]);
}

/// 一个索引持续不可达、另一个健康：健康索引的成功不清零故障索引的退避，后者按自己的连续次数翻倍。
pub async fn an_unreachable_index_backs_off_on_its_own_count(fixture: &Fixture) {
    poison::create_table(fixture).await;
    fixture.engine.unreachable_index(Item::INDEX);
    let slow = SyncSettings {
        poll_interval: Duration::from_millis(200),
        max_backoff: Duration::from_secs(10),
        ..settings()
    };
    let registry = SyncRegistry::new().register::<Item>().register::<Poison>();
    let relay = SyncRelay::new(fixture.handle(slow), Arc::new(registry));
    for round in 1..=4_u32 {
        let id = i64::from(round);
        fixture.insert(id, "item").await;
        poison::insert(fixture, id, Some("fine")).await;
        let before = now_millis();
        let report = relay.run_once().await.unwrap();
        let after = now_millis();
        assert_eq!(report.applied, 1, "round {round}");
        // 退避从本轮提交时刻起算，所以只能夹在 run_once 前后两个时刻之间；剩余时长会被慢库的轮次耗时吃掉。
        let retry_at = newest_lease_until(fixture, Item::INDEX).await;
        let backoff = i64::try_from(slow.backoff(round).as_millis()).unwrap();
        assert!(
            (before + backoff..=after + backoff).contains(&retry_at),
            "round {round}: retry at {retry_at}, expected {before}..={after} + {backoff}ms"
        );
    }
    assert_eq!(
        fixture.engine.keys(&Poison::schema()).await,
        ["1", "2", "3", "4"]
    );
}

fn now_millis() -> i64 {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
    i64::try_from(now.as_millis()).unwrap()
}

/// `index` 最新一行 outbox 可被重新领取的时刻（Unix 毫秒）。
async fn newest_lease_until(fixture: &Fixture, index: &str) -> i64 {
    let backend = fixture.db.get_database_backend();
    let sql = format!(
        "SELECT lease_until FROM {OUTBOX_TABLE} WHERE index_name = '{index}' ORDER BY id DESC"
    );
    let rows = fixture
        .db
        .query_all_raw(Statement::from_string(backend, sql))
        .await
        .unwrap();
    rows[0].try_get_by_index::<i64>(0).unwrap()
}
