use super::{MockTransport, OrderCreated, build_service};
use crate::domain_events::AppCtxDomainEvents;
use crate::domain_events::config::DomainEventsConfig;
use crate::domain_events::consumer::SubscriptionRegistry;
use crate::domain_events::error::DomainEventError;
use crate::domain_events::plugin::DomainEventsPlugin;
use crate::domain_events::store::{DomainEventStore, MemoryDomainEventStore};
use crate::domain_events::types::{DomainEventEnvelope, InboxOutcome, VersionedKey};
use kxed_core::plugin::{Plugin, PluginDeclaration, PluginResult, PluginRun};
use kxed_core::testing::PluginHarness;
use kxed_core::{AppCtx, AppErr};
use parking_lot::Mutex;
use std::sync::Arc;

#[derive(Clone, Default)]
struct LateRuntime {
    tag: String,
    seen: Arc<Mutex<Vec<(String, String, i64)>>>,
}

struct LateRuntimePlugin {
    runtime: LateRuntime,
}

impl Plugin for LateRuntimePlugin {
    fn declare(&self, declaration: &mut PluginDeclaration) {
        declaration.after::<DomainEventsPlugin>();
    }

    async fn start(&mut self, ctx: PluginRun) -> PluginResult {
        ctx.provide(self.runtime.clone())?;
        Ok(())
    }
}

fn make_envelope(
    event_id: &str,
    order_id: &str,
    amount_cents: i64,
    schema_version: u32,
    updated_at_ms: i64,
    target_group: &str,
) -> DomainEventEnvelope {
    DomainEventEnvelope {
        event_id: event_id.to_owned(),
        source_service: "gw-orders".to_owned(),
        event_name: "orders.created".to_owned(),
        schema_version,
        idempotency_key: event_id.to_owned(),
        partition_key: order_id.to_owned(),
        entity_key: Some(order_id.to_owned()),
        payload_json: serde_json::to_string(&OrderCreated {
            order_id: order_id.to_owned(),
            amount_cents,
            revoked: false,
        })
        .unwrap(),
        occurred_at_ms: updated_at_ms,
        source_updated_at_ms: updated_at_ms,
        target_consumer_group: Some(target_group.to_owned()),
        replay: false,
        force_override: false,
        request_id: None,
        traceparent: None,
    }
}

#[tokio::test]
async fn plugin_with_subscribe_ctx_and_versioned_ctx_receive_runtime_state() {
    let runtime = LateRuntime {
        tag: "attr-runtime".to_owned(),
        seen: Arc::new(Mutex::new(Vec::new())),
    };
    let plugin = DomainEventsPlugin::new("gw-attr")
        .with_config(DomainEventsConfig {
            enabled: false,
            ..Default::default()
        })
        .with_subscribe_ctx::<OrderCreated, _, _>("plain-ctx", |ctx, evt, _env| async move {
            let rt = ctx
                .state::<LateRuntime>()
                .ok_or_else(|| AppErr::internal("missing LateRuntime"))?;
            rt.seen
                .lock()
                .push((rt.tag.clone(), evt.order_id, evt.amount_cents));
            Ok(())
        })
        .with_subscribe_versioned_ctx::<OrderCreated, _, _, _>(
            "versioned-ctx",
            |evt, env| {
                Some(VersionedKey {
                    entity_key: evt.order_id.clone(),
                    schema_version: env.schema_version,
                    source_updated_at_ms: env.source_updated_at_ms,
                    force_override: evt.revoked || env.force_override,
                })
            },
            |ctx, evt, _env| async move {
                let rt = ctx
                    .state::<LateRuntime>()
                    .ok_or_else(|| AppErr::internal("missing LateRuntime"))?;
                rt.seen
                    .lock()
                    .push((format!("{}:v", rt.tag), evt.order_id, evt.amount_cents));
                Ok(())
            },
        );

    let mut running = PluginHarness::new()
        .plugin(plugin)
        .plugin(LateRuntimePlugin {
            runtime: runtime.clone(),
        })
        .boot()
        .await
        .expect("boot plugins");

    let app_ctx = AppCtx::new(running.app_state());
    let svc = app_ctx.domain_events();

    let out = svc
        .dispatch_inbound(make_envelope("e-1", "ord-1", 100, 1, 1_000, "plain-ctx"))
        .await
        .unwrap();
    assert_eq!(out, vec![InboxOutcome::Processed]);

    let out_v2 = svc
        .dispatch_inbound(make_envelope(
            "e-2",
            "ord-2",
            200,
            1,
            2_000,
            "versioned-ctx",
        ))
        .await
        .unwrap();
    assert_eq!(out_v2, vec![InboxOutcome::Processed]);

    let out_stale = svc
        .dispatch_inbound(make_envelope(
            "e-3",
            "ord-2",
            150,
            1,
            1_500,
            "versioned-ctx",
        ))
        .await
        .unwrap();
    assert_eq!(out_stale, vec![InboxOutcome::StaleIgnored]);

    assert_eq!(
        *runtime.seen.lock(),
        vec![
            ("attr-runtime".to_owned(), "ord-1".to_owned(), 100),
            ("attr-runtime:v".to_owned(), "ord-2".to_owned(), 200),
        ]
    );

    running.shutdown().await.expect("shutdown plugins");
}

#[tokio::test]
async fn subscribe_ctx_without_bound_app_ctx_fails_and_does_not_commit_inbox() {
    let store: Arc<dyn DomainEventStore> = Arc::new(MemoryDomainEventStore::new());
    let mut subs = SubscriptionRegistry::new();
    subs.subscribe_ctx::<OrderCreated, _, _>("unbound-ctx", |_ctx, _evt, _env| async { Ok(()) });

    let svc = build_service(
        "gw-attr",
        Arc::clone(&store),
        Arc::new(MockTransport::new(0)),
        subs,
        DomainEventsConfig::default(),
    );

    let err = svc
        .dispatch_inbound(make_envelope(
            "e-unbound",
            "ord-9",
            99,
            1,
            1_000,
            "unbound-ctx",
        ))
        .await
        .unwrap_err();
    assert!(matches!(
        err,
        DomainEventError::Handler { ref consumer_group, .. } if consumer_group == "unbound-ctx"
    ));
    assert!(
        !store
            .has_inbox_event("unbound-ctx", "gw-orders", "e-unbound")
            .await
            .unwrap()
    );
}

#[cfg(all(feature = "domain-events-sql", feature = "seaorm-sqlite"))]
#[tokio::test]
async fn plugin_with_subscribe_in_tx_ctx_receives_app_ctx_and_rolls_back_on_error() {
    use sea_orm::{ConnectionTrait, Statement};
    use std::sync::atomic::{AtomicBool, Ordering};

    #[derive(Clone)]
    struct TxFlag {
        fail_first: Arc<AtomicBool>,
        label: String,
    }

    struct TxFlagPlugin(TxFlag);
    impl Plugin for TxFlagPlugin {
        fn declare(&self, declaration: &mut PluginDeclaration) {
            declaration.after::<DomainEventsPlugin>();
        }
        async fn start(&mut self, ctx: PluginRun) -> PluginResult {
            ctx.provide(self.0.clone())?;
            Ok(())
        }
    }

    let db = super::sqlite_db().await;
    db.execute_unprepared(
        "CREATE TABLE ctx_biz_rows (event_id TEXT PRIMARY KEY, label TEXT NOT NULL, amount BIGINT NOT NULL)",
    )
    .await
    .unwrap();
    let store: Arc<dyn DomainEventStore> = Arc::new(
        crate::domain_events::store::SqlDomainEventStore::new(db.clone()),
    );
    let flag = TxFlag {
        fail_first: Arc::new(AtomicBool::new(true)),
        label: "tx-ctx-ok".to_owned(),
    };

    let plugin = DomainEventsPlugin::new("gw-attr")
        .with_config(DomainEventsConfig {
            enabled: false,
            ..Default::default()
        })
        .with_store(Arc::clone(&store))
        .with_subscribe_versioned_in_tx_ctx::<OrderCreated, _, _>(
            "tx-ctx",
            |evt, env| {
                Some(VersionedKey {
                    entity_key: evt.order_id.clone(),
                    schema_version: env.schema_version,
                    source_updated_at_ms: env.source_updated_at_ms,
                    force_override: env.force_override,
                })
            },
            |ctx, tx, evt, env| {
                Box::pin(async move {
                    let cfg = ctx
                        .state::<TxFlag>()
                        .ok_or_else(|| AppErr::internal("missing TxFlag"))?;
                    tx.execute_raw(Statement::from_sql_and_values(
                        tx.get_database_backend(),
                        "INSERT INTO ctx_biz_rows (event_id, label, amount) VALUES (?, ?, ?)",
                        vec![
                            env.event_id.into(),
                            cfg.label.clone().into(),
                            evt.amount_cents.into(),
                        ],
                    ))
                    .await
                    .map_err(|err| AppErr::internal(err.to_string()))?;
                    if cfg.fail_first.swap(false, Ordering::SeqCst) {
                        return Err(AppErr::internal("rollback once"));
                    }
                    Ok(())
                })
            },
        );

    let mut running = PluginHarness::new()
        .plugin(plugin)
        .plugin(TxFlagPlugin(flag))
        .boot()
        .await
        .expect("boot plugins");

    let svc = AppCtx::new(running.app_state()).domain_events();

    let env = make_envelope("e-tx-1", "ord-tx-1", 500, 1, 1_000, "tx-ctx");
    assert!(svc.dispatch_inbound(env.clone()).await.is_err());

    let count_after_fail: i64 = db
        .query_one_raw(Statement::from_string(
            db.get_database_backend(),
            "SELECT COUNT(*) FROM ctx_biz_rows".to_owned(),
        ))
        .await
        .unwrap()
        .unwrap()
        .try_get_by_index(0)
        .unwrap();
    assert_eq!(count_after_fail, 0);

    let out = svc.dispatch_inbound(env).await.unwrap();
    assert_eq!(out, vec![InboxOutcome::Processed]);
    let row = db
        .query_one_raw(Statement::from_string(
            db.get_database_backend(),
            "SELECT label, amount FROM ctx_biz_rows WHERE event_id = 'e-tx-1'".to_owned(),
        ))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(row.try_get_by_index::<String>(0).unwrap(), "tx-ctx-ok");
    assert_eq!(row.try_get_by_index::<i64>(1).unwrap(), 500);

    running.shutdown().await.expect("shutdown plugins");
}
