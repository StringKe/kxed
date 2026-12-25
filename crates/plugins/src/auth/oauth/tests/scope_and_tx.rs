use crate::auth::oauth::{
    MemoryOAuthIdentityStore, OAuthError, OAuthIdentityLink, OAuthIdentityStore,
};
#[cfg(feature = "testing")]
use crate::auth::{AppCtxAuth, AuthPlugin};
use serde_json::json;

fn link(subject: &str, provider: &str, external_sub: &str, linked_at: i64) -> OAuthIdentityLink {
    OAuthIdentityLink {
        subject: subject.to_owned(),
        provider: provider.to_owned(),
        external_sub: external_sub.to_owned(),
        email: Some(format!("{subject}@example.com")),
        email_verified: true,
        profile: json!({ "sub": external_sub }),
        linked_at,
    }
}

async fn verify_multi_scope_isolation(store: &impl OAuthIdentityStore) {
    let default_link = link("user-default", "google", "same-sub", 1_700_000_001);
    let br_link = link("user-br", "google", "same-sub", 1_700_000_002);
    let ph_link = link("user-ph", "google", "same-sub", 1_700_000_003);

    // 同一 (provider, external_sub) 在不同 scope 下互不冲突。
    store.link(default_link.clone()).await.unwrap();
    store
        .link_in_scope("site_br", br_link.clone())
        .await
        .unwrap();
    store
        .link_in_scope("site_ph", ph_link.clone())
        .await
        .unwrap();

    assert_eq!(
        store.find_by_external("google", "same-sub").await.unwrap(),
        Some(default_link.clone())
    );
    assert_eq!(
        store
            .find_by_external_in_scope("site_br", "google", "same-sub")
            .await
            .unwrap(),
        Some(br_link.clone())
    );
    assert_eq!(
        store
            .find_by_external_in_scope("site_ph", "google", "same-sub")
            .await
            .unwrap(),
        Some(ph_link.clone())
    );

    // 同一 scope 内不同主体争抢同一外部身份仍返回 AlreadyLinked。
    let conflict = link("user-br-other", "google", "same-sub", 1_700_000_010);
    assert!(matches!(
        store.link_in_scope("site_br", conflict).await,
        Err(OAuthError::AlreadyLinked)
    ));

    // 同 subject 跨不同 scope 时，list 与防自锁按 (scope, subject) 隔离。
    let shared_subject_br = link("shared-user", "apple", "ap-1", 1_700_000_020);
    let shared_subject_ph = link("shared-user", "apple", "ap-1", 1_700_000_021);
    store
        .link_in_scope("site_br", shared_subject_br.clone())
        .await
        .unwrap();
    store
        .link_in_scope("site_ph", shared_subject_ph.clone())
        .await
        .unwrap();
    assert_eq!(
        store
            .list_by_subject_in_scope("site_br", "shared-user")
            .await
            .unwrap(),
        vec![shared_subject_br]
    );
    assert!(matches!(
        store
            .unlink_in_scope("site_br", "shared-user", "apple", "ap-1", false)
            .await,
        Err(OAuthError::LastLoginFactor)
    ));
    store
        .unlink_in_scope("site_br", "shared-user", "apple", "ap-1", true)
        .await
        .unwrap();
    // 删除 site_br 不影响 site_ph。
    assert_eq!(
        store
            .list_by_subject_in_scope("site_ph", "shared-user")
            .await
            .unwrap(),
        vec![shared_subject_ph]
    );

    // 非法 scope（首尾空白或超长）返回 InvalidInput。
    assert!(matches!(
        store
            .find_by_external_in_scope(" site_br", "google", "same-sub")
            .await,
        Err(OAuthError::InvalidInput { .. })
    ));
    assert!(matches!(
        store
            .find_by_external_in_scope(&"s".repeat(129), "google", "same-sub")
            .await,
        Err(OAuthError::InvalidInput { .. })
    ));
}

#[tokio::test]
async fn memory_oauth_identity_store_isolates_scopes_and_scoped_views() {
    let store = MemoryOAuthIdentityStore::new();
    verify_multi_scope_isolation(&store).await;

    let br_view = store.scoped("site_br").unwrap();
    assert_eq!(br_view.scope(), "site_br");
    assert_eq!(
        br_view
            .find_by_external("google", "same-sub")
            .await
            .unwrap()
            .map(|item| item.subject),
        Some("user-br".to_owned())
    );
}

#[cfg(feature = "auth-sqlite")]
#[tokio::test]
async fn sql_oauth_identity_store_supports_scopes_external_tx_and_legacy_upgrade() {
    use crate::auth::oauth::SqlOAuthIdentityStore;
    use sea_orm::{ConnectionTrait, TransactionTrait};

    // 1) 新库多域隔离与 scoped 视图。
    let db = sea_orm::Database::connect("sqlite::memory:").await.unwrap();
    SqlOAuthIdentityStore::migrate(&db).await.unwrap();
    let store = SqlOAuthIdentityStore::new(db.clone()).await.unwrap();
    verify_multi_scope_isolation(&store).await;

    let ph_view = store.scoped("site_ph").unwrap();
    assert_eq!(ph_view.scope(), "site_ph");
    assert_eq!(
        ph_view
            .find_by_external("google", "same-sub")
            .await
            .unwrap()
            .map(|item| item.subject),
        Some("user-ph".to_owned())
    );

    // 2) 外部事务 link_in_tx / unlink_in_tx 的回滚与提交语义。
    let tx_rollback = db.begin().await.unwrap();
    let pending = link("tx-user", "google", "tx-sub-1", 1_700_000_100);
    store
        .link_in_tx_with_scope(&tx_rollback, "site_tx", pending.clone())
        .await
        .unwrap();
    assert_eq!(
        store
            .find_by_external_in_tx_with_scope(&tx_rollback, "site_tx", "google", "tx-sub-1")
            .await
            .unwrap(),
        Some(pending.clone())
    );
    tx_rollback.rollback().await.unwrap();
    assert_eq!(
        store
            .find_by_external_in_scope("site_tx", "google", "tx-sub-1")
            .await
            .unwrap(),
        None
    );

    let tx_commit = db.begin().await.unwrap();
    let scoped_tx = store.scoped("site_tx").unwrap();
    scoped_tx
        .link_in_tx(&tx_commit, pending.clone())
        .await
        .unwrap();
    tx_commit.commit().await.unwrap();
    assert_eq!(
        scoped_tx
            .find_by_external("google", "tx-sub-1")
            .await
            .unwrap(),
        Some(pending.clone())
    );

    let tx_unlink_rollback = db.begin().await.unwrap();
    assert!(matches!(
        scoped_tx
            .unlink_in_tx(&tx_unlink_rollback, "tx-user", "google", "tx-sub-1", false)
            .await,
        Err(OAuthError::LastLoginFactor)
    ));
    scoped_tx
        .unlink_in_tx(&tx_unlink_rollback, "tx-user", "google", "tx-sub-1", true)
        .await
        .unwrap();
    tx_unlink_rollback.rollback().await.unwrap();
    assert!(
        scoped_tx
            .find_by_external("google", "tx-sub-1")
            .await
            .unwrap()
            .is_some()
    );

    let tx_unlink_commit = db.begin().await.unwrap();
    scoped_tx
        .unlink_in_tx(&tx_unlink_commit, "tx-user", "google", "tx-sub-1", true)
        .await
        .unwrap();
    tx_unlink_commit.commit().await.unwrap();
    assert_eq!(
        scoped_tx
            .find_by_external("google", "tx-sub-1")
            .await
            .unwrap(),
        None
    );

    // 3) 存量无 scope 列旧表执行 migrate 自动升级并重建 (scope, provider, external_sub) 唯一索引。
    let legacy_db = sea_orm::Database::connect("sqlite::memory:").await.unwrap();
    legacy_db
        .execute_unprepared(
            "CREATE TABLE kxed_oauth_identities (\
                id BIGINT PRIMARY KEY, \
                provider VARCHAR(64) NOT NULL, \
                external_sub VARCHAR(255) NOT NULL, \
                subject VARCHAR(128) NOT NULL, \
                email VARCHAR(320) NULL, \
                email_verified SMALLINT NOT NULL DEFAULT 0, \
                profile TEXT NOT NULL, \
                linked_at BIGINT NOT NULL\
            )",
        )
        .await
        .unwrap();
    legacy_db
        .execute_unprepared(
            "CREATE UNIQUE INDEX kxed_oauth_identities_external \
             ON kxed_oauth_identities (provider, external_sub)",
        )
        .await
        .unwrap();
    legacy_db
        .execute_unprepared(
            "CREATE INDEX kxed_oauth_identities_subject ON kxed_oauth_identities (subject)",
        )
        .await
        .unwrap();
    legacy_db
        .execute_unprepared(
            "INSERT INTO kxed_oauth_identities \
             (id, provider, external_sub, subject, email, email_verified, profile, linked_at) \
             VALUES (1, 'google', 'legacy-sub', 'legacy-user', 'legacy@example.com', 1, '{}', 1700000000)",
        )
        .await
        .unwrap();

    SqlOAuthIdentityStore::migrate(&legacy_db).await.unwrap();
    SqlOAuthIdentityStore::migrate(&legacy_db).await.unwrap();
    let upgraded = SqlOAuthIdentityStore::new(legacy_db).await.unwrap();
    let existing = upgraded
        .find_by_external("google", "legacy-sub")
        .await
        .unwrap()
        .expect("legacy row must remain readable in default empty scope");
    assert_eq!(existing.subject, "legacy-user");
    // 同一个 (provider, external_sub) 现在可以在新 scope 下绑定另一主体。
    upgraded
        .link_in_scope(
            "site_new",
            link("new-tenant-user", "google", "legacy-sub", 1_700_000_999),
        )
        .await
        .unwrap();
    assert_eq!(
        upgraded
            .find_by_external_in_scope("site_new", "google", "legacy-sub")
            .await
            .unwrap()
            .map(|item| item.subject),
        Some("new-tenant-user".to_owned())
    );
}

#[cfg(feature = "testing")]
#[tokio::test]
async fn app_ctx_auth_exposes_oauth_store() {
    use kxed_core::testing::PluginHarness;

    let mut bare = PluginHarness::new().boot().await.expect("boot bare");
    let missing = bare.app().oauth_store();
    assert!(missing.is_err());
    bare.shutdown().await.expect("shutdown bare");

    let mut harness = PluginHarness::new()
        .plugin(AuthPlugin::new())
        .boot()
        .await
        .expect("boot auth plugin");
    let store = harness
        .app()
        .oauth_store()
        .expect("AppCtxAuth::oauth_store must resolve registered store");
    let record = link("ctx-user", "google", "ctx-sub-1", 1_700_000_500);
    store
        .link_in_scope("site_ctx", record.clone())
        .await
        .unwrap();
    assert_eq!(
        store
            .find_by_external_in_scope("site_ctx", "google", "ctx-sub-1")
            .await
            .unwrap(),
        Some(record)
    );
    harness.shutdown().await.expect("shutdown auth");
}
