use kxed_core::{testing::PluginHarness, ExposeSecret};
use kxed_plugin_auth::{
    sea_orm::{ConnectOptions, Database},
    AuthPlugin, AuthPrincipal, AuthSessions, LoginOptions, RevokeScope, SqlAuthStore,
};
use kxed_plugin_session::{MokaStore, Session, SessionPlugin};
use std::sync::Arc;

pub async fn verify() -> Result<(), Box<dyn std::error::Error>> {
    let mut options = ConnectOptions::new("sqlite::memory:");
    options.max_connections(1).sqlx_logging(false);
    let database = Database::connect(options).await?;
    SqlAuthStore::migrate(&database).await?;
    let store = Arc::new(SqlAuthStore::new(database.clone(), "consumer")?);
    let cookies = MokaStore::new(Some(16));
    let mut running = PluginHarness::new()
        .plugin(SessionPlugin::with_store(cookies.clone()))
        .plugin(AuthPlugin::new().with_store(store).with_sessions())
        .boot()
        .await?;
    let auth = running.require_state::<AuthSessions>()?;
    let token = auth
        .issue_token(AuthPrincipal::new("consumer-user"), LoginOptions::default())
        .await?;
    let identity = auth.authenticate_token(token.token.expose_secret()).await?;
    let session = Session::new(None, Arc::new(cookies), None);
    auth.login(
        &session,
        AuthPrincipal::new("consumer-user"),
        LoginOptions::default(),
    )
    .await?;
    assert_eq!(
        auth.authenticate_session(&session)
            .await?
            .unwrap()
            .subject(),
        "consumer-user"
    );
    assert_eq!(auth.revoke("consumer-user", RevokeScope::All).await?, 2);
    assert!(!auth.validate_identity(&identity).await?);
    assert!(auth.authenticate_session(&session).await?.is_none());
    running.shutdown().await?;
    database.close().await?;
    Ok(())
}
