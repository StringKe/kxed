use kxed_core::{audit::ActorIdKind, testing::PluginHarness, ExposeSecret};
use kxed_plugin_auth::{
    sea_orm::{ConnectOptions, Database},
    AuthPlugin, AuthPrincipal, AuthSessions, LoginOptions, RevokeScope, SqlAuthStore,
};
use kxed_plugin_session::{MokaStore, Session, SessionPlugin, SessionRecords};
use std::sync::Arc;

pub async fn verify() -> Result<(), Box<dyn std::error::Error>> {
    let mut options = ConnectOptions::new("sqlite::memory:");
    options.max_connections(1).sqlx_logging(false);
    let database = Database::connect(options).await?;
    SqlAuthStore::migrate(&database, ActorIdKind::BigInt).await?;
    let store = Arc::new(SqlAuthStore::new(database.clone(), "consumer").await?);
    let cookies = MokaStore::new(16, 16);
    let mut running = PluginHarness::new()
        .plugin(SessionPlugin::with_backend(cookies.clone()))
        .plugin(AuthPlugin::new().with_store(store).with_sessions())
        .boot()
        .await?;
    let auth = running.require_state::<AuthSessions>()?;
    let token = auth
        .issue_token(AuthPrincipal::new("1001"), LoginOptions::default())
        .await?;
    let identity = auth.authenticate_token(token.token.expose_secret()).await?;
    let session = Session::new(None, Arc::new(SessionRecords::new(cookies)), None);
    auth.login(&session, AuthPrincipal::new("1001"), LoginOptions::default())
        .await?;
    assert_eq!(
        auth.authenticate_session(&session)
            .await?
            .unwrap()
            .subject(),
        "1001"
    );
    assert_eq!(auth.revoke("1001", RevokeScope::All).await?, 2);
    assert!(!auth.validate_identity(&identity).await?);
    assert!(auth.authenticate_session(&session).await?.is_none());
    running.shutdown().await?;
    database.close().await?;
    Ok(())
}
