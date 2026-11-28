use crate::sync::support::{item, Fixture, Item};
use kxed_plugins::seaorm::sea_orm::{
    ActiveModelTrait, ActiveValue::Set, ConnectionTrait, Statement, TransactionTrait,
};
use kxed_plugins::search::sync::{MAX_INDEX_BYTES, MAX_KEY_BYTES, OUTBOX_TABLE};
use kxed_plugins::search::{IndexWriter, SearchError, Searchable};
use std::time::Duration;

pub async fn max_seq(fixture: &Fixture) -> u64 {
    let backend = fixture.db.get_database_backend();
    let sql = format!("SELECT MAX(id) FROM {OUTBOX_TABLE}");
    let row = fixture
        .db
        .query_one_raw(Statement::from_string(backend, sql))
        .await
        .unwrap()
        .unwrap();
    let seq: Option<i64> = row.try_get_by_index(0).unwrap();
    u64::try_from(seq.unwrap_or_default()).unwrap()
}

pub async fn rollback_leaves_no_outbox_rows(fixture: &Fixture) {
    let transaction = fixture.db.begin().await.unwrap();
    item::ActiveModel {
        id: Set(1),
        title: Set("draft".to_owned()),
        hidden: Set(false),
    }
    .insert(&transaction)
    .await
    .unwrap();
    fixture
        .search
        .record_change(&transaction, Item::INDEX, "1")
        .await
        .unwrap();
    transaction.rollback().await.unwrap();
    let status = fixture.search.sync_status(Item::INDEX).await.unwrap();
    assert_eq!(status.pending, 0);
    assert_eq!(status.oldest_pending, None);

    fixture.insert(2, "kept").await;
    assert_eq!(
        fixture
            .search
            .sync_status(Item::INDEX)
            .await
            .unwrap()
            .pending,
        1
    );
}

pub async fn changes_to_one_key_merge_into_one_write(fixture: &Fixture) {
    fixture.insert(1, "first").await;
    fixture.update(1, "second", false).await;
    fixture.update(1, "third", false).await;
    let latest = max_seq(fixture).await;
    let report = fixture.relay().run_once().await.unwrap();
    assert_eq!((report.claimed, report.keys, report.applied), (3, 1, 1));
    let writes = fixture.engine.applied("1");
    assert_eq!(writes.len(), 1, "{writes:?}");
    assert_eq!(writes[0].version, latest);
    assert!(!writes[0].delete);
    assert_eq!(fixture.keys().await, ["1"]);
    assert_eq!(
        fixture
            .search
            .sync_status(Item::INDEX)
            .await
            .unwrap()
            .pending,
        0
    );
}

/// `transaction` 交给闭包的是 `Arc<DatabaseTransaction>`，`record` 直接收 `&txn`，与业务行同一事务提交。
pub async fn record_takes_the_arc_transaction_of_a_replayed_transaction(fixture: &Fixture) {
    let search = &fixture.search;
    let id = kxed_plugins::seaorm::transaction(&fixture.db, 1, |txn| async move {
        let model = item::ActiveModel {
            id: Set(5),
            title: Set("replayed".to_owned()),
            hidden: Set(false),
        }
        .insert(&*txn)
        .await?;
        search.record::<Item>(&txn, &model).await.unwrap();
        Ok(model.id)
    })
    .await
    .unwrap();
    assert_eq!(id, 5);
    let report = fixture.relay().run_once().await.unwrap();
    assert_eq!((report.claimed, report.applied), (1, 1));
    assert_eq!(fixture.keys().await, ["5"]);
}

pub async fn removed_and_hidden_rows_sync_as_deletes(fixture: &Fixture) {
    fixture.insert(1, "one").await;
    fixture.insert(2, "two").await;
    fixture.relay().run_once().await.unwrap();
    assert_eq!(fixture.keys().await, ["1", "2"]);

    fixture.remove(1).await;
    fixture.update(2, "two", true).await;
    let report = fixture.relay().run_once().await.unwrap();
    assert_eq!(report.applied, 2);
    assert!(fixture.keys().await.is_empty());
    for key in ["1", "2"] {
        let writes = fixture.engine.applied(key);
        assert!(writes.last().unwrap().delete, "{key}: {writes:?}");
    }
}

pub async fn status_reports_backlog_age(fixture: &Fixture) {
    fixture.insert(1, "one").await;
    fixture.insert(2, "two").await;
    tokio::time::sleep(Duration::from_millis(50)).await;
    let status = fixture.search.sync_status(Item::INDEX).await.unwrap();
    assert_eq!(status.pending, 2);
    assert!(status.oldest_pending.unwrap() >= Duration::from_millis(50));
    assert_eq!(status.dead_letters, 0);
    assert_eq!(status.import, None);

    fixture.relay().run_once().await.unwrap();
    let status = fixture.search.sync_status(Item::INDEX).await.unwrap();
    assert_eq!((status.pending, status.oldest_pending), (0, None));
}

pub async fn invalid_changes_are_rejected(fixture: &Fixture) {
    let oversized = "k".repeat(MAX_KEY_BYTES + 1);
    let oversized_index = "i".repeat(MAX_INDEX_BYTES + 1);
    for (index, key) in [
        (Item::INDEX, ""),
        ("", "1"),
        (Item::INDEX, oversized.as_str()),
        (oversized_index.as_str(), "1"),
    ] {
        let error = fixture
            .search
            .record_change(&fixture.db, index, key)
            .await
            .unwrap_err();
        assert!(matches!(error, SearchError::InvalidRequest(_)), "{error}");
    }
    let status = fixture.search.sync_status(Item::INDEX).await.unwrap();
    assert_eq!(status.pending, 0);
}

pub async fn maximum_sized_changes_are_accepted(fixture: &Fixture) {
    let index = "i".repeat(MAX_INDEX_BYTES);
    let key = "k".repeat(MAX_KEY_BYTES);
    fixture
        .search
        .record_change(&fixture.db, &index, &key)
        .await
        .unwrap();
    let status = fixture.search.sync_status(&index).await.unwrap();
    assert_eq!(status.pending, 1);
}

pub async fn older_versions_do_not_overwrite_newer_documents(fixture: &Fixture) {
    fixture.insert(1, "stale").await;
    let newer = max_seq(fixture).await + 1_000;
    let document = serde_json::json!({"id": 1, "title": "newer"});
    fixture.search.prepare::<Item>().await.unwrap();
    fixture
        .engine
        .upsert(Item::INDEX, "1", newer, document)
        .await
        .unwrap();
    let report = fixture.relay().run_once().await.unwrap();
    assert_eq!((report.applied, report.ignored), (0, 1));
    assert_eq!(
        fixture
            .search
            .sync_status(Item::INDEX)
            .await
            .unwrap()
            .pending,
        0
    );
    let latest = fixture.engine.writes().last().cloned().unwrap();
    assert_eq!(latest.version, newer - 1_000);
    assert_eq!(fixture.engine.applied("1").last().unwrap().version, newer);
}
