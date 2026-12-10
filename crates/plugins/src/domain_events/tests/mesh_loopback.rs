use super::{sqlite_db, OrderCreated};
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
        wake: orders_wake,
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
        wake: analytics_wake,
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
