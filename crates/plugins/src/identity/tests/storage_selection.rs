use crate::identity::compat::UtcTimestamp;
use crate::identity::config::IdentityBackendKind;
use crate::identity::model::{User, UserKind, UserStatus};
use crate::identity::plugin::IdentityPlugin;
use crate::identity::service::IdentityHandle;
use crate::seaorm::{AppCtxDatabase, MigrationLock, SeaOrmPlugin};
use kxed_core::crypto::{AppKey, AppKeyRing};
use kxed_core::testing::PluginHarness;
use sea_orm_migration::SchemaManager;

fn mk_user(id: i64, realm: &str, public_id: &str, kind: UserKind) -> User {
    let now = UtcTimestamp::now();
    User {
        id,
        realm_id: realm.to_owned(),
        public_id: public_id.to_owned(),
        kind,
        status: UserStatus::Active,
        status_reason: None,
        merged_into_user_id: None,
        security_stamp: format!("stamp-{id}"),
        revoked_before_at: None,
        preferred_locale: Some("zh-CN".to_owned()),
        timezone: Some("Asia/Dubai".to_owned()),
        erased_at: None,
        lock_version: 0,
        created_at: now,
        created_by_id: Some(1),
        created_by_type: Some("employee".to_owned()),
        updated_at: now,
        updated_by_id: Some(1),
        updated_by_type: Some("employee".to_owned()),
        deleted_at: None,
        deleted_by_id: None,
        deleted_by_type: None,
    }
}

#[tokio::test]
async fn identity_storage_selection_respects_config_and_auto_migrate() {
    // 1. default() 与 with_sql() 在 auto_migrate=all 下均只建 audit_users（绝不建 kxed_users），且数据持久化可重开读回。
    for explicit_sql in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let url = format!("sqlite://{}/state.db?mode=rwc", dir.path().display());
        let boot = || {
            let ring = AppKeyRing::new(AppKey::from_bytes(&[7u8; 64]).unwrap(), None);
            let plugin = if explicit_sql {
                IdentityPlugin::with_sql()
            } else {
                IdentityPlugin::default()
            };
            PluginHarness::new()
                .config_override("identity.backend", "sql")
                .config_override("identity.table_prefix", "audit")
                .config_override("database.url", url.clone())
                .config_override("database.auto_migrate", "all")
                .plugin(SeaOrmPlugin::new().with_auto_migrate(MigrationLock::new("audit")))
                .plugin(plugin.with_keyring(ring).without_routes())
        };
        let mut running = boot().boot().await.unwrap();
        let db = running.app().db().unwrap();
        let schema = SchemaManager::new(&*db);
        assert!(schema.has_table("audit_users").await.unwrap());
        assert!(!schema.has_table("kxed_users").await.unwrap());
        let handle = running.require_state::<IdentityHandle>().unwrap();
        assert_eq!(handle.service().config().backend, IdentityBackendKind::Sql);
        handle
            .service()
            .store()
            .insert_user(mk_user(101, "main", "audit-101", UserKind::Member))
            .await
            .unwrap();
        drop(handle);
        drop(db);
        running.shutdown().await.unwrap();

        let mut next = boot().boot().await.unwrap();
        let handle = next.require_state::<IdentityHandle>().unwrap();
        assert!(
            handle
                .service()
                .store()
                .find_user_by_id(101)
                .await
                .unwrap()
                .is_some(),
            "explicit_sql={explicit_sql} should persist user across reopen"
        );
        next.shutdown().await.unwrap();
    }

    // 2. auto_migrate=off 时不建表，且不会静默回落到内存存储。
    {
        let dir = tempfile::tempdir().unwrap();
        let url = format!("sqlite://{}/off.db?mode=rwc", dir.path().display());
        let ring = AppKeyRing::new(AppKey::from_bytes(&[7u8; 64]).unwrap(), None);
        let mut running = PluginHarness::new()
            .config_override("identity.backend", "sql")
            .config_override("identity.table_prefix", "audit")
            .config_override("database.url", url)
            .config_override("database.auto_migrate", "off")
            .plugin(SeaOrmPlugin::new().with_auto_migrate(MigrationLock::new("audit_off")))
            .plugin(
                IdentityPlugin::default()
                    .with_keyring(ring)
                    .without_routes(),
            )
            .boot()
            .await
            .unwrap();
        let db = running.app().db().unwrap();
        let schema = SchemaManager::new(&*db);
        assert!(!schema.has_table("audit_users").await.unwrap());
        assert!(!schema.has_table("kxed_users").await.unwrap());
        let handle = running.require_state::<IdentityHandle>().unwrap();
        assert_eq!(handle.service().config().backend, IdentityBackendKind::Sql);
        assert!(
            handle
                .service()
                .store()
                .insert_user(mk_user(102, "main", "audit-102", UserKind::Member))
                .await
                .is_err(),
            "missing sql table must fail instead of silently writing to memory"
        );
        drop(handle);
        drop(db);
        running.shutdown().await.unwrap();
    }

    // 3. 构造器显式 with_memory() 与配置 identity.backend=sql 冲突时明确报错。
    {
        let ring = AppKeyRing::new(AppKey::from_bytes(&[7u8; 64]).unwrap(), None);
        let err = PluginHarness::new()
            .config_override("identity.backend", "sql")
            .config_override("database.url", "sqlite::memory:")
            .plugin(SeaOrmPlugin::new())
            .plugin(
                IdentityPlugin::with_memory()
                    .with_keyring(ring)
                    .without_routes(),
            )
            .boot()
            .await
            .err()
            .expect("explicit memory backend conflicting with identity.backend=sql must fail");
        assert!(err.to_string().contains("conflicts"), "{err}");
    }
}
