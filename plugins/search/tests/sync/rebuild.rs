use crate::fixture::{Fixture, Item};
use kxed_plugin_search::sync::{ImportOptions, ImportState, ReindexOptions};
use kxed_plugin_search::{Scope, SearchRequest, Searchable};
use std::time::Duration;

const TARGET: &str = "sync_items__rebuild";

/// 导入一页后停下，留下一条 running 的重建进度，relay 此后对 `TARGET` 双写。
async fn start_rebuild(fixture: &Fixture) {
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
    let report = fixture.search.import::<Item>(options).await.unwrap();
    assert!(!report.completed);
}

/// 重建目标拒绝写入时只放弃重建：主索引照常结算，不进 dead letter，此后不再双写。
pub async fn a_rejecting_rebuild_target_is_abandoned_without_failing_the_index(fixture: &Fixture) {
    start_rebuild(fixture).await;
    fixture.engine.reject_index(TARGET);
    fixture.update(1, "changed", false).await;
    let relay = fixture.relay();
    let report = relay.run_once().await.unwrap();
    assert_eq!(
        (report.applied, report.retried, report.dead_lettered),
        (1, 0, 0)
    );
    let changed = SearchRequest::new(Scope::global()).text("changed");
    assert_eq!(
        fixture.search.keys::<Item>(changed).await.unwrap().keys,
        ["1"]
    );
    let status = fixture.search.sync_status(Item::INDEX).await.unwrap();
    assert_eq!((status.pending, status.dead_letters), (0, 0));
    let import = status.import.unwrap();
    assert_eq!(
        (import.target.as_str(), import.state),
        (TARGET, ImportState::Failed)
    );

    fixture.update(2, "later", false).await;
    let before = fixture.engine.batch_sizes().len();
    assert_eq!(relay.run_once().await.unwrap().applied, 1);
    assert_eq!(fixture.engine.batch_sizes().len(), before + 1);
}

/// 运维放弃进行中的重建：进度改为 failed，目标被删除，relay 停止双写，之后可以开始新的重建。
pub async fn abandon_rebuild_stops_double_writes_and_drops_the_target(fixture: &Fixture) {
    start_rebuild(fixture).await;
    let relay = fixture.relay();
    let abandoned = relay.abandon_rebuild(Item::INDEX).await.unwrap();
    assert_eq!(abandoned.as_deref(), Some(TARGET));
    assert_eq!(fixture.engine.drops(), [TARGET]);
    assert_eq!(relay.abandon_rebuild(Item::INDEX).await.unwrap(), None);

    fixture.update(1, "changed", false).await;
    let before = fixture.engine.batch_sizes().len();
    assert_eq!(relay.run_once().await.unwrap().applied, 1);
    assert_eq!(fixture.engine.batch_sizes().len(), before + 1);

    let report = relay
        .reindex::<Item>(ReindexOptions::default())
        .await
        .unwrap();
    assert_ne!(report.physical, TARGET);
    assert!(report.caught_up);
}
