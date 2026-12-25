use super::{OrderCreated, sqlite_db};
use crate::domain_events::config::DomainEventsConfig;
use crate::domain_events::consumer::{DomainEventDispatcher, SubscriptionRegistry};
use crate::domain_events::relay::OutboxRelay;
use crate::domain_events::service::{DomainEvents, DomainEventsInner};
use crate::domain_events::store::{DomainEventStore, SqlDomainEventStore};
use crate::domain_events::transport::MeshDomainEventTransport;
use crate::domain_events::types::{
    DomainEventEnvelope, DomainEventRoute, OutboxMeta, ReplayRequest,
};
use crate::domain_events::{MESH_RPC_REPLAY, MESH_TOPIC_EVENT};
use crate::mesh::plugin::test_mesh_loopback_pair;
use kxed_core::AppErr;
use parking_lot::Mutex;
use std::collections::BTreeMap;
use std::sync::Arc;
use tokio::sync::Notify;

#[tokio::test]
async fn mesh_loopback_delivers_outbox_to_consumer_inbox_and_supports_remote_replay() {
    let orders_db = sqlite_db().await;
    let analytics_db = sqlite_db().await;
    let orders_store: Arc<dyn DomainEventStore> = Arc::new(SqlDomainEventStore::new(orders_db));
    let analytics_store: Arc<dyn DomainEventStore> =
        Arc::new(SqlDomainEventStore::new(analytics_db));

    let ((orders_mesh, orders_registrar), (analytics_mesh, analytics_registrar)) =
        test_mesh_loopback_pair("gw-orders", "gw-analytics");

    let mut routes = BTreeMap::new();
    routes.insert(
        "orders.created".to_owned(),
        vec![
            DomainEventRoute {
                consumer_group: "analytics-live".to_owned(),
                target_peer: "gw-analytics".to_owned(),
            },
            DomainEventRoute {
                consumer_group: "analytics-backfill".to_owned(),
                target_peer: "gw-analytics".to_owned(),
            },
        ],
    );
    let orders_transport: Arc<dyn crate::domain_events::DomainEventTransport> =
        Arc::new(MeshDomainEventTransport::new(orders_mesh.clone(), routes));

    let orders_cfg = Arc::new(DomainEventsConfig::default());
    let orders_wake = Arc::new(Notify::new());
    let orders_svc = DomainEvents::new(DomainEventsInner {
        service_name: "gw-orders".to_owned(),
        config: Arc::clone(&orders_cfg),
        store: Arc::clone(&orders_store),
        transport: Arc::clone(&orders_transport),
        dispatcher: DomainEventDispatcher::new(
            Arc::clone(&orders_store),
            Arc::new(SubscriptionRegistry::new()),
        ),
        relay: Arc::new(OutboxRelay::new(
            Arc::clone(&orders_store),
            Arc::clone(&orders_transport),
            orders_cfg,
            "gw-orders-1".to_owned(),
            Arc::clone(&orders_wake),
        )),
        wakeup: crate::outbox::OutboxWakeup::from_notify(orders_wake),
        event_bridges: Arc::default(),
        #[cfg(feature = "domain-events-sql")]
        tables: crate::domain_events::tables::DomainEventTables::default(),
        mesh: Some(orders_mesh),
    });

    let live_seen = Arc::new(Mutex::new(Vec::<String>::new()));
    let backfill_seen = Arc::new(Mutex::new(Vec::<(String, bool)>::new()));
    let live_ref = Arc::clone(&live_seen);
    let backfill_ref = Arc::clone(&backfill_seen);

    let mut subs = SubscriptionRegistry::new();
    subs.subscribe::<OrderCreated, _, _>("analytics-live", move |evt, _env| {
        let seen = Arc::clone(&live_ref);
        async move {
            seen.lock().push(evt.order_id);
            Ok(())
        }
    });
    subs.subscribe::<OrderCreated, _, _>("analytics-backfill", move |evt, env| {
        let seen = Arc::clone(&backfill_ref);
        async move {
            seen.lock().push((evt.order_id, env.replay));
            Ok(())
        }
    });

    let analytics_cfg = Arc::new(DomainEventsConfig::default());
    let analytics_wake = Arc::new(Notify::new());
    let noop: Arc<dyn crate::domain_events::DomainEventTransport> =
        Arc::new(crate::domain_events::NoopTransport);
    let analytics_svc = DomainEvents::new(DomainEventsInner {
        service_name: "gw-analytics".to_owned(),
        config: Arc::clone(&analytics_cfg),
        store: Arc::clone(&analytics_store),
        transport: Arc::clone(&noop),
        dispatcher: DomainEventDispatcher::new(Arc::clone(&analytics_store), Arc::new(subs)),
        relay: Arc::new(OutboxRelay::new(
            Arc::clone(&analytics_store),
            noop,
            analytics_cfg,
            "gw-analytics-1".to_owned(),
            Arc::clone(&analytics_wake),
        )),
        wakeup: crate::outbox::OutboxWakeup::from_notify(analytics_wake),
        event_bridges: Arc::default(),
        #[cfg(feature = "domain-events-sql")]
        tables: crate::domain_events::tables::DomainEventTables::default(),
        mesh: Some(analytics_mesh),
    });

    let orders_for_rpc = orders_svc.clone();
    orders_registrar.register_call(MESH_RPC_REPLAY, move |_caller, req: ReplayRequest| {
        let svc = orders_for_rpc.clone();
        async move { svc.replay(req).await.map_err(AppErr::from) }
    });

    let analytics_for_notify = analytics_svc.clone();
    analytics_registrar.register_notify(
        MESH_TOPIC_EVENT,
        move |_caller, env: DomainEventEnvelope| {
            let svc = analytics_for_notify.clone();
            async move {
                svc.dispatch_inbound(env)
                    .await
                    .map(|_| ())
                    .map_err(AppErr::from)
            }
        },
    );

    // 1. 源服务写入 Outbox 并经 Mesh 投递到消费端。
    orders_svc
        .emit_with(
            &OrderCreated {
                order_id: "ord-mesh-1".to_owned(),
                amount_cents: 999,
                revoked: false,
            },
            OutboxMeta {
                event_id: Some("evt-mesh-1".to_owned()),
                occurred_at_ms: Some(10_000),
                ..Default::default()
            },
        )
        .await
        .unwrap();

    let tick = orders_svc
        .drain_once_at(kxed_utils::time::now_unix_ms_i64() + 10_000)
        .await
        .unwrap();
    assert_eq!(tick.sent, 1);
    assert_eq!(*live_seen.lock(), vec!["ord-mesh-1".to_owned()]);
    assert_eq!(
        *backfill_seen.lock(),
        vec![("ord-mesh-1".to_owned(), false)]
    );

    // 2. 消费端经 Mesh RPC `_kxed.domain_event.replay.v1` 请求源服务重放；因已落 Inbox 幂等不重复执行。
    let report = analytics_svc
        .request_remote_replay(
            "gw-orders",
            ReplayRequest {
                event_name: "orders.created".to_owned(),
                consumer_group: "analytics-backfill".to_owned(),
                from_occurred_at_ms: Some(5_000),
                to_occurred_at_ms: Some(15_000),
                limit: Some(10),
            },
        )
        .await
        .unwrap();
    assert_eq!(report.matched, 1);
    assert_eq!(report.delivered, 1);
    assert_eq!(report.failed, 0);
    assert_eq!(backfill_seen.lock().len(), 1);
}

#[tokio::test]
async fn mesh_missing_target_consumer_group_blocks_sent_and_recovers_after_restore() {
    use crate::domain_events::types::InboxOutcome;
    use parking_lot::RwLock;
    use sea_orm::{ConnectionTrait, Statement};

    let orders_db = sqlite_db().await;
    let analytics_db = sqlite_db().await;
    analytics_db
        .execute_unprepared(
            "CREATE TABLE analytics_orders (order_id TEXT PRIMARY KEY, amount_cents BIGINT NOT NULL)",
        )
        .await
        .unwrap();

    let orders_store: Arc<dyn DomainEventStore> =
        Arc::new(SqlDomainEventStore::new(orders_db.clone()));
    let analytics_store: Arc<dyn DomainEventStore> =
        Arc::new(SqlDomainEventStore::new(analytics_db.clone()));

    let ((orders_mesh, _orders_registrar), (analytics_mesh, analytics_registrar)) =
        test_mesh_loopback_pair("gw-orders", "gw-analytics");

    let mut routes = BTreeMap::new();
    routes.insert(
        "orders.created".to_owned(),
        vec![DomainEventRoute {
            consumer_group: "analytics-live".to_owned(),
            target_peer: "gw-analytics".to_owned(),
        }],
    );
    let orders_transport: Arc<dyn crate::domain_events::DomainEventTransport> =
        Arc::new(MeshDomainEventTransport::new(orders_mesh.clone(), routes));
    let orders_cfg = Arc::new(DomainEventsConfig {
        max_attempts: 4,
        base_backoff: std::time::Duration::from_millis(50),
        max_backoff: std::time::Duration::from_millis(500),
        ..Default::default()
    });
    let orders_wake = Arc::new(Notify::new());
    let orders_svc = DomainEvents::new(DomainEventsInner {
        service_name: "gw-orders".to_owned(),
        config: Arc::clone(&orders_cfg),
        store: Arc::clone(&orders_store),
        transport: Arc::clone(&orders_transport),
        dispatcher: DomainEventDispatcher::new(
            Arc::clone(&orders_store),
            Arc::new(SubscriptionRegistry::new()),
        ),
        relay: Arc::new(OutboxRelay::new(
            Arc::clone(&orders_store),
            Arc::clone(&orders_transport),
            orders_cfg,
            "gw-orders-1".to_owned(),
            Arc::clone(&orders_wake),
        )),
        wakeup: crate::outbox::OutboxWakeup::from_notify(orders_wake),
        event_bridges: Arc::default(),
        #[cfg(feature = "domain-events-sql")]
        tables: crate::domain_events::tables::DomainEventTables::default(),
        mesh: Some(orders_mesh),
    });

    let build_analytics = |with_live_group: bool| {
        let mut subs = SubscriptionRegistry::new();
        if with_live_group {
            subs.subscribe_in_tx::<OrderCreated, _>("analytics-live", |tx, evt, _env| {
                Box::pin(async move {
                    tx.execute_raw(Statement::from_sql_and_values(
                        tx.get_database_backend(),
                        "INSERT INTO analytics_orders (order_id, amount_cents) VALUES (?, ?)",
                        vec![evt.order_id.into(), evt.amount_cents.into()],
                    ))
                    .await
                    .map_err(|err| AppErr::internal(err.to_string()))?;
                    Ok(())
                })
            });
        }
        let cfg = Arc::new(DomainEventsConfig::default());
        let wake = Arc::new(Notify::new());
        let noop: Arc<dyn crate::domain_events::DomainEventTransport> =
            Arc::new(crate::domain_events::NoopTransport);
        DomainEvents::new(DomainEventsInner {
            service_name: "gw-analytics".to_owned(),
            config: Arc::clone(&cfg),
            store: Arc::clone(&analytics_store),
            transport: Arc::clone(&noop),
            dispatcher: DomainEventDispatcher::new(Arc::clone(&analytics_store), Arc::new(subs)),
            relay: Arc::new(OutboxRelay::new(
                Arc::clone(&analytics_store),
                noop,
                cfg,
                "gw-analytics-1".to_owned(),
                Arc::clone(&wake),
            )),
            wakeup: crate::outbox::OutboxWakeup::from_notify(wake),
            event_bridges: Arc::default(),
            #[cfg(feature = "domain-events-sql")]
            tables: crate::domain_events::tables::DomainEventTables::default(),
            mesh: Some(analytics_mesh.clone()),
        })
    };

    let active_receiver = Arc::new(RwLock::new(build_analytics(true)));
    let receiver_ref = Arc::clone(&active_receiver);
    analytics_registrar.register_notify(
        MESH_TOPIC_EVENT,
        move |_caller, env: DomainEventEnvelope| {
            let svc = receiver_ref.read().clone();
            async move {
                svc.dispatch_inbound(env)
                    .await
                    .map(|_| ())
                    .map_err(AppErr::from)
            }
        },
    );

    let t0 = kxed_utils::time::now_unix_ms_i64() + 10_000;
    let first = orders_svc
        .emit_with(
            &OrderCreated {
                order_id: "ord-ok-1".to_owned(),
                amount_cents: 500,
                revoked: false,
            },
            OutboxMeta {
                event_id: Some("evt-ok-1".to_owned()),
                occurred_at_ms: Some(t0),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    let tick1 = orders_svc.drain_once_at(t0).await.unwrap();
    assert_eq!(tick1.sent, 1);
    assert_eq!(tick1.retried, 0);

    // 2. 接收端下线目标消费组：已有 Inbox 证据的重复投递仍确认成功，新事件禁止记 sent 并进入重试。
    *active_receiver.write() = build_analytics(false);
    let mut dup_env = first.to_envelope();
    dup_env.target_consumer_group = Some("analytics-live".to_owned());
    let receiver_snapshot = active_receiver.read().clone();
    let dup_out = receiver_snapshot.dispatch_inbound(dup_env).await.unwrap();
    assert_eq!(dup_out, vec![InboxOutcome::DuplicateSkipped]);

    orders_svc
        .emit_with(
            &OrderCreated {
                order_id: "ord-miss-2".to_owned(),
                amount_cents: 888,
                revoked: false,
            },
            OutboxMeta {
                event_id: Some("evt-miss-2".to_owned()),
                occurred_at_ms: Some(t0 + 100),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    let tick2 = orders_svc.drain_once_at(t0 + 100).await.unwrap();
    assert_eq!(tick2.sent, 0);
    assert_eq!(tick2.retried, 1);

    let outbox_row = orders_db
        .query_one_raw(Statement::from_sql_and_values(
            orders_db.get_database_backend(),
            "SELECT status, attempts, last_error FROM kxed_domain_outbox WHERE event_id = ?",
            vec!["evt-miss-2".into()],
        ))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(outbox_row.try_get_by_index::<String>(0).unwrap(), "pending");
    assert_eq!(outbox_row.try_get_by_index::<i32>(1).unwrap(), 1);
    let last_err = outbox_row
        .try_get_by_index::<Option<String>>(2)
        .unwrap()
        .unwrap();
    assert!(
        last_err.contains("analytics-live"),
        "unexpected error: {last_err}"
    );
    assert!(
        !analytics_store
            .has_inbox_event("analytics-live", "gw-orders", "evt-miss-2")
            .await
            .unwrap()
    );

    // 3. 恢复目标消费组后重试投递，发送端 Outbox 转 sent，接收端 Inbox 与业务表落库。
    *active_receiver.write() = build_analytics(true);
    let tick3 = orders_svc.drain_once_at(t0 + 5_000).await.unwrap();
    assert_eq!(tick3.sent, 1);
    assert_eq!(tick3.retried, 0);

    let status_after: String = orders_db
        .query_one_raw(Statement::from_sql_and_values(
            orders_db.get_database_backend(),
            "SELECT status FROM kxed_domain_outbox WHERE event_id = ?",
            vec!["evt-miss-2".into()],
        ))
        .await
        .unwrap()
        .unwrap()
        .try_get_by_index(0)
        .unwrap();
    assert_eq!(status_after, "sent");
    assert!(
        analytics_store
            .has_inbox_event("analytics-live", "gw-orders", "evt-miss-2")
            .await
            .unwrap()
    );
    let biz_count: i64 = analytics_db
        .query_one_raw(Statement::from_string(
            analytics_db.get_database_backend(),
            "SELECT COUNT(*) FROM analytics_orders",
        ))
        .await
        .unwrap()
        .unwrap()
        .try_get_by_index(0)
        .unwrap();
    assert_eq!(biz_count, 2);
}
