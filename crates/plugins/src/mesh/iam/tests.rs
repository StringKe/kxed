use crate::mesh::iam::error::IamError;
use crate::mesh::iam::store::{IamStore, MemoryIamStore, RoleFilter, UserRoleFilter};
use crate::mesh::iam::types::{
    AppManifest, IamRole, PermissionSpec, DEFAULT_TENANT_ID, WILDCARD_APP_SLUG,
};
use kxed_core::{AppErr, CallFailure, StatusCode};

fn sample_manifest(slug: &str, name: &str, url: &str) -> AppManifest {
    AppManifest::new(slug, name, url)
        .with_description(format!("{name} admin"))
        .with_icon("shield")
        .with_permission(
            PermissionSpec::new(format!("{slug}:core:item:read"), "Read")
                .with_description("Can read data"),
        )
        .with_permission(
            PermissionSpec::new(format!("{slug}:core:item:write"), "Write")
                .with_description("Can write data"),
        )
}

#[tokio::test]
async fn memory_store_multi_role_stacking_cross_app_and_revocation() {
    let store = MemoryIamStore::new();
    store
        .register_app(sample_manifest(
            "shubh_oracle",
            "Oracle",
            "https://oracle.local",
        ))
        .await
        .expect("register oracle");
    store
        .register_app(sample_manifest(
            "billing",
            "Billing",
            "https://billing.local",
        ))
        .await
        .expect("register billing");

    let r_oracle_read = store
        .upsert_role(
            IamRole::new("oracle_reader", "Oracle Reader")
                .with_permission("shubh_oracle:core:item:read"),
        )
        .await
        .expect("upsert oracle_reader");
    assert_eq!(r_oracle_read.version, 1);

    let r_cross_ops = store
        .upsert_role(
            IamRole::new("cross_ops", "Cross Ops")
                .with_permissions(["shubh_oracle:core:item:write", "billing:*"]),
        )
        .await
        .expect("upsert cross_ops");
    assert_eq!(r_cross_ops.version, 1);

    let r_empty = store
        .upsert_role(IamRole::new("empty_role", "Empty"))
        .await
        .expect("upsert empty");
    let r_super = store
        .upsert_role(IamRole::super_admin("super_admin", "Super Admin"))
        .await
        .expect("upsert super_admin");

    // 同一用户叠加多个角色（含跨应用岗位角色）。
    store
        .set_user_roles(
            "bob",
            "t1",
            &[r_oracle_read.id.clone(), r_cross_ops.id.clone()],
        )
        .await
        .expect("set bob roles");
    store
        .assign_role("alice", "t1", &r_super.id)
        .await
        .expect("assign alice super");
    store
        .assign_role("carol", "t1", &r_empty.id)
        .await
        .expect("assign carol empty");

    let bob_oracle = store
        .resolve_access("bob", "t1", "shubh_oracle")
        .await
        .expect("resolve bob oracle");
    assert!(bob_oracle.has_access());
    assert_eq!(bob_oracle.roles, vec!["cross_ops", "oracle_reader"]);
    assert!(bob_oracle.has_role("oracle_reader"));
    assert!(bob_oracle.has_role("cross_ops"));
    assert!(bob_oracle.can_quad("shubh_oracle", "core", "item", "read"));
    assert!(bob_oracle.can_quad("shubh_oracle", "core", "item", "write"));
    assert!(!bob_oracle.is_super_admin);
    assert_eq!(bob_oracle.version, 2);
    let bob_apps: Vec<&str> = bob_oracle
        .accessible_apps
        .iter()
        .map(|a| a.app_slug.as_str())
        .collect();
    assert_eq!(bob_apps, vec!["billing", "shubh_oracle"]);

    let bob_billing = store
        .resolve_access("bob", "t1", "billing")
        .await
        .expect("resolve bob billing");
    assert!(bob_billing.has_access());
    assert_eq!(bob_billing.roles, vec!["cross_ops"]);
    assert!(bob_billing.can_quad("billing", "core", "item", "write"));

    // 空权限角色不授予任何应用访问权。
    let carol_billing = store
        .resolve_access("carol", "t1", "billing")
        .await
        .expect("resolve carol billing");
    assert!(!carol_billing.has_access());
    assert!(carol_billing.accessible_apps.is_empty());

    // 超管角色放行全部应用。
    let alice_billing = store
        .resolve_access("alice", "t1", "billing")
        .await
        .expect("resolve alice billing");
    assert!(alice_billing.has_access());
    assert!(alice_billing.is_super_admin);
    assert!(alice_billing.has_permission("billing:anything:x:y"));
    assert_eq!(alice_billing.accessible_apps.len(), 2);

    // slug 冲突校验与绑定不存在角色拒绝。
    let dup = store
        .upsert_role(IamRole::new("cross_ops", "Dup").with_id("other_id"))
        .await;
    assert!(matches!(dup, Err(IamError::InvalidInput { .. })));
    let missing = store.assign_role("bob", "t1", "nonexistent").await;
    assert!(matches!(missing, Err(IamError::InvalidInput { .. })));

    // 删除角色返回受影响用户并级联清理绑定。
    let deleted = store
        .delete_role(&r_cross_ops.id)
        .await
        .expect("delete cross_ops");
    assert!(deleted.existed);
    assert_eq!(deleted.affected_users, vec![("bob".into(), "t1".into())]);
    let bob_billing_after = store
        .resolve_access("bob", "t1", "billing")
        .await
        .expect("resolve bob billing after delete");
    assert!(!bob_billing_after.has_access());
    assert_eq!(bob_billing_after.accessible_apps.len(), 1);
    assert_eq!(
        bob_billing_after.accessible_apps[0].app_slug,
        "shubh_oracle"
    );

    let removed = store.revoke_user_all("bob").await.expect("revoke bob all");
    assert_eq!(removed, 1);
    let bob_after = store
        .resolve_access("bob", "t1", "shubh_oracle")
        .await
        .expect("resolve bob after");
    assert!(!bob_after.has_access());
    assert!(bob_after.accessible_apps.is_empty());
}

#[test]
fn iam_error_codes_and_statuses() {
    let cases = [
        (
            IamError::NotRegistered { role: "spoke" },
            "mesh_iam_not_registered",
            StatusCode::INTERNAL_SERVER_ERROR,
        ),
        (
            IamError::InvalidInput {
                message: "empty".to_owned(),
            },
            "mesh_iam_rejected",
            StatusCode::BAD_REQUEST,
        ),
        (
            IamError::Forbidden {
                message: "denied".to_owned(),
            },
            "mesh_iam_forbidden",
            StatusCode::FORBIDDEN,
        ),
        (
            IamError::Unavailable {
                message: "down".to_owned(),
            },
            "mesh_iam_unavailable",
            StatusCode::SERVICE_UNAVAILABLE,
        ),
        (
            IamError::Storage {
                message: "io".to_owned(),
            },
            "mesh_iam_failed",
            StatusCode::INTERNAL_SERVER_ERROR,
        ),
    ];
    for (err, expected_code, expected_status) in cases {
        assert_eq!(err.code(), expected_code);
        let app_err = AppErr::from(err);
        assert_eq!(app_err.code(), Some(expected_code));
        assert_eq!(app_err.status(), expected_status);
    }
    assert_eq!(WILDCARD_APP_SLUG, "*");
    assert_eq!(DEFAULT_TENANT_ID, "default");
}

#[cfg(feature = "mesh-iam-sql")]
#[test]
fn sql_ddl_covers_all_dialects() {
    use crate::mesh::iam::store::{
        iam_migrations, IAM_APPS_TABLE, IAM_ROLES_TABLE, IAM_USER_ROLES_TABLE,
    };

    assert_eq!(iam_migrations().len(), 1);
    assert!(!IAM_APPS_TABLE.is_empty());
    assert!(!IAM_ROLES_TABLE.is_empty());
    assert!(!IAM_USER_ROLES_TABLE.is_empty());
}

#[cfg(all(feature = "mesh-iam-sql", feature = "seaorm-sqlite"))]
#[tokio::test]
async fn sql_store_sqlite_migrations_and_rbac_crud() {
    use crate::mesh::iam::store::{iam_migrations, SqlIamStore};
    use sea_orm::Database;
    use sea_orm_migration::SchemaManager;

    let db = Database::connect("sqlite::memory:")
        .await
        .expect("connect sqlite memory");

    let manager = SchemaManager::new(&db);
    for migration in iam_migrations() {
        migration.up(&manager).await.expect("run iam migration up");
    }

    let store = SqlIamStore::from_connection(db.clone());
    store
        .register_app(sample_manifest("oracle", "Oracle", "https://oracle.local"))
        .await
        .expect("register oracle");
    store
        .register_app(sample_manifest(
            "billing",
            "Billing",
            "https://billing.local",
        ))
        .await
        .expect("register billing");

    let r1 = store
        .upsert_role(
            IamRole::new("finance", "Finance").with_permissions(["billing:core:item:read"]),
        )
        .await
        .expect("insert finance");
    assert_eq!(r1.version, 1);

    let r1_v2 = store
        .upsert_role(
            IamRole::new("finance", "Finance Pro")
                .with_permissions(["billing:core:item:read", "billing:core:item:write"]),
        )
        .await
        .expect("update finance");
    assert_eq!(r1_v2.version, 2);

    let r2 = store
        .upsert_role(IamRole::new("oracle_ops", "Oracle Ops").with_permission("oracle:*"))
        .await
        .expect("insert oracle_ops");

    assert!(store.assign_role("bob", "t1", &r1.id).await.unwrap());
    assert!(!store.assign_role("bob", "t1", &r1.id).await.unwrap());
    assert!(store.assign_role("bob", "t1", &r2.id).await.unwrap());

    let roles_page = store
        .list_roles(RoleFilter::default(), 0, 10)
        .await
        .unwrap();
    assert_eq!(roles_page.total, 2);

    let bindings_page = store
        .list_user_role_bindings(UserRoleFilter::default(), 0, 10)
        .await
        .unwrap();
    assert_eq!(bindings_page.total, 1);
    assert_eq!(
        bindings_page.items[0].role_slugs,
        vec!["finance", "oracle_ops"]
    );

    let bob_access = store.resolve_access("bob", "t1", "billing").await.unwrap();
    assert!(bob_access.has_access());
    assert!(bob_access.can_quad("billing", "core", "item", "write"));
    assert_eq!(bob_access.accessible_apps.len(), 2);

    let deleted = store.delete_role(&r1.id).await.unwrap();
    assert!(deleted.existed);
    assert_eq!(deleted.affected_users, vec![("bob".into(), "t1".into())]);
    assert!(store.get_role(&r1.id).await.unwrap().is_none());

    let removed = store.revoke_user_all("bob").await.unwrap();
    assert_eq!(removed, 1);

    for migration in iam_migrations().into_iter().rev() {
        migration
            .down(&manager)
            .await
            .expect("run iam migration down");
    }
}

#[tokio::test]
async fn hub_spoke_register_preserves_operator_hierarchy_metadata() {
    use crate::mesh::iam::hub::MeshIamHub;

    let hub = MeshIamHub::in_memory();
    hub.register_app_local(
        AppManifest::new("gw_miniapp_oracle", "Oracle", "https://oracle.local/admin")
            .with_category("增长核心")
            .with_parent("MiniApp 裂变站")
            .with_sort_order(50)
            .with_icon("sparkles"),
    )
    .await
    .expect("seed manifest");

    hub.register_app_from_spoke(
        AppManifest::new(
            "gw_miniapp_oracle",
            "Oracle V2",
            "https://oracle.local/admin",
        )
        .with_role("editor"),
    )
    .await
    .expect("spoke reconnect");

    let apps = hub.registered_apps().await.expect("list");
    assert_eq!(apps.len(), 1);
    assert_eq!(apps[0].display_name, "Oracle V2");
    assert_eq!(apps[0].category.as_deref(), Some("增长核心"));
    assert_eq!(apps[0].parent.as_deref(), Some("MiniApp 裂变站"));
    assert_eq!(apps[0].sort_order, 50);
    assert_eq!(apps[0].icon.as_deref(), Some("sparkles"));
    assert_eq!(apps[0].roles, vec!["editor"]);
}
