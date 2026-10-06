use super::sql_audit::{audit_defaults, cleanup, soft_deletion};
use super::sql_writes::{concurrent_writers, same_second_activity};
use crate::{AuthPrincipal, AuthStore, LoginOptions, SqlAuthStore, StatefulAuthConfig};
use kxed_core::ExposeSecret;
use sea_orm::{ConnectOptions, Database};
use std::{
    sync::Arc,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

fn options(url: &str) -> ConnectOptions {
    let mut options = ConnectOptions::new(url);
    options
        .max_connections(8)
        .connect_timeout(Duration::from_secs(5))
        .acquire_timeout(Duration::from_secs(5))
        .sqlx_logging(false);
    #[cfg(feature = "storage-sqlite")]
    options.map_sqlx_sqlite_opts(|value| value.busy_timeout(Duration::from_secs(5)));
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
    let namespace = format!(
        "auth_test_{}_{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    );
    let one = Arc::new(SqlAuthStore::new(first.clone(), &namespace).await.unwrap());
    let two = Arc::new(SqlAuthStore::new(second.clone(), &namespace).await.unwrap());
    super::store::contract(one.clone(), two.clone()).await;
    concurrent_writers(one.clone(), two.clone()).await;
    same_second_activity(&first, one.clone(), &namespace).await;
    soft_deletion(&first, &namespace).await;
    audit_defaults(&first, &namespace).await;
    let auth = super::sessions(one, StatefulAuthConfig::default());
    let token = auth
        .issue_token(AuthPrincipal::new("restart-user"), LoginOptions::default())
        .await
        .unwrap();
    let isolated = SqlAuthStore::new(second.clone(), format!("{namespace}_other"))
        .await
        .unwrap();
    assert!(isolated
        .load(&token.session.id, token.session.created_at, false)
        .await
        .unwrap()
        .is_none());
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
            "tests::stateful::sql::shared_database_auth_contract",
            "--ignored",
        ])
        .env("KXED_AUTH_TEST_DATABASE_URL", url)
        .env("KXED_AUTH_CHILD_NAMESPACE", &namespace)
        .env("KXED_AUTH_CHILD_TOKEN", token.token.expose_secret())
        .status()
        .unwrap();
    assert!(status.success(), "authentication subprocess failed");
    let observer = super::sessions(two, StatefulAuthConfig::default());
    assert!(!observer.validate_identity(&identity).await.unwrap());
    assert!(!auth.validate_identity(&identity).await.unwrap());
    cleanup(&reopened, &namespace).await;
    second.close().await.unwrap();
    reopened.close().await.unwrap();
}

#[cfg(feature = "storage-sqlite")]
#[tokio::test]
async fn sqlite_connections_share_revocation_and_survive_reopen() {
    let name = format!(
        "kxed-auth-{}-{}.sqlite",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    );
    let path = std::env::temp_dir().join(name);
    contract(&format!("sqlite://{}?mode=rwc", path.display())).await;
    std::fs::remove_file(path).unwrap();
}

#[tokio::test]
#[ignore = "requires KXED_AUTH_TEST_DATABASE_URL pointing to an isolated PostgreSQL, MySQL or TiDB test database"]
async fn shared_database_auth_contract() {
    let url =
        std::env::var("KXED_AUTH_TEST_DATABASE_URL").expect("set KXED_AUTH_TEST_DATABASE_URL");
    if let Ok(namespace) = std::env::var("KXED_AUTH_CHILD_NAMESPACE") {
        let token = std::env::var("KXED_AUTH_CHILD_TOKEN").unwrap();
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
    contract(&url).await;
}
