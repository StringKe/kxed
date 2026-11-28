use crate::sync::engine::BatchFault;
use crate::sync::support::{settings, Fixture, Item, TABLE};
use kxed_plugins::seaorm::sea_orm::{ConnectionTrait, TransactionTrait};
use kxed_plugins::search::sync::{
    ImportOptions, ImportState, ReindexOptions, SyncRelay, SyncSettings,
};
use kxed_plugins::search::{Scope, SearchError, SearchRequest, Searchable};
use std::sync::Arc;
use std::time::{Duration, Instant};

pub const TARGET: &str = "sync_items__rebuild";

/// 导入一页后停下，留下一条 running 的重建进度，relay 此后对 `TARGET` 双写。
pub async fn start_rebuild(fixture: &Fixture) {
    for id in 1..=3 {
        fixture.insert(id, "original").await;
    }
    fixture
        .relay()
        .drain_for(Duration::from_secs(10))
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

/// 重建目标拒绝写入时仅终止本次重建：主索引正常结算且不进 dead letter，后续轮次停止双写。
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

/// 追平阶段的轮次因数据库忙失败（`Unavailable`）时退避后继续，到 `catch_up_timeout` 按未追平切换，留下的变更由 relay 在租约到期后写入新索引。另一连接持有写锁、relay 连接不等待锁，只在 SQLite 上成立。
#[tokio::test]
async fn an_unavailable_catch_up_round_backs_off_and_still_switches() {
    let fixture = crate::sync::support::sqlite().await;
    let leased = SyncSettings {
        lease: Duration::from_secs(2),
        ..settings()
    };
    let relay = SyncRelay::new(
        fixture.busy_handle(leased, Duration::ZERO).await,
        fixture.registry.clone(),
    );
    fixture.insert(1, "original").await;
    fixture.insert(2, "original").await;
    relay.drain_for(Duration::from_secs(10)).await.unwrap();
    let options = ImportOptions {
        target: Some(TARGET.to_owned()),
        max_pages: Some(1),
        ..ImportOptions::default()
    };
    fixture.search.import::<Item>(options).await.unwrap();
    fixture.update(1, "changed", false).await;
    fixture.engine.fail_batches(BatchFault::Pause, 1);

    let reindex = ReindexOptions {
        catch_up_timeout: Duration::from_millis(600),
        ..ReindexOptions::default()
    };
    let lock = async {
        fixture.engine.paused().await;
        let holder = fixture.db.begin().await.unwrap();
        let write = format!("INSERT INTO {TABLE} (id, title, hidden) VALUES (99, 'lock', 0)");
        holder.execute_unprepared(&write).await.unwrap();
        fixture.engine.resume();
        tokio::time::sleep(Duration::from_millis(200)).await;
        holder.rollback().await.unwrap();
    };
    let (report, ()) = tokio::join!(relay.reindex::<Item>(reindex), lock);
    let report = report.unwrap();
    assert_eq!(report.physical, TARGET);
    assert!(!report.caught_up, "{report:?}");
    assert_eq!(
        fixture.engine.served(Item::INDEX).await.as_deref(),
        Some(TARGET)
    );

    tokio::time::sleep(Duration::from_secs(2)).await;
    relay.drain_for(Duration::from_secs(10)).await.unwrap();
    let status = fixture.search.sync_status(Item::INDEX).await.unwrap();
    assert_eq!((status.pending, status.dead_letters), (0, 0));
    let changed = SearchRequest::new(Scope::global()).text("changed");
    assert_eq!(
        fixture.search.keys::<Item>(changed).await.unwrap().keys,
        ["1"]
    );
}

/// 不支持切换别名的引擎在标记进度为 failed 时遇到写锁：直接返回 `Unsupported` 错误，进度停留在 switching，目标不删除、别名不变。另一连接持有写锁、relay 连接不等待锁，只在 SQLite 上成立。
#[tokio::test]
async fn an_unsupported_swap_keeps_its_error_when_marking_failed_fails() {
    let fixture = crate::sync::support::sqlite().await;
    let relay = SyncRelay::new(
        fixture.busy_handle(settings(), Duration::ZERO).await,
        fixture.registry.clone(),
    );
    fixture.insert(1, "original").await;
    relay.drain_for(Duration::from_secs(10)).await.unwrap();
    fixture.engine.unsupported_swap();
    fixture.engine.pause_next_swap();

    let lock = async {
        fixture.engine.paused().await;
        let holder = fixture.db.begin().await.unwrap();
        let write = format!("INSERT INTO {TABLE} (id, title, hidden) VALUES (99, 'lock', 0)");
        holder.execute_unprepared(&write).await.unwrap();
        fixture.engine.resume();
        holder
    };
    let (refused, holder) = tokio::join!(relay.reindex::<Item>(ReindexOptions::default()), lock);
    holder.rollback().await.unwrap();
    assert!(
        matches!(refused, Err(SearchError::Unsupported(_))),
        "{refused:?}"
    );
    assert!(fixture.engine.drops().is_empty());
    assert_eq!(
        fixture.engine.served(Item::INDEX).await.as_deref(),
        Some(Item::INDEX)
    );
    let status = fixture.search.sync_status(Item::INDEX).await.unwrap();
    assert_eq!(status.import.unwrap().state, ImportState::Running);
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

/// 建目标期间运维放弃重建，导入随后建好目标、正删除它时调用方丢弃 reindex：删除在独立 task 里做完，目标不残留。
pub async fn an_abandoned_preparing_target_is_dropped_after_the_caller_leaves(fixture: &Fixture) {
    for id in 1..=3 {
        fixture.insert(id, "original").await;
    }
    fixture
        .relay()
        .drain_for(Duration::from_secs(10))
        .await
        .unwrap();
    fixture.engine.pause_next_ensure();
    let relay = Arc::new(fixture.relay());
    let task = tokio::spawn({
        let relay = relay.clone();
        async move { relay.reindex::<Item>(ReindexOptions::default()).await }
    });
    fixture.engine.paused().await;
    let abandoned = fixture.relay().abandon_rebuild(Item::INDEX).await.unwrap();
    let target = abandoned.expect("the preparing rebuild is abandoned");
    fixture.engine.pause_next_drop();
    fixture.engine.resume();
    fixture.engine.paused().await;
    task.abort();
    assert!(task.await.unwrap_err().is_cancelled());
    assert_eq!(
        fixture.engine.served(&target).await.as_deref(),
        Some(target.as_str())
    );

    fixture.engine.resume();
    let deadline = Instant::now() + crate::support::EVENT_LIMIT;
    while fixture.engine.served(&target).await.is_some() {
        assert!(
            Instant::now() < deadline,
            "the abandoned target was left behind"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}
