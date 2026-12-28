use super::sqlite_db;
use crate::domain_events::cleanup::DomainEventsCleanup;
use crate::domain_events::config::DomainEventsCleanupConfig;
use crate::domain_events::store::{
    DomainEventStore, InboxCommit, SqlDomainEventStore, insert_outbox_batch_in_tx,
};
use crate::domain_events::types::{InboxOutcome, NewOutboxRecord, VersionedKey};
use kxed_core::plugin::PluginStopSignal;
use parking_lot::Mutex;
use sea_orm::{ConnectionTrait, DatabaseConnection, Statement};
use std::sync::Arc;
use std::time::Duration;

const NOW_MS: i64 = 1_700_000_000_000;
const DAY_MS: i64 = 86_400_000;

fn make_outbox(event_id: &str, created_at_ms: i64) -> NewOutboxRecord {
    NewOutboxRecord {
        event_id: event_id.to_owned(),
        source_service: "orders".to_owned(),
        event_name: "orders.created".to_owned(),
        schema_version: 1,
        idempotency_key: event_id.to_owned(),
        partition_key: event_id.to_owned(),
        entity_key: None,
        payload_json: "{}".to_owned(),
        occurred_at_ms: created_at_ms,
        source_updated_at_ms: created_at_ms,
        max_attempts: 3,
        created_at_ms,
        request_id: None,
        traceparent: None,
    }
}

async fn explain_plan(db: &DatabaseConnection, sql: &str) -> String {
    let rows = db
        .query_all_raw(Statement::from_string(
            db.get_database_backend(),
            format!("EXPLAIN QUERY PLAN {sql}"),
        ))
        .await
        .unwrap();
    rows.iter()
        .filter_map(|row| row.try_get::<String>("", "detail").ok())
        .collect::<Vec<_>>()
        .join(" | ")
}

#[tokio::test]
async fn cleanup_avoids_full_table_scan_when_zero_rows_are_expired() {
    let mut db = sqlite_db().await;
    let fresh_ts = NOW_MS - DAY_MS;
    let rows: Vec<NewOutboxRecord> = (0..120)
        .map(|i| make_outbox(&format!("fresh-outbox-{i:03}"), fresh_ts))
        .collect();
    insert_outbox_batch_in_tx(&db, &rows).await.unwrap();
    db.execute_unprepared(&format!(
        "UPDATE kxed_domain_outbox SET status = 'sent', sent_at_ms = {fresh_ts}"
    ))
    .await
    .unwrap();

    let seed_store = SqlDomainEventStore::new(db.clone());
    for i in 0..120 {
        let group = if i % 2 == 0 { "cg-a" } else { "cg-b" };
        assert!(
            seed_store
                .commit_inbox(InboxCommit {
                    consumer_group: group.to_owned(),
                    source_service: "orders".to_owned(),
                    event_id: format!("fresh-inbox-{i:03}"),
                    event_name: "orders.created".to_owned(),
                    outcome: InboxOutcome::Processed,
                    versioned_key: Some(VersionedKey {
                        entity_key: format!("ent-{i:03}"),
                        schema_version: 1,
                        source_updated_at_ms: fresh_ts,
                        force_override: false,
                    }),
                    processed_at_ms: fresh_ts,
                })
                .await
                .unwrap()
        );
    }

    // 验证 inbox 查询走 (consumer_group, processed_at_ms) 索引而非整表扫描
    let inbox_plan = explain_plan(
        &db,
        "SELECT id FROM kxed_domain_inbox \
         WHERE consumer_group = 'cg-a' AND processed_at_ms < 1 \
         ORDER BY processed_at_ms LIMIT 10",
    )
    .await;
    assert!(
        inbox_plan.contains("kxed_domain_inbox_processed_idx"),
        "inbox 清理必须命中 (consumer_group, processed_at_ms) 索引，实际计划: {inbox_plan}"
    );
    let inbox_min_plan = explain_plan(
        &db,
        "SELECT MIN(consumer_group) FROM kxed_domain_inbox WHERE consumer_group > 'cg-a'",
    )
    .await;
    assert!(
        inbox_min_plan.contains("kxed_domain_inbox_processed_idx")
            || inbox_min_plan.contains("kxed_domain_inbox_dedup_uq"),
        "消费组跳取必须走索引而非整表扫描，实际计划: {inbox_min_plan}"
    );

    let recorded_sql = Arc::new(Mutex::new(Vec::<String>::new()));
    let capture = Arc::clone(&recorded_sql);
    db.set_metric_callback(move |info| {
        capture.lock().push(info.statement.sql.clone());
    });

    let store: Arc<dyn DomainEventStore> = Arc::new(SqlDomainEventStore::new(db.clone()));
    let cleanup = DomainEventsCleanup::new(
        store,
        DomainEventsCleanupConfig {
            enabled: true,
            batch_size: 10,
            max_batches_per_round: 10,
            batch_interval: Duration::ZERO,
            outbox_retention: Some(Duration::from_secs(7 * 86_400)),
            inbox_retention: Some(Duration::from_secs(7 * 86_400)),
            watermark_retention: Some(Duration::from_secs(7 * 86_400)),
            ..Default::default()
        },
        "inst-plan".to_owned(),
    );
    let (_sig, stop) = PluginStopSignal::new();
    let report = cleanup.run_once_at(NOW_MS, Some(&stop)).await.unwrap();
    assert_eq!(
        (
            report.outbox_deleted,
            report.inbox_deleted,
            report.watermark_deleted
        ),
        (0, 0, 0)
    );

    let sqls = recorded_sql.lock().clone();
    let outbox_selects = sqls
        .iter()
        .filter(|s| s.contains("FROM kxed_domain_outbox") && s.contains("ORDER BY id LIMIT"))
        .count();
    let watermark_selects = sqls
        .iter()
        .filter(|s| {
            s.contains("FROM kxed_domain_watermark")
                && s.contains("ORDER BY consumer_group, entity_key LIMIT")
        })
        .count();
    assert_eq!(
        outbox_selects, 1,
        "无过期行时 outbox 首批遇未过期即停，仅查询 1 次"
    );
    assert_eq!(
        watermark_selects, 1,
        "watermark 按游标每轮仅查常数行批次，不整表扫描"
    );
    assert!(
        !sqls.iter().any(|s| s.contains("DISTINCT")),
        "枚举消费组不得使用 DISTINCT 扫全表"
    );
}

#[tokio::test]
async fn outbox_cleanup_skips_leading_dead_letters_with_cursor_and_stops_at_cutoff() {
    let db = sqlite_db().await;
    let old_ts = NOW_MS - 10 * DAY_MS;
    let fresh_ts = NOW_MS - DAY_MS;

    // 顺序插入：前 25 条死信 -> 中间 10 条过期 sent -> 后 30 条未过期 sent（雪花 id 单调递增）
    let mut batch = Vec::new();
    for i in 0..25 {
        batch.push(make_outbox(&format!("dlq-{i:02}"), old_ts));
    }
    for i in 0..10 {
        batch.push(make_outbox(&format!("expired-sent-{i:02}"), old_ts));
    }
    for i in 0..30 {
        batch.push(make_outbox(&format!("fresh-sent-{i:02}"), fresh_ts));
    }
    insert_outbox_batch_in_tx(&db, &batch).await.unwrap();
    db.execute_unprepared(
        "UPDATE kxed_domain_outbox SET status = 'dead_letter' WHERE event_id LIKE 'dlq-%'",
    )
    .await
    .unwrap();
    db.execute_unprepared(&format!(
        "UPDATE kxed_domain_outbox SET status = 'sent', sent_at_ms = {old_ts} \
         WHERE event_id LIKE 'expired-sent-%'"
    ))
    .await
    .unwrap();
    db.execute_unprepared(&format!(
        "UPDATE kxed_domain_outbox SET status = 'sent', sent_at_ms = {fresh_ts} \
         WHERE event_id LIKE 'fresh-sent-%'"
    ))
    .await
    .unwrap();

    let store: Arc<dyn DomainEventStore> = Arc::new(SqlDomainEventStore::new(db.clone()));
    let cleanup = DomainEventsCleanup::new(
        store,
        DomainEventsCleanupConfig {
            enabled: true,
            batch_size: 10,
            max_batches_per_round: 10,
            batch_interval: Duration::ZERO,
            outbox_retention: Some(Duration::from_secs(7 * 86_400)),
            ..Default::default()
        },
        "inst-skip-dlq".to_owned(),
    );
    let (_sig, stop) = PluginStopSignal::new();
    let report = cleanup.run_once_at(NOW_MS, Some(&stop)).await.unwrap();
    assert_eq!(report.outbox_deleted, 10);

    let remaining_dlq: i64 = db
        .query_one_raw(Statement::from_string(
            db.get_database_backend(),
            "SELECT COUNT(*) FROM kxed_domain_outbox WHERE status = 'dead_letter'".to_owned(),
        ))
        .await
        .unwrap()
        .unwrap()
        .try_get_by_index(0)
        .unwrap();
    let remaining_fresh: i64 = db
        .query_one_raw(Statement::from_string(
            db.get_database_backend(),
            "SELECT COUNT(*) FROM kxed_domain_outbox WHERE status = 'sent'".to_owned(),
        ))
        .await
        .unwrap()
        .unwrap()
        .try_get_by_index(0)
        .unwrap();
    assert_eq!((remaining_dlq, remaining_fresh), (25, 30));
}

#[tokio::test]
async fn watermark_cleanup_advances_cursor_across_rounds() {
    let db = sqlite_db().await;
    let old_ts = NOW_MS - 20 * DAY_MS;
    let fresh_ts = NOW_MS - DAY_MS;
    let store = Arc::new(SqlDomainEventStore::new(db.clone()));

    // 前 20 个实体未过期，后 3 个实体已过期（按主键字典序排在后面）
    for i in 0..20 {
        assert!(
            store
                .commit_inbox(InboxCommit {
                    consumer_group: "cg-wm".to_owned(),
                    source_service: "orders".to_owned(),
                    event_id: format!("wm-f-{i:02}"),
                    event_name: "orders.created".to_owned(),
                    outcome: InboxOutcome::Processed,
                    versioned_key: Some(VersionedKey {
                        entity_key: format!("a-fresh-{i:02}"),
                        schema_version: 1,
                        source_updated_at_ms: fresh_ts,
                        force_override: false,
                    }),
                    processed_at_ms: fresh_ts,
                })
                .await
                .unwrap()
        );
    }
    for i in 0..3 {
        assert!(
            store
                .commit_inbox(InboxCommit {
                    consumer_group: "cg-wm".to_owned(),
                    source_service: "orders".to_owned(),
                    event_id: format!("wm-o-{i:02}"),
                    event_name: "orders.created".to_owned(),
                    outcome: InboxOutcome::Processed,
                    versioned_key: Some(VersionedKey {
                        entity_key: format!("z-old-{i:02}"),
                        schema_version: 1,
                        source_updated_at_ms: old_ts,
                        force_override: false,
                    }),
                    processed_at_ms: old_ts,
                })
                .await
                .unwrap()
        );
    }

    let cleanup = DomainEventsCleanup::new(
        store,
        DomainEventsCleanupConfig {
            enabled: true,
            batch_size: 10,
            max_batches_per_round: 1,
            batch_interval: Duration::ZERO,
            watermark_retention: Some(Duration::from_secs(7 * 86_400)),
            ..Default::default()
        },
        "inst-wm-cursor".to_owned(),
    );
    let (_sig, stop) = PluginStopSignal::new();

    // 第 1、2 轮各扫 10 行未过期并推进跨轮游标；第 3 轮到达尾部删掉 3 条过期水位并归零游标
    let r1 = cleanup.run_once_at(NOW_MS, Some(&stop)).await.unwrap();
    let r2 = cleanup.run_once_at(NOW_MS, Some(&stop)).await.unwrap();
    let r3 = cleanup.run_once_at(NOW_MS, Some(&stop)).await.unwrap();
    assert_eq!(
        (
            r1.watermark_deleted,
            r2.watermark_deleted,
            r3.watermark_deleted
        ),
        (0, 0, 3)
    );
}
