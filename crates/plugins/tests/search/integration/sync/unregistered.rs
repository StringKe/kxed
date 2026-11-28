//! 未在当前 relay 实例登记的索引：领取到的变更按不可达退避、不递增 attempts、不进 dead letter，由已登记该索引的 relay 实例完成写入。

use crate::sync::support::{settings, Fixture, Item};
use kxed_plugins::search::sync::{SyncRegistry, SyncRelay};
use kxed_plugins::search::Searchable;
use std::sync::Arc;
use std::time::Duration;

pub async fn an_unregistered_index_backs_off_until_a_registering_relay_writes_it(
    fixture: &Fixture,
) {
    fixture.insert(1, "one").await;
    let empty_relay = SyncRelay::new(fixture.search.clone(), Arc::new(SyncRegistry::new()));
    let rounds = settings().max_attempts + 2;
    for round in 0..rounds {
        let report = empty_relay.run_once().await.unwrap();
        assert_eq!(
            (report.claimed, report.unavailable, report.dead_lettered),
            (1, 1, 0),
            "round {round}"
        );
        assert_eq!(fixture.attempts().await, [0], "round {round}");
        tokio::time::sleep(Duration::from_millis(60)).await;
    }
    assert!(fixture.engine.applied("1").is_empty());
    let status = fixture.search.sync_status(Item::INDEX).await.unwrap();
    assert_eq!((status.pending, status.dead_letters), (1, 0));

    let report = fixture.relay().run_once().await.unwrap();
    assert_eq!(report.applied, 1);
    assert_eq!(fixture.keys().await, ["1"]);
    let status = fixture.search.sync_status(Item::INDEX).await.unwrap();
    assert_eq!((status.pending, status.dead_letters), (0, 0));
}
