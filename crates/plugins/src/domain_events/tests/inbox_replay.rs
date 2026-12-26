use super::{MockTransport, OrderCreated, build_service};
use crate::domain_events::config::DomainEventsConfig;
use crate::domain_events::consumer::SubscriptionRegistry;
use crate::domain_events::store::{DomainEventStore, MemoryDomainEventStore};
use crate::domain_events::types::{DomainEventEnvelope, InboxOutcome, VersionedKey};
use kxed_core::AppErr;
use parking_lot::Mutex;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

async fn assert_inbox_idempotency_and_out_of_order(store: Arc<dyn DomainEventStore>) {
    let applied = Arc::new(Mutex::new(Vec::<(String, i64, bool)>::new()));
    let fail_once = Arc::new(AtomicBool::new(true));

    let mut subs = SubscriptionRegistry::new();
    let applied_ref = Arc::clone(&applied);
    let fail_ref = Arc::clone(&fail_once);
    subs.subscribe_versioned::<OrderCreated, _, _, _>(
        "analytics-orders",
        |evt, env| {
            Some(VersionedKey {
                entity_key: evt.order_id.clone(),
                schema_version: env.schema_version,
                source_updated_at_ms: env.source_updated_at_ms,
                force_override: evt.revoked || env.force_override,
            })
        },
        move |evt, _env| {
            let applied = Arc::clone(&applied_ref);
            let fail = Arc::clone(&fail_ref);
            async move {
                if fail.swap(false, Ordering::SeqCst) {
                    return Err(AppErr::internal("transient consumer failure"));
                }
                applied
                    .lock()
                    .push((evt.order_id, evt.amount_cents, evt.revoked));
                Ok(())
            }
        },
    );

    let svc = build_service(
        "gw-analytics",
        Arc::clone(&store),
        Arc::new(MockTransport::new(0)),
        subs,
        DomainEventsConfig::default(),
    );

    let make_env = |event_id: &str, amount: i64, version: u32, updated_at: i64, revoked: bool| {
        DomainEventEnvelope {
            event_id: event_id.to_owned(),
            source_service: "gw-orders".to_owned(),
            event_name: "orders.created".to_owned(),
            schema_version: version,
            idempotency_key: event_id.to_owned(),
            partition_key: "ord-1".to_owned(),
            entity_key: Some("ord-1".to_owned()),
            payload_json: serde_json::to_string(&OrderCreated {
                order_id: "ord-1".to_owned(),
                amount_cents: amount,
                revoked,
            })
            .unwrap(),
            occurred_at_ms: updated_at,
            source_updated_at_ms: updated_at,
            target_consumer_group: Some("analytics-orders".to_owned()),
            replay: false,
            force_override: false,
            request_id: None,
            traceparent: None,
        }
    };

    // 首次消费报错不落 Inbox，重试可成功。
    let env_v2 = make_env("e-v2", 200, 1, 2_000, false);
    assert!(svc.dispatch_inbound(env_v2.clone()).await.is_err());
    assert!(applied.lock().is_empty());

    let out1 = svc.dispatch_inbound(env_v2.clone()).await.unwrap();
    assert_eq!(out1, vec![InboxOutcome::Processed]);
    assert_eq!(applied.lock().len(), 1);

    // 重复投递同一 event_id 幂等跳过。
    let out_dup = svc.dispatch_inbound(env_v2).await.unwrap();
    assert_eq!(out_dup, vec![InboxOutcome::DuplicateSkipped]);
    assert_eq!(applied.lock().len(), 1);

    // 乱序旧包（source_updated_at_ms=1000 < 2000）被忽略。
    let env_stale = make_env("e-v1-stale", 100, 1, 1_000, false);
    let out_stale = svc.dispatch_inbound(env_stale).await.unwrap();
    assert_eq!(out_stale, vec![InboxOutcome::StaleIgnored]);
    assert_eq!(applied.lock().len(), 1);

    // 更高 schema_version（v2）覆盖旧水位。
    let env_newer = make_env("e-v3-newer", 300, 2, 1_500, false);
    let out_newer = svc.dispatch_inbound(env_newer).await.unwrap();
    assert_eq!(out_newer, vec![InboxOutcome::Processed]);
    assert_eq!(applied.lock().len(), 2);

    // 显式撤销标记即使版本更旧也强制覆盖水位并执行 handler。
    let env_revoke = make_env("e-revoke", 0, 1, 500, true);
    let out_revoke = svc.dispatch_inbound(env_revoke).await.unwrap();
    assert_eq!(out_revoke, vec![InboxOutcome::Processed]);
    assert_eq!(applied.lock().len(), 3);
    assert!(applied.lock()[2].2);
}

#[tokio::test]
async fn memory_inbox_idempotency_and_versioned_watermark() {
    let store: Arc<dyn DomainEventStore> = Arc::new(MemoryDomainEventStore::new());
    assert_inbox_idempotency_and_out_of_order(store).await;
}

#[cfg(all(feature = "domain-events-sql", feature = "seaorm-sqlite"))]
#[tokio::test]
async fn sqlite_inbox_idempotency_and_versioned_watermark() {
    use crate::domain_events::store::SqlDomainEventStore;
    let db = super::sqlite_db().await;
    let store: Arc<dyn DomainEventStore> = Arc::new(SqlDomainEventStore::new(db));
    assert_inbox_idempotency_and_out_of_order(store).await;
}

#[cfg(all(feature = "domain-events-sql", feature = "seaorm-sqlite"))]
#[tokio::test]
async fn sqlite_replay_by_event_name_and_time_window_to_new_consumer_group() {
    use super::PaymentSettled;
    use crate::domain_events::store::SqlDomainEventStore;
    use crate::domain_events::types::{OutboxMeta, ReplayRequest};

    let db = super::sqlite_db().await;
    let store: Arc<dyn DomainEventStore> = Arc::new(SqlDomainEventStore::new(db));
    let transport = Arc::new(MockTransport::new(0));
    let replayed = Arc::new(Mutex::new(Vec::<(String, bool)>::new()));
    let replayed_ref = Arc::clone(&replayed);

    let mut subs = SubscriptionRegistry::new();
    subs.subscribe::<OrderCreated, _, _>("backfill-bi", move |evt, env| {
        let list = Arc::clone(&replayed_ref);
        async move {
            list.lock().push((evt.order_id, env.replay));
            Ok(())
        }
    });

    let svc = build_service(
        "gw-orders",
        Arc::clone(&store),
        Arc::clone(&transport) as Arc<dyn crate::domain_events::DomainEventTransport>,
        subs,
        DomainEventsConfig::default(),
    );

    for (id, ts) in [("o-1000", 1_000), ("o-2000", 2_000), ("o-3000", 3_000)] {
        svc.emit_with(
            &OrderCreated {
                order_id: id.to_owned(),
                amount_cents: ts,
                revoked: false,
            },
            OutboxMeta {
                event_id: Some(format!("evt-{id}")),
                occurred_at_ms: Some(ts),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    }
    svc.emit_with(
        &PaymentSettled {
            payment_id: "pay-1".to_owned(),
        },
        OutboxMeta {
            event_id: Some("evt-pay-1".to_owned()),
            occurred_at_ms: Some(2_000),
            ..Default::default()
        },
    )
    .await
    .unwrap();

    // 先全部投递进入 sent 状态。
    let tick = svc
        .drain_once_at(kxed_utils::time::now_unix_ms_i64() + 10_000)
        .await
        .unwrap();
    assert_eq!(tick.sent, 4);

    // 仅重放 orders.created 在 [1500, 3500] 窗口内的记录给新消费组 backfill-bi。
    let report = svc
        .replay(ReplayRequest {
            event_name: "orders.created".to_owned(),
            consumer_group: "backfill-bi".to_owned(),
            from_occurred_at_ms: Some(1_500),
            to_occurred_at_ms: Some(3_500),
            limit: Some(10),
        })
        .await
        .unwrap();
    assert_eq!(report.matched, 2);
    assert_eq!(report.delivered, 2);
    assert_eq!(report.failed, 0);
    assert_eq!(
        *replayed.lock(),
        vec![("o-2000".to_owned(), true), ("o-3000".to_owned(), true)]
    );

    // 同一消费组重复触发重放被 Inbox 幂等跳过，不会重复执行 handler。
    let report2 = svc
        .replay(ReplayRequest {
            event_name: "orders.created".to_owned(),
            consumer_group: "backfill-bi".to_owned(),
            from_occurred_at_ms: Some(1_500),
            to_occurred_at_ms: Some(3_500),
            limit: Some(10),
        })
        .await
        .unwrap();
    assert_eq!(report2.delivered, 2);
    assert_eq!(replayed.lock().len(), 2);
}

#[tokio::test]
async fn dispatch_explicit_missing_consumer_group_returns_error_unless_already_in_inbox() {
    use crate::domain_events::error::DomainEventError;
    use crate::domain_events::store::InboxCommit;

    let store = Arc::new(MemoryDomainEventStore::new());
    let mut subs = SubscriptionRegistry::new();
    subs.subscribe::<OrderCreated, _, _>("other-group", |_evt, _env| async { Ok(()) });

    let svc = build_service(
        "gw-analytics",
        Arc::clone(&store) as Arc<dyn DomainEventStore>,
        Arc::new(MockTransport::new(0)),
        subs,
        DomainEventsConfig::default(),
    );

    let mut env = DomainEventEnvelope {
        event_id: "evt-missing-1".to_owned(),
        source_service: "gw-orders".to_owned(),
        event_name: "orders.created".to_owned(),
        schema_version: 1,
        idempotency_key: "evt-missing-1".to_owned(),
        partition_key: "ord-1".to_owned(),
        entity_key: Some("ord-1".to_owned()),
        payload_json: serde_json::to_string(&OrderCreated {
            order_id: "ord-1".to_owned(),
            amount_cents: 100,
            revoked: false,
        })
        .unwrap(),
        occurred_at_ms: 1_000,
        source_updated_at_ms: 1_000,
        target_consumer_group: Some("missing-group".to_owned()),
        replay: false,
        force_override: false,
        request_id: None,
        traceparent: None,
    };

    let err = svc.dispatch_inbound(env.clone()).await.unwrap_err();
    assert!(matches!(
        err,
        DomainEventError::ConsumerGroupNotFound {
            ref event_name,
            ref consumer_group,
        } if event_name == "orders.created" && consumer_group == "missing-group"
    ));

    // 无任何订阅的事件在显式指定 target_consumer_group 时同样报错。
    let mut unknown_evt = env.clone();
    unknown_evt.event_name = "unknown.event".to_owned();
    assert!(matches!(
        svc.dispatch_inbound(unknown_evt).await.unwrap_err(),
        DomainEventError::ConsumerGroupNotFound { .. }
    ));

    // 未显式指定 target_consumer_group 且无订阅时保持空结果。
    let mut broadcast_unknown = env.clone();
    broadcast_unknown.event_name = "unknown.event".to_owned();
    broadcast_unknown.target_consumer_group = None;
    assert!(
        svc.dispatch_inbound(broadcast_unknown)
            .await
            .unwrap()
            .is_empty()
    );

    // 已有 Inbox 消费记录时，即使消费组已下线仍返回幂等跳过确认。
    store
        .commit_inbox(InboxCommit {
            consumer_group: "missing-group".to_owned(),
            source_service: "gw-orders".to_owned(),
            event_id: "evt-missing-1".to_owned(),
            event_name: "orders.created".to_owned(),
            outcome: InboxOutcome::Processed,
            versioned_key: None,
            processed_at_ms: 1_000,
        })
        .await
        .unwrap();
    env.target_consumer_group = Some("missing-group".to_owned());
    assert_eq!(
        svc.dispatch_inbound(env).await.unwrap(),
        vec![InboxOutcome::DuplicateSkipped]
    );
}

#[tokio::test]
async fn subscription_mode_distinguishes_every_event_retry_from_latest_per_entity() {
    use crate::domain_events::types::{InboxSkipReason, SubscriptionMode, WatermarkSnapshot};

    let make_env = |event_id: &str, amount: i64, updated_at: i64| DomainEventEnvelope {
        event_id: event_id.to_owned(),
        source_service: "gw-orders".to_owned(),
        event_name: "orders.created".to_owned(),
        schema_version: 1,
        idempotency_key: event_id.to_owned(),
        partition_key: "ord-1".to_owned(),
        entity_key: Some("ord-1".to_owned()),
        payload_json: serde_json::to_string(&OrderCreated {
            order_id: "ord-1".to_owned(),
            amount_cents: amount,
            revoked: false,
        })
        .unwrap(),
        occurred_at_ms: updated_at,
        source_updated_at_ms: updated_at,
        target_consumer_group: Some("analytics-orders".to_owned()),
        replay: false,
        force_override: false,
        request_id: None,
        traceparent: None,
    };

    for latest_only in [false, true] {
        let store: Arc<dyn DomainEventStore> = Arc::new(MemoryDomainEventStore::new());
        let applied = Arc::new(Mutex::new(Vec::<i64>::new()));
        let fail_once = Arc::new(AtomicBool::new(true));
        let mut subs = SubscriptionRegistry::new();
        let applied_ref = Arc::clone(&applied);
        let mut sub = subs.subscribe::<OrderCreated, _, _>("analytics-orders", move |evt, _env| {
            let fail = Arc::clone(&fail_once);
            let seen = Arc::clone(&applied_ref);
            async move {
                if fail.swap(false, Ordering::SeqCst) {
                    return Err(AppErr::internal("transient error on A"));
                }
                seen.lock().push(evt.amount_cents);
                Ok(())
            }
        });
        if latest_only {
            sub.latest_per_entity();
        }

        let svc = build_service(
            "gw-analytics",
            Arc::clone(&store),
            Arc::new(MockTransport::new(0)),
            subs,
            DomainEventsConfig::default(),
        );

        let evt_a = make_env("evt-a", 100, 1_000);
        let evt_b = make_env("evt-b", 200, 2_000);

        // 同实体 A 首次失败，B 成功，随后重试 A。
        assert!(svc.dispatch_inbound(evt_a.clone()).await.is_err());
        let b_receipts = svc.dispatch_inbound_with_receipts(evt_b).await.unwrap();
        assert_eq!(b_receipts.len(), 1);
        assert_eq!(b_receipts[0].outcome, InboxOutcome::Processed);

        let a_retry = svc
            .dispatch_inbound_with_receipts(evt_a.clone())
            .await
            .unwrap();
        assert_eq!(a_retry.len(), 1);
        let a_again = svc.dispatch_inbound_with_receipts(evt_a).await.unwrap();
        assert_eq!(a_again[0].outcome, InboxOutcome::DuplicateSkipped);
        assert_eq!(
            a_again[0].skip_reason,
            Some(InboxSkipReason::DuplicateEventId)
        );

        let stats = svc.inbox_stats().unwrap();
        if latest_only {
            assert_eq!(a_retry[0].mode, SubscriptionMode::LatestPerEntity);
            assert_eq!(a_retry[0].outcome, InboxOutcome::StaleIgnored);
            assert_eq!(
                a_retry[0].skip_reason,
                Some(InboxSkipReason::StaleEntityWatermark)
            );
            assert_eq!(
                a_retry[0].watermark,
                Some(WatermarkSnapshot {
                    entity_key: "ord-1".to_owned(),
                    schema_version: 1,
                    source_updated_at_ms: 2_000,
                })
            );
            assert_eq!(*applied.lock(), vec![200]);
            assert_eq!(
                (
                    stats.processed,
                    stats.stale_ignored,
                    stats.duplicate_skipped
                ),
                (1, 1, 1)
            );
        } else {
            assert_eq!(a_retry[0].mode, SubscriptionMode::EveryEvent);
            assert_eq!(a_retry[0].outcome, InboxOutcome::Processed);
            assert_eq!(a_retry[0].skip_reason, None);
            assert_eq!(a_retry[0].watermark, None);
            assert_eq!(*applied.lock(), vec![200, 100]);
            assert_eq!(
                (
                    stats.processed,
                    stats.stale_ignored,
                    stats.duplicate_skipped
                ),
                (2, 0, 1)
            );
        }
    }
}
