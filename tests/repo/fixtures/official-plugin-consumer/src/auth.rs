use kxed_core::{audit::AuditConfig, testing::PluginHarness, ConfigLoader, ExposeSecret};
use kxed_plugins::auth::{
    sea_orm::{ConnectOptions, Database},
    AuthError, AuthPlugin, AuthPrincipal, AuthSessionValidator, AuthSessions, LoginOptions,
    RevokeScope, SqlAuthStore, StoredAuthSession,
};
use kxed_plugins::session::{MemorySessionStore, Session, SessionPlugin, SessionRecords};
use std::sync::Arc;

/// consumer 没有账户表，账户总是有效；真实应用在这里查询账户状态与安全戳。
struct Accounts;

impl AuthSessionValidator for Accounts {
    async fn is_valid(&self, _: &StoredAuthSession) -> Result<bool, AuthError> {
        Ok(true)
    }
}

pub async fn verify() -> Result<(), Box<dyn std::error::Error>> {
    let mut options = ConnectOptions::new("sqlite::memory:");
    options.max_connections(1).sqlx_logging(false);
    let database = Database::connect(options).await?;
    let audit = ConfigLoader::testing().load()?.config::<AuditConfig>()?;
    SqlAuthStore::migrate(&database, audit.actor_id_kind()).await?;
    let store = Arc::new(SqlAuthStore::new(database.clone(), "consumer").await?);
    let cookies = MemorySessionStore::new(16, 16);
    let mut running = PluginHarness::new()
        .plugin(SessionPlugin::backend(cookies.clone()))
        .plugin(
            AuthPlugin::new()
                .with_store(store, Accounts)
                .with_sessions(),
        )
        .boot()
        .await?;
    let auth = running.require_state::<AuthSessions>()?;
    let token = auth
        .issue_token(AuthPrincipal::new("1001"), LoginOptions::default())
        .await?;
    let identity = auth.authenticate_token(token.token.expose_secret()).await?;
    let session = Session::new(None, Arc::new(SessionRecords::new(cookies)), None);
    auth.login(
        &session,
        AuthPrincipal::new("1001"),
        LoginOptions::default(),
    )
    .await?;
    assert_eq!(
        auth.authenticate_session(&session)
            .await?
            .unwrap()
            .subject(),
        "1001"
    );
    assert_eq!(auth.revoke("1001", RevokeScope::All).await?, 2);
    assert!(!auth.is_identity_valid(&identity).await?);
    assert!(auth.authenticate_session(&session).await?.is_none());
    running.shutdown().await?;
    database.close().await?;
    Ok(())
}
