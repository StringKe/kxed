//! 进度更新已提交而回执丢失。SQLite 的 `AFTER UPDATE` 触发器以 `RAISE(FAIL)` 报错时不回退这一行的更新，语句返回错误而改动照常提交，只在 SQLite 上运行。

use crate::sync::metrics::sample;
use crate::sync::rebuild::{start_rebuild, TARGET};
use crate::sync::support::{sqlite, Item};
use kxed_plugins::seaorm::sea_orm::ConnectionTrait;
use kxed_plugins::search::sync::{ImportState, ReindexOptions, PROGRESS_TABLE};
use kxed_plugins::search::Searchable;
use metrics_exporter_prometheus::PrometheusBuilder;
use std::time::Duration;

fn lose_receipt(trigger: &str, from: &str, to: &str) -> String {
    format!(
        "CREATE TRIGGER {trigger} AFTER UPDATE ON {PROGRESS_TABLE} \
         WHEN OLD.state = '{from}' AND NEW.state = '{to}' \
         BEGIN SELECT RAISE(FAIL, 'scripted lost receipt'); END"
    )
}

/// 写 done 的回执丢失：reindex 重读进度为 done，按本调用完成的切换删除原物理索引并返回成功。
#[tokio::test]
async fn a_lost_done_receipt_still_finishes_the_switch() {
    let fixture = sqlite().await;
    for id in 1..=3 {
        fixture.insert(id, "original").await;
    }
    let relay = fixture.relay();
    relay.drain_for(Duration::from_secs(10)).await.unwrap();
    let first = relay
        .reindex::<Item>(ReindexOptions::default())
        .await
        .unwrap();
    assert!(fixture.engine.drops().is_empty());

    let lose = lose_receipt("kxed_test_lose_done", "switching", "done");
    fixture.db.execute_unprepared(&lose).await.unwrap();
    let second = relay.reindex::<Item>(ReindexOptions::default()).await;
    fixture
        .db
        .execute_unprepared("DROP TRIGGER kxed_test_lose_done")
        .await
        .unwrap();
    let second = second.unwrap();
    assert_ne!(second.physical, first.physical);
    assert_eq!(second.previous.as_deref(), Some(first.physical.as_str()));
    assert_eq!(
        fixture.engine.drops(),
        std::slice::from_ref(&first.physical)
    );
    assert_eq!(
        fixture.engine.served(Item::INDEX).await.as_deref(),
        Some(second.physical.as_str())
    );
    let import = fixture
        .search
        .sync_status(Item::INDEX)
        .await
        .unwrap()
        .import
        .unwrap();
    assert_eq!(
        (import.target.as_str(), import.state),
        (second.physical.as_str(), ImportState::Done)
    );
}

/// 放弃重建的回执丢失：relay 重读进度为 failed，照常停止双写、记一次放弃，本轮不返回错误。
#[tokio::test]
async fn a_lost_abandon_receipt_still_records_the_abandon() {
    let recorder = PrometheusBuilder::new().build_recorder();
    let handle = recorder.handle();
    let _guard = ::metrics::set_default_local_recorder(&recorder);
    let fixture = sqlite().await;
    start_rebuild(&fixture).await;
    fixture.engine.reject_index(TARGET);
    let lose = lose_receipt("kxed_test_lose_abandon", "running", "failed");
    fixture.db.execute_unprepared(&lose).await.unwrap();
    fixture.update(1, "changed", false).await;
    let relay = fixture.relay();
    let report = relay.run_once().await;
    fixture
        .db
        .execute_unprepared("DROP TRIGGER kxed_test_lose_abandon")
        .await
        .unwrap();
    assert_eq!(report.unwrap().applied, 1);
    let import = fixture
        .search
        .sync_status(Item::INDEX)
        .await
        .unwrap()
        .import
        .unwrap();
    assert_eq!(
        (import.target.as_str(), import.state),
        (TARGET, ImportState::Failed)
    );
    let abandoned = "kxed_search_sync_rebuild_abandon_total";
    assert_eq!(
        sample(&handle, abandoned, "index=\"sync_items\""),
        Some(1.0)
    );

    fixture.update(2, "later", false).await;
    let before = fixture.engine.batch_sizes().len();
    assert_eq!(relay.run_once().await.unwrap().applied, 1);
    assert_eq!(fixture.engine.batch_sizes().len(), before + 1);
}
