use super::{OrderCreated, build_service, sqlite_db};
use crate::domain_events::cleanup::DomainEventsCleanup;
use crate::domain_events::config::{DomainEventsCleanupConfig, DomainEventsConfig};
use crate::domain_events::consumer::SubscriptionRegistry;
use crate::domain_events::store::{
    DomainEventStore, InboxCommit, SqlDomainEventStore, insert_outbox_batch_in_tx,
};
use crate::domain_events::transport::NoopTransport;
use crate::domain_events::types::{
    DomainEventEnvelope, InboxOutcome, NewOutboxRecord, VersionedKey,
};
use kxed_core::plugin::PluginStopSignal;
use kxed_core::testing::STORAGE_SETTLE;
use sea_orm::{ConnectionTrait, DatabaseConnection, Statement};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

const NOW_MS: i64 = 1_700_000_000_000;
const DAY_MS: i64 = 86_400_000;

fn outbox_row(event_id: &str, created_at_ms: i64) -> NewOutboxRecord {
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

async fn count_rows(db: &DatabaseConnection, sql: &str) -> i64 {
    db.query_one_raw(Statement::from_string(
        db.get_database_backend(),
        sql.to_owned(),
    ))
    .await
    .unwrap()
    .unwrap()
    .try_get_by_index(0)
    .unwrap()
}

#[tokio::test]
async fn cleanup_preserves_pending_and_dead_letter_outbox_and_keeps_watermark_by_default() {
    let db = sqlite_db().await;
    let old_ts = NOW_MS - 10 * DAY_MS;
    let fresh_ts = NOW_MS - 2 * DAY_MS;

    insert_outbox_batch_in_tx(
        &db,
        &[
            outbox_row("sent-old", old_ts),
            outbox_row("sent-fresh", fresh_ts),
            outbox_row("pending-old", old_ts),
            outbox_row("dlq-old", old_ts),
        ],
    )
    .await
    .unwrap();
    db.execute_unprepared(&format!(
        "UPDATE kxed_domain_outbox SET status = 'sent', sent_at_ms = {old_ts} WHERE event_id = 'sent-old'"
    ))
    .await
    .unwrap();
    db.execute_unprepared(&format!(
        "UPDATE kxed_domain_outbox SET status = 'sent', sent_at_ms = {fresh_ts} WHERE event_id = 'sent-fresh'"
    ))
    .await
    .unwrap();
    db.execute_unprepared(
        "UPDATE kxed_domain_outbox SET status = 'dead_letter' WHERE event_id = 'dlq-old'",
    )
    .await
    .unwrap();

    let store: Arc<dyn DomainEventStore> = Arc::new(SqlDomainEventStore::new(db.clone()));
    assert!(
        store
            .commit_inbox(InboxCommit {
                consumer_group: "cg-a".to_owned(),
                source_service: "orders".to_owned(),
                event_id: "wm-old-evt".to_owned(),
                event_name: "orders.created".to_owned(),
                outcome: InboxOutcome::Processed,
                versioned_key: Some(VersionedKey {
                    entity_key: "entity-old".to_owned(),
                    schema_version: 1,
                    source_updated_at_ms: old_ts,
                    force_override: false,
                }),
                processed_at_ms: old_ts,
            })
            .await
            .unwrap()
    );
    assert!(
        store
            .commit_inbox(InboxCommit {
                consumer_group: "cg-a".to_owned(),
                source_service: "orders".to_owned(),
                event_id: "wm-fresh-evt".to_owned(),
                event_name: "orders.created".to_owned(),
                outcome: InboxOutcome::Processed,
                versioned_key: Some(VersionedKey {
                    entity_key: "entity-fresh".to_owned(),
                    schema_version: 1,
                    source_updated_at_ms: fresh_ts,
                    force_override: false,
                }),
                processed_at_ms: fresh_ts,
            })
            .await
            .unwrap()
    );

    let cleanup = DomainEventsCleanup::new(
        Arc::clone(&store),
        DomainEventsCleanupConfig {
            enabled: true,
            outbox_retention: Some(Duration::from_secs(7 * 86_400)),
            inbox_retention: None,
            watermark_retention: None,
            ..Default::default()
        },
        "inst-1".to_owned(),
    );
    let (_sig, stop) = PluginStopSignal::new();
    let r1 = cleanup.run_once_at(NOW_MS, Some(&stop)).await.unwrap();
    assert!(r1.acquired_lease);
    assert_eq!((r1.outbox_deleted, r1.watermark_deleted), (1, 0));

    assert_eq!(
        count_rows(
            &db,
            "SELECT COUNT(*) FROM kxed_domain_outbox WHERE event_id = 'sent-old'"
        )
        .await,
        0
    );
    assert_eq!(
        count_rows(
            &db,
            "SELECT COUNT(*) FROM kxed_domain_outbox WHERE event_id IN ('sent-fresh', 'pending-old', 'dlq-old')"
        )
        .await,
        3
    );
    assert_eq!(
        count_rows(&db, "SELECT COUNT(*) FROM kxed_domain_watermark").await,
        2
    );

    let cleanup_wm = DomainEventsCleanup::new(
        store,
        DomainEventsCleanupConfig {
            enabled: true,
            watermark_retention: Some(Duration::from_secs(7 * 86_400)),
            ..Default::default()
        },
        "inst-1".to_owned(),
    );
    let r2 = cleanup_wm.run_once_at(NOW_MS, Some(&stop)).await.unwrap();
    assert_eq!(r2.watermark_deleted, 1);
    assert_eq!(
        count_rows(
            &db,
            "SELECT COUNT(*) FROM kxed_domain_watermark WHERE entity_key = 'entity-fresh'"
        )
        .await,
        1
    );
}

#[tokio::test]
async fn cleanup_keeps_unexpired_inbox_records_blocking_duplicate_events() {
    let db = sqlite_db().await;
    let store: Arc<dyn DomainEventStore> = Arc::new(SqlDomainEventStore::new(db.clone()));
    let old_ts = NOW_MS - 20 * DAY_MS;
    let fresh_ts = NOW_MS - 3 * DAY_MS;

    for (id, ts) in [("evt-inbox-old", old_ts), ("evt-inbox-fresh", fresh_ts)] {
        assert!(
            store
                .commit_inbox(InboxCommit {
                    consumer_group: "cg-billing".to_owned(),
                    source_service: "orders".to_owned(),
                    event_id: id.to_owned(),
                    event_name: "orders.created".to_owned(),
                    outcome: InboxOutcome::Processed,
                    versioned_key: None,
                    processed_at_ms: ts,
                })
                .await
                .unwrap()
        );
    }

    let handled = Arc::new(AtomicUsize::new(0));
    let handled_clone = Arc::clone(&handled);
    let mut registry = SubscriptionRegistry::new();
    registry.subscribe::<OrderCreated, _, _>("cg-billing", move |_ctx, _evt| {
        let count = Arc::clone(&handled_clone);
        async move {
            count.fetch_add(1, Ordering::SeqCst);
            Ok(())
        }
    });

    let svc = build_service(
        "billing",
        Arc::clone(&store),
        Arc::new(NoopTransport),
        registry,
        DomainEventsConfig {
            cleanup: DomainEventsCleanupConfig {
                enabled: true,
                inbox_retention: Some(Duration::from_secs(14 * 86_400)),
                ..Default::default()
            },
            ..Default::default()
        },
    );

    let report = svc.run_cleanup_once_at(NOW_MS).await.unwrap();
    assert_eq!(report.inbox_deleted, 1);
    assert!(
        !store
            .has_inbox_event("cg-billing", "orders", "evt-inbox-old")
            .await
            .unwrap()
    );
    assert!(
        store
            .has_inbox_event("cg-billing", "orders", "evt-inbox-fresh")
            .await
            .unwrap()
    );

    let outcomes = svc
        .dispatch_inbound(DomainEventEnvelope {
            event_id: "evt-inbox-fresh".to_owned(),
            source_service: "orders".to_owned(),
            event_name: "orders.created".to_owned(),
            schema_version: 1,
            idempotency_key: "evt-inbox-fresh".to_owned(),
            partition_key: "p1".to_owned(),
            entity_key: None,
            payload_json: r#"{"order_id":"o1","amount_cents":10,"revoked":false}"#.to_owned(),
            occurred_at_ms: fresh_ts,
            source_updated_at_ms: fresh_ts,
            target_consumer_group: Some("cg-billing".to_owned()),
            replay: false,
            force_override: false,
            request_id: None,
            traceparent: None,
        })
        .await
        .unwrap();
    assert_eq!(outcomes, vec![InboxOutcome::DuplicateSkipped]);
    assert_eq!(handled.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn cleanup_resumes_remaining_rows_after_mid_batch_shutdown() {
    let db = sqlite_db().await;
    let old_ts = NOW_MS - 10 * DAY_MS;
    let rows: Vec<NewOutboxRecord> = (0..25)
        .map(|i| outbox_row(&format!("resume-evt-{i}"), old_ts))
        .collect();
    insert_outbox_batch_in_tx(&db, &rows).await.unwrap();
    db.execute_unprepared(&format!(
        "UPDATE kxed_domain_outbox SET status = 'sent', sent_at_ms = {old_ts}"
    ))
    .await
    .unwrap();

    let store: Arc<dyn DomainEventStore> = Arc::new(SqlDomainEventStore::new(db.clone()));
    let cfg = DomainEventsCleanupConfig {
        enabled: true,
        batch_size: 5,
        max_batches_per_round: 10,
        // 批间隔长到第二批不会自己开始，只有停止信号能结束这一轮。
        batch_interval: Duration::from_secs(3_600),
        outbox_retention: Some(Duration::from_secs(7 * 86_400)),
        ..Default::default()
    };
    let cleanup = Arc::new(DomainEventsCleanup::new(
        Arc::clone(&store),
        cfg.clone(),
        "inst-resume".to_owned(),
    ));

    let (signal, stop) = PluginStopSignal::new();
    let runner = Arc::clone(&cleanup);
    let task = tokio::spawn(async move { runner.run_once_at(NOW_MS, Some(&stop)).await.unwrap() });
    tokio::time::timeout(STORAGE_SETTLE, async {
        while count_rows(&db, "SELECT COUNT(*) FROM kxed_domain_outbox").await > 20 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("the first batch is deleted");
    signal.cancel();

    let first = tokio::time::timeout(STORAGE_SETTLE, task)
        .await
        .expect("the stop signal ends the round between batches")
        .unwrap();
    assert!(first.acquired_lease);
    assert_eq!(first.outbox_deleted, 5);
    assert!(first.has_more);
    assert_eq!(
        count_rows(&db, "SELECT COUNT(*) FROM kxed_domain_outbox").await,
        20
    );

    let (_sig2, stop2) = PluginStopSignal::new();
    let second = DomainEventsCleanup::new(
        store,
        DomainEventsCleanupConfig {
            batch_interval: Duration::ZERO,
            ..cfg
        },
        "inst-resume-2".to_owned(),
    )
    .run_once_at(NOW_MS, Some(&stop2))
    .await
    .unwrap();
    assert!(second.acquired_lease);
    assert_eq!(first.outbox_deleted + second.outbox_deleted, 25);
    assert!(!second.has_more);
    assert_eq!(
        count_rows(&db, "SELECT COUNT(*) FROM kxed_domain_outbox").await,
        0
    );
}

#[tokio::test]
async fn cleanup_runs_on_only_one_instance_when_two_instances_start_concurrently() {
    let db = sqlite_db().await;
    let old_ts = NOW_MS - 10 * DAY_MS;
    insert_outbox_batch_in_tx(&db, &[outbox_row("dup-inst-1", old_ts)])
        .await
        .unwrap();
    db.execute_unprepared(&format!(
        "UPDATE kxed_domain_outbox SET status = 'sent', sent_at_ms = {old_ts}"
    ))
    .await
    .unwrap();

    let store_a = Arc::new(SqlDomainEventStore::new(db.clone()));
    let store_b: Arc<dyn DomainEventStore> = Arc::new(SqlDomainEventStore::new(db.clone()));

    let cfg = DomainEventsCleanupConfig {
        enabled: true,
        outbox_retention: Some(Duration::from_secs(7 * 86_400)),
        ..Default::default()
    };
    let inst_b = DomainEventsCleanup::new(store_b, cfg, "inst-b".to_owned());

    let lease_a = store_a
        .acquire_cleanup_lease("inst-a", NOW_MS, NOW_MS + 60_000)
        .await
        .unwrap()
        .expect("实例 A 应成功获取互斥租约");
    let (_sig, stop) = PluginStopSignal::new();
    let report_b_while_held = inst_b.run_once_at(NOW_MS, Some(&stop)).await.unwrap();
    assert!(!report_b_while_held.acquired_lease);
    assert_eq!(report_b_while_held.outbox_deleted, 0);
    assert_eq!(
        count_rows(&db, "SELECT COUNT(*) FROM kxed_domain_outbox").await,
        1
    );

    lease_a.release().await;
    let report_b_after_release = inst_b.run_once_at(NOW_MS, Some(&stop)).await.unwrap();
    assert!(report_b_after_release.acquired_lease);
    assert_eq!(report_b_after_release.outbox_deleted, 1);
    assert_eq!(
        count_rows(&db, "SELECT COUNT(*) FROM kxed_domain_outbox").await,
        0
    );
}
