#![cfg(feature = "seaorm-sqlite")]

use crate::auth::engine::audit::AuthzAuditSink;
use crate::auth::engine::audit_sql::SqlAuthzAuditSink;
use crate::auth::engine::authorizer::CedarAuthorizer;
use crate::auth::engine::closure_cache;
use crate::auth::engine::store::{EntityStore, StoredEdge, StoredEntity};
use crate::auth::engine::store_sql::SqlEntityStore;
use kxed_core::audit::{Actor, AuthzDecisionEvent};
use kxed_core::auth::{
    ActionSchema, AttrSchema, AttrType, AttrValue, Authorizer, AuthzDecision, AuthzRequest,
    EntityTypeSchema, EntityUid, SchemaRegistry,
};
use sea_orm::Database;
use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

#[derive(Default)]
struct SqlCounters {
    audit_inserts: AtomicUsize,
    entity_selects: AtomicUsize,
    edge_selects: AtomicUsize,
}

impl SqlCounters {
    fn reset(&self) {
        self.audit_inserts.store(0, Ordering::SeqCst);
        self.entity_selects.store(0, Ordering::SeqCst);
        self.edge_selects.store(0, Ordering::SeqCst);
    }

    fn install(db: &mut sea_orm::DatabaseConnection) -> Arc<Self> {
        let counters = Arc::new(Self::default());
        let cb = Arc::clone(&counters);
        db.set_metric_callback(move |info| {
            let sql = info.statement.sql.to_ascii_lowercase();
            if sql.contains("insert into") && sql.contains("kxed_audit_log") {
                cb.audit_inserts.fetch_add(1, Ordering::SeqCst);
            } else if sql.contains("select ") && sql.contains("kxed_auth_entities") {
                cb.entity_selects.fetch_add(1, Ordering::SeqCst);
            } else if sql.contains("select ") && sql.contains("kxed_auth_edges") {
                cb.edge_selects.fetch_add(1, Ordering::SeqCst);
            }
        });
        counters
    }
}

fn build_profile_page_registry() -> SchemaRegistry {
    let mut reg = SchemaRegistry::new();
    reg.register_entity(EntityTypeSchema::new("Employee").with_member_of(["Role", "Group"]))
        .unwrap();
    for (name, table) in [
        ("AuditLog", "kxed_audit_log"),
        ("Tenant", "tenants"),
        ("Webhook", "webhooks"),
    ] {
        reg.register_entity(EntityTypeSchema::new(name).with_table(table))
            .unwrap();
    }
    reg.register_entity(
        EntityTypeSchema::new("Order")
            .with_table("orders")
            .with_attr("owner_id", AttrSchema::required(AttrType::String)),
    )
    .unwrap();

    for (ns, name, rt, read, write) in [
        ("Panel", "Access", "Resource", true, false),
        ("App", "Access", "Resource", true, false),
        ("AuditLog", "List", "AuditLog", true, false),
        ("Tenant", "List", "Tenant", true, false),
        ("Webhook", "List", "Webhook", true, false),
        ("Order", "View", "Order", true, false),
        ("Order", "Delete", "Order", false, true),
    ] {
        reg.register_action(ActionSchema {
            id: format!("{ns}::Action::\"{name}\""),
            namespace: ns.to_owned(),
            name: name.to_owned(),
            principal_types: vec!["Employee".to_owned()],
            resource_types: vec![rt.to_owned()],
            read,
            write,
            sensitive: false,
        })
        .unwrap();
    }
    reg
}

const PROFILE_PAGE_POLICY: &str = r#"
    @id("allow-panel-access")
    permit(principal in Role::"admin", action == Panel::Action::"Access", resource is Resource);
    @id("allow-app-hub")
    permit(principal in Role::"admin", action == App::Action::"Access", resource == Resource::"app:hub");
    @id("allow-app-tg")
    permit(principal in Role::"admin", action == App::Action::"Access", resource == Resource::"app:tg");
    @id("allow-audit-list")
    permit(principal in Role::"admin", action == AuditLog::Action::"List", resource is AuditLog);
    @id("allow-tenant-list")
    permit(principal in Role::"admin", action == Tenant::Action::"List", resource is Tenant);
    @id("allow-webhook-list")
    permit(principal in Role::"admin", action == Webhook::Action::"List", resource is Webhook);
    @id("allow-order-view")
    permit(principal in Role::"admin", action == Order::Action::"View", resource is Order)
    when { resource.owner_id == "emp-1" };
"#;

#[tokio::test]
async fn page_request_16_authz_checks_batches_audit_dedups_and_caches_closure() {
    let mut db = Database::connect("sqlite::memory:").await.unwrap();
    let counters = SqlCounters::install(&mut db);

    let sink = Arc::new(SqlAuthzAuditSink::new(db.clone()));
    sink.ensure_schema().await.unwrap();
    let store = Arc::new(SqlEntityStore::new(db.clone()).with_sql_audit_sink(sink.clone()));
    store.ensure_schema().await.unwrap();

    let actor = Actor::system();
    let emp = EntityUid::new("Employee", "emp-1").unwrap();
    let role = EntityUid::new("Role", "admin").unwrap();
    store
        .upsert_entity(StoredEntity::new(emp.clone()), &actor, "seed employee")
        .await
        .unwrap();
    store
        .upsert_entity(StoredEntity::new(role.clone()), &actor, "seed role")
        .await
        .unwrap();
    store
        .grant_edge(
            StoredEdge::new(emp.clone(), role, &actor, "grant admin"),
            &actor,
            "grant admin",
        )
        .await
        .unwrap();

    let authorizer =
        CedarAuthorizer::build(&build_profile_page_registry(), PROFILE_PAGE_POLICY, store)
            .unwrap()
            .with_audit_sink(sink.clone());

    let mut order_attrs = BTreeMap::new();
    order_attrs.insert("owner_id".to_owned(), AttrValue::String("emp-1".to_owned()));
    counters.reset();

    // 模拟 1 次页面请求内 16 次授权判定（12 条唯一判定 + 4 次同请求重复判定）
    closure_cache::scope(async {
        let panel_req = AuthzRequest::new(emp.clone(), "Panel::Action::\"Access\"").with_resource(
            EntityUid::new("Resource", "account:/account/profile").unwrap(),
            BTreeMap::new(),
        );
        assert!(authorizer.inspect(&panel_req).await.unwrap().is_allowed());

        let app_reqs: Vec<AuthzRequest> = ["hub", "tg", "crm", "ops", "billing", "analytics"]
            .into_iter()
            .map(|slug| {
                AuthzRequest::new(emp.clone(), "App::Action::\"Access\"").with_resource(
                    EntityUid::new("Resource", format!("app:{slug}")).unwrap(),
                    BTreeMap::new(),
                )
            })
            .collect();
        let app_decisions =
            futures_util::future::join_all(app_reqs.iter().map(|r| authorizer.inspect(r))).await;
        assert!(app_decisions[0].as_ref().unwrap().is_allowed());
        assert!(app_decisions[1].as_ref().unwrap().is_allowed());
        for denied in &app_decisions[2..] {
            assert!(!denied.as_ref().unwrap().is_allowed());
        }

        let audit_list = AuthzRequest::new(emp.clone(), "AuditLog::Action::\"List\"")
            .with_resource_type("AuditLog");
        let tenant_list =
            AuthzRequest::new(emp.clone(), "Tenant::Action::\"List\"").with_resource_type("Tenant");
        let webhook_list = AuthzRequest::new(emp.clone(), "Webhook::Action::\"List\"")
            .with_resource_type("Webhook");
        assert!(authorizer.inspect(&audit_list).await.unwrap().is_allowed());
        assert!(authorizer.inspect(&tenant_list).await.unwrap().is_allowed());
        assert!(
            authorizer
                .inspect(&webhook_list)
                .await
                .unwrap()
                .is_allowed()
        );

        let order_uid = EntityUid::new("Order", "ord-1").unwrap();
        let order_view = AuthzRequest::new(emp.clone(), "Order::Action::\"View\"")
            .with_resource(order_uid.clone(), order_attrs.clone());
        let order_delete = AuthzRequest::new(emp.clone(), "Order::Action::\"Delete\"")
            .with_resource(order_uid, order_attrs.clone());
        assert!(authorizer.inspect(&order_view).await.unwrap().is_allowed());
        assert!(
            !authorizer
                .inspect(&order_delete)
                .await
                .unwrap()
                .is_allowed()
        );

        // 4 次同请求重复判定（导航 + 按钮 + 数据层）
        assert!(authorizer.inspect(&panel_req).await.unwrap().is_allowed());
        assert!(authorizer.inspect(&app_reqs[0]).await.unwrap().is_allowed());
        assert!(authorizer.inspect(&audit_list).await.unwrap().is_allowed());
        assert!(authorizer.inspect(&order_view).await.unwrap().is_allowed());

        // 请求关键路径上：同步 INSERT INTO kxed_audit_log = 0
        assert_eq!(counters.audit_inserts.load(Ordering::SeqCst), 0);
        // 16 次判定共仅查库 2 跳（Employee -> Role），零额外资源查库
        assert_eq!(counters.entity_selects.load(Ordering::SeqCst), 2);
        assert_eq!(counters.edge_selects.load(Ordering::SeqCst), 2);
    })
    .await;

    // 后台 flush 将去重后的 12 条记录合并为 1 条多行 INSERT，不丢记录
    sink.flush().await.unwrap();
    assert_eq!(counters.audit_inserts.load(Ordering::SeqCst), 1);
    assert_eq!(sink.dropped_events_total(), 0);
    assert_eq!(sink.query_decisions(64).await.unwrap().len(), 12);
    sink.shutdown().await.unwrap();
}

#[tokio::test]
async fn concurrent_cold_cache_coalesces_inflight_closure_loads() {
    let mut db = Database::connect("sqlite::memory:").await.unwrap();
    let counters = SqlCounters::install(&mut db);

    let store = Arc::new(SqlEntityStore::new(db));
    store.ensure_schema().await.unwrap();

    let actor = Actor::system();
    let emp = EntityUid::new("Employee", "emp-concurrent").unwrap();
    let role = EntityUid::new("Role", "admin").unwrap();
    store
        .upsert_entity(StoredEntity::new(emp.clone()), &actor, "seed emp")
        .await
        .unwrap();
    store
        .grant_edge(
            StoredEdge::new(emp.clone(), role, &actor, "grant admin"),
            &actor,
            "grant admin",
        )
        .await
        .unwrap();

    let authorizer =
        CedarAuthorizer::build(&build_profile_page_registry(), PROFILE_PAGE_POLICY, store).unwrap();

    counters.reset();
    closure_cache::scope(async {
        let reqs: Vec<AuthzRequest> = ["hub", "tg", "crm", "ops", "billing", "analytics", "a", "b"]
            .into_iter()
            .map(|slug| {
                AuthzRequest::new(emp.clone(), "App::Action::\"Access\"").with_resource(
                    EntityUid::new("Resource", format!("app:{slug}")).unwrap(),
                    BTreeMap::new(),
                )
            })
            .collect();
        let results =
            futures_util::future::join_all(reqs.iter().map(|r| authorizer.inspect(r))).await;
        assert_eq!(results.len(), 8);
        assert!(results[0].as_ref().unwrap().is_allowed());
    })
    .await;

    assert_eq!(counters.entity_selects.load(Ordering::SeqCst), 2);
    assert_eq!(counters.edge_selects.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn shutdown_drains_buffered_batch_in_single_insert_without_losing_records() {
    let mut db = Database::connect("sqlite::memory:").await.unwrap();
    let counters = SqlCounters::install(&mut db);

    let sink = SqlAuthzAuditSink::new(db);
    sink.ensure_schema().await.unwrap();
    counters.reset();

    for idx in 0..5 {
        let req = AuthzRequest::new(
            EntityUid::new("Employee", format!("emp-{idx}")).unwrap(),
            "Panel::Action::\"Access\"",
        );
        let event =
            AuthzDecisionEvent::from_request_and_decision(&req, &AuthzDecision::allow(vec![], 10));
        sink.record_decision(event);
    }

    assert_eq!(counters.audit_inserts.load(Ordering::SeqCst), 0);
    sink.shutdown().await.unwrap();
    assert_eq!(counters.audit_inserts.load(Ordering::SeqCst), 1);
    assert_eq!(sink.dropped_events_total(), 0);
    assert_eq!(sink.query_decisions(16).await.unwrap().len(), 5);
}
