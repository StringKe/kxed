use crate::sync::changes::max_seq;
use crate::sync::engine::{BatchFault, KeyFault};
use crate::sync::fixture::{item, settings, Fixture, Item};
use kxed_plugin_seaorm::sea_orm::{
    ActiveModelTrait, ActiveValue::Set, ConnectionTrait, EntityTrait,
};
use kxed_plugin_search::sync::{ImportOptions, ImportState, ReindexOptions, PROGRESS_TABLE};
use kxed_plugin_search::{Scope, SearchError, SearchRequest, Searchable};
use std::time::Duration;

/// 直接写业务表、不登记变更，模拟接入同步之前就存在的数据。
pub async fn seed(fixture: &Fixture, ids: std::ops::RangeInclusive<i64>) {
    for id in ids {
        item::ActiveModel {
            id: Set(id),
            title: Set(format!("item {id}")),
            hidden: Set(false),
        }
        .insert(&*fixture.db)
        .await
        .unwrap();
    }
}

async fn db_keys(fixture: &Fixture) -> Vec<String> {
    let mut keys: Vec<String> = Item::find()
        .all(&*fixture.db)
        .await
        .unwrap()
        .iter()
        .filter(|model| !model.hidden)
        .map(Item::key)
        .collect();
    keys.sort();
    keys
}

pub async fn import_resumes_from_its_checkpoint(fixture: &Fixture) {
    seed(fixture, 1..=5).await;
    let first = ImportOptions {
        max_pages: Some(1),
        ..ImportOptions::default()
    };
    let partial = fixture.search.import::<Item>(first).await.unwrap();
    assert!(!partial.completed);
    assert_eq!(partial.rows, 2);
    let progress = fixture
        .search
        .sync_status(Item::INDEX)
        .await
        .unwrap()
        .import
        .unwrap();
    assert_eq!(progress.state, ImportState::Running);
    assert_eq!(progress.last_key.as_deref(), Some("2"));

    let rest = fixture
        .search
        .import::<Item>(ImportOptions::default())
        .await
        .unwrap();
    assert!(rest.completed);
    assert_eq!(rest.rows, 5);
    assert_eq!(rest.started_seq, partial.started_seq);
    assert_eq!(fixture.keys().await, db_keys(fixture).await);
    for key in ["1", "2", "3", "4", "5"] {
        let writes = fixture.engine.applied(key);
        assert_eq!(writes.len(), 1, "{key} must be imported once: {writes:?}");
        assert_eq!(writes[0].version, partial.started_seq);
    }
    let progress = fixture
        .search
        .sync_status(Item::INDEX)
        .await
        .unwrap()
        .import
        .unwrap();
    assert_eq!((progress.state, progress.rows), (ImportState::Done, 5));
}

/// 单个文档超过引擎单批字节上限：导入把它记入 dead letter，其余行照常写入。
pub async fn an_oversized_document_is_dead_lettered_by_import(fixture: &Fixture) {
    seed(fixture, 1..=3).await;
    item::ActiveModel {
        id: Set(2),
        title: Set("x".repeat(120)),
        hidden: Set(false),
    }
    .update(&*fixture.db)
    .await
    .unwrap();
    fixture.engine.limit_batch_bytes(100);
    let report = fixture
        .search
        .import::<Item>(ImportOptions::default())
        .await
        .unwrap();
    assert!(report.completed);
    assert_eq!(report.failed, 1);
    assert_eq!(fixture.keys().await, ["1", "3"]);
    let letters = fixture.search.dead_letters(Item::INDEX, 10).await.unwrap();
    assert_eq!(letters.len(), 1);
    assert_eq!(letters[0].key, "2");
    assert!(
        letters[0].reason.contains("exceeds the engine batch limit"),
        "{}",
        letters[0].reason
    );
}

/// 页内条目持续过载：用尽 `max_attempts` 时导入返回 `Unavailable`、不写 dead letter，恢复后从断点续传。
pub async fn an_overloaded_import_item_fails_the_page_without_dead_letters(fixture: &Fixture) {
    seed(fixture, 1..=2).await;
    let attempts = settings().max_attempts;
    fixture
        .engine
        .fail_key("1", KeyFault::Unavailable, attempts);
    let error = fixture
        .search
        .import::<Item>(ImportOptions::default())
        .await
        .unwrap_err();
    assert_eq!(error, SearchError::Unavailable);
    let status = fixture.search.sync_status(Item::INDEX).await.unwrap();
    assert_eq!(status.dead_letters, 0);
    let report = fixture
        .search
        .import::<Item>(ImportOptions::default())
        .await
        .unwrap();
    assert!(report.completed);
    assert_eq!(fixture.keys().await, ["1", "2"]);
}

/// 导入前已登记、导入后才处理的变更换发新序号，最终写入的是业务库的最新状态而不是被导入版本压住。
pub async fn changes_older_than_an_import_are_reissued(fixture: &Fixture) {
    fixture.insert(1, "before import").await;
    fixture.update(1, "latest", false).await;
    let report = fixture
        .search
        .import::<Item>(ImportOptions::default())
        .await
        .unwrap();
    assert!(report.started_seq > max_seq(fixture).await);

    let relay = fixture.relay();
    let first = relay.run_once().await.unwrap();
    assert_eq!((first.claimed, first.reissued), (2, 1));
    let second = relay.run_once().await.unwrap();
    assert_eq!(second.applied, 1);
    let last = fixture.engine.applied("1").pop().unwrap();
    assert!(last.version > report.started_seq);
    let request = SearchRequest::new(Scope::global()).text("latest");
    assert_eq!(
        fixture.search.keys::<Item>(request).await.unwrap().keys,
        ["1"]
    );
}

pub async fn reindex_switches_the_alias_without_losing_writes(fixture: &Fixture) {
    for id in 1..=4 {
        fixture.insert(id, "original").await;
    }
    fixture
        .relay()
        .drain(Duration::from_secs(10))
        .await
        .unwrap();
    fixture.update(2, "renamed", false).await;

    let relay = fixture.relay();
    let writer = async {
        for id in 10..=15 {
            fixture.insert(id, "concurrent").await;
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        fixture.update(3, "hidden", true).await;
    };
    let options = ReindexOptions {
        page_size: Some(1),
        ..ReindexOptions::default()
    };
    let (report, ()) = tokio::join!(relay.reindex::<Item>(options), writer);
    let report = report.unwrap();
    assert!(report.physical.starts_with("sync_items__"), "{report:?}");
    assert_eq!(report.previous.as_deref(), Some(Item::INDEX));
    assert!(report.caught_up);

    relay.drain(Duration::from_secs(10)).await.unwrap();
    assert_eq!(fixture.keys().await, db_keys(fixture).await);
    let renamed = SearchRequest::new(Scope::global()).text("renamed");
    assert_eq!(
        fixture.search.keys::<Item>(renamed).await.unwrap().keys,
        ["2"]
    );
    let progress = fixture
        .search
        .sync_status(Item::INDEX)
        .await
        .unwrap()
        .import
        .unwrap();
    assert_eq!(progress.target, report.physical);
    assert_eq!(progress.state, ImportState::Done);
    let imported = fixture.engine.writes();
    assert!(imported.iter().any(|write| write.index == report.physical));
    let physical = Item::schema().with_index(report.physical.clone());
    assert_eq!(fixture.engine.keys(&physical).await, db_keys(fixture).await);
}

/// 导入整批不可达用尽重试（如磁盘写满）：重建报错、进度保持 running、别名不切换、旧索引不删，恢复后续传同一个物理索引。
pub async fn an_unreachable_rebuild_import_does_not_switch(fixture: &Fixture) {
    for id in 1..=3 {
        fixture.insert(id, "original").await;
    }
    let relay = fixture.relay();
    relay.drain(Duration::from_secs(10)).await.unwrap();
    let attempts = fixture.search.sync_settings().max_attempts as usize;
    fixture
        .engine
        .fail_batches(BatchFault::Unavailable, attempts);
    let failed = relay.reindex::<Item>(ReindexOptions::default()).await;
    assert!(
        matches!(failed, Err(SearchError::Unavailable)),
        "{failed:?}"
    );
    let progress = fixture
        .search
        .sync_status(Item::INDEX)
        .await
        .unwrap()
        .import
        .unwrap();
    assert_eq!(progress.state, ImportState::Running);
    assert_ne!(progress.target, Item::INDEX);
    assert_eq!(
        fixture.engine.served(Item::INDEX).await.as_deref(),
        Some(Item::INDEX)
    );
    assert!(fixture.engine.drops().is_empty());
    assert_eq!(fixture.keys().await, db_keys(fixture).await);

    let retry = relay
        .reindex::<Item>(ReindexOptions::default())
        .await
        .unwrap();
    assert_eq!(retry.physical, progress.target);
    assert_eq!(retry.failed, 0);
    assert_eq!(fixture.keys().await, db_keys(fixture).await);
}

/// 别名切换生效但回包丢失：重试沿用首次切换前记录的旧索引，正在服务的新索引不被删除，旧索引只删一次。
pub async fn reindex_retry_after_a_lost_swap_reply_keeps_the_live_index(fixture: &Fixture) {
    lost_swap_reply(fixture, false).await;
}

/// 引擎在重试时把别名当前指向的新索引当作旧索引返回，重建仍以记录为准。
pub async fn reindex_retry_ignores_an_echoed_alias_target(fixture: &Fixture) {
    lost_swap_reply(fixture, true).await;
}

async fn lost_swap_reply(fixture: &Fixture, echo: bool) {
    for id in 1..=3 {
        fixture.insert(id, "original").await;
    }
    let relay = fixture.relay();
    relay.drain(Duration::from_secs(10)).await.unwrap();
    let first = relay
        .reindex::<Item>(ReindexOptions::default())
        .await
        .unwrap();
    if echo {
        fixture.engine.echo_alias_target();
    }
    fixture.engine.lose_next_swap_reply();
    let lost = relay.reindex::<Item>(ReindexOptions::default()).await;
    assert!(matches!(lost, Err(SearchError::Unavailable)), "{lost:?}");
    assert!(fixture.engine.drops().is_empty());

    let retry = relay
        .reindex::<Item>(ReindexOptions::default())
        .await
        .unwrap();
    assert_ne!(retry.physical, first.physical);
    assert_eq!(retry.previous.as_deref(), Some(first.physical.as_str()));
    assert_eq!(
        fixture.engine.drops(),
        std::slice::from_ref(&first.physical)
    );
    fixture.insert(4, "after retry").await;
    relay.drain(Duration::from_secs(10)).await.unwrap();
    assert_eq!(fixture.keys().await, db_keys(fixture).await);
    let live = Item::schema().with_index(retry.physical.clone());
    assert_eq!(fixture.engine.keys(&live).await, db_keys(fixture).await);
}

/// 一页的 dead letter 与断点同一事务：推进断点失败时一并回滚，续传重做这一页只记一次。
/// 用 SQLite 触发器让断点更新失败，只在 SQLite 上运行。
#[tokio::test]
async fn import_dead_letters_commit_with_the_checkpoint() {
    let fixture = crate::sync::fixture::sqlite().await;
    seed(&fixture, 1..=2).await;
    fixture.engine.fail_key("1", KeyFault::Failed, 2);
    let block = format!(
        "CREATE TRIGGER kxed_test_block_advance BEFORE UPDATE ON {PROGRESS_TABLE} \
         BEGIN SELECT RAISE(ABORT, 'scripted'); END"
    );
    fixture.db.execute_unprepared(&block).await.unwrap();
    let failed = fixture
        .search
        .import::<Item>(ImportOptions::default())
        .await;
    assert!(failed.is_err(), "{failed:?}");
    let letters = fixture.search.dead_letters(Item::INDEX, 10).await.unwrap();
    assert!(letters.is_empty(), "{letters:?}");

    fixture
        .db
        .execute_unprepared("DROP TRIGGER kxed_test_block_advance")
        .await
        .unwrap();
    let report = fixture
        .search
        .import::<Item>(ImportOptions::default())
        .await
        .unwrap();
    assert!(report.completed);
    let letters = fixture.search.dead_letters(Item::INDEX, 10).await.unwrap();
    let keys: Vec<&str> = letters.iter().map(|letter| letter.key.as_str()).collect();
    assert_eq!(keys, ["1"]);
}
