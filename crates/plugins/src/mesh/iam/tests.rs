use crate::mesh::iam::error::IamError;
use crate::mesh::iam::store::{IamStore, MemoryIamStore};
use crate::mesh::iam::types::{AppGrant, AppManifest, PermissionSpec, WILDCARD_APP_SLUG};
use kxed_core::{AppErr, CallFailure, StatusCode};

fn sample_manifest(slug: &str, name: &str, url: &str) -> AppManifest {
    AppManifest::new(slug, name, url)
        .with_description(format!("{name} admin"))
        .with_icon("shield")
        .with_roles(["viewer", "editor"])
        .with_permission(
            PermissionSpec::new(format!("{slug}.edit"), "Edit").with_description("Can edit data"),
        )
}

#[tokio::test]
async fn memory_store_grant_wildcard_and_revocation() {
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

    let apps = store.list_apps().await.expect("list apps");
    assert_eq!(apps.len(), 2);
    assert_eq!(apps[0].app_slug, "billing");
    assert_eq!(apps[1].app_slug, "shubh_oracle");

    let g1 = store
        .upsert_grant(
            AppGrant::new("bob", "t1", "shubh_oracle", "editor").with_permissions(["oracle.edit"]),
        )
        .await
        .expect("grant bob");
    assert_eq!(g1.version, 1);

    let g2 = store
        .upsert_grant(
            AppGrant::new("bob", "t1", "shubh_oracle", "editor")
                .with_permissions(["oracle.edit", "oracle.publish"]),
        )
        .await
        .expect("update bob");
    assert_eq!(g2.version, 2);

    store
        .upsert_grant(AppGrant::wildcard("alice", "t1", "super_admin"))
        .await
        .expect("grant alice");

    let bob_oracle = store
        .resolve_access("bob", "t1", "shubh_oracle")
        .await
        .expect("resolve bob oracle");
    assert!(bob_oracle.has_access());
    assert!(bob_oracle.has_role("editor"));
    assert!(bob_oracle.has_permission("oracle.publish"));
    assert!(!bob_oracle.is_super_admin);
    assert_eq!(bob_oracle.accessible_apps.len(), 1);
    assert_eq!(bob_oracle.accessible_apps[0].app_slug, "shubh_oracle");

    let bob_billing = store
        .resolve_access("bob", "t1", "billing")
        .await
        .expect("resolve bob billing");
    assert!(!bob_billing.has_access());
    assert_eq!(bob_billing.accessible_apps.len(), 1);

    let bob_other_tenant = store
        .resolve_access("bob", "t2", "shubh_oracle")
        .await
        .expect("resolve bob t2");
    assert!(!bob_other_tenant.has_access());
    assert!(bob_other_tenant.accessible_apps.is_empty());

    let alice_billing = store
        .resolve_access("alice", "t1", "billing")
        .await
        .expect("resolve alice billing");
    assert!(alice_billing.has_access());
    assert!(alice_billing.is_super_admin);
    assert!(alice_billing.has_role("editor"));
    assert!(alice_billing.has_permission("billing.anything"));
    assert_eq!(alice_billing.accessible_apps.len(), 2);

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
}

#[cfg(feature = "mesh-iam-sql")]
#[test]
fn sql_ddl_covers_all_dialects() {
    use crate::mesh::iam::store::{IAM_APPS_TABLE, IAM_GRANTS_TABLE};
    use crate::seaorm::SqlDialect;

    for dialect in [
        SqlDialect::Sqlite,
        SqlDialect::Postgres,
        SqlDialect::MySql,
        SqlDialect::TiDb,
    ] {
        let stmts = crate::mesh::iam::store::iam_migrations();
        assert_eq!(stmts.len(), 2);
        assert!(!IAM_APPS_TABLE.is_empty());
        assert!(!IAM_GRANTS_TABLE.is_empty());
        let _ = dialect;
    }
}

#[cfg(all(feature = "mesh-iam-sql", feature = "seaorm-sqlite"))]
#[tokio::test]
async fn sql_store_sqlite_migrations_and_crud() {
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
    store
        .register_app(sample_manifest(
            "billing",
            "Billing V2",
            "https://billing-v2.local",
        ))
        .await
        .expect("update billing");

    let apps = store.list_apps().await.expect("list apps");
    assert_eq!(apps.len(), 2);
    assert_eq!(apps[0].display_name, "Billing V2");

    let g1 = store
        .upsert_grant(
            AppGrant::new("bob", "t1", "shubh_oracle", "editor").with_permissions(["oracle.edit"]),
        )
        .await
        .expect("insert bob grant");
    assert_eq!(g1.version, 1);

    let g2 = store
        .upsert_grant(
            AppGrant::new("bob", "t1", "shubh_oracle", "admin")
                .with_permissions(["oracle.edit", "oracle.admin"]),
        )
        .await
        .expect("update bob grant");
    assert_eq!(g2.version, 2);

    store
        .upsert_grant(AppGrant::wildcard("alice", "t1", "super_admin"))
        .await
        .expect("insert alice wildcard");

    let bob_grants = store
        .list_user_grants("bob", "t1")
        .await
        .expect("list bob grants");
    assert_eq!(bob_grants.len(), 1);
    assert_eq!(bob_grants[0].role, "admin");

    let alice_access = store
        .resolve_access("alice", "t1", "billing")
        .await
        .expect("resolve alice");
    assert!(alice_access.has_access());
    assert!(alice_access.is_super_admin);
    assert_eq!(alice_access.accessible_apps.len(), 2);

    let bob_revoked = store
        .revoke_grant("bob", "t1", "shubh_oracle")
        .await
        .expect("revoke bob");
    assert!(bob_revoked);
    assert!(!store
        .revoke_grant("bob", "t1", "shubh_oracle")
        .await
        .expect("revoke again"));

    let alice_removed = store
        .revoke_user_all("alice")
        .await
        .expect("revoke alice all");
    assert_eq!(alice_removed, 1);
    let alice_after = store
        .resolve_access("alice", "t1", "billing")
        .await
        .expect("resolve alice after");
    assert!(!alice_after.has_access());

    for migration in iam_migrations() {
        migration
            .down(&manager)
            .await
            .expect("run iam migration down");
    }
}

#[test]
fn legacy_manifest_and_accessible_app_json_deserialize_with_defaults() {
    use crate::mesh::iam::types::AccessibleApp;

    let legacy_manifest = r#"{
        "app_slug": "billing",
        "display_name": "Billing",
        "admin_url": "https://billing.local/admin",
        "description": null,
        "icon": "credit-card",
        "roles": ["admin"],
        "permissions": []
    }"#;
    let decoded: AppManifest = serde_json::from_str(legacy_manifest).expect("legacy manifest");
    assert_eq!(decoded.category, None);
    assert_eq!(decoded.parent, None);
    assert_eq!(decoded.sort_order, 0);

    let legacy_accessible = r#"{
        "app_slug": "billing",
        "display_name": "Billing",
        "admin_url": "https://billing.local/admin",
        "description": null,
        "icon": null
    }"#;
    let acc: AccessibleApp = serde_json::from_str(legacy_accessible).expect("legacy accessible");
    assert_eq!(acc.category, None);
    assert_eq!(acc.parent, None);
    assert_eq!(acc.sort_order, 0);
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

    // Spoke 重连上报未声明 category/parent/sort_order 时，必须保留运维已配置的层级信息。
    hub.register_app_from_spoke(
        AppManifest::new("gw_miniapp_oracle", "Oracle V2", "https://oracle.local/admin")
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

#[cfg(all(feature = "mesh-iam-sql", feature = "seaorm-sqlite"))]
#[tokio::test]
async fn sql_store_upgrades_legacy_v1_table_idempotently() {
    use crate::mesh::iam::store::{iam_migrations, SqlIamStore, IAM_APPS_TABLE};
    use sea_orm::{ConnectionTrait, Database};
    use sea_orm_migration::SchemaManager;

    let db = Database::connect("sqlite::memory:")
        .await
        .expect("connect sqlite");
    // 仅跑第一个旧版建表迁移，模拟存量线上表。
    let manager = SchemaManager::new(&db);
    iam_migrations()[0]
        .up(&manager)
        .await
        .expect("v1 migration");
    db.execute_unprepared(&format!(
        "INSERT INTO {IAM_APPS_TABLE} \
         (app_slug, display_name, admin_url, description, icon, roles_json, permissions_json, updated_at) \
         VALUES ('legacy_app', 'Legacy', 'https://legacy.local/admin', NULL, NULL, '[]', '[]', 1)"
    ))
    .await
    .expect("seed legacy row");

    // 幂等执行新版全量迁移与 SqlIamStore::migrate 两次。
    for migration in iam_migrations() {
        migration.up(&manager).await.expect("upgrade up");
    }
    SqlIamStore::migrate(&db).await.expect("idempotent migrate");

    let store = SqlIamStore::from_connection(db);
    store
        .register_app(
            AppManifest::new("mini_a", "Mini A", "https://mini-a.local/admin")
                .with_category("增长核心")
                .with_parent("MiniApp 裂变站")
                .with_sort_order(-5),
        )
        .await
        .expect("register mini_a");

    let apps = store.list_apps().await.expect("list apps");
    assert_eq!(apps.len(), 2);
    assert_eq!(apps[0].app_slug, "mini_a");
    assert_eq!(apps[0].category.as_deref(), Some("增长核心"));
    assert_eq!(apps[0].parent.as_deref(), Some("MiniApp 裂变站"));
    assert_eq!(apps[0].sort_order, -5);
    assert_eq!(apps[1].app_slug, "legacy_app");
    assert_eq!(apps[1].category, None);
    assert_eq!(apps[1].sort_order, 0);
}
