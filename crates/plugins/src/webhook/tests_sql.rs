use super::tests::ScriptedTransport;
use super::*;
use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::Duration;

fn sample_record(id: &str, now_ms: i64) -> WebhookOutboxRecord {
    WebhookOutboxRecord {
        id: id.to_owned(),
        url: format!("https://hooks.example.com/{id}"),
        event_type: "order.created".to_owned(),
        payload: br#"{"ok":true}"#.to_vec(),
        headers_masked: Default::default(),
        status: WebhookDeliveryStatus::Pending,
        attempts: 0,
        next_attempt_at_ms: now_ms,
        last_status_code: None,
        last_error: None,
        attempt_history: Vec::new(),
        created_at_ms: now_ms,
        updated_at_ms: now_ms,
        request_id: None,
        traceparent: None,
    }
}

#[tokio::test]
async fn sql_webhook_outbox_store_persists_and_delivers() {
    let db = sea_orm::Database::connect("sqlite::memory:").await.unwrap();
    SqlWebhookOutboxStore::migrate(&db).await.unwrap();
    let store = SqlWebhookOutboxStore::new(db);
    let transport = Arc::new(ScriptedTransport::new(vec![
        Err(WebhookTransportError::retryable(Some(503), "busy")),
        Ok(WebhookDeliveryResponse { status: 200 }),
    ]));
    let signer = WebhookSigner::new("sql_webhook_secret").unwrap();
    let outbox = SignedWebhookOutbox::new(store, transport, signer);

    let id = outbox
        .enqueue(
            WebhookEnqueueRequest::new(
                "https://hooks.example.com/sql",
                "order.created",
                br#"{"sql":true}"#.to_vec(),
            )
            .with_header("Authorization", "Bearer top_secret_value")
            .with_header("X-Tenant", "t_01"),
        )
        .await
        .unwrap();

    let rec = outbox.store().get(&id).await.unwrap().unwrap();
    assert_eq!(
        rec.headers_masked.get("authorization").map(String::as_str),
        Some(REDACTED_HEADER_VALUE)
    );
    outbox.drain_once_at(rec.created_at_ms).await.unwrap();
    let retrying = outbox.store().get(&id).await.unwrap().unwrap();
    assert_eq!(retrying.status, WebhookDeliveryStatus::Pending);
    assert_eq!(retrying.attempts, 1);

    outbox
        .drain_once_at(retrying.next_attempt_at_ms)
        .await
        .unwrap();
    let done = outbox.store().get(&id).await.unwrap().unwrap();
    assert_eq!(done.status, WebhookDeliveryStatus::Delivered);
    assert_eq!(done.attempts, 2);
    assert_eq!(done.attempt_history.len(), 2);
}

#[tokio::test]
async fn sql_webhook_outbox_multi_instance_claims_are_mutually_exclusive() {
    let db = sea_orm::Database::connect("sqlite::memory:").await.unwrap();
    SqlWebhookOutboxStore::migrate(&db).await.unwrap();
    let store_a = SqlWebhookOutboxStore::new(db.clone())
        .with_lease_owner("replica-a")
        .with_lease_duration(Duration::from_secs(30));
    let store_b = SqlWebhookOutboxStore::new(db)
        .with_lease_owner("replica-b")
        .with_lease_duration(Duration::from_secs(30));

    let now_ms = 1_700_000_000_000;
    for idx in 0..3 {
        store_a
            .enqueue(sample_record(&format!("wh_seq_{idx}"), now_ms + idx))
            .await
            .unwrap();
    }

    let claimed_a = store_a.claim_due(now_ms + 10, 2).await.unwrap();
    let claimed_b = store_b.claim_due(now_ms + 10, 2).await.unwrap();
    let claimed_c = store_b.claim_due(now_ms + 10, 2).await.unwrap();

    assert_eq!(claimed_a.len(), 2);
    assert_eq!(claimed_b.len(), 1);
    assert!(claimed_c.is_empty());

    let ids_a: BTreeSet<String> = claimed_a.into_iter().map(|r| r.id).collect();
    let ids_b: BTreeSet<String> = claimed_b.into_iter().map(|r| r.id).collect();
    assert!(ids_a.is_disjoint(&ids_b));
    assert_eq!(ids_a.len() + ids_b.len(), 3);

    for idx in 0..6 {
        store_a
            .enqueue(sample_record(&format!("wh_race_{idx}"), now_ms + 100 + idx))
            .await
            .unwrap();
    }
    let (race_a, race_b) = tokio::join!(
        store_a.claim_due(now_ms + 200, 6),
        store_b.claim_due(now_ms + 200, 6)
    );
    let race_a = race_a.unwrap();
    let race_b = race_b.unwrap();
    let race_ids_a: BTreeSet<String> = race_a.into_iter().map(|r| r.id).collect();
    let race_ids_b: BTreeSet<String> = race_b.into_iter().map(|r| r.id).collect();
    assert!(race_ids_a.is_disjoint(&race_ids_b));
    assert_eq!(race_ids_a.len() + race_ids_b.len(), 6);
}

#[tokio::test]
async fn sql_webhook_outbox_expired_lease_is_reclaimed_by_other_instance() {
    let db = sea_orm::Database::connect("sqlite::memory:").await.unwrap();
    SqlWebhookOutboxStore::migrate(&db).await.unwrap();
    let store_a = SqlWebhookOutboxStore::new(db.clone())
        .with_lease_owner("replica-a")
        .with_lease_duration(Duration::from_millis(5_000));
    let store_b = SqlWebhookOutboxStore::new(db)
        .with_lease_owner("replica-b")
        .with_lease_duration(Duration::from_millis(5_000));

    let t0 = 1_700_000_001_000;
    store_a
        .enqueue(sample_record("wh_expire_1", t0))
        .await
        .unwrap();

    // replica-a 认领后模拟崩溃（未结算）
    let first = store_a.claim_due(t0, 4).await.unwrap();
    assert_eq!(first.len(), 1);
    assert_eq!(first[0].id, "wh_expire_1");

    // 租约尚未到期前，replica-b 不可重复认领
    let before_expiry = store_b.claim_due(t0 + 4_999, 4).await.unwrap();
    assert!(before_expiry.is_empty());

    // 租约到期后，replica-b 成功回收并完成投递
    let reclaimed = store_b.claim_due(t0 + 5_000, 4).await.unwrap();
    assert_eq!(reclaimed.len(), 1);
    assert_eq!(reclaimed[0].id, "wh_expire_1");

    store_b
        .mark_delivered(
            "wh_expire_1",
            WebhookAttemptRecord {
                attempt: 1,
                attempted_at_ms: t0 + 5_001,
                status_code: Some(200),
                error: None,
                request_headers_masked: Default::default(),
                next_retry_at_ms: None,
            },
        )
        .await
        .unwrap();

    let after_done = store_a.claim_due(t0 + 20_000, 4).await.unwrap();
    assert!(after_done.is_empty());
    let done = store_b.get("wh_expire_1").await.unwrap().unwrap();
    assert_eq!(done.status, WebhookDeliveryStatus::Delivered);
}

#[tokio::test]
async fn single_clean_webhook_outbox_migration_includes_lease_and_trace_columns() {
    use sea_orm::{ConnectOptions, Database};
    use sea_orm_migration::{MigrationTrait, MigratorTrait};

    struct CleanMigrator;
    impl MigratorTrait for CleanMigrator {
        fn migrations() -> Vec<Box<dyn MigrationTrait>> {
            webhook_outbox_migrations()
        }
    }

    assert_eq!(webhook_outbox_migrations().len(), 1);
    assert_eq!(
        webhook_outbox_migrations()[0].name(),
        "m20261206_000001_kxed_webhook_outbox"
    );

    let mut opts = ConnectOptions::new("sqlite::memory:");
    opts.max_connections(1).min_connections(1);
    let db = Database::connect(opts).await.unwrap();

    CleanMigrator::up(&db, None).await.unwrap();

    let store = SqlWebhookOutboxStore::new(db);
    let mut rec = sample_record("wh_trace_1", 1_700_000_002_000);
    rec.request_id = Some("req-wh-01".to_owned());
    rec.traceparent = Some("00-0af7651916cd43dd8448eb211c80319c-b7ad6b7169203331-01".to_owned());
    store.enqueue(rec.clone()).await.unwrap();

    let loaded = store.get("wh_trace_1").await.unwrap().unwrap();
    assert_eq!(loaded.request_id, rec.request_id);
    assert_eq!(loaded.traceparent, rec.traceparent);

    let claimed = store.claim_due(1_700_000_002_000, 4).await.unwrap();
    assert_eq!(claimed.len(), 1);
    assert_eq!(claimed[0].id, "wh_trace_1");
}

#[test]
fn webhook_tables_validation_and_dialect_ddl() {
    use crate::seaorm::SqlDialect;

    assert_eq!(WebhookTables::default().outbox, "kxed_webhook_outbox");
    assert_eq!(
        WebhookTables::with_prefix("app").unwrap().outbox,
        "app_webhook_outbox"
    );
    assert_eq!(
        WebhookTables::with_prefix("app_").unwrap().outbox,
        "app_webhook_outbox"
    );
    assert!(WebhookTables::with_prefix("").is_err());
    assert!(WebhookTables::new("").is_err());
    assert!(WebhookTables::new("1bad").is_err());
    assert!(WebhookTables::new("bad;drop").is_err());
    assert!(WebhookTables::new("a".repeat(64)).is_err());

    let custom = WebhookTables::with_prefix("acme").unwrap();
    for dialect in [
        SqlDialect::Sqlite,
        SqlDialect::Postgres,
        SqlDialect::MySql,
        SqlDialect::TiDb,
    ] {
        let statements = sql_schema::create_statements(dialect, &custom);
        assert!(statements
            .iter()
            .any(|sql| sql.contains("acme_webhook_outbox")));
        assert!(statements
            .iter()
            .any(|sql| sql.contains("acme_webhook_outbox_due")));
        assert!(statements
            .iter()
            .any(|sql| sql.contains("acme_webhook_outbox_owner")));
    }
    let custom_migs = webhook_outbox_migrations_with_tables(custom);
    assert_eq!(custom_migs.len(), 1);
    assert_eq!(custom_migs[0].name(), "m20261206_000001_acme_webhook_outbox");
}

#[tokio::test]
async fn sql_webhook_outbox_store_works_with_custom_table_prefix() {
    use sea_orm::ConnectionTrait;

    let db = sea_orm::Database::connect("sqlite::memory:").await.unwrap();
    let tables = WebhookTables::with_prefix("custom_app").unwrap();
    SqlWebhookOutboxStore::migrate_with_tables(&db, &tables)
        .await
        .unwrap();
    SqlWebhookOutboxStore::migrate_with_tables(&db, &tables)
        .await
        .unwrap();

    assert!(db
        .execute_unprepared("SELECT 1 FROM kxed_webhook_outbox LIMIT 1")
        .await
        .is_err());
    assert!(db
        .execute_unprepared("SELECT 1 FROM custom_app_webhook_outbox LIMIT 1")
        .await
        .is_ok());

    let store = SqlWebhookOutboxStore::new(db)
        .with_tables(tables.clone())
        .unwrap();
    assert_eq!(store.tables(), &tables);

    let now_ms = 1_700_000_005_000;
    store
        .enqueue(sample_record("wh_custom_1", now_ms))
        .await
        .unwrap();
    let claimed = store.claim_due(now_ms, 4).await.unwrap();
    assert_eq!(claimed.len(), 1);
    assert_eq!(claimed[0].id, "wh_custom_1");
    store
        .mark_delivered(
            "wh_custom_1",
            WebhookAttemptRecord {
                attempt: 1,
                attempted_at_ms: now_ms + 10,
                status_code: Some(200),
                error: None,
                request_headers_masked: Default::default(),
                next_retry_at_ms: None,
            },
        )
        .await
        .unwrap();
    let done = store.get("wh_custom_1").await.unwrap().unwrap();
    assert_eq!(done.status, WebhookDeliveryStatus::Delivered);
}

#[tokio::test]
async fn webhook_plugin_prefers_custom_store_and_honors_custom_table_prefix() {
    use kxed_core::plugin::PluginManager;
    use kxed_core::{ConfigLoader, ProcessTopology};
    use sea_orm::ConnectionTrait;

    // 1) 自定义 store 优先使用，即使 AppState 中已有数据库连接也跳过 SQL 建表。
    let db = sea_orm::Database::connect("sqlite::memory:").await.unwrap();
    let custom = Arc::new(MemoryWebhookOutboxStore::new());
    custom
        .enqueue(sample_record("wh_mem_1", 1_700_000_000_000))
        .await
        .unwrap();

    let repo = ConfigLoader::testing().load().unwrap();
    let mut manager = PluginManager::new();
    manager.provide_framework_state(repo).unwrap();
    manager
        .provide_framework_state(ProcessTopology::single_process())
        .unwrap();
    manager.provide_framework_state(db.clone()).unwrap();
    manager
        .register(WebhookPlugin::new().with_store(custom.clone()))
        .unwrap();
    manager.boot().await.unwrap();

    let resolved = manager
        .app_state()
        .get::<Arc<dyn WebhookOutboxStore>>()
        .expect("WebhookPlugin must provide WebhookOutboxStore");
    assert!(resolved.get("wh_mem_1").await.unwrap().is_some());
    assert!(db
        .execute_unprepared("SELECT 1 FROM kxed_webhook_outbox LIMIT 1")
        .await
        .is_err());
    manager.shutdown().await.unwrap();

    // 2) 配置 with_table_prefix 时启动按自定义表名建表并装配 SqlWebhookOutboxStore。
    let db2 = sea_orm::Database::connect("sqlite::memory:").await.unwrap();
    let repo2 = ConfigLoader::testing().load().unwrap();
    let mut manager2 = PluginManager::new();
    manager2.provide_framework_state(repo2).unwrap();
    manager2
        .provide_framework_state(ProcessTopology::single_process())
        .unwrap();
    manager2.provide_framework_state(db2.clone()).unwrap();
    manager2
        .register(WebhookPlugin::new().with_table_prefix("tenant_y"))
        .unwrap();
    manager2.boot().await.unwrap();

    let resolved2 = manager2
        .app_state()
        .get::<Arc<dyn WebhookOutboxStore>>()
        .expect("WebhookPlugin must provide SqlWebhookOutboxStore");
    resolved2
        .enqueue(sample_record("wh_tenant_1", 1_700_000_010_000))
        .await
        .unwrap();
    assert!(resolved2.get("wh_tenant_1").await.unwrap().is_some());
    assert!(db2
        .execute_unprepared("SELECT 1 FROM tenant_y_webhook_outbox LIMIT 1")
        .await
        .is_ok());
    assert!(db2
        .execute_unprepared("SELECT 1 FROM kxed_webhook_outbox LIMIT 1")
        .await
        .is_err());
    manager2.shutdown().await.unwrap();

    // 3) 非法前缀在 check_config 阶段拒绝。
    let invalid_repo = ConfigLoader::testing().load().unwrap();
    let probe = kxed_core::plugin::ProcessLocalProbe::new(invalid_repo, Vec::new());
    let err = kxed_core::plugin::Plugin::check_config(
        &WebhookPlugin::new().with_table_prefix("bad;drop"),
        &probe,
    )
    .expect_err("invalid table prefix must fail check_config");
    assert!(err.to_string().contains("invalid SQL table identifier"));
}
