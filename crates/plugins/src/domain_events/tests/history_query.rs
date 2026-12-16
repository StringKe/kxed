use super::{build_service, MockTransport, OrderCreated, PaymentSettled};
use crate::domain_events::config::DomainEventsConfig;
use crate::domain_events::consumer::SubscriptionRegistry;
use crate::domain_events::error::DomainEventError;
use crate::domain_events::history::{OutboxHistoryQuery, MAX_HISTORY_QUERY_LIMIT};
use crate::domain_events::plugin::DomainEventsPlugin;
use crate::domain_events::store::{DomainEventStore, MemoryDomainEventStore};
use crate::domain_events::types::{OutboxMeta, OutboxStatus};
use crate::domain_events::AppCtxDomainEvents;
use kxed_core::testing::PluginHarness;
use kxed_core::AppCtx;
use std::sync::Arc;
use std::time::Duration;

async fn assert_history_query_contract(store: Arc<dyn DomainEventStore>) {
    let transport = Arc::new(MockTransport::new(0));
    let svc = build_service(
        "gw-igaming",
        Arc::clone(&store),
        Arc::clone(&transport) as Arc<dyn crate::domain_events::DomainEventTransport>,
        SubscriptionRegistry::new(),
        DomainEventsConfig {
            max_attempts: 2,
            ..Default::default()
        },
    );

    let items = [
        ("evt-1", "wg:site_3695:1001", 1_000),
        ("evt-2", "wg:site_3695:1002", 2_000),
        ("evt-3", "wg:site_3695:1003", 2_000),
        ("evt-4", "wg:siteX3695:1004", 2_000),
        ("evt-5", "wg:site_3695:1005", 3_000),
    ];
    for (event_id, entity_key, ts) in items {
        svc.emit_with(
            &OrderCreated {
                order_id: entity_key.to_owned(),
                amount_cents: ts,
                revoked: false,
            },
            OutboxMeta {
                event_id: Some(event_id.to_owned()),
                entity_key: Some(entity_key.to_owned()),
                occurred_at_ms: Some(ts),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    }
    svc.emit_with(
        &PaymentSettled {
            payment_id: "pay-ignore".to_owned(),
        },
        OutboxMeta {
            event_id: Some("evt-pay".to_owned()),
            entity_key: Some("wg:site_3695:pay".to_owned()),
            occurred_at_ms: Some(2_000),
            ..Default::default()
        },
    )
    .await
    .unwrap();

    // 先全部投递成 sent。
    let tick = svc
        .drain_once_at(kxed_utils::time::now_unix_ms_i64() + 10_000)
        .await
        .unwrap();
    assert_eq!(tick.sent, 6);

    // 再写一条死信记录用于验证 include_dead_letter。
    let dlq_svc = build_service(
        "gw-igaming",
        Arc::clone(&store),
        Arc::new(MockTransport::new(10)),
        SubscriptionRegistry::new(),
        DomainEventsConfig {
            max_attempts: 1,
            ..Default::default()
        },
    );
    dlq_svc
        .emit_with(
            &OrderCreated {
                order_id: "wg:site_3695:dead".to_owned(),
                amount_cents: 999,
                revoked: false,
            },
            OutboxMeta {
                event_id: Some("evt-dead".to_owned()),
                entity_key: Some("wg:site_3695:dead".to_owned()),
                occurred_at_ms: Some(2_500),
                max_attempts: Some(1),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    let dlq_tick = dlq_svc
        .drain_once_at(kxed_utils::time::now_unix_ms_i64() + 20_000)
        .await
        .unwrap();
    assert_eq!(dlq_tick.dead_lettered, 1);

    // 1. 验证半开时间区间 [1000, 3000)、entity_key 前缀下划线转义（不误匹配 siteX3695）与游标翻页。
    let mut cursor = None;
    let mut collected = Vec::new();
    let mut pages = 0;
    loop {
        let page = svc
            .query_history(OutboxHistoryQuery {
                event_name: "orders.created".to_owned(),
                from_occurred_at_ms: Some(1_000),
                to_occurred_at_ms: Some(3_000),
                entity_key_prefixes: vec!["wg:site_3695:".to_owned()],
                cursor,
                limit: Some(2),
                ..Default::default()
            })
            .await
            .unwrap();
        pages += 1;
        collected.extend(page.items.into_iter().map(|r| r.event_id));
        if !page.has_more {
            assert!(page.next_cursor.is_none());
            break;
        }
        cursor = page.next_cursor;
        assert!(cursor.is_some());
    }
    assert_eq!(pages, 2);
    assert_eq!(collected, vec!["evt-1", "evt-2", "evt-3"]);

    // 2. 开启 include_dead_letter 后返回死信事件。
    let with_dlq = svc
        .query_history(OutboxHistoryQuery {
            event_name: "orders.created".to_owned(),
            include_dead_letter: true,
            from_occurred_at_ms: Some(1_000),
            to_occurred_at_ms: Some(3_000),
            entity_key_prefixes: vec!["wg:site_3695:".to_owned()],
            limit: Some(10),
            ..Default::default()
        })
        .await
        .unwrap();
    let ids: Vec<&str> = with_dlq.items.iter().map(|r| r.event_id.as_str()).collect();
    assert_eq!(ids, vec!["evt-1", "evt-2", "evt-3", "evt-dead"]);
    assert_eq!(with_dlq.items[3].status, OutboxStatus::DeadLetter);

    // 3. 校验非法参数被拒绝。
    assert!(matches!(
        svc.query_history(OutboxHistoryQuery {
            event_name: " ".to_owned(),
            ..Default::default()
        })
        .await
        .unwrap_err(),
        DomainEventError::InvalidArgument(_)
    ));
    assert!(matches!(
        svc.query_history(OutboxHistoryQuery {
            event_name: "orders.created".to_owned(),
            from_occurred_at_ms: Some(3_000),
            to_occurred_at_ms: Some(3_000),
            ..Default::default()
        })
        .await
        .unwrap_err(),
        DomainEventError::InvalidArgument(_)
    ));
    assert!(matches!(
        svc.query_history(OutboxHistoryQuery {
            event_name: "orders.created".to_owned(),
            limit: Some(0),
            ..Default::default()
        })
        .await
        .unwrap_err(),
        DomainEventError::InvalidArgument(_)
    ));
    assert!(matches!(
        svc.query_history(OutboxHistoryQuery {
            event_name: "orders.created".to_owned(),
            entity_key_prefixes: vec![String::new()],
            ..Default::default()
        })
        .await
        .unwrap_err(),
        DomainEventError::InvalidArgument(_)
    ));
    assert_eq!(MAX_HISTORY_QUERY_LIMIT, 1_000);
}

#[tokio::test]
async fn memory_history_query_supports_cursor_time_window_and_prefix_escape() {
    let store: Arc<dyn DomainEventStore> = Arc::new(MemoryDomainEventStore::new());
    assert_history_query_contract(store).await;
}

#[cfg(all(feature = "domain-events-sql", feature = "seaorm-sqlite"))]
#[tokio::test]
async fn sqlite_history_query_supports_cursor_time_window_and_prefix_escape() {
    use crate::domain_events::store::SqlDomainEventStore;
    let db = super::sqlite_db().await;
    let store: Arc<dyn DomainEventStore> = Arc::new(SqlDomainEventStore::new(db));
    assert_history_query_contract(store).await;
}

#[tokio::test]
async fn plugin_retry_policy_overrides_preserve_other_config_fields_and_validate() {
    let plugin = DomainEventsPlugin::new("gw-gamestore")
        .with_max_attempts(1_440)
        .with_backoff(Duration::from_secs(2), Duration::from_secs(120));

    let mut running = PluginHarness::new()
        .config_override("domain_events.enabled", false)
        .config_override("domain_events.poll_interval", "3s")
        .plugin(plugin)
        .boot()
        .await
        .expect("boot with retry policy overrides");

    let svc = AppCtx::new(running.app_state()).domain_events();
    assert_eq!(svc.max_attempts().unwrap(), 1_440);
    let cfg = svc.config().unwrap();
    assert_eq!(cfg.poll_interval, Duration::from_secs(3));
    assert_eq!(cfg.base_backoff, Duration::from_secs(2));
    assert_eq!(cfg.max_backoff, Duration::from_secs(120));

    let rec = svc
        .emit(&OrderCreated {
            order_id: "gs-1".to_owned(),
            amount_cents: 10,
            revoked: false,
        })
        .await
        .unwrap();
    assert_eq!(rec.max_attempts, 1_440);
    running.shutdown().await.expect("shutdown");

    let invalid = PluginHarness::new()
        .plugin(
            DomainEventsPlugin::new("gw-gamestore").with_retry_policy(
                10,
                Duration::from_secs(120),
                Duration::from_secs(60),
            ),
        )
        .boot()
        .await;
    assert!(invalid.is_err(), "base_backoff > max_backoff must be rejected");
}

#[cfg(all(feature = "domain-events-sql", feature = "seaorm-mysql"))]
#[tokio::test]
#[ignore = "需要设置 KXED_TEST_SEAORM_DATABASE_URL 指向真实 TiDB/MySQL 实例"]
async fn tidb_online_history_index_migration_and_cursor_feed() {
    use crate::domain_events::store::{
        domain_events_migrations_with_tables, SqlDomainEventStore,
    };
    use crate::domain_events::tables::DomainEventTables;
    use sea_orm::{ConnectionTrait, Database, Statement};
    use sea_orm_migration::SchemaManager;

    let url = std::env::var("KXED_TEST_SEAORM_DATABASE_URL")
        .expect("set KXED_TEST_SEAORM_DATABASE_URL to TiDB/MySQL");
    let db = Database::connect(&url).await.expect("connect TiDB");
    let tables = DomainEventTables::with_prefix("e2_tidb").unwrap();
    for tbl in [&tables.watermark, &tables.inbox, &tables.outbox] {
        db.execute_unprepared(&format!("DROP TABLE IF EXISTS `{tbl}`"))
            .await
            .unwrap();
    }

    // 1. 模拟存量老表（无 history 索引），写入一条旧数据后执行增量在线索引迁移。
    let migrations = domain_events_migrations_with_tables(tables.clone());
    assert_eq!(migrations.len(), 2);
    assert_eq!(
        migrations[1].name(),
        "m20261216_000001_e2_tidb_domain_outbox_history_index"
    );
    let manager = SchemaManager::new(&db);
    migrations[0].up(&manager).await.unwrap();
    let history_idx = tables.outbox_history_index();
    db.execute_unprepared(&format!(
        "ALTER TABLE `{}` DROP INDEX `{history_idx}`",
        tables.outbox
    ))
    .await
    .unwrap();

    // 二次运行在线增量迁移验证幂等不报错。
    migrations[1].up(&manager).await.unwrap();
    migrations[1].up(&manager).await.unwrap();

    // 2. 跑完整历史对账查询契约（含下划线前缀转义、半开时间区间、游标分页与死信包含）。
    let store: Arc<dyn DomainEventStore> = Arc::new(
        SqlDomainEventStore::new(db.clone())
            .with_tables(tables.clone())
            .unwrap(),
    );
    assert_history_query_contract(store).await;

    // 3. 验证 TiDB 查询计划命中二级索引而非全表扫描。
    let explain = db
        .query_all_raw(Statement::from_string(
            db.get_database_backend(),
            format!(
                "EXPLAIN SELECT id, event_id FROM `{}` \
                 WHERE event_name = 'orders.created' AND status = 'sent' \
                 AND occurred_at_ms >= 1000 AND occurred_at_ms < 3000 \
                 ORDER BY occurred_at_ms ASC, id ASC LIMIT 20",
                tables.outbox
            ),
        ))
        .await
        .unwrap();
    let plan: String = explain
        .iter()
        .filter_map(|row| row.try_get_by_index::<String>(0).ok())
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        plan.contains("IndexRangeScan") || plan.contains("IndexLookUp"),
        "expected TiDB index scan plan, got:\n{plan}"
    );

    for tbl in [&tables.watermark, &tables.inbox, &tables.outbox] {
        db.execute_unprepared(&format!("DROP TABLE IF EXISTS `{tbl}`"))
            .await
            .unwrap();
    }
}
