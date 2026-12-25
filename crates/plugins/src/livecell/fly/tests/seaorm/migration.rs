use super::{
    FlyAccounts, MigrationLock, NewAccount, PASSWORD, PluginHarness, SeaOrmPlugin, TOTP_KEY, plugin,
};
use std::sync::Arc;

#[tokio::test]
async fn auto_migrate_publishes_fly_account_and_audit_migrations_without_explicit_migrator() {
    use crate::seaorm::sea_orm::{ConnectionTrait, DatabaseConnection};

    let mut running = PluginHarness::new()
        .config_override("database.url", "sqlite::memory:")
        .config_override("fly.accounts.totp_key", TOTP_KEY)
        .plugin(SeaOrmPlugin::new().with_auto_migrate(MigrationLock::new("fly.auto_migrate")))
        .bundle(plugin().with_audit_log())
        .boot()
        .await
        .expect("FlyDatabaseAccountPlugin must auto-publish account and audit migrations");

    let accounts = running.require_state::<FlyAccounts>().unwrap();
    let admin = accounts.admin().unwrap();
    let tenants = [
        ("acme", "Acme", "admin"),
        ("north", "北区", "editor"),
        ("west", "West", "viewer"),
    ];
    for (tenant, label, _) in tenants {
        assert!(admin.create_tenant(tenant, label).await.unwrap());
        assert_eq!(
            admin.find_tenant(tenant).await.unwrap().unwrap().name,
            label
        );
    }
    let user = admin
        .create_user(NewAccount {
            username: "auto-migrated",
            display_name: "Auto",
            password: PASSWORD,
        })
        .await
        .unwrap();
    for (tenant, _, role) in tenants {
        assert!(
            admin
                .add_member_in_tenant(user, tenant, role)
                .await
                .unwrap()
        );
    }
    for (tenant, _, role) in tenants {
        let members = admin.list_members_in_tenant(tenant, None, 2).await.unwrap();
        assert_eq!(members.len(), 1, "{tenant}");
        assert_eq!(members[0].account.id, user);
        assert_eq!(members[0].role, role, "{tenant}");
    }

    let db = running.require_state::<DatabaseConnection>().unwrap();
    db.execute_unprepared("SELECT COUNT(*) FROM kxed_audit_log")
        .await
        .expect("with_audit_log must auto-publish kxed_audit_log migration");

    running.shutdown().await.unwrap();
}

struct AllowEverything;

impl kxed_core::auth::Authorizer for AllowEverything {
    fn inspect<'a>(
        &'a self,
        _request: &'a kxed_core::auth::AuthzRequest,
    ) -> kxed_core::auth::BoxFuture<
        'a,
        Result<kxed_core::auth::AuthzDecision, kxed_core::auth::AuthzError>,
    > {
        Box::pin(async { Ok(kxed_core::auth::AuthzDecision::allow(Vec::new(), 0)) })
    }

    fn plan_filter<'a>(
        &'a self,
        _request: &'a kxed_core::auth::FilterRequest,
    ) -> kxed_core::auth::BoxFuture<
        'a,
        Result<kxed_core::auth::FilterPlan, kxed_core::auth::AuthzError>,
    > {
        Box::pin(async { Ok(kxed_core::auth::FilterPlan::AllowAll) })
    }
}

/// Fly 提交被拒时框架总会往 `kxed_audit_log` 写一行 `denied`。应用接了自己的 `Authorizer`、又没开 `with_audit_log` 与 `with_export_audit` 时，也要有这张表。
#[tokio::test]
async fn denied_submit_rows_have_their_table_without_any_audit_opt_in() {
    use crate::seaorm::audit::history::{AuditLogQuery, AuditLogStore, LogLine};
    use kxed_core::audit::Actor;

    let mut running = PluginHarness::new()
        .config_override("database.url", "sqlite::memory:")
        .config_override("fly.accounts.totp_key", TOTP_KEY)
        .plugin(SeaOrmPlugin::new().with_auto_migrate(MigrationLock::new("fly.denied_table")))
        .bundle(plugin().with_authorizer(Arc::new(AllowEverything)))
        .boot()
        .await
        .expect("boot without any audit opt-in");

    let store = running
        .require_state::<Arc<dyn AuditLogStore>>()
        .expect("the Fly database plugin installs the default audit store");
    let actor = Actor::new("web", "1").unwrap();
    let tenants = ["acme", "north"];
    let actions = [("1", "export"), ("2", "update"), ("3", "delete")];
    for tenant_id in tenants {
        for (subject_id, action) in actions {
            store
                .write(LogLine {
                    kind: "denied",
                    subject: "orders",
                    subject_id,
                    tenant_id,
                    action,
                    changes: serde_json::json!({}),
                    actor: &actor,
                })
                .await
                .expect("the denied row must find kxed_audit_log");
        }
    }
    for tenant in tenants {
        let mut rows = store
            .query(AuditLogQuery {
                kind: Some("denied".to_owned()),
                tenant_id: Some(tenant.to_owned()),
                ..Default::default()
            })
            .await
            .unwrap();
        assert_eq!(rows.len(), actions.len());
        rows.sort_by(|a, b| a.subject_id.cmp(&b.subject_id));
        for (row, (id, action)) in rows.into_iter().zip(actions) {
            assert_eq!(row.kind, "denied");
            assert_eq!(row.subject, "orders");
            assert_eq!(row.tenant_id.as_deref(), Some(tenant));
            assert_eq!(row.subject_id, id);
            assert_eq!(row.action, action);
        }
    }
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn account_migration_keeps_tenants_without_enabling_audit() {
    let mut running = PluginHarness::new()
        .config_override("database.url", "sqlite::memory:")
        .config_override("fly.accounts.totp_key", TOTP_KEY)
        .plugin(SeaOrmPlugin::new().with_auto_migrate(MigrationLock::new("fly.tenants")))
        .bundle(plugin())
        .boot()
        .await
        .unwrap();
    let accounts = running.require_state::<FlyAccounts>().unwrap();
    let admin = accounts.admin().unwrap();
    let tenants = [("one", "First"), ("north", "北区"), ("third", "West")];
    for (id, label) in tenants {
        assert!(admin.find_tenant(id).await.unwrap().is_none());
        assert!(admin.create_tenant(id, label).await.unwrap());
    }
    for (id, label) in tenants {
        assert_eq!(admin.find_tenant(id).await.unwrap().unwrap().name, label);
    }
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn audit_migration_and_store_use_the_same_configured_table() {
    use crate::seaorm::audit::history::{AuditLogQuery, AuditLogStore};
    use crate::seaorm::sea_orm::{ConnectionTrait, DatabaseConnection, DbBackend, Statement};

    for (prefix, expected) in [
        ("sales", "sales_audit_log"),
        ("sales_", "sales_audit_log"),
        ("ops_2", "ops_2_audit_log"),
    ] {
        let mut running = PluginHarness::new()
            .config_override("database.url", "sqlite::memory:")
            .config_override("fly.accounts.totp_key", TOTP_KEY)
            .plugin(SeaOrmPlugin::new().with_auto_migrate(MigrationLock::new("fly.audit_prefix")))
            .bundle(
                plugin()
                    .with_authorizer(Arc::new(AllowEverything))
                    .with_audit_table_prefix(prefix)
                    .unwrap(),
            )
            .boot()
            .await
            .unwrap();
        let db = running.require_state::<DatabaseConnection>().unwrap();
        let tables = db
            .query_all_raw(Statement::from_string(
                DbBackend::Sqlite,
                "SELECT name FROM sqlite_master WHERE type = 'table' AND name GLOB '*_audit_log'",
            ))
            .await
            .unwrap();
        let names: Vec<String> = tables
            .iter()
            .map(|row| row.try_get("", "name").unwrap())
            .collect();
        assert_eq!(names, [expected], "{prefix}");
        let store = running.require_state::<Arc<dyn AuditLogStore>>().unwrap();
        assert!(
            store
                .query(AuditLogQuery::default())
                .await
                .unwrap()
                .is_empty()
        );
        running.shutdown().await.unwrap();
    }
}
