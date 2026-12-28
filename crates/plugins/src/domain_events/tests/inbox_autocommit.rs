use super::{OrderCreated, build_service, sqlite_db};
use crate::domain_events::config::DomainEventsConfig;
use crate::domain_events::consumer::SubscriptionRegistry;
use crate::domain_events::store::{DomainEventStore, SqlDomainEventStore};
use crate::domain_events::transport::NoopTransport;
use crate::domain_events::types::{DomainEventEnvelope, InboxOutcome, VersionedKey};
use parking_lot::Mutex;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

fn make_envelope(event_id: &str, entity_key: Option<&str>, ts: i64) -> DomainEventEnvelope {
    DomainEventEnvelope {
        event_id: event_id.to_owned(),
        source_service: "orders".to_owned(),
        event_name: "orders.created".to_owned(),
        schema_version: 1,
        idempotency_key: event_id.to_owned(),
        partition_key: entity_key.unwrap_or(event_id).to_owned(),
        entity_key: entity_key.map(str::to_owned),
        payload_json: r#"{"order_id":"ord-1","amount_cents":100,"revoked":false}"#.to_owned(),
        occurred_at_ms: ts,
        source_updated_at_ms: ts,
        target_consumer_group: None,
        replay: false,
        force_override: false,
        request_id: None,
        traceparent: None,
    }
}

#[tokio::test]
async fn unversioned_inbox_skips_explicit_transaction_and_still_deduplicates() {
    let mut db = sqlite_db().await;
    let sql_log = Arc::new(Mutex::new(Vec::<String>::new()));
    let capture = Arc::clone(&sql_log);
    db.set_metric_callback(move |info| {
        capture.lock().push(info.statement.sql.clone());
    });

    let handled = Arc::new(AtomicUsize::new(0));
    let handled_clone = Arc::clone(&handled);
    let mut registry = SubscriptionRegistry::new();
    registry.subscribe::<OrderCreated, _, _>("cg-unversioned", move |_ctx, _evt| {
        let count = Arc::clone(&handled_clone);
        async move {
            count.fetch_add(1, Ordering::SeqCst);
            Ok(())
        }
    });

    let store: Arc<dyn DomainEventStore> = Arc::new(SqlDomainEventStore::new(db));
    let svc = build_service(
        "billing",
        Arc::clone(&store),
        Arc::new(NoopTransport),
        registry,
        DomainEventsConfig::default(),
    );

    let env = make_envelope("evt-autocommit-1", None, 1_700_000_000_000);
    let first = svc.dispatch_inbound(env.clone()).await.unwrap();
    assert_eq!(first, vec![InboxOutcome::Processed]);
    assert_eq!(handled.load(Ordering::SeqCst), 1);

    let sqls = sql_log.lock().clone();
    assert!(
        !sqls
            .iter()
            .any(|s| s.eq_ignore_ascii_case("BEGIN") || s.eq_ignore_ascii_case("COMMIT")),
        "无版本键事件只写 inbox 单表，不应发起显式 BEGIN/COMMIT 事务: {sqls:?}"
    );
    assert!(
        sqls.iter()
            .any(|s| s.contains("INSERT") && s.contains("kxed_domain_inbox")),
        "应执行单条自动提交幂等插入"
    );

    // 重复事件返回 DuplicateSkipped 且不调用处理函数
    let second = svc.dispatch_inbound(env).await.unwrap();
    assert_eq!(second, vec![InboxOutcome::DuplicateSkipped]);
    assert_eq!(handled.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn versioned_inbox_still_writes_inbox_and_watermark_in_one_transaction() {
    let mut db = sqlite_db().await;
    let sql_log = Arc::new(Mutex::new(Vec::<String>::new()));
    let capture = Arc::clone(&sql_log);
    db.set_metric_callback(move |info| {
        capture.lock().push(info.statement.sql.clone());
    });

    let mut registry = SubscriptionRegistry::new();
    registry.subscribe_versioned::<OrderCreated, _, _, _>(
        "cg-versioned",
        |evt, env| {
            Some(VersionedKey {
                entity_key: evt.order_id.clone(),
                schema_version: env.schema_version,
                source_updated_at_ms: env.source_updated_at_ms,
                force_override: false,
            })
        },
        |_ctx, _evt| async { Ok(()) },
    );

    let store: Arc<dyn DomainEventStore> = Arc::new(SqlDomainEventStore::new(db));
    let svc = build_service(
        "billing",
        Arc::clone(&store),
        Arc::new(NoopTransport),
        registry,
        DomainEventsConfig::default(),
    );

    let env = make_envelope("evt-versioned-1", Some("ord-1"), 1_700_000_000_000);
    let outcome = svc.dispatch_inbound(env).await.unwrap();
    assert_eq!(outcome, vec![InboxOutcome::Processed]);

    let sqls = sql_log.lock().clone();
    assert!(
        sqls.iter().any(|s| s.contains("kxed_domain_inbox")),
        "应写入 inbox"
    );
    assert!(
        sqls.iter().any(|s| s.contains("kxed_domain_watermark")),
        "应写入 watermark"
    );
    assert!(
        store
            .get_watermark("cg-versioned", "ord-1")
            .await
            .unwrap()
            .is_some()
    );
}
