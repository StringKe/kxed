use crate::auth::oauth::{
    MemoryOAuthIdentityStore, OAuthEmailMatch, OAuthError, OAuthIdentityLink, OAuthIdentityProfile,
    OAuthIdentityStore, OAuthTables, can_auto_link_by_email, resolve_email_match,
};
use serde_json::json;

fn sample_link(
    subject: &str,
    provider: &str,
    external_sub: &str,
    linked_at: i64,
) -> OAuthIdentityLink {
    OAuthIdentityLink {
        subject: subject.to_owned(),
        provider: provider.to_owned(),
        external_sub: external_sub.to_owned(),
        email: Some(format!("{subject}@example.com")),
        email_verified: provider == "google",
        profile: json!({ "provider": provider, "sub": external_sub }),
        linked_at,
    }
}

async fn verify_identity_store_contract(store: &impl OAuthIdentityStore) {
    let google = sample_link("user-1", "google", "g-100", 1_700_000_001);
    let telegram = sample_link("user-1", "telegram", "tg-200", 1_700_000_002);

    store.link(google.clone()).await.unwrap();
    store.link(telegram.clone()).await.unwrap();

    let found = store
        .find_by_external("google", "g-100")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(found, google);

    let list = store.list_by_subject("user-1").await.unwrap();
    assert_eq!(list.len(), 2);
    assert_eq!(list[0].provider, "google");
    assert_eq!(list[1].provider, "telegram");

    // 同一主体重复绑定相同外部身份时幂等更新资料。
    let mut updated_google = google.clone();
    updated_google.profile = json!({ "provider": "google", "name": "Updated" });
    updated_google.linked_at = 1_700_000_010;
    store.link(updated_google.clone()).await.unwrap();
    assert_eq!(
        store.find_by_external("google", "g-100").await.unwrap(),
        Some(updated_google)
    );

    // 不同主体试图关联已被占用的 (provider, external_sub) 必须被拒绝。
    let hijacked = sample_link("user-2", "google", "g-100", 1_700_000_020);
    assert!(matches!(
        store.link(hijacked).await,
        Err(OAuthError::AlreadyLinked)
    ));

    // 试图解绑不存在或归属他人的外部身份返回 NotFound。
    assert!(matches!(
        store.unlink("user-2", "google", "g-100", true).await,
        Err(OAuthError::NotFound)
    ));

    // 有两条外部身份时，即使无其他本地登录因子，也允许先解绑其中一条。
    store
        .unlink("user-1", "telegram", "tg-200", false)
        .await
        .unwrap();
    assert_eq!(store.list_by_subject("user-1").await.unwrap().len(), 1);

    // 仅剩最后一条外部身份且无本地密码/其他登录因子时，必须拒绝解绑以防自锁。
    assert!(matches!(
        store.unlink("user-1", "google", "g-100", false).await,
        Err(OAuthError::LastLoginFactor)
    ));
    assert!(
        store
            .find_by_external("google", "g-100")
            .await
            .unwrap()
            .is_some()
    );

    // 当主体拥有其他登录因子（如已设密码）时，允许解绑最后一条外部身份。
    store
        .unlink("user-1", "google", "g-100", true)
        .await
        .unwrap();
    assert!(store.list_by_subject("user-1").await.unwrap().is_empty());
    assert!(
        store
            .find_by_external("google", "g-100")
            .await
            .unwrap()
            .is_none()
    );
}

#[test]
fn unverified_or_missing_email_is_rejected_from_auto_linking() {
    let unverified = OAuthIdentityProfile {
        provider: "github".to_owned(),
        external_sub: "gh-1".to_owned(),
        email: Some("victim@example.com".to_owned()),
        email_verified: false,
        display_name: None,
        username: Some("attacker".to_owned()),
        avatar_url: None,
        raw: json!({}),
    };
    assert!(!can_auto_link_by_email(&unverified));
    assert!(matches!(
        resolve_email_match(&unverified, Some("user-victim")),
        Err(OAuthError::EmailNotVerified)
    ));
    assert!(matches!(
        resolve_email_match(&unverified, None),
        Err(OAuthError::EmailNotVerified)
    ));

    let missing_email = OAuthIdentityProfile {
        email: None,
        email_verified: true,
        ..unverified.clone()
    };
    assert!(!can_auto_link_by_email(&missing_email));
    assert!(matches!(
        resolve_email_match(&missing_email, Some("user-victim")),
        Err(OAuthError::EmailNotVerified)
    ));

    let verified = OAuthIdentityProfile {
        provider: "google".to_owned(),
        external_sub: "g-7".to_owned(),
        email: Some("alice@example.com".to_owned()),
        email_verified: true,
        display_name: Some("Alice".to_owned()),
        username: None,
        avatar_url: None,
        raw: json!({}),
    };
    assert!(can_auto_link_by_email(&verified));
    assert_eq!(
        resolve_email_match(&verified, Some("user-alice")).unwrap(),
        OAuthEmailMatch::LinkExisting {
            subject: "user-alice".to_owned(),
            email: "alice@example.com".to_owned(),
        }
    );
    assert_eq!(
        resolve_email_match(&verified, None).unwrap(),
        OAuthEmailMatch::CreateNew {
            verified_email: "alice@example.com".to_owned(),
        }
    );
}

#[tokio::test]
async fn memory_oauth_identity_store_enforces_conflict_and_anti_lockout_guards() {
    let store = MemoryOAuthIdentityStore::new();
    assert!(store.is_process_local());
    verify_identity_store_contract(&store).await;
}

#[cfg(feature = "auth-sqlite")]
#[tokio::test]
async fn sql_oauth_identity_store_enforces_conflict_and_anti_lockout_guards() {
    use crate::auth::oauth::{OAUTH_IDENTITIES_TABLE, SqlOAuthIdentityStore};

    let db = sea_orm::Database::connect("sqlite::memory:").await.unwrap();
    // 连续执行两次迁移确认幂等且第二次走只读探测。
    SqlOAuthIdentityStore::migrate(&db).await.unwrap();
    SqlOAuthIdentityStore::migrate(&db).await.unwrap();

    let store = SqlOAuthIdentityStore::new(db).await.unwrap();
    assert!(store.is_process_local());
    assert_eq!(OAUTH_IDENTITIES_TABLE, "kxed_oauth_identities");
    verify_identity_store_contract(&store).await;
}

#[cfg(any(feature = "auth-sql", all(feature = "auth-oauth", feature = "seaorm")))]
#[test]
fn oauth_identity_ddl_defines_unique_external_index_for_all_dialects() {
    use crate::auth::oauth::store::sql_create_statements;
    use crate::seaorm::SqlDialect;

    let default_tables = OAuthTables::default();
    for dialect in [SqlDialect::MySql, SqlDialect::TiDb] {
        let statements = sql_create_statements(dialect, &default_tables);
        assert_eq!(statements.len(), 1, "{dialect:?}");
        assert!(statements[0].contains(
            "UNIQUE INDEX kxed_oauth_identities_external (scope, provider, external_sub)"
        ));
        assert!(statements[0].contains("INDEX kxed_oauth_identities_subject (scope, subject)"));
    }
    for dialect in [SqlDialect::Postgres, SqlDialect::Sqlite] {
        let statements = sql_create_statements(dialect, &default_tables);
        assert_eq!(statements.len(), 3, "{dialect:?}");
        assert!(statements[1].contains(
            "CREATE UNIQUE INDEX IF NOT EXISTS kxed_oauth_identities_external ON kxed_oauth_identities (scope, provider, external_sub)"
        ));
        assert!(statements[2].contains(
            "CREATE INDEX IF NOT EXISTS kxed_oauth_identities_subject ON kxed_oauth_identities (scope, subject)"
        ));
    }

    let custom_tables = OAuthTables::with_prefix("acme").unwrap();
    for dialect in [SqlDialect::MySql, SqlDialect::TiDb] {
        let statements = sql_create_statements(dialect, &custom_tables);
        assert!(statements[0].contains("CREATE TABLE IF NOT EXISTS acme_oauth_identities"));
        assert!(statements[0].contains(
            "UNIQUE INDEX acme_oauth_identities_external (scope, provider, external_sub)"
        ));
        assert!(statements[0].contains("INDEX acme_oauth_identities_subject (scope, subject)"));
    }
    for dialect in [SqlDialect::Postgres, SqlDialect::Sqlite] {
        let statements = sql_create_statements(dialect, &custom_tables);
        assert!(statements[0].contains("CREATE TABLE IF NOT EXISTS acme_oauth_identities"));
        assert!(statements[1].contains(
            "CREATE UNIQUE INDEX IF NOT EXISTS acme_oauth_identities_external ON acme_oauth_identities (scope, provider, external_sub)"
        ));
        assert!(statements[2].contains(
            "CREATE INDEX IF NOT EXISTS acme_oauth_identities_subject ON acme_oauth_identities (scope, subject)"
        ));
    }
}

#[test]
fn oauth_tables_validates_identifiers_and_prefixes() {
    assert_eq!(OAuthTables::default().identities, "kxed_oauth_identities");
    assert_eq!(
        OAuthTables::with_prefix("app").unwrap().identities,
        "app_oauth_identities"
    );
    assert_eq!(
        OAuthTables::with_prefix("app_").unwrap().identities,
        "app_oauth_identities"
    );
    assert!(OAuthTables::with_prefix("").is_err());
    assert!(OAuthTables::new("").is_err());
    assert!(OAuthTables::new("1bad").is_err());
    assert!(OAuthTables::new("bad;drop").is_err());
    assert!(OAuthTables::new("a".repeat(64)).is_err());
    let max_valid = OAuthTables::new("a".repeat(63)).unwrap();
    assert_eq!(max_valid.identities.len(), 63);
    #[cfg(any(feature = "auth-sql", all(feature = "auth-oauth", feature = "seaorm")))]
    {
        assert!(max_valid.external_index().len() <= 63);
        assert!(max_valid.subject_index().len() <= 63);
        assert_ne!(max_valid.external_index(), max_valid.subject_index());
    }
}

#[cfg(feature = "auth-sqlite")]
#[tokio::test]
async fn sql_oauth_identity_store_works_with_custom_table_prefix() {
    use crate::auth::oauth::SqlOAuthIdentityStore;
    use sea_orm::ConnectionTrait;

    let db = sea_orm::Database::connect("sqlite::memory:").await.unwrap();
    let tables = OAuthTables::with_prefix("custom_app").unwrap();
    SqlOAuthIdentityStore::migrate_with_tables(&db, &tables)
        .await
        .unwrap();
    SqlOAuthIdentityStore::migrate_with_tables(&db, &tables)
        .await
        .unwrap();

    // 默认表未创建，仅创建自定义表。
    assert!(
        db.execute_unprepared("SELECT 1 FROM kxed_oauth_identities LIMIT 1")
            .await
            .is_err()
    );
    assert!(
        db.execute_unprepared("SELECT 1 FROM custom_app_oauth_identities LIMIT 1")
            .await
            .is_ok()
    );

    let store = SqlOAuthIdentityStore::new_with_tables(db, tables.clone())
        .await
        .unwrap();
    assert_eq!(store.tables(), &tables);
    verify_identity_store_contract(&store).await;
}

#[cfg(feature = "auth-sqlite")]
#[tokio::test]
async fn auth_plugin_prefers_custom_oauth_store_and_honors_custom_oauth_tables() {
    use crate::auth::AuthPlugin;
    use kxed_core::plugin::PluginManager;
    use kxed_core::{ConfigLoader, ProcessTopology};
    use sea_orm::ConnectionTrait;
    use std::sync::Arc;

    // 1) 宿主注入自定义 OAuthIdentityStore 时优先使用，即使 AppState 中已有数据库连接。
    let db = sea_orm::Database::connect("sqlite::memory:").await.unwrap();
    let injected = Arc::new(MemoryOAuthIdentityStore::new());
    let link = sample_link("injected-user", "google", "g-injected", 1_700_000_001);
    injected.link(link.clone()).await.unwrap();

    let repo = ConfigLoader::testing().load().unwrap();
    let mut manager = PluginManager::new();
    manager.provide_framework_state(repo).unwrap();
    manager
        .provide_framework_state(ProcessTopology::single_process())
        .unwrap();
    manager.provide_framework_state(db.clone()).unwrap();
    manager
        .register(AuthPlugin::new().with_oauth_store(injected.clone()))
        .unwrap();
    manager.boot().await.unwrap();

    let resolved = manager
        .app_state()
        .get::<Arc<dyn OAuthIdentityStore>>()
        .expect("AuthPlugin must provide OAuthIdentityStore");
    assert_eq!(
        resolved
            .find_by_external("google", "g-injected")
            .await
            .unwrap(),
        Some(link)
    );
    // 跳过默认 SQL 建表。
    assert!(
        db.execute_unprepared("SELECT 1 FROM kxed_oauth_identities LIMIT 1")
            .await
            .is_err()
    );
    manager.shutdown().await.unwrap();

    // 2) 配置 with_oauth_tables 时启动自动按自定义表名建表并装配 SqlOAuthIdentityStore。
    let db2 = sea_orm::Database::connect("sqlite::memory:").await.unwrap();
    let custom_tables = OAuthTables::with_prefix("tenant_x").unwrap();
    let repo2 = ConfigLoader::testing().load().unwrap();
    let mut manager2 = PluginManager::new();
    manager2.provide_framework_state(repo2).unwrap();
    manager2
        .provide_framework_state(ProcessTopology::single_process())
        .unwrap();
    manager2.provide_framework_state(db2.clone()).unwrap();
    manager2
        .register(AuthPlugin::new().with_oauth_tables(custom_tables))
        .unwrap();
    manager2.boot().await.unwrap();

    let resolved2 = manager2
        .app_state()
        .get::<Arc<dyn OAuthIdentityStore>>()
        .expect("AuthPlugin must provide SqlOAuthIdentityStore");
    let link2 = sample_link("sql-user", "github", "gh-42", 1_700_000_099);
    resolved2.link(link2.clone()).await.unwrap();
    assert_eq!(
        resolved2.find_by_external("github", "gh-42").await.unwrap(),
        Some(link2)
    );
    assert!(
        db2.execute_unprepared("SELECT 1 FROM tenant_x_oauth_identities LIMIT 1")
            .await
            .is_ok()
    );
    assert!(
        db2.execute_unprepared("SELECT 1 FROM kxed_oauth_identities LIMIT 1")
            .await
            .is_err()
    );
    manager2.shutdown().await.unwrap();
}
