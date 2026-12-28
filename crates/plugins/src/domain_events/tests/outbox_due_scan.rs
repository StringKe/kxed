use super::sqlite_db;
use crate::domain_events::store::{
    DomainEventStore, SqlDomainEventStore, insert_outbox_batch_in_tx,
};
use crate::domain_events::types::NewOutboxRecord;
use sea_orm::{ConnectionTrait, Database, DatabaseConnection, Statement};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

const NOW_MS: i64 = 1_700_000_000_000;
const SECOND_MS: i64 = 1_000;
const HOUR_MS: i64 = 3_600 * SECOND_MS;
const LEASE_MS: i64 = 30 * SECOND_MS;
/// 文档承诺的上限：落在时间下界之前的待办最晚这么久后被取到。
const WORST_DELAY_MS: i64 = 120 * SECOND_MS;

fn record(event_id: &str, created_at_ms: i64) -> NewOutboxRecord {
    NewOutboxRecord {
        event_id: event_id.to_owned(),
        source_service: "orders".to_owned(),
        event_name: "orders.created".to_owned(),
        schema_version: 1,
        idempotency_key: format!("idem-{event_id}"),
        partition_key: "p1".to_owned(),
        entity_key: None,
        payload_json: "{}".to_owned(),
        occurred_at_ms: created_at_ms,
        source_updated_at_ms: created_at_ms,
        max_attempts: 1,
        created_at_ms,
        request_id: None,
        traceparent: None,
    }
}

async fn claim(store: &SqlDomainEventStore, now_ms: i64, limit: u32) -> Vec<String> {
    store
        .claim_outbox(&format!("relay-{now_ms}"), now_ms, now_ms + LEASE_MS, limit)
        .await
        .unwrap()
        .into_iter()
        .map(|row| row.event_id)
        .collect()
}

async fn settled_store(db: &DatabaseConnection) -> SqlDomainEventStore {
    let store = SqlDomainEventStore::new(db.clone());
    assert!(claim(&store, NOW_MS, 10).await.is_empty());
    store
}

async fn status_of(db: &DatabaseConnection, event_id: &str) -> String {
    db.query_one_raw(Statement::from_string(
        db.get_database_backend(),
        format!("SELECT status FROM kxed_domain_outbox WHERE event_id = '{event_id}'"),
    ))
    .await
    .unwrap()
    .unwrap()
    .try_get_by_index(0)
    .unwrap()
}

#[tokio::test]
async fn first_poll_after_a_long_outage_takes_the_whole_backlog() {
    let db = sqlite_db().await;
    let backlog = [
        record("days-ago", NOW_MS - 72 * HOUR_MS),
        record("hours-ago", NOW_MS - HOUR_MS),
        record("now", NOW_MS),
    ];
    insert_outbox_batch_in_tx(&db, &backlog).await.unwrap();

    let store = SqlDomainEventStore::new(db);
    assert_eq!(
        claim(&store, NOW_MS, 10).await,
        ["days-ago", "hours-ago", "now"]
    );
}

#[tokio::test]
async fn an_old_event_that_appears_behind_the_bound_is_sent_within_the_promised_delay() {
    let db = sqlite_db().await;
    let store = settled_store(&db).await;
    insert_outbox_batch_in_tx(&db, &[record("late", NOW_MS - HOUR_MS)])
        .await
        .unwrap();

    assert!(claim(&store, NOW_MS + SECOND_MS, 10).await.is_empty());
    assert_eq!(claim(&store, NOW_MS + WORST_DELAY_MS, 10).await, ["late"]);
}

#[tokio::test]
async fn a_backlog_keeps_its_order_when_newer_events_arrive() {
    let db = sqlite_db().await;
    let store = settled_store(&db).await;
    let old = NOW_MS - 100 * SECOND_MS;
    insert_outbox_batch_in_tx(&db, &["e1", "e2", "e3"].map(|id| record(id, old)))
        .await
        .unwrap();

    let first_poll = NOW_MS + 60 * SECOND_MS;
    let first_batch = store
        .claim_outbox("relay-first", first_poll, first_poll + LEASE_MS, 2)
        .await
        .unwrap();
    let first_ids: Vec<&str> = first_batch.iter().map(|r| r.event_id.as_str()).collect();
    assert_eq!(first_ids, ["e1", "e2"]);
    for row in &first_batch {
        assert!(
            store
                .mark_sent("relay-first", row.id, first_poll)
                .await
                .unwrap()
        );
    }
    insert_outbox_batch_in_tx(&db, &[record("e4", first_poll)])
        .await
        .unwrap();
    assert_eq!(
        claim(&store, first_poll + SECOND_MS, 2).await,
        ["e3", "e4"],
        "积压没扫空时下界不能越过旧事件"
    );
}

#[tokio::test]
async fn a_crashed_owner_has_its_events_taken_over_or_dead_lettered() {
    let db = sqlite_db().await;
    let mut retryable = record("retryable", NOW_MS);
    retryable.max_attempts = 3;
    insert_outbox_batch_in_tx(&db, &[retryable, record("exhausted", NOW_MS)])
        .await
        .unwrap();
    let crashed = SqlDomainEventStore::new(db.clone());
    assert_eq!(claim(&crashed, NOW_MS, 10).await.len(), 2);

    let survivor = settled_store(&db).await;
    assert!(claim(&survivor, NOW_MS + LEASE_MS - 1, 10).await.is_empty());
    assert_eq!(claim(&survivor, NOW_MS + LEASE_MS, 10).await, ["retryable"]);
    // 带下界扫描轮不执行死信清扫；exhausted 在全量扫描周期内变为 dead_letter
    assert_eq!(status_of(&db, "exhausted").await, "pending");
    assert_eq!(
        claim(&survivor, NOW_MS + WORST_DELAY_MS, 10).await,
        ["retryable"]
    );
    assert_eq!(status_of(&db, "exhausted").await, "dead_letter");
}

#[tokio::test]
async fn empty_outbox_runs_dead_letter_sweep_at_most_once_across_30_rounds() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    let mut db = sqlite_db().await;
    let sweep_count = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&sweep_count);
    db.set_metric_callback(move |info| {
        if info.statement.sql.contains("attempts >= max_attempts")
            && info.statement.sql.starts_with("UPDATE ")
        {
            counter.fetch_add(1, Ordering::SeqCst);
        }
    });

    let store = SqlDomainEventStore::new(db);
    // 首轮启动即执行一次清扫
    assert!(claim(&store, NOW_MS, 64).await.is_empty());
    assert_eq!(sweep_count.load(Ordering::SeqCst), 1);

    // 后续 29 轮（在全量扫描周期内）不再执行死信清扫
    for step in 1..30_i64 {
        assert!(
            claim(&store, NOW_MS + step * SECOND_MS, 64)
                .await
                .is_empty()
        );
    }
    assert_eq!(
        sweep_count.load(Ordering::SeqCst),
        1,
        "空 outbox 连续 30 轮认领，死信清扫至多执行 1 次"
    );
}

#[tokio::test]
async fn exhausted_lease_becomes_dead_letter_within_full_scan_and_unblocks_same_key_follower() {
    let db = sqlite_db().await;
    let exhausted = record("exhausted-head", NOW_MS);
    insert_outbox_batch_in_tx(&db, &[exhausted]).await.unwrap();

    // 崩溃实例认领 exhausted-head 后失联（attempts=1 等于 max_attempts=1）
    let crashed = SqlDomainEventStore::new(db.clone());
    assert_eq!(claim(&crashed, NOW_MS, 10).await, ["exhausted-head"]);

    let survivor = settled_store(&db).await;
    // 同顺序键 p1 的后续事件入队
    let mut follower = record("follower-after-exhausted", NOW_MS + SECOND_MS);
    follower.max_attempts = 3;
    insert_outbox_batch_in_tx(&db, &[follower]).await.unwrap();

    // 租约过期但仍在带下界窗口内：exhausted-head 尚未清扫，仍挡住同键 follower
    assert!(claim(&survivor, NOW_MS + LEASE_MS, 10).await.is_empty());
    assert_eq!(status_of(&db, "exhausted-head").await, "pending");

    // 到达全量扫描周期：exhausted-head 变为 dead_letter，同键 follower 随即解除阻塞并可投递
    assert_eq!(
        claim(&survivor, NOW_MS + WORST_DELAY_MS, 10).await,
        ["follower-after-exhausted"]
    );
    assert_eq!(status_of(&db, "exhausted-head").await, "dead_letter");
}

#[tokio::test]
async fn an_old_exhausted_lease_behind_the_bound_is_dead_lettered_within_the_promised_delay() {
    let db = sqlite_db().await;
    insert_outbox_batch_in_tx(&db, &[record("exhausted", NOW_MS - HOUR_MS)])
        .await
        .unwrap();
    let crashed = SqlDomainEventStore::new(db.clone());
    assert_eq!(claim(&crashed, NOW_MS, 10).await, ["exhausted"]);

    let survivor = settled_store(&db).await;
    assert!(claim(&survivor, NOW_MS + LEASE_MS, 10).await.is_empty());
    assert_eq!(status_of(&db, "exhausted").await, "pending");
    assert!(
        claim(&survivor, NOW_MS + WORST_DELAY_MS, 10)
            .await
            .is_empty()
    );
    assert_eq!(status_of(&db, "exhausted").await, "dead_letter");
}

/// 认领查询在 TiDB 上实际扫过的键数，含已删除、还没被存储引擎压实的索引键。
async fn scanned_keys(db: &DatabaseConnection, from_ms: Option<i64>, now_ms: i64) -> u64 {
    let lower = from_ms.map_or_else(String::new, |from| {
        format!("AND next_attempt_at_ms >= {from} ")
    });
    let rows = db
        .query_all_raw(Statement::from_string(
            db.get_database_backend(),
            format!(
                "EXPLAIN ANALYZE SELECT id FROM kxed_domain_outbox WHERE status = 'pending' \
                 {lower}AND next_attempt_at_ms <= {now_ms} AND lease_until_ms <= {now_ms} \
                 AND attempts < max_attempts ORDER BY id LIMIT 100"
            ),
        ))
        .await
        .unwrap();
    rows.iter()
        .filter_map(|row| row.try_get::<String>("", "execution info").ok())
        .filter_map(|info| {
            let (_, tail) = info.split_once("total_keys: ")?;
            tail.split(|c: char| !c.is_ascii_digit())
                .next()?
                .parse::<u64>()
                .ok()
        })
        .sum()
}

#[tokio::test]
#[ignore = "requires local TiDB on KXED_TEST_TIDB_BASE_URL or 127.0.0.1:4000"]
async fn tidb_bounded_scan_skips_the_keys_of_delivered_events() {
    let base = std::env::var("KXED_TEST_TIDB_BASE_URL")
        .unwrap_or_else(|_| "mysql://root@127.0.0.1:4000".to_owned());
    let admin = Database::connect(&base).await.unwrap();
    let suffix = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_micros();
    let db_name = format!("kxed_outbox_scan_{}_{suffix}", std::process::id());
    admin
        .execute_unprepared(&format!("CREATE DATABASE `{db_name}`"))
        .await
        .unwrap();
    let test_result = tokio::spawn({
        let url = format!("{}/{db_name}", base.trim_end_matches('/'));
        async move {
            let db = Database::connect(&url).await.unwrap();
            SqlDomainEventStore::migrate(&db).await.unwrap();
            let delivered: Vec<_> = (0..20_000)
                .map(|index| record(&format!("sent-{index}"), NOW_MS - HOUR_MS + index))
                .collect();
            insert_outbox_batch_in_tx(&db, &delivered).await.unwrap();
            db.execute_unprepared("UPDATE kxed_domain_outbox SET status = 'sent'")
                .await
                .unwrap();
            insert_outbox_batch_in_tx(&db, &[record("due", NOW_MS)])
                .await
                .unwrap();

            let full = scanned_keys(&db, None, NOW_MS).await;
            let bounded = scanned_keys(&db, Some(NOW_MS - WORST_DELAY_MS), NOW_MS).await;
            let store = SqlDomainEventStore::new(db);
            let started = Instant::now();
            assert_eq!(claim(&store, NOW_MS, 100).await, ["due"]);
            tracing::info!(
                full,
                bounded,
                claim_ms = started.elapsed().as_millis(),
                "扫描键数"
            );
            assert!(full >= 20_000, "全量扫应跳过全部已投递的键，实际 {full}");
            assert!(bounded < 100, "带下界只该扫到近期的键，实际 {bounded}");
        }
    })
    .await;
    admin
        .execute_unprepared(&format!("DROP DATABASE `{db_name}`"))
        .await
        .unwrap();
    test_result.unwrap();
}
