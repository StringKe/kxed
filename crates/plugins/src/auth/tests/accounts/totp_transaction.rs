use super::{account_id, accounts, unique};
use crate::auth::{AuthError, AuthPlugin, LoginOptions, LoginStep, TwoFactorAccounts};
use crate::seaorm::SeaOrmPlugin;
use crate::session::{MemorySessionStore, Session, SessionPlugin, SessionRecords};
use base64::{engine::general_purpose::STANDARD, Engine};
use kxed_core::crypto::MIN_APP_KEY_BYTES;
use kxed_core::testing::PluginHarness;
use kxed_core::{ExposeSecret, SecretString};
use sea_orm::{ConnectionTrait, DatabaseConnection};
use std::sync::Arc;

#[tokio::test]
async fn sqlite_totp_changes_roll_back_together_and_invalidate_credentials_when_revoke_fails() {
    let path = std::env::temp_dir().join(format!("kxed-{}.sqlite", unique("totp-atomic")));
    let mut running = PluginHarness::new()
        .config_override(
            "database.url",
            format!("sqlite://{}?mode=rwc", path.display()),
        )
        .config_override(
            "app.key",
            STANDARD.encode(std::array::from_fn::<u8, MIN_APP_KEY_BYTES, _>(|i| {
                7u8.wrapping_add((i as u8).wrapping_mul(37)) ^ (i as u8)
            })),
        )
        .plugin(SeaOrmPlugin::new())
        .plugin(SessionPlugin::backend(MemorySessionStore::new(16, 16)))
        .plugin(AuthPlugin::new().with_accounts().with_sessions())
        .boot()
        .await
        .unwrap();
    let accounts = accounts(&running);
    let db = running.require_state::<DatabaseConnection>().unwrap();
    let auth = accounts.auth_sessions();
    let name = unique("totp-atomic");
    let before = accounts
        .register(&name, SecretString::from("correct horse battery"))
        .await
        .unwrap();
    let id = account_id(&before.subject);
    let issued = auth
        .issue_token(before.clone(), LoginOptions::default())
        .await
        .unwrap();
    let identity = auth
        .authenticate_token(issued.token.expose_secret())
        .await
        .unwrap();
    let session = Session::new(
        None,
        Arc::new(SessionRecords::new(MemorySessionStore::new(16, 16))),
        None,
    );
    auth.login(&session, before.clone(), LoginOptions::default())
        .await
        .unwrap();
    let setup = accounts.totp_setup();
    let enrollment = setup.begin(&identity, "Acme", &name).await.unwrap();
    let code = super::two_factor::current_code(&enrollment.secret);

    db.execute_unprepared("CREATE TRIGGER refuse_recovery_insert BEFORE INSERT ON kxed_user_recovery_codes BEGIN SELECT RAISE(ABORT, 'insert refused'); END").await.unwrap();
    assert!(setup
        .confirm(&identity, &enrollment.setup, &code)
        .await
        .is_err());
    let unchanged = accounts.find_by_id(id).await.unwrap().unwrap();
    assert_eq!(Some(unchanged.security_stamp), before.security_stamp);
    assert!(unchanged.totp_secret.is_none());
    assert_eq!(unchanged.totp_last_step, 0);
    assert!(auth
        .authenticate_token(issued.token.expose_secret())
        .await
        .is_ok());
    assert!(auth.authenticate_session(&session).await.unwrap().is_some());
    db.execute_unprepared("DROP TRIGGER refuse_recovery_insert")
        .await
        .unwrap();

    for sql in [
        "CREATE TRIGGER refuse_auth_retire BEFORE UPDATE OF deleted_at ON kxed_auth_records BEGIN SELECT RAISE(ABORT, 'revoke refused'); END",
        "CREATE TRIGGER refuse_auth_delete BEFORE DELETE ON kxed_auth_records BEGIN SELECT RAISE(ABORT, 'revoke refused'); END",
    ] {
        db.execute_unprepared(sql).await.unwrap();
    }
    let codes = setup
        .confirm(
            &identity,
            &enrollment.setup,
            &super::two_factor::current_code(&enrollment.secret),
        )
        .await
        .unwrap();
    let enabled = accounts.find_by_id(id).await.unwrap().unwrap();
    assert_ne!(Some(enabled.security_stamp.clone()), before.security_stamp);
    assert!(enabled.totp_secret.is_some());
    assert!(!auth.sessions(&before.subject).await.unwrap().is_empty());
    assert_eq!(
        auth.authenticate_token(issued.token.expose_secret())
            .await
            .unwrap_err(),
        AuthError::Unauthorized
    );
    assert!(auth.authenticate_session(&session).await.unwrap().is_none());
    assert_eq!(
        auth.issue_token(before, LoginOptions::default())
            .await
            .err(),
        Some(AuthError::Unauthorized)
    );

    let LoginStep::Challenge(challenge) = accounts
        .login(&name, SecretString::from("correct horse battery"))
        .await
        .unwrap()
    else {
        panic!("enabled TOTP requires a challenge");
    };
    let principal = accounts.verify(&challenge, &codes[0]).await.unwrap();
    let issued = auth
        .issue_token(principal.clone(), LoginOptions::default())
        .await
        .unwrap();
    let identity = auth
        .authenticate_token(issued.token.expose_secret())
        .await
        .unwrap();
    let session = Session::new(
        None,
        Arc::new(SessionRecords::new(MemorySessionStore::new(16, 16))),
        None,
    );
    auth.login(&session, principal.clone(), LoginOptions::default())
        .await
        .unwrap();
    db.execute_unprepared("CREATE TRIGGER refuse_recovery_delete BEFORE DELETE ON kxed_user_recovery_codes BEGIN SELECT RAISE(ABORT, 'delete refused'); END").await.unwrap();
    assert!(setup.disable(&identity).await.is_err());
    let unchanged = accounts.find_by_id(id).await.unwrap().unwrap();
    assert_eq!(unchanged.security_stamp, enabled.security_stamp);
    assert_eq!(unchanged.totp_secret, enabled.totp_secret);
    assert_eq!(unchanged.totp_last_step, enabled.totp_last_step);
    assert!(auth
        .authenticate_token(issued.token.expose_secret())
        .await
        .is_ok());
    assert!(auth.authenticate_session(&session).await.unwrap().is_some());
    db.execute_unprepared("DROP TRIGGER refuse_recovery_delete")
        .await
        .unwrap();
    assert!(accounts
        .consume_recovery_code(&principal.subject, &codes[1])
        .await
        .unwrap());
    assert!(!accounts
        .consume_recovery_code(&principal.subject, &codes[1])
        .await
        .unwrap());

    setup.disable(&identity).await.unwrap();
    let disabled = accounts.find_by_id(id).await.unwrap().unwrap();
    assert_ne!(disabled.security_stamp, enabled.security_stamp);
    assert!(disabled.totp_secret.is_none());
    assert_eq!(disabled.totp_last_step, 0);
    assert_eq!(
        auth.authenticate_token(issued.token.expose_secret())
            .await
            .unwrap_err(),
        AuthError::Unauthorized
    );
    assert!(auth.authenticate_session(&session).await.unwrap().is_none());
    assert_eq!(
        auth.issue_token(principal, LoginOptions::default())
            .await
            .err(),
        Some(AuthError::Unauthorized)
    );
    assert_eq!(
        accounts
            .verify(&challenge, &codes[2])
            .await
            .unwrap_err()
            .code(),
        Some("invalid_login_challenge")
    );
    assert!(!accounts
        .consume_recovery_code(identity.subject(), &codes[2])
        .await
        .unwrap());
    for name in ["refuse_auth_retire", "refuse_auth_delete"] {
        db.execute_unprepared(&format!("DROP TRIGGER {name}"))
            .await
            .unwrap();
    }
    running.shutdown().await.unwrap();
    std::fs::remove_file(path).unwrap();
}
