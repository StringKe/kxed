//! 滚动发布时旧进程的 relay 没有登记新索引：领到它的行按不可达退避、不计 attempts，不进 dead letter，
//! 登记了这个索引的 relay 随后写入。

use crate::sync::support::{settings, Fixture, Item};
use kxed_plugin_search::sync::{SyncRegistry, SyncRelay};
use kxed_plugin_search::Searchable;
use std::sync::Arc;
use std::time::Duration;

pub async fn an_unregistered_index_backs_off_until_a_registering_relay_writes_it(
    fixture: &Fixture,
) {
    fixture.insert(1, "one").await;
    let old = SyncRelay::new(fixture.search.clone(), Arc::new(SyncRegistry::new()));
    let rounds = settings().max_attempts + 2;
    for round in 0..rounds {
        let report = old.run_once().await.unwrap();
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
