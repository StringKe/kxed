use super::sql_audit::{audit_defaults, cleanup, soft_deletion};
use super::sql_writes::{concurrent_writers, same_second_activity};
use crate::auth::{AuthPrincipal, AuthStore, LoginOptions, SqlAuthStore, StatefulAuthConfig};
use kxed_core::ExposeSecret;
use kxed_core::testing::EVENT_LIMIT;
use sea_orm::{ConnectOptions, Database};
use std::sync::Arc;

fn options(url: &str) -> ConnectOptions {
    let mut options = ConnectOptions::new(url);
    options
        .max_connections(8)
        .connect_timeout(EVENT_LIMIT)
        .acquire_timeout(EVENT_LIMIT)
        .sqlx_logging(false);
    #[cfg(feature = "auth-sqlite")]
    options.map_sqlx_sqlite_opts(|value| value.busy_timeout(EVENT_LIMIT));
    options
}

async fn contract(url: &str) {
    let first = Database::connect(options(url)).await.unwrap();
    let second = Database::connect(options(url)).await.unwrap();
    SqlAuthStore::migrate(&first, super::TEXT_IDS)
        .await
        .unwrap();
    SqlAuthStore::migrate(&second, super::TEXT_IDS)
        .await
        .unwrap();
    let namespace = super::sql_shared::namespace("test");
    let one = Arc::new(SqlAuthStore::new(first.clone(), &namespace).await.unwrap());
    let two = Arc::new(SqlAuthStore::new(second.clone(), &namespace).await.unwrap());
    Box::pin(super::store::contract(one.clone(), two.clone())).await;
    concurrent_writers(one.clone(), two.clone()).await;
    same_second_activity(&first, one.clone(), &namespace).await;
    soft_deletion(&first, &namespace).await;
    audit_defaults(&first, &namespace).await;
    super::session_source::source_contract(one.clone()).await;
    let auth = super::sessions(one, StatefulAuthConfig::default());
    let token = auth
        .issue_token(AuthPrincipal::new("restart-user"), LoginOptions::default())
        .await
        .unwrap();
    let isolated = SqlAuthStore::new(second.clone(), format!("{namespace}_other"))
        .await
        .unwrap();
    assert!(
        isolated
            .load(&token.session.id, token.session.created_at, false)
            .await
            .unwrap()
            .is_none()
    );
    drop(auth);
    first.close().await.unwrap();
    let reopened = Database::connect(options(url)).await.unwrap();
    let auth = super::sessions(
        Arc::new(
            SqlAuthStore::new(reopened.clone(), &namespace)
                .await
                .unwrap(),
        ),
        StatefulAuthConfig::default(),
    );
    let identity = auth
        .authenticate_token(token.token.expose_secret())
        .await
        .unwrap();
    assert_eq!(identity.subject(), "restart-user");
    let status = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "auth::tests::stateful::sql::shared_database_auth_contract",
            "--ignored",
        ])
        .env("KXED_TEST_AUTH_DATABASE_URL", url)
        .env("KXED_TEST_AUTH_CHILD_NAMESPACE", &namespace)
        .env("KXED_TEST_AUTH_CHILD_TOKEN", token.token.expose_secret())
        .status()
        .unwrap();
    assert!(status.success(), "authentication subprocess failed");
    let observer = super::sessions(two, StatefulAuthConfig::default());
    assert!(!observer.is_identity_valid(&identity).await.unwrap());
    assert!(!auth.is_identity_valid(&identity).await.unwrap());
    cleanup(&reopened, &namespace).await;
    second.close().await.unwrap();
    reopened.close().await.unwrap();
}

#[cfg(feature = "auth-sqlite")]
#[tokio::test]
async fn sqlite_connections_share_revocation_and_survive_reopen() {
    let name = format!("kxed-{}.sqlite", super::sql_shared::namespace("sqlite"));
    let path = std::env::temp_dir().join(name);
    Box::pin(contract(&format!("sqlite://{}?mode=rwc", path.display()))).await;
    std::fs::remove_file(path).unwrap();
}

#[tokio::test]
#[ignore = "requires KXED_TEST_AUTH_DATABASE_URL pointing to an isolated PostgreSQL, MySQL or TiDB test database"]
async fn shared_database_auth_contract() {
    let url =
        std::env::var("KXED_TEST_AUTH_DATABASE_URL").expect("set KXED_TEST_AUTH_DATABASE_URL");
    if let Ok(namespace) = std::env::var("KXED_TEST_AUTH_CHILD_NAMESPACE") {
        let token = std::env::var("KXED_TEST_AUTH_CHILD_TOKEN").unwrap();
        let database = Database::connect(options(&url)).await.unwrap();
        let auth = super::sessions(
            Arc::new(
                SqlAuthStore::new(database.clone(), namespace)
                    .await
                    .unwrap(),
            ),
            StatefulAuthConfig::default(),
        );
        let identity = auth.authenticate_token(&token).await.unwrap();
        assert_eq!(identity.subject(), "restart-user");
        assert!(auth.revoke_current(&identity).await.unwrap());
        database.close().await.unwrap();
        return;
    }
    assert!(
        url.starts_with("postgres://")
            || url.starts_with("postgresql://")
            || url.starts_with("mysql://")
    );
    Box::pin(contract(&url)).await;
}

/// 启用认证存储特性而未注册 `SeaOrmPlugin` 时，`config check` 预检与启动报同一错误并指明通过 facade 启用任一 `seaorm-*` 特性。
#[tokio::test]
async fn with_database_without_seaorm_names_the_facade_features() {
    use kxed_core::plugin::{Plugin, ProcessLocalProbe};
    let probe = ProcessLocalProbe::new(
        kxed_core::ConfigLoader::testing().load().unwrap(),
        Vec::new(),
    );
    let checked = crate::auth::AuthPlugin::new()
        .with_database(super::accepting())
        .check_config(&probe)
        .expect_err("the check must fail without SeaOrmPlugin")
        .to_string();
    let started = kxed_core::testing::PluginHarness::new()
        .plugin(crate::auth::AuthPlugin::new().with_database(super::accepting()))
        .boot()
        .await
        .err()
        .expect("boot must fail without SeaOrmPlugin");
    assert!(started.is_configuration(), "{started}");
    let started = started.to_string();
    for message in [&checked, &started] {
        assert!(
            message.contains("AuthPlugin::with_database requires SeaOrmPlugin"),
            "{message}"
        );
        assert!(message.contains("`seaorm-*`"), "{message}");
    }
    assert!(started.contains(&checked), "{started}\n{checked}");
}
