use super::{MockTransport, OrderCreated, build_service};
use crate::domain_events::config::DomainEventsConfig;
use crate::domain_events::consumer::SubscriptionRegistry;
use crate::domain_events::store::{DomainEventStore, SqlDomainEventStore};
use crate::domain_events::types::{DomainEventEnvelope, InboxOutcome, VersionedKey};
use kxed_core::AppErr;
use sea_orm::{ConnectOptions, ConnectionTrait, Database, DatabaseConnection, Statement};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use tokio::sync::Barrier;

async fn sqlite_concurrent_db() -> (DatabaseConnection, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("inbox_tx_concurrency.sqlite");
    let url = format!("sqlite://{}?mode=rwc", db_path.display());
    let mut opts = ConnectOptions::new(url);
    opts.max_connections(4).min_connections(1);
    let db = Database::connect(opts).await.unwrap();
    db.execute_unprepared("PRAGMA journal_mode = WAL; PRAGMA busy_timeout = 5000;")
        .await
        .unwrap();
    SqlDomainEventStore::migrate(&db).await.unwrap();
    db.execute_unprepared(
        "CREATE TABLE biz_writes (id INTEGER PRIMARY KEY AUTOINCREMENT, event_id TEXT NOT NULL, entity_key TEXT NOT NULL, amount_cents BIGINT NOT NULL)",
    )
    .await
    .unwrap();
    db.execute_unprepared(
        "CREATE TABLE order_state (entity_key TEXT PRIMARY KEY, amount_cents BIGINT NOT NULL, schema_version INT NOT NULL, source_updated_at_ms BIGINT NOT NULL)",
    )
    .await
    .unwrap();
    (db, dir)
}

fn make_order_envelope(
    event_id: &str,
    entity_key: &str,
    amount_cents: i64,
    schema_version: u32,
    source_updated_at_ms: i64,
    revoked: bool,
) -> DomainEventEnvelope {
    DomainEventEnvelope {
        event_id: event_id.to_owned(),
        source_service: "gw-orders".to_owned(),
        event_name: "orders.created".to_owned(),
        schema_version,
        idempotency_key: event_id.to_owned(),
        partition_key: entity_key.to_owned(),
        entity_key: Some(entity_key.to_owned()),
        payload_json: serde_json::to_string(&OrderCreated {
            order_id: entity_key.to_owned(),
            amount_cents,
            revoked,
        })
        .unwrap(),
        occurred_at_ms: source_updated_at_ms,
        source_updated_at_ms,
        target_consumer_group: Some("billing-tx".to_owned()),
        replay: false,
        force_override: revoked,
        request_id: None,
        traceparent: None,
    }
}

async fn count_rows(db: &DatabaseConnection, table: &str) -> i64 {
    db.query_one_raw(Statement::from_string(
        db.get_database_backend(),
        format!("SELECT COUNT(*) FROM {table}"),
    ))
    .await
    .unwrap()
    .unwrap()
    .try_get_by_index(0)
    .unwrap()
}

#[tokio::test]
async fn sqlite_concurrent_same_key_inbox_tx_writes_business_table_strictly_once() {
    let (db, _dir) = sqlite_concurrent_db().await;
    let store = Arc::new(SqlDomainEventStore::new(db.clone()));

    let mut subs = SubscriptionRegistry::new();
    subs.subscribe_versioned_in_tx::<OrderCreated, _, _>(
        "billing-tx",
        |evt, env| {
            Some(VersionedKey {
                entity_key: evt.order_id.clone(),
                schema_version: env.schema_version,
                source_updated_at_ms: env.source_updated_at_ms,
                force_override: evt.revoked || env.force_override,
            })
        },
        |tx, evt, env| {
            Box::pin(async move {
                let backend = tx.get_database_backend();
                tx.execute_raw(Statement::from_sql_and_values(
                    backend,
                    "INSERT INTO biz_writes (event_id, entity_key, amount_cents) VALUES (?, ?, ?)",
                    vec![
                        env.event_id.into(),
                        evt.order_id.clone().into(),
                        evt.amount_cents.into(),
                    ],
                ))
                .await
                .map_err(|err| AppErr::internal(err.to_string()))?;
                tx.execute_raw(Statement::from_sql_and_values(
                    backend,
                    "INSERT INTO order_state (entity_key, amount_cents, schema_version, source_updated_at_ms) \
                     VALUES (?, ?, ?, ?) \
                     ON CONFLICT(entity_key) DO UPDATE SET \
                     amount_cents = excluded.amount_cents, \
                     schema_version = excluded.schema_version, \
                     source_updated_at_ms = excluded.source_updated_at_ms",
                    vec![
                        evt.order_id.into(),
                        evt.amount_cents.into(),
                        i32::try_from(env.schema_version).unwrap().into(),
                        env.source_updated_at_ms.into(),
                    ],
                ))
                .await
                .map_err(|err| AppErr::internal(err.to_string()))?;
                Ok(())
            })
        },
    );

    let svc = build_service(
        "gw-billing",
        Arc::clone(&store) as Arc<dyn DomainEventStore>,
        Arc::new(MockTransport::new(0)),
        subs,
        DomainEventsConfig::default(),
    );

    // 1. 12 路并发投递同一业务键与同一 event_id：业务表严格写 1 次，Inbox 仅 1 行。
    let workers = 12;
    let barrier = Arc::new(Barrier::new(workers));
    let env = make_order_envelope("evt-dup-1", "ord-concurrent", 1200, 1, 1_000, false);
    let mut handles = Vec::with_capacity(workers);
    for _ in 0..workers {
        let svc = svc.clone();
        let barrier = Arc::clone(&barrier);
        let env = env.clone();
        handles.push(tokio::spawn(async move {
            barrier.wait().await;
            svc.dispatch_inbound(env).await.unwrap()
        }));
    }
    let mut processed = 0;
    let mut skipped = 0;
    for handle in handles {
        let out = handle.await.unwrap();
        assert_eq!(out.len(), 1);
        match out[0] {
            InboxOutcome::Processed => processed += 1,
            InboxOutcome::DuplicateSkipped => skipped += 1,
            InboxOutcome::StaleIgnored => panic!("unexpected stale outcome"),
        }
    }
    assert_eq!(processed, 1);
    assert_eq!(skipped, workers - 1);
    assert_eq!(count_rows(&db, "biz_writes").await, 1);
    assert_eq!(count_rows(&db, "kxed_domain_inbox").await, 1);

    // 2. 并发乱序投递同一业务键的新旧版本，最终按权威水位收敛到最高版本 (v3, ts=1500)。
    let versions = vec![
        make_order_envelope("evt-v1-old", "ord-concurrent", 900, 1, 500, false),
        make_order_envelope("evt-v2-mid", "ord-concurrent", 2200, 2, 2_000, false),
        make_order_envelope("evt-v3-top", "ord-concurrent", 3300, 3, 1_500, false),
        make_order_envelope("evt-v2-stale", "ord-concurrent", 2100, 2, 1_800, false),
    ];
    let ver_barrier = Arc::new(Barrier::new(versions.len()));
    let mut ver_handles = Vec::with_capacity(versions.len());
    for item in versions {
        let svc = svc.clone();
        let barrier = Arc::clone(&ver_barrier);
        ver_handles.push(tokio::spawn(async move {
            barrier.wait().await;
            svc.dispatch_inbound(item).await.unwrap()
        }));
    }
    for handle in ver_handles {
        let _ = handle.await.unwrap();
    }

    let state_row = db
        .query_one_raw(Statement::from_sql_and_values(
            db.get_database_backend(),
            "SELECT amount_cents, schema_version, source_updated_at_ms FROM order_state WHERE entity_key = ?",
            vec!["ord-concurrent".into()],
        ))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(state_row.try_get_by_index::<i64>(0).unwrap(), 3300);
    assert_eq!(state_row.try_get_by_index::<i32>(1).unwrap(), 3);
    assert_eq!(state_row.try_get_by_index::<i64>(2).unwrap(), 1_500);

    let wm = store
        .get_watermark("billing-tx", "ord-concurrent")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(wm.schema_version, 3);
    assert_eq!(wm.source_updated_at_ms, 1_500);

    // 落后于水位的旧事件被忽略，不写业务表。
    let writes_before = count_rows(&db, "biz_writes").await;
    let stale_out = svc
        .dispatch_inbound(make_order_envelope(
            "evt-after-stale",
            "ord-concurrent",
            777,
            2,
            9_999,
            false,
        ))
        .await
        .unwrap();
    assert_eq!(stale_out, vec![InboxOutcome::StaleIgnored]);
    assert_eq!(count_rows(&db, "biz_writes").await, writes_before);

    // 显式撤销 force_override 可覆盖旧水位。
    let revoke_out = svc
        .dispatch_inbound(make_order_envelope(
            "evt-force-revoke",
            "ord-concurrent",
            0,
            1,
            100,
            true,
        ))
        .await
        .unwrap();
    assert_eq!(revoke_out, vec![InboxOutcome::Processed]);
    let revoked_amount: i64 = db
        .query_one_raw(Statement::from_sql_and_values(
            db.get_database_backend(),
            "SELECT amount_cents FROM order_state WHERE entity_key = ?",
            vec!["ord-concurrent".into()],
        ))
        .await
        .unwrap()
        .unwrap()
        .try_get_by_index(0)
        .unwrap();
    assert_eq!(revoked_amount, 0);
}

#[tokio::test]
async fn sqlite_inbox_tx_rollback_on_business_failure_allows_clean_retry() {
    let (db, _dir) = sqlite_concurrent_db().await;
    let store = SqlDomainEventStore::new(db.clone());
    let fail_once = Arc::new(AtomicBool::new(true));
    let env = make_order_envelope("evt-rb-1", "ord-rb", 450, 1, 2_000, false);
    let vk = Some(VersionedKey {
        entity_key: "ord-rb".to_owned(),
        schema_version: 1,
        source_updated_at_ms: 2_000,
        force_override: false,
    });

    // 首次业务写后抛错：业务表、Inbox、Watermark 整事务原子回滚。
    let fail_flag = Arc::clone(&fail_once);
    let err = store
        .execute_inbox_tx("billing-tx", &env, vk.clone(), move |tx| {
            Box::pin(async move {
                tx.execute_raw(Statement::from_sql_and_values(
                    tx.get_database_backend(),
                    "INSERT INTO biz_writes (event_id, entity_key, amount_cents) VALUES (?, ?, ?)",
                    vec!["evt-rb-1".into(), "ord-rb".into(), 450_i64.into()],
                ))
                .await
                .map_err(|e| AppErr::internal(e.to_string()))?;
                if fail_flag.swap(false, Ordering::SeqCst) {
                    return Err(AppErr::internal("simulated business tx failure"));
                }
                Ok(())
            })
        })
        .await
        .unwrap_err();
    assert!(matches!(
        err,
        crate::domain_events::error::DomainEventError::Handler {
            ref consumer_group,
            ..
        } if consumer_group == "billing-tx"
    ));
    assert_eq!(count_rows(&db, "biz_writes").await, 0);
    assert_eq!(count_rows(&db, "kxed_domain_inbox").await, 0);
    assert!(
        store
            .get_watermark("billing-tx", "ord-rb")
            .await
            .unwrap()
            .is_none()
    );

    // 重试同一事件成功落库，再次重放返回 DuplicateSkipped。
    let outcome = store
        .execute_inbox_tx("billing-tx", &env, vk.clone(), |tx| {
            Box::pin(async move {
                tx.execute_raw(Statement::from_sql_and_values(
                    tx.get_database_backend(),
                    "INSERT INTO biz_writes (event_id, entity_key, amount_cents) VALUES (?, ?, ?)",
                    vec!["evt-rb-1".into(), "ord-rb".into(), 450_i64.into()],
                ))
                .await
                .map_err(|e| AppErr::internal(e.to_string()))?;
                Ok(())
            })
        })
        .await
        .unwrap();
    assert_eq!(outcome, InboxOutcome::Processed);
    assert_eq!(count_rows(&db, "biz_writes").await, 1);
    assert_eq!(count_rows(&db, "kxed_domain_inbox").await, 1);
    assert!(
        store
            .get_watermark("billing-tx", "ord-rb")
            .await
            .unwrap()
            .is_some()
    );

    let dup = store
        .execute_inbox_tx("billing-tx", &env, vk, |_tx| Box::pin(async { Ok(()) }))
        .await
        .unwrap();
    assert_eq!(dup, InboxOutcome::DuplicateSkipped);
    assert_eq!(count_rows(&db, "biz_writes").await, 1);
}

#[tokio::test]
async fn inbox_retries_preserve_the_watermark_and_business_rows_per_group() {
    use super::{DomainEventDispatcher, DomainEventError};
    use crate::proptest_support::Rng;
    use std::collections::HashMap;

    let (db, _dir) = sqlite_concurrent_db().await;
    let store = Arc::new(SqlDomainEventStore::new(db.clone()));
    let mut subs = SubscriptionRegistry::new();
    let abort = Arc::new(AtomicBool::new(false));
    let groups = ["billing", "stock"];
    for group in groups {
        let fail = abort.clone();
        subs.subscribe_versioned_in_tx::<OrderCreated, _, _>(
            group,
            |order, env| Some(VersionedKey {
                entity_key: order.order_id.clone(),
                schema_version: env.schema_version,
                source_updated_at_ms: env.source_updated_at_ms,
                force_override: env.force_override,
            }),
            move |tx, order, env| {
                let stop = fail.load(Ordering::Relaxed);
                Box::pin(async move {
                    tx.execute_raw(Statement::from_sql_and_values(
                        tx.get_database_backend(),
                        "INSERT INTO biz_writes (event_id, entity_key, amount_cents) VALUES (?, ?, ?)",
                        [env.event_id.into(), order.order_id.into(), order.amount_cents.into()],
                    )).await.map_err(|err| AppErr::internal(err.to_string()))?;
                    if stop { return Err(AppErr::internal("retry after business write")); }
                    Ok(())
                })
            },
        );
    }
    let consumer = DomainEventDispatcher::new(store.clone(), Arc::new(subs));
    let offline = DomainEventDispatcher::new(store.clone(), Arc::new(SubscriptionRegistry::new()));
    let mut model = HashMap::new();
    let mut writes = 0;
    let mut rng = Rng::new(0x39ff_4947);
    for index in 0..32 {
        let key = *rng.choose(&["order-a", "order-b", "order-c"]);
        let version = (rng.range(1, 3) as u32, rng.range(1, 5) as i64);
        let force = rng.usize(5) == 0;
        let mut env = make_order_envelope(
            &format!("evt-{index}"),
            key,
            index,
            version.0,
            version.1,
            force,
        );
        for group in groups {
            env.target_consumer_group = Some(group.to_owned());
            assert!(matches!(offline.dispatch(env.clone()).await,
                Err(DomainEventError::ConsumerGroupNotFound { consumer_group, .. }) if consumer_group == group));
            let old = model.get(&(group, key)).copied();
            let expected = if !force && old.is_some_and(|prev| version < prev) {
                InboxOutcome::StaleIgnored
            } else {
                abort.store(true, Ordering::Relaxed);
                assert!(matches!(
                    consumer.dispatch(env.clone()).await,
                    Err(DomainEventError::Handler { .. })
                ));
                abort.store(false, Ordering::Relaxed);
                assert_eq!(count_rows(&db, "biz_writes").await, writes);
                let mark = store.get_watermark(group, key).await.unwrap();
                assert_eq!(
                    mark.map(|v| (v.schema_version, v.source_updated_at_ms)),
                    old
                );
                assert!(
                    !store
                        .has_inbox_event(group, &env.source_service, &env.event_id)
                        .await
                        .unwrap()
                );
                model.insert((group, key), version);
                writes += 1;
                InboxOutcome::Processed
            };
            assert_eq!(
                consumer.dispatch(env.clone()).await.unwrap(),
                [expected],
                "{env:?}"
            );
            for source in [&consumer, &offline] {
                assert_eq!(
                    source.dispatch(env.clone()).await.unwrap(),
                    [InboxOutcome::DuplicateSkipped]
                );
            }
            assert_eq!(count_rows(&db, "biz_writes").await, writes);
            let mark = store.get_watermark(group, key).await.unwrap().unwrap();
            assert_eq!(
                (mark.schema_version, mark.source_updated_at_ms),
                model[&(group, key)]
            );
        }
    }
}
