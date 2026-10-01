//! 写入时索引不存在：引擎按不可达返回（Typesense、ClickHouse 的分类），relay 不消耗 attempts，
//! 平时重新 ensure，重建进行中则不重建别名名下的索引并继续双写。

use crate::fixture::{Fixture, Item};
use kxed_plugin_seaorm::sea_orm::{ConnectionTrait, Statement};
use kxed_plugin_search::sync::{ImportOptions, OUTBOX_TABLE};
use kxed_plugin_search::{IndexWriter, Scope, SearchRequest, Searchable};
use std::time::Duration;

const TARGET: &str = "sync_items__gap";

async fn attempts(fixture: &Fixture) -> Vec<i32> {
    let backend = fixture.db.get_database_backend();
    let sql = format!("SELECT attempts FROM {OUTBOX_TABLE} ORDER BY id");
    let rows = fixture
        .db
        .query_all_raw(Statement::from_string(backend, sql))
        .await
        .unwrap();
    rows.iter()
        .map(|row| row.try_get_by_index::<i32>(0).unwrap())
        .collect()
}

/// 索引被外部删除后写入不可达：本轮退还 attempts，下一轮重新 ensure 并写入，不进 dead letter。
pub async fn a_dropped_index_is_ensured_again(fixture: &Fixture) {
    fixture.engine.missing_is_unavailable();
    fixture.insert(1, "one").await;
    let relay = fixture.relay();
    assert_eq!(relay.run_once().await.unwrap().applied, 1);

    fixture.engine.drop_index(Item::INDEX).await.unwrap();
    fixture.insert(2, "two").await;
    let lost = relay.run_once().await.unwrap();
    assert_eq!((lost.applied, lost.dead_lettered), (0, 0));
    assert_eq!(attempts(fixture).await, [0]);

    tokio::time::sleep(Duration::from_millis(60)).await;
    assert_eq!(relay.run_once().await.unwrap().applied, 1);
    assert_eq!(fixture.keys().await, ["2"]);
    let status = fixture.search.sync_status(Item::INDEX).await.unwrap();
    assert_eq!((status.pending, status.dead_letters), (0, 0));
}

/// 首次重建删除同名索引后、别名建好之前：新进程的 relay 不在别名名下建空索引，变更按不可达退避、
/// 不计 attempts，并照常写入重建目标；别名建好后检索到缺口期的变更。
pub async fn a_rebuild_gap_keeps_double_writing(fixture: &Fixture) {
    fixture.engine.missing_is_unavailable();
    for id in 1..=3 {
        fixture.insert(id, "original").await;
    }
    fixture
        .relay()
        .drain(Duration::from_secs(10))
        .await
        .unwrap();
    let options = ImportOptions {
        target: Some(TARGET.to_owned()),
        max_pages: Some(1),
        ..ImportOptions::default()
    };
    assert!(
        !fixture
            .search
            .import::<Item>(options)
            .await
            .unwrap()
            .completed
    );
    fixture.engine.drop_index(Item::INDEX).await.unwrap();

    fixture.update(1, "changed", false).await;
    let relay = fixture.relay();
    let report = relay.run_once().await.unwrap();
    assert_eq!((report.applied, report.dead_lettered), (0, 0));
    assert_eq!(attempts(fixture).await, [0]);
    assert_eq!(fixture.engine.served(Item::INDEX).await, None);

    fixture
        .engine
        .swap_alias(Item::INDEX, TARGET)
        .await
        .unwrap();
    let changed = SearchRequest::new(Scope::global()).text("changed");
    assert_eq!(
        fixture.search.keys::<Item>(changed).await.unwrap().keys,
        ["1"]
    );
    tokio::time::sleep(Duration::from_millis(60)).await;
    relay.drain(Duration::from_secs(5)).await.unwrap();
    let status = fixture.search.sync_status(Item::INDEX).await.unwrap();
    assert_eq!((status.pending, status.dead_letters), (0, 0));
}
