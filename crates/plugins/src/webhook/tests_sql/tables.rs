use super::sample_record;
use crate::webhook::*;
use std::sync::Arc;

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
            .any(|sql| sql.contains("acme_webhook_outbox_due")
                && sql.contains("status, next_attempt_at_ms, created_at_ms, lease_until_ms")));
        assert!(statements
            .iter()
            .any(|sql| sql.contains("acme_webhook_outbox_owner")));
    }
    let custom_migs = webhook_outbox_migrations_with_tables(custom);
    assert_eq!(custom_migs.len(), 2);
    assert_eq!(
        custom_migs[0].name(),
        "m20261206_000001_acme_webhook_outbox"
    );
    assert_eq!(
        custom_migs[1].name(),
        "m20261220_000008_acme_webhook_outbox_comments"
    );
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
