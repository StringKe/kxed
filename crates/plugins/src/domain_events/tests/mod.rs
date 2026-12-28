#[cfg(all(feature = "domain-events-sql", feature = "seaorm-sqlite"))]
mod cleanup;
#[cfg(all(feature = "domain-events-sql", feature = "seaorm-sqlite"))]
mod cleanup_scan;
mod config;
mod history_query;
#[cfg(all(feature = "domain-events-sql", feature = "seaorm-sqlite"))]
mod inbox_autocommit;
mod inbox_replay;
#[cfg(all(feature = "domain-events-sql", feature = "seaorm-sqlite"))]
mod inbox_tx_concurrency;
#[cfg(all(
    feature = "domain-events-mesh",
    feature = "domain-events-sql",
    feature = "seaorm-sqlite"
))]
mod mesh_loopback;
#[cfg(feature = "domain-events-mesh")]
mod mesh_roles;
#[cfg(all(feature = "domain-events-sql", feature = "seaorm-sqlite"))]
mod outbox_batch;
#[cfg(all(feature = "domain-events-sql", feature = "seaorm-sqlite"))]
mod outbox_due_scan;
#[cfg(all(feature = "domain-events-sql", feature = "seaorm-sqlite"))]
mod outbox_mark_sent_batch;
mod outbox_ordering;
#[cfg(all(feature = "domain-events-sql", feature = "seaorm-sqlite"))]
mod outbox_ordering_processes;
#[cfg(all(
    feature = "domain-events-sql",
    feature = "seaorm-sqlite",
    feature = "seaorm-migration"
))]
mod outbox_ordering_rework;
#[cfg(all(feature = "domain-events-sql", feature = "seaorm-sqlite"))]
mod outbox_sql;
mod relay_dlq;
mod relay_drain;
mod subscribe_ctx;
#[cfg(feature = "testing")]
mod wakeup_and_surfaces;

use crate::domain_events::config::DomainEventsConfig;
use crate::domain_events::consumer::{DomainEventDispatcher, SubscriptionRegistry};
use crate::domain_events::error::DomainEventError;
use crate::domain_events::relay::OutboxRelay;
use crate::domain_events::service::{DomainEvents, DomainEventsInner};
use crate::domain_events::store::DomainEventStore;
use crate::domain_events::transport::DomainEventTransport;
use crate::domain_events::types::DomainEventEnvelope;
use futures_util::future::BoxFuture;
use kxed_runtime::event::Event;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use tokio::sync::Notify;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct OrderCreated {
    pub order_id: String,
    pub amount_cents: i64,
    pub revoked: bool,
}

impl Event for OrderCreated {
    const NAME: &'static str = "orders.created";
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct PaymentSettled {
    pub payment_id: String,
}

impl Event for PaymentSettled {
    const NAME: &'static str = "payments.settled";
}

/// 可编程成败次数并记录投递信封的测试通道。
pub(super) struct MockTransport {
    fail_remaining: AtomicUsize,
    delivered: Mutex<Vec<DomainEventEnvelope>>,
}

impl MockTransport {
    pub(super) fn new(fail_times: usize) -> Self {
        Self {
            fail_remaining: AtomicUsize::new(fail_times),
            delivered: Mutex::new(Vec::new()),
        }
    }

    pub(super) fn delivered(&self) -> Vec<DomainEventEnvelope> {
        self.delivered.lock().clone()
    }
}

impl DomainEventTransport for MockTransport {
    fn deliver<'a>(
        &'a self,
        envelope: &'a DomainEventEnvelope,
    ) -> BoxFuture<'a, Result<(), DomainEventError>> {
        Box::pin(async move {
            let prev = self
                .fail_remaining
                .try_update(Ordering::SeqCst, Ordering::SeqCst, |v| {
                    if v > 0 { Some(v - 1) } else { None }
                });
            if prev.is_ok() {
                return Err(DomainEventError::Transport("simulated failure".to_owned()));
            }
            self.delivered.lock().push(envelope.clone());
            Ok(())
        })
    }
}

pub(super) fn build_service(
    service_name: &str,
    store: Arc<dyn DomainEventStore>,
    transport: Arc<dyn DomainEventTransport>,
    subscriptions: SubscriptionRegistry,
    config: DomainEventsConfig,
) -> DomainEvents {
    let config = Arc::new(config);
    let wake = Arc::new(Notify::new());
    let relay = Arc::new(OutboxRelay::new(
        Arc::clone(&store),
        Arc::clone(&transport),
        Arc::clone(&config),
        format!("{service_name}-inst"),
        Arc::clone(&wake),
    ));
    let dispatcher = DomainEventDispatcher::new(Arc::clone(&store), Arc::new(subscriptions));
    DomainEvents::new(DomainEventsInner {
        service_name: service_name.to_owned(),
        config,
        store,
        transport,
        dispatcher,
        relay,
        wakeup: crate::outbox::OutboxWakeup::from_notify(wake),
        event_bridges: Arc::default(),
        #[cfg(feature = "domain-events-sql")]
        tables: crate::domain_events::DomainEventTables::default(),
        #[cfg(feature = "domain-events-mesh")]
        mesh: None,
    })
}

#[cfg(all(feature = "domain-events-sql", feature = "seaorm-sqlite"))]
pub(super) async fn sqlite_db() -> sea_orm::DatabaseConnection {
    use crate::domain_events::store::SqlDomainEventStore;
    use sea_orm::{ConnectOptions, Database};

    let mut opts = ConnectOptions::new("sqlite::memory:");
    opts.max_connections(1).min_connections(1);
    let db = Database::connect(opts).await.unwrap();
    SqlDomainEventStore::migrate(&db).await.unwrap();
    db
}
