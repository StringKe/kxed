//! 重建切换别名的进度判定：切换中不可放弃、并发调用共用一个物理索引、切换中与写 done 之后的收尾与断点前的建索引。

use crate::sync::engine::{BatchFault, FaultEngine};
use crate::sync::support::{Fixture, Item, TABLE};
use kxed_plugins::seaorm::sea_orm::{ConnectionTrait, TransactionTrait};
use kxed_plugins::search::sync::{ImportState, ReindexOptions, SyncRelay, PROGRESS_TABLE};
use kxed_plugins::search::{Scope, SearchError, SearchRequest, Searchable};
use std::sync::Arc;
use std::time::{Duration, Instant};

async fn seeded(fixture: &Fixture) {
    for id in 1..=3 {
        fixture.insert(id, "original").await;
    }
    fixture
        .relay()
        .drain_for(Duration::from_secs(10))
        .await
        .unwrap();
}

fn rebuilt(fixture: &Fixture) -> Vec<String> {
    let prefix = format!("{}__", Item::INDEX);
    let mut names = fixture.engine.ensured();
    names.retain(|name| name.starts_with(&prefix));
    names
}

async fn physical_keys(fixture: &Fixture, physical: &str) -> Vec<String> {
    let schema = Item::schema().with_index(physical.to_owned());
    fixture.engine.keys(&schema).await
}

/// 切换别名期间运维放弃被拒绝；目标拒绝写入时这一批按不可达退避，切换后经别名重写，不漏写也不进 dead letter。
pub async fn a_switching_rebuild_is_neither_abandoned_nor_missed(fixture: &Fixture) {
    seeded(fixture).await;
    fixture.engine.pause_next_swap();
    let relay = fixture.relay();
    let other = fixture.relay();
    let racer = async {
        fixture.engine.paused().await;
        let status = fixture.search.sync_status(Item::INDEX).await.unwrap();
        let physical = status.import.unwrap().target;
        let refused = other.abandon_rebuild(Item::INDEX).await;
        assert!(
            matches!(refused, Err(SearchError::InvalidRequest(_))),
            "{refused:?}"
        );
        fixture.engine.reject_index(&physical);
        fixture.update(1, "changed", false).await;
        let round = other.run_once().await.unwrap();
        assert_eq!((round.applied, round.dead_lettered), (0, 0));
        fixture.engine.resume();
        physical
    };
    let (report, physical) = tokio::join!(relay.reindex::<Item>(ReindexOptions::default()), racer);
    let report = report.unwrap();
    assert_eq!(report.physical, physical);
    assert_eq!(
        fixture.engine.served(Item::INDEX).await.as_deref(),
        Some(physical.as_str())
    );
    assert!(fixture.engine.drops().is_empty());

    tokio::time::sleep(Duration::from_millis(60)).await;
    other.drain_for(Duration::from_secs(10)).await.unwrap();
    let status = fixture.search.sync_status(Item::INDEX).await.unwrap();
    assert_eq!((status.pending, status.dead_letters), (0, 0));
    assert_eq!(status.import.unwrap().state, ImportState::Done);
    let changed = SearchRequest::new(Scope::global()).text("changed");
    assert_eq!(
        fixture.search.keys::<Item>(changed).await.unwrap().keys,
        ["1"]
    );
}

/// 同一索引并发两次 reindex：后发起者复用进行中的目标先完成切换，先发起者随后同样返回成功，只建一个物理索引。
pub async fn concurrent_reindexes_share_one_physical_index(fixture: &Fixture) {
    seeded(fixture).await;
    fixture.engine.fail_batches(BatchFault::Pause, 1);
    let first = fixture.relay();
    let second = fixture.relay();
    let later = async {
        fixture.engine.paused().await;
        let report = second.reindex::<Item>(ReindexOptions::default()).await;
        fixture.engine.resume();
        report
    };
    let (earlier, later) = tokio::join!(first.reindex::<Item>(ReindexOptions::default()), later);
    let (earlier, later) = (earlier.unwrap(), later.unwrap());
    assert_eq!(earlier.physical, later.physical);
    assert_eq!(earlier.previous.as_deref(), Some(Item::INDEX));
    assert_eq!(rebuilt(fixture), std::slice::from_ref(&later.physical));
    assert_eq!(
        fixture.engine.served(Item::INDEX).await.as_deref(),
        Some(later.physical.as_str())
    );
    assert_eq!(
        physical_keys(fixture, &later.physical).await,
        ["1", "2", "3"]
    );
}

/// 写 done 之后 flush 失败只记 warn：重建照常返回成功并删除旧物理索引。
pub async fn a_failed_flush_after_the_switch_still_drops_the_previous_index(fixture: &Fixture) {
    seeded(fixture).await;
    let relay = fixture.relay();
    let first = relay
        .reindex::<Item>(ReindexOptions::default())
        .await
        .unwrap();
    fixture.engine.fail_next_flush();
    let second = relay
        .reindex::<Item>(ReindexOptions::default())
        .await
        .unwrap();
    assert_eq!(second.previous.as_deref(), Some(first.physical.as_str()));
    assert_eq!(
        fixture.engine.drops(),
        std::slice::from_ref(&first.physical)
    );
    assert_eq!(
        fixture.engine.served(Item::INDEX).await.as_deref(),
        Some(second.physical.as_str())
    );
}

/// 写 done 之后调用方丢弃 reindex（HTTP 取消、Task drain 到期）：收尾在独立 task 里继续，旧物理索引照常删除。
pub async fn a_reindex_cancelled_after_the_switch_still_drops_the_previous_index(
    fixture: &Fixture,
) {
    seeded(fixture).await;
    let relay = Arc::new(fixture.relay());
    let first = relay
        .reindex::<Item>(ReindexOptions::default())
        .await
        .unwrap();
    fixture.engine.pause_next_flush();
    let task = tokio::spawn({
        let relay = relay.clone();
        async move { relay.reindex::<Item>(ReindexOptions::default()).await }
    });
    fixture.engine.paused().await;
    task.abort();
    assert!(task.await.unwrap_err().is_cancelled());
    fixture.engine.resume();
    let deadline = Instant::now() + crate::support::EVENT_LIMIT;
    while fixture.engine.drops().is_empty() {
        assert!(
            Instant::now() < deadline,
            "the previous index was left behind"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(
        fixture.engine.drops(),
        std::slice::from_ref(&first.physical)
    );
}

/// 切换别名期间调用方丢弃 reindex：切换、写 done 与删除旧物理索引在同一个独立 task 里做完。
pub async fn a_reindex_cancelled_during_the_swap_still_finishes_the_switch(fixture: &Fixture) {
    seeded(fixture).await;
    let relay = Arc::new(fixture.relay());
    let first = relay
        .reindex::<Item>(ReindexOptions::default())
        .await
        .unwrap();
    fixture.engine.pause_next_swap();
    let task = tokio::spawn({
        let relay = relay.clone();
        async move { relay.reindex::<Item>(ReindexOptions::default()).await }
    });
    fixture.engine.paused().await;
    task.abort();
    assert!(task.await.unwrap_err().is_cancelled());
    fixture.engine.resume();
    let deadline = Instant::now() + crate::support::EVENT_LIMIT;
    while fixture.engine.drops().is_empty() {
        assert!(
            Instant::now() < deadline,
            "the previous index was left behind"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(
        fixture.engine.drops(),
        std::slice::from_ref(&first.physical)
    );
    let status = fixture.search.sync_status(Item::INDEX).await.unwrap();
    assert_eq!(status.import.unwrap().state, ImportState::Done);
}

/// 写 done 的语句被另一连接的写锁挡住时调用方丢弃 reindex：语句随后提交，旧物理索引仍由独立 task 删除。
/// 另一连接持写锁、relay 连接等待锁，只在 SQLite 上成立。
#[tokio::test]
async fn a_reindex_dropped_while_writing_done_still_drops_the_previous_index() {
    let fixture = crate::sync::support::sqlite().await;
    seeded(&fixture).await;
    let relay = Arc::new(fixture.relay());
    let first = relay
        .reindex::<Item>(ReindexOptions::default())
        .await
        .unwrap();
    fixture.engine.pause_next_swap();
    let task = tokio::spawn({
        let relay = relay.clone();
        async move { relay.reindex::<Item>(ReindexOptions::default()).await }
    });
    fixture.engine.paused().await;
    let holder = fixture.db.begin().await.unwrap();
    let write = format!("INSERT INTO {TABLE} (id, title, hidden) VALUES (99, 'lock', 0)");
    holder.execute_unprepared(&write).await.unwrap();
    fixture.engine.resume();
    crate::support::until_async("the alias to switch to the new index", async || {
        fixture.engine.served(Item::INDEX).await.as_deref() != Some(first.physical.as_str())
    })
    .await;
    task.abort();
    assert!(task.await.unwrap_err().is_cancelled());
    assert!(fixture.engine.drops().is_empty());

    holder.rollback().await.unwrap();
    let deadline = Instant::now() + crate::support::EVENT_LIMIT;
    while fixture.engine.drops().is_empty() {
        assert!(
            Instant::now() < deadline,
            "the previous index was left behind"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(
        fixture.engine.drops(),
        std::slice::from_ref(&first.physical)
    );
    let status = fixture.search.sync_status(Item::INDEX).await.unwrap();
    assert_eq!(status.import.unwrap().state, ImportState::Done);
}

/// 建物理索引时进度表被移走：进度行先于物理索引登记，恢复后重调续传同一个目标，不留孤儿索引。
pub async fn a_rebuild_interrupted_at_ensure_resumes_its_target(fixture: &Fixture) {
    seeded(fixture).await;
    let moved = format!("{PROGRESS_TABLE}_moved");
    fixture.engine.pause_next_ensure();
    let relay = fixture.relay();
    let interrupt = async {
        fixture.engine.paused().await;
        let rename = format!("ALTER TABLE {PROGRESS_TABLE} RENAME TO {moved}");
        fixture.db.execute_unprepared(&rename).await.unwrap();
        fixture.engine.resume();
    };
    let (failed, ()) = tokio::join!(relay.reindex::<Item>(ReindexOptions::default()), interrupt);
    assert!(failed.is_err(), "{failed:?}");
    let restore = format!("ALTER TABLE {moved} RENAME TO {PROGRESS_TABLE}");
    fixture.db.execute_unprepared(&restore).await.unwrap();

    let report = relay
        .reindex::<Item>(ReindexOptions::default())
        .await
        .unwrap();
    assert_eq!(rebuilt(fixture), std::slice::from_ref(&report.physical));
    assert_eq!(
        physical_keys(fixture, &report.physical).await,
        ["1", "2", "3"]
    );
}

/// 一轮 relay 处理一条新变更后，进行中的重建仍未被放弃。
async fn changed_without_abandoning(fixture: &Fixture, relay: &SyncRelay<FaultEngine>) {
    fixture.insert(4, "added").await;
    assert_eq!(relay.run_once().await.unwrap().applied, 1);
    let status = fixture.search.sync_status(Item::INDEX).await.unwrap();
    assert_eq!(status.import.unwrap().state, ImportState::Running);
}

/// 进度已登记而建索引失败：期间的变更不让 relay 放弃重建，续传时重新 ensure 同一个目标后完成重建。
pub async fn a_rebuild_whose_index_was_never_created_ensures_it_on_resume(fixture: &Fixture) {
    seeded(fixture).await;
    fixture.engine.fail_next_ensure();
    let relay = fixture.relay();
    let failed = relay.reindex::<Item>(ReindexOptions::default()).await;
    assert!(
        matches!(failed, Err(SearchError::Unavailable)),
        "{failed:?}"
    );
    let status = fixture.search.sync_status(Item::INDEX).await.unwrap();
    let progress = status.import.unwrap();
    assert_eq!(
        (progress.state, progress.last_key),
        (ImportState::Running, None)
    );
    changed_without_abandoning(fixture, &fixture.relay()).await;

    let report = relay
        .reindex::<Item>(ReindexOptions::default())
        .await
        .unwrap();
    assert_eq!(report.physical, progress.target);
    assert_eq!(
        physical_keys(fixture, &report.physical).await,
        ["1", "2", "3", "4"]
    );
}

/// 建重建目标期间到达的变更只写主索引、不放弃重建；建好后导入扫描到它，切换后的索引包含这条变更。
pub async fn a_rebuild_ignores_changes_until_its_index_is_created(fixture: &Fixture) {
    seeded(fixture).await;
    fixture.engine.pause_next_ensure();
    let relay = fixture.relay();
    let other = fixture.relay();
    let writer = async {
        fixture.engine.paused().await;
        changed_without_abandoning(fixture, &other).await;
        fixture.engine.resume();
    };
    let (report, ()) = tokio::join!(relay.reindex::<Item>(ReindexOptions::default()), writer);
    let report = report.unwrap();
    assert_eq!(rebuilt(fixture), std::slice::from_ref(&report.physical));
    assert_eq!(
        fixture.engine.served(Item::INDEX).await.as_deref(),
        Some(report.physical.as_str())
    );
    assert_eq!(
        physical_keys(fixture, &report.physical).await,
        ["1", "2", "3", "4"]
    );
    assert!(fixture.engine.drops().is_empty());
}
