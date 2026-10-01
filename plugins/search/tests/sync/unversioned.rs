use crate::engine::BatchFault;
use crate::fixture::{Fixture, Item};
use crate::import::seed;
use kxed_plugin_search::sync::ImportOptions;
use kxed_plugin_search::{Scope, SearchRequest, Searchable};
use std::time::Duration;

async fn titled(fixture: &Fixture, text: &str) -> Vec<String> {
    let request = SearchRequest::new(Scope::global()).text(text);
    fixture.search.keys::<Item>(request).await.unwrap().keys
}

async fn pending(fixture: &Fixture) -> u64 {
    fixture
        .search
        .sync_status(Item::INDEX)
        .await
        .unwrap()
        .pending
}

/// 导入一页的写入在引擎里停住，期间业务行被改并由 relay 写入新值，之后才让这次写入按 `fault` 继续。
async fn import_across_a_relay_write(fixture: &Fixture, fault: BatchFault) {
    fixture.engine.without_external_versions();
    seed(fixture, 1..=2).await;
    fixture.engine.fail_batches(fault, 1);
    let relay = fixture.relay();
    let import = fixture.search.import::<Item>(ImportOptions::default());
    let change = async {
        fixture.engine.paused().await;
        fixture.update(1, "renamed", false).await;
        assert_eq!(relay.run_once().await.unwrap().applied, 1);
        assert_eq!(titled(fixture, "renamed").await, ["1"]);
        fixture.engine.resume();
    };
    let (report, ()) = tokio::join!(import, change);
    assert!(report.unwrap().completed);
}

/// 无外部版本的引擎上导入一页整批不可达：退避后按 key 重读业务行再写，不用读页时的旧快照覆盖 relay 已写入的新值。
pub async fn an_unversioned_import_retry_rereads_the_rows(fixture: &Fixture) {
    import_across_a_relay_write(fixture, BatchFault::PauseUnavailable).await;
    assert_eq!(titled(fixture, "renamed").await, ["1"]);
    assert_eq!(
        pending(fixture).await,
        0,
        "the retry already wrote the current row"
    );
}

/// 无外部版本的引擎上导入写入晚于 relay 落地、旧快照覆盖了新值：写后重读发现差异，把该 key 交给 relay 再写一次当前状态。
pub async fn an_unversioned_import_requeues_rows_changed_during_its_write(fixture: &Fixture) {
    import_across_a_relay_write(fixture, BatchFault::Pause).await;
    assert!(
        titled(fixture, "renamed").await.is_empty(),
        "the import overwrote the relay write"
    );
    assert_eq!(pending(fixture).await, 1);

    fixture
        .relay()
        .drain(Duration::from_secs(10))
        .await
        .unwrap();
    assert_eq!(titled(fixture, "renamed").await, ["1"]);
    assert_eq!(pending(fixture).await, 0);
}
