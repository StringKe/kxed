#[cfg(feature = "seaorm-sqlite")]
use crate::auth::engine::{CedarAuthorizer, EntityStatus, SqlAuthzAuditSink, SqlEntityStore};
use crate::auth::engine::{EntityStore, MemoryEntityStore, StoredEdge, StoredEntity};
#[cfg(feature = "seaorm-sqlite")]
use crate::auth::sync::{
    AppAuthzManifest, AppRoleManifestMaterializer, AuthSyncHub, RoleTemplateManifest,
};
use kxed_core::audit::Actor;
#[cfg(feature = "seaorm-sqlite")]
use kxed_core::auth::{AttrValue, SchemaFragment, SchemaRegistry};
use kxed_core::auth::{AuthzError, EntityUid};
#[cfg(feature = "seaorm-sqlite")]
use std::sync::Arc;
#[cfg(feature = "seaorm-sqlite")]
use std::sync::atomic::{AtomicUsize, Ordering};

fn admin_actor() -> Actor {
    Actor::new("Employee", "emp-admin").unwrap()
}

async fn assert_admin_contract(store: &dyn EntityStore) {
    let actor = admin_actor();
    let e1 = EntityUid::new("Employee", "e1").unwrap();
    let e2 = EntityUid::new("Employee", "e2").unwrap();
    let e3 = EntityUid::new("Employee", "e3").unwrap();
    let g1 = EntityUid::new("Group", "g1").unwrap();
    let g2 = EntityUid::new("Group", "g2").unwrap();
    let other_child = EntityUid::new("Service", "svc-1").unwrap();

    store
        .grant_edge(
            StoredEdge::new(e1.clone(), g1.clone(), &actor, "join g1"),
            &actor,
            "join",
        )
        .await
        .unwrap();
    store
        .grant_edge(
            StoredEdge::new(e1.clone(), g2.clone(), &actor, "expired").with_expires_at_us(100),
            &actor,
            "join exp",
        )
        .await
        .unwrap();
    store
        .grant_edge(
            StoredEdge::new(other_child.clone(), g2.clone(), &actor, "svc"),
            &actor,
            "svc",
        )
        .await
        .unwrap();

    let empty = store.list_edges_by_children(&[], 200).await.unwrap();
    assert!(empty.is_empty());

    let batch = store
        .list_edges_by_children(
            &[e1.clone(), e2.clone(), e1.clone(), other_child.clone()],
            200,
        )
        .await
        .unwrap();
    assert_eq!(batch.len(), 3);
    assert_eq!(batch[&e1].len(), 1);
    assert_eq!(batch[&e1][0].parent, g1);
    assert!(batch[&e2].is_empty());
    assert_eq!(batch[&other_child].len(), 1);
    assert_eq!(batch[&other_child][0].parent, g2);

    // 唯一新建与 ASCII 大小写不敏感查重（含软删除记录）
    store
        .create_entity_unique(
            StoredEntity::new(g1.clone()).with_attr("name", "Alpha"),
            &actor,
            "create g1",
        )
        .await
        .unwrap();
    let dup = store
        .create_entity_unique(
            StoredEntity::new(EntityUid::new("Group", "G1").unwrap()),
            &actor,
            "dup case",
        )
        .await
        .unwrap_err();
    assert!(matches!(dup, AuthzError::EntityAlreadyExists(_)));

    let app_err = kxed_core::AppErr::from(dup);
    assert_eq!(app_err.status(), kxed_core::http::StatusCode::CONFLICT);
    assert_eq!(app_err.code(), Some("auth_entity_conflict"));

    store
        .delete_entity(&g1, &actor, "soft delete g1")
        .await
        .unwrap();
    let dup_deleted = store
        .create_entity_unique(StoredEntity::new(g1.clone()), &actor, "recreate deleted")
        .await
        .unwrap_err();
    assert!(matches!(dup_deleted, AuthzError::EntityAlreadyExists(_)));

    // 分页与 created_at 稳定保留
    store
        .upsert_entity(
            StoredEntity::new(e1.clone()).with_attr("v", 1i64),
            &actor,
            "init e1",
        )
        .await
        .unwrap();
    store
        .upsert_entity(
            StoredEntity::new(e2.clone()).with_attr("v", 1i64),
            &actor,
            "init e2",
        )
        .await
        .unwrap();
    store
        .upsert_entity(
            StoredEntity::new(e3.clone()).with_attr("v", 1i64),
            &actor,
            "init e3",
        )
        .await
        .unwrap();
    let created_before = store
        .list_entity_created_at_by_type("Employee")
        .await
        .unwrap();
    assert_eq!(created_before.len(), 3);

    store
        .upsert_entity(
            StoredEntity::new(e1.clone()).with_attr("v", 2i64),
            &actor,
            "update e1",
        )
        .await
        .unwrap();
    let created_after = store
        .list_entity_created_at_by_type("Employee")
        .await
        .unwrap();
    assert_eq!(created_after["e1"], created_before["e1"]);

    let (page_asc, total) = store
        .paginate_entity_ids_by_created_at("Employee", false, 2, 0)
        .await
        .unwrap();
    assert_eq!(total, 3);
    assert_eq!(page_asc.len(), 2);

    let (page_tail, total_tail) = store
        .paginate_entity_ids_by_created_at("Employee", false, 2, 2)
        .await
        .unwrap();
    assert_eq!(total_tail, 3);
    assert_eq!(page_tail.len(), 1);
    assert!(!page_asc.contains(&page_tail[0]));

    let (page_zero, total_zero) = store
        .paginate_entity_ids_by_created_at("Employee", true, 0, 0)
        .await
        .unwrap();
    assert!(page_zero.is_empty());
    assert_eq!(total_zero, 3);
}

#[tokio::test]
async fn memory_entity_store_admin_contract() {
    let store = MemoryEntityStore::new();
    assert_admin_contract(&store).await;
}

#[cfg(feature = "seaorm-sqlite")]
#[tokio::test]
async fn sql_entity_store_admin_tx_and_custom_audit_contract() {
    use crate::seaorm::audit::history::AuditTables;
    use sea_orm::{Database, TransactionTrait};

    let db = Database::connect("sqlite::memory:").await.unwrap();
    let audit_tables = AuditTables::with_prefix("hub").unwrap();
    let audit_sink = Arc::new(SqlAuthzAuditSink::with_tables(db.clone(), audit_tables));
    audit_sink.ensure_schema().await.unwrap();

    let store = SqlEntityStore::new(db.clone()).with_sql_audit_sink(Arc::clone(&audit_sink));
    store.ensure_schema().await.unwrap();
    assert_admin_contract(&store).await;

    let actor = admin_actor();
    let emp = EntityUid::new("Employee", "tx-emp").unwrap();

    // 外部事务回滚必须同时回滚实体写入与同事务审计
    {
        let tx = db.begin().await.unwrap();
        store
            .upsert_entity_on_tx(
                &tx,
                StoredEntity::new(emp.clone())
                    .with_attr("active", true)
                    .with_metadata_field("name", "Alice"),
                &actor,
                "rolled back create",
            )
            .await
            .unwrap();
        tx.rollback().await.unwrap();
    }
    let found = store.list_entities_by_type("Employee").await.unwrap();
    assert!(!found.iter().any(|e| e.uid == emp));

    // 外部事务提交 + set_entity_active_on_tx 幂等与状态切换
    {
        let tx = db.begin().await.unwrap();
        store
            .upsert_entity_on_tx(
                &tx,
                StoredEntity::new(emp.clone())
                    .with_attr("active", true)
                    .with_metadata_field("name", "Alice"),
                &actor,
                "commit create",
            )
            .await
            .unwrap();
        let unchanged = store
            .set_entity_active_on_tx(&tx, &emp, true, &actor, "noop")
            .await
            .unwrap();
        assert!(!unchanged);

        let missing = store
            .set_entity_active_on_tx(
                &tx,
                &EntityUid::new("Employee", "nobody").unwrap(),
                false,
                &actor,
                "missing",
            )
            .await
            .unwrap();
        assert!(!missing);

        let changed = store
            .set_entity_active_on_tx(&tx, &emp, false, &actor, "disable emp")
            .await
            .unwrap();
        assert!(changed);
        tx.commit().await.unwrap();
    }

    let emp_row = store
        .list_entities_by_type("Employee")
        .await
        .unwrap()
        .into_iter()
        .find(|e| e.uid == emp)
        .expect("committed employee must exist");
    assert_eq!(emp_row.attrs.get("active"), Some(&AttrValue::Bool(false)));
    assert_eq!(emp_row.metadata_value()["name"], "Alice");

    let changes = audit_sink.query_changes(50).await.unwrap();
    assert!(changes.iter().any(|c| c.reason == "commit create"));
    assert!(changes.iter().any(|c| c.reason == "disable emp"));
    assert!(!changes.iter().any(|c| c.reason == "rolled back create"));
    assert!(!changes.iter().any(|c| c.reason == "noop"));
}

#[cfg(feature = "seaorm-sqlite")]
#[tokio::test]
async fn auth_sync_hub_manifest_materialization_preserves_admin_state_and_deprecates_missing_roles()
{
    use sea_orm::Database;

    let db = Database::connect("sqlite::memory:").await.unwrap();
    let store = Arc::new(SqlEntityStore::new(db));
    store.ensure_schema().await.unwrap();

    let authorizer =
        Arc::new(CedarAuthorizer::build(&SchemaRegistry::new(), "", store.clone()).unwrap());
    let hub = AuthSyncHub::new(authorizer).with_app_role_materialization();
    let observed = Arc::new(AtomicUsize::new(0));
    let observed_ref = Arc::clone(&observed);
    hub.on_manifest_updated(move |_| {
        observed_ref.fetch_add(1, Ordering::SeqCst);
    });

    let actor = admin_actor();
    let manifest_v1 = AppAuthzManifest {
        app_slug: "gw_attr".to_owned(),
        build_version: "1.0.0".to_owned(),
        schema_fragment: SchemaFragment::new(None),
        action_ids: vec!["Attr::Action::\"Read\"".to_owned()],
        display_name: Some("归因平台".to_owned()),
        admin_url: Some("https://attr.example.com/admin".to_owned()),
        role_templates: vec![
            RoleTemplateManifest {
                role_key: "admin".to_owned(),
                display_name: Some("管理员".to_owned()),
                ..Default::default()
            },
            RoleTemplateManifest {
                role_key: "legacy".to_owned(),
                display_name: Some("旧角色".to_owned()),
                ..Default::default()
            },
            RoleTemplateManifest {
                role_key: "disabled_role".to_owned(),
                display_name: Some("停用角色".to_owned()),
                ..Default::default()
            },
        ],
    };

    hub.register_manifest_persisted(manifest_v1, &actor, "register v1")
        .await
        .unwrap();
    assert_eq!(observed.load(Ordering::SeqCst), 1);
    assert_eq!(store.authoritative_revision().await.unwrap(), 0);
    assert!(store.current_revision().await.unwrap() > 0);

    // 模拟管理员禁用应用、配置 allowed_methods/icon，并禁用其中一个角色
    let mut app_ent = store
        .list_entities_by_type("App")
        .await
        .unwrap()
        .into_iter()
        .find(|e| e.uid.id() == "gw_attr")
        .unwrap();
    app_ent = app_ent
        .with_attr("status", "disabled")
        .with_attr(
            "allowed_methods",
            AttrValue::Set(vec![AttrValue::String("attr.channels.list".to_owned())]),
        )
        .with_metadata_field("icon", "chart-line");
    store
        .upsert_entity(app_ent, &actor, "admin tune app")
        .await
        .unwrap();

    let mut disabled_role = store
        .list_entities_by_type("AppRole")
        .await
        .unwrap()
        .into_iter()
        .find(|e| e.uid.id() == "gw_attr:disabled_role")
        .unwrap();
    disabled_role = disabled_role.with_attr("status", "disabled");
    store
        .upsert_entity(disabled_role, &actor, "admin disable role")
        .await
        .unwrap();

    // v2 移除了 legacy 角色、更新版本与名称
    let manifest_v2 = AppAuthzManifest {
        app_slug: "gw_attr".to_owned(),
        build_version: "2.0.0".to_owned(),
        schema_fragment: SchemaFragment::new(None),
        action_ids: vec!["Attr::Action::\"Read\"".to_owned()],
        display_name: Some("归因中心".to_owned()),
        admin_url: Some("https://attr.example.com/admin".to_owned()),
        role_templates: vec![
            RoleTemplateManifest {
                role_key: "admin".to_owned(),
                display_name: Some("超管".to_owned()),
                ..Default::default()
            },
            RoleTemplateManifest {
                role_key: "disabled_role".to_owned(),
                display_name: Some("停用角色".to_owned()),
                ..Default::default()
            },
        ],
    };
    hub.register_manifest_persisted(manifest_v2, &actor, "register v2")
        .await
        .unwrap();
    assert_eq!(observed.load(Ordering::SeqCst), 2);

    let app_v2 = store
        .list_entities_by_type("App")
        .await
        .unwrap()
        .into_iter()
        .find(|e| e.uid.id() == "gw_attr")
        .unwrap();
    assert_eq!(
        app_v2.attrs.get("status"),
        Some(&AttrValue::String("disabled".to_owned()))
    );
    assert_eq!(
        app_v2.attrs.get("allowed_methods"),
        Some(&AttrValue::Set(vec![AttrValue::String(
            "attr.channels.list".to_owned()
        )]))
    );
    assert_eq!(app_v2.metadata_value()["icon"], "chart-line");
    assert_eq!(app_v2.metadata_value()["build_version"], "2.0.0");

    let roles = store.list_entities_by_type("AppRole").await.unwrap();
    let legacy = roles
        .iter()
        .find(|r| r.uid.id() == "gw_attr:legacy")
        .unwrap();
    assert_eq!(
        legacy.attrs.get("status"),
        Some(&AttrValue::String("deprecated".to_owned()))
    );
    assert_eq!(
        legacy.status,
        EntityStatus::Deprecated { replaced_by: None }
    );

    let still_disabled = roles
        .iter()
        .find(|r| r.uid.id() == "gw_attr:disabled_role")
        .unwrap();
    assert_eq!(
        still_disabled.attrs.get("status"),
        Some(&AttrValue::String("disabled".to_owned()))
    );

    // 启动重放物化
    let hub2 = AuthSyncHub::new(Arc::new(
        CedarAuthorizer::build(&SchemaRegistry::new(), "", store.clone()).unwrap(),
    ))
    .with_manifest_materializer(Arc::new(AppRoleManifestMaterializer::default()));
    let count = hub2
        .materialize_persisted_manifests(&actor, "boot replay")
        .await
        .unwrap();
    assert_eq!(count, 1);
    assert_eq!(hub2.manifests().len(), 1);
}
