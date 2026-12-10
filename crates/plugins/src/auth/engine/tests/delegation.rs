use super::support::build_record_registry;
use crate::auth::engine::authorizer::CedarAuthorizer;
use crate::auth::engine::store::{EntityStore, MemoryEntityStore, StoredEdge, StoredEntity};
use kxed_core::audit::Actor;
use kxed_core::auth::{
    ActionSchema, AttrSchema, AttrType, AttrValue, AuthContext, Authorizer, AuthzRequest,
    EntityTypeSchema, EntityUid, SchemaRegistry,
};
use std::collections::BTreeMap;
use std::sync::Arc;

#[tokio::test]
async fn on_behalf_of_entity_uid_loads_closure_for_dual_evaluation() {
    let mut reg = build_record_registry();
    reg.register_entity(EntityTypeSchema::new("Group").with_member_of(["Role"]))
        .unwrap();
    let store = Arc::new(MemoryEntityStore::new());
    let admin = Actor::new("AdminUser", "root").unwrap();

    let svc = EntityUid::new("Service", "gw_attr").unwrap();
    let alice = EntityUid::new("AdminUser", "alice").unwrap();
    let bob = EntityUid::new("AdminUser", "bob").unwrap();
    let group_fin = EntityUid::new("Group", "finance").unwrap();
    let role_writer = EntityUid::new("Role", "internal_writer").unwrap();
    let role_approver = EntityUid::new("Role", "payout_approver").unwrap();

    store.insert_entity_sync(StoredEntity::new(svc.clone()));
    store.insert_entity_sync(
        StoredEntity::new(alice.clone())
            .with_attr("tenant_id", "t1")
            .with_attr("allowed_visibilities", AttrValue::Set(vec![])),
    );
    store.insert_entity_sync(
        StoredEntity::new(bob.clone())
            .with_attr("tenant_id", "t1")
            .with_attr("allowed_visibilities", AttrValue::Set(vec![])),
    );
    store.insert_entity_sync(StoredEntity::new(group_fin.clone()));
    store.insert_entity_sync(StoredEntity::new(role_writer.clone()));
    store.insert_entity_sync(StoredEntity::new(role_approver.clone()));

    // 服务白名单：Service::"gw_attr" -> Role::"internal_writer"
    store.insert_edge_sync(StoredEdge::new(
        svc.clone(),
        role_writer.clone(),
        &admin,
        "service whitelist",
    ));
    // 发起人闭包：AdminUser::"alice" -> Group::"finance" -> Role::"payout_approver"
    store.insert_edge_sync(StoredEdge::new(
        alice.clone(),
        group_fin.clone(),
        &admin,
        "alice in finance",
    ));
    store.insert_edge_sync(StoredEdge::new(
        group_fin.clone(),
        role_approver.clone(),
        &admin,
        "finance has payout_approver",
    ));

    let policy_src = r#"
        @id("service-and-initiator-dual-check")
        permit(
            principal is Service in Role::"internal_writer",
            action == Record::Action::"Delete",
            resource is Record
        ) when {
            context has on_behalf_of &&
            context.on_behalf_of in Role::"payout_approver" &&
            context.on_behalf_of.tenant_id == resource.tenant_id
        };
    "#;
    let authorizer = CedarAuthorizer::build(&reg, policy_src, store).unwrap();

    let mut rec_attrs = BTreeMap::new();
    rec_attrs.insert("id".to_owned(), AttrValue::Int(42));
    rec_attrs.insert("tenant_id".to_owned(), AttrValue::String("t1".to_owned()));
    rec_attrs.insert("owner_id".to_owned(), AttrValue::String("alice".to_owned()));
    rec_attrs.insert(
        "visibility".to_owned(),
        AttrValue::String("private".to_owned()),
    );
    rec_attrs.insert("amount".to_owned(), AttrValue::Int(500));
    rec_attrs.insert("locked".to_owned(), AttrValue::Bool(false));
    let rec_uid = EntityUid::new("Record", "42").unwrap();

    // 1. 服务在白名单 + 发起人 alice 经由 Group 继承 payout_approver -> 单次 authorize 放行
    let req_ok = AuthzRequest::new(svc.clone(), "Record::Action::\"Delete\"")
        .with_resource(rec_uid.clone(), rec_attrs.clone())
        .with_context(AuthContext::new().with_on_behalf_of(alice));
    assert!(authorizer.inspect(&req_ok).await.unwrap().is_allowed());

    // 2. 发起人 bob 不在 payout_approver 闭包内 -> 拒绝
    let req_bob = AuthzRequest::new(svc.clone(), "Record::Action::\"Delete\"")
        .with_resource(rec_uid.clone(), rec_attrs.clone())
        .with_context(AuthContext::new().with_on_behalf_of(bob));
    assert!(!authorizer.inspect(&req_bob).await.unwrap().is_allowed());

    // 3. 未携带 on_behalf_of -> 拒绝
    let req_none =
        AuthzRequest::new(svc, "Record::Action::\"Delete\"").with_resource(rec_uid, rec_attrs);
    assert!(!authorizer.inspect(&req_none).await.unwrap().is_allowed());
}

#[tokio::test]
async fn deactivate_principal_revokes_sessions_marks_inactive_and_builds_invalidation() {
    use crate::auth::{AuthPlugin, AuthSyncHub};
    use kxed_core::plugin::AppState;

    let mut reg = SchemaRegistry::new();
    reg.register_entity(
        EntityTypeSchema::new("Employee")
            .with_member_of(["Role"])
            .with_attr("active", AttrSchema::required(AttrType::Bool)),
    )
    .unwrap();
    reg.register_action(ActionSchema {
        id: "App::View".to_owned(),
        namespace: "App".to_owned(),
        name: "View".to_owned(),
        principal_types: vec!["Employee".to_owned()],
        resource_types: vec!["Resource".to_owned()],
        read: true,
        write: false,
        sensitive: false,
    })
    .unwrap();

    let policy_src = r#"
        @id("forbid-inactive-employee")
        forbid(principal is Employee, action, resource)
        when { !principal.active };

        @id("permit-active-employee")
        permit(principal is Employee, action == App::Action::"View", resource)
        when { principal.active };
    "#;

    let store = Arc::new(MemoryEntityStore::new());
    let admin = Actor::new("Employee", "root").unwrap();
    let alice = EntityUid::new("Employee", "alice").unwrap();
    store
        .upsert_entity(
            StoredEntity::new(alice.clone()).with_attr("active", true),
            &admin,
            "seed active employee",
        )
        .await
        .unwrap();

    let cedar = Arc::new(CedarAuthorizer::build(&reg, policy_src, store.clone()).unwrap());

    let req = AuthzRequest::new(alice.clone(), "App::Action::\"View\"");
    assert!(cedar.inspect(&req).await.unwrap().is_allowed());

    let state = AppState::default();
    state.insert("test", cedar.clone()).unwrap();
    state
        .insert("test", AuthSyncHub::new(cedar.clone()))
        .unwrap();

    let report = AuthPlugin::deactivate_principal(&state, &alice, &admin, "employee offboarded")
        .await
        .unwrap();
    assert_eq!(report.principal, alice);
    let inv = report.invalidation.expect("hub invalidation event built");
    assert_eq!(inv.affected_entities, vec![alice.clone()]);
    assert!(!inv.policy_changed);

    // 停用后立即被 Cedar 策略拒绝
    assert!(!cedar.inspect(&req).await.unwrap().is_allowed());
}

#[cfg(feature = "seaorm-sqlite")]
#[tokio::test]
async fn auth_plugin_auto_wires_sql_entity_store_and_audit_sink_when_seaorm_ready() {
    use crate::auth::engine::audit_sql::SqlAuthzAuditSink;
    use crate::auth::engine::store_sql::AUTH_ENTITIES_TABLE;
    use crate::auth::AuthPlugin;
    use crate::seaorm::SeaOrmPlugin;
    use kxed_core::audit::AuthzDecisionOutcome;
    use kxed_core::testing::PluginHarness;
    use sea_orm::{ConnectionTrait, Statement};

    let schema = kxed_core::auth::SchemaFragment::new(None)
        .with_entity(
            EntityTypeSchema::new("AdminUser")
                .with_attr("tenant_id", AttrSchema::required(AttrType::String))
                .with_attr(
                    "allowed_visibilities",
                    AttrSchema::required(AttrType::Set(Box::new(AttrType::String))),
                ),
        )
        .with_entity(
            EntityTypeSchema::new("Record")
                .with_attr("id", AttrSchema::required(AttrType::Long))
                .with_attr("tenant_id", AttrSchema::required(AttrType::String))
                .with_attr("owner_id", AttrSchema::required(AttrType::String))
                .with_attr("visibility", AttrSchema::required(AttrType::String))
                .with_attr("amount", AttrSchema::required(AttrType::Long))
                .with_attr("locked", AttrSchema::required(AttrType::Bool)),
        )
        .with_action(ActionSchema {
            id: "Record::Action::\"View\"".to_owned(),
            namespace: "Record".to_owned(),
            name: "View".to_owned(),
            principal_types: vec!["AdminUser".to_owned()],
            resource_types: vec!["Record".to_owned()],
            read: true,
            write: false,
            sensitive: false,
        });
    let policy_src = r#"
        @id("allow-auto-wired-view")
        permit(
            principal is AdminUser,
            action == Record::Action::"View",
            resource is Record
        );
    "#;
    let mut running = PluginHarness::new()
        .config_override("database.url", "sqlite::memory:")
        .config_override("database.max_connections", 1)
        .config_override("database.min_connections", 1)
        // 故意先注册 AuthPlugin 再注册 SeaOrmPlugin，验证 declare 中的 after::<SeaOrmPlugin>() 生效
        .plugin(
            AuthPlugin::new()
                .with_schema_fragment(schema)
                .with_policies(policy_src),
        )
        .plugin(SeaOrmPlugin::new())
        .boot()
        .await
        .unwrap();

    let db = running
        .require_state::<sea_orm::DatabaseConnection>()
        .unwrap();
    let cedar = running.require_state::<Arc<CedarAuthorizer>>().unwrap();

    let admin = Actor::new("AdminUser", "root").unwrap();
    let alice = EntityUid::new("AdminUser", "alice").unwrap();
    cedar
        .store()
        .upsert_entity(
            StoredEntity::new(alice.clone())
                .with_attr("tenant_id", "t1")
                .with_attr("allowed_visibilities", AttrValue::Set(vec![])),
            &admin,
            "auto-wire test create alice",
        )
        .await
        .unwrap();

    // 验证实体已落库到 kxed_auth_entities
    let row = db
        .query_one_raw(Statement::from_string(
            db.get_database_backend(),
            format!(
                "SELECT COUNT(*) AS cnt FROM {AUTH_ENTITIES_TABLE} WHERE entity_type = 'AdminUser' AND entity_id = 'alice'"
            ),
        ))
        .await
        .unwrap()
        .unwrap();
    let cnt: i64 = row.try_get("", "cnt").unwrap();
    assert_eq!(
        cnt, 1,
        "entity should be persisted in {AUTH_ENTITIES_TABLE}"
    );

    // 验证 authz_change 已同事务落库到 kxed_audit_log
    let query_sink = SqlAuthzAuditSink::new((*db).clone());
    let changes = query_sink.query_changes(10).await.unwrap();
    assert_eq!(changes.len(), 1);
    assert_eq!(changes[0].reason, "auto-wire test create alice");

    // 触发一次授权决策，验证 authz_decision 也自动落库到 kxed_audit_log
    let mut rec_attrs = BTreeMap::new();
    rec_attrs.insert("id".to_owned(), AttrValue::Int(42));
    rec_attrs.insert("tenant_id".to_owned(), AttrValue::String("t1".to_owned()));
    rec_attrs.insert("owner_id".to_owned(), AttrValue::String("alice".to_owned()));
    rec_attrs.insert(
        "visibility".to_owned(),
        AttrValue::String("public".to_owned()),
    );
    rec_attrs.insert("amount".to_owned(), AttrValue::Int(10));
    rec_attrs.insert("locked".to_owned(), AttrValue::Bool(false));
    let req = AuthzRequest::new(alice, "Record::Action::\"View\"")
        .with_resource(EntityUid::new("Record", "42").unwrap(), rec_attrs);
    assert!(cedar.inspect(&req).await.unwrap().is_allowed());

    let mut decisions = Vec::new();
    for _ in 0..40 {
        decisions = query_sink.query_decisions(10).await.unwrap();
        if !decisions.is_empty() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
    assert_eq!(decisions.len(), 1);
    assert_eq!(decisions[0].outcome, AuthzDecisionOutcome::Allow);

    running.shutdown().await.unwrap();
}
