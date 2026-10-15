//! 「记住我」登录：记录期限取 `remember_lifetime` 且不闲置过期，session cookie 带持久期限；
//! 撤销与安全戳变化照常让它失效，token 签发不接受这个选项。

use super::AccountVersion;
use crate::{AuthError, AuthPlugin, AuthPrincipal, AuthSessions, LoginOptions, MemoryAuthStore};
use kxed_core::ConfigLoader;
use kxed_plugin_session::tower_sessions::Expiry;
use kxed_plugin_session::{
    MemorySessionStore, Session, SessionPlugin, SessionRecords, PERSIST_UNTIL_KEY,
};
use std::sync::atomic::Ordering;
use std::sync::Arc;

const DAY: i64 = 86_400;

fn remembered() -> LoginOptions {
    LoginOptions {
        remember: true,
        ..LoginOptions::default()
    }
}

fn alice(stamp: usize) -> AuthPrincipal {
    AuthPrincipal::new("alice").with_security_stamp(stamp.to_string())
}

#[tokio::test]
async fn a_remembered_login_outlives_the_session_lifetime_until_revoked_or_restamped() {
    let cookies = MemorySessionStore::new(16, 16);
    let accounts = Arc::new(AccountVersion::default());
    let mut running = super::harness()
        .plugin(SessionPlugin::backend(cookies.clone()))
        .plugin(
            AuthPlugin::new()
                .with_store(MemoryAuthStore::new(16).unwrap(), accounts.clone())
                .with_sessions(),
        )
        .boot()
        .await
        .unwrap();
    let auth = running.state::<AuthSessions>().unwrap();
    let records = Arc::new(SessionRecords::new(cookies.clone()));
    let session = Session::new(None, records.clone(), None);

    let info = auth.login(&session, alice(0), remembered()).await.unwrap();
    assert_eq!(info.expires_at - info.created_at, 30 * DAY);
    assert_eq!(info.idle_seconds, 0, "a remembered login never idles out");
    let Some(Expiry::AtDateTime(until)) = session.expiry() else {
        panic!("a remembered login gives the cookie a persistent expiry");
    };
    assert_eq!(until.unix_timestamp(), info.expires_at);
    let reopened = Session::new(session.id(), records.clone(), None);
    assert_eq!(
        reopened.get::<i64>(PERSIST_UNTIL_KEY).await.unwrap(),
        Some(info.expires_at)
    );
    assert!(auth
        .authenticate_session(&reopened)
        .await
        .unwrap()
        .is_some());

    accounts.0.store(1, Ordering::SeqCst);
    assert!(auth
        .authenticate_session(&reopened)
        .await
        .unwrap()
        .is_none());

    accounts.0.store(0, Ordering::SeqCst);
    let again = Session::new(None, records.clone(), None);
    auth.login(&again, alice(0), remembered()).await.unwrap();
    auth.revoke("alice", crate::RevokeScope::All).await.unwrap();
    assert!(auth.authenticate_session(&again).await.unwrap().is_none());
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn plain_logins_keep_the_session_lifetime_and_tokens_refuse_remember() {
    let cookies = MemorySessionStore::new(16, 16);
    let mut running = super::harness()
        .plugin(SessionPlugin::backend(cookies.clone()))
        .plugin(
            AuthPlugin::new()
                .with_store(MemoryAuthStore::new(16).unwrap(), super::accepting())
                .with_sessions(),
        )
        .boot()
        .await
        .unwrap();
    let auth = running.state::<AuthSessions>().unwrap();
    let records = Arc::new(SessionRecords::new(cookies.clone()));
    let session = Session::new(None, records.clone(), None);
    let info = auth
        .login(
            &session,
            AuthPrincipal::new("alice"),
            LoginOptions::default(),
        )
        .await
        .unwrap();
    assert_eq!(info.expires_at - info.created_at, DAY);
    assert_eq!(info.idle_seconds, 1_800);
    let reopened = Session::new(session.id(), records.clone(), None);
    assert_eq!(reopened.get::<i64>(PERSIST_UNTIL_KEY).await.unwrap(), None);

    assert_eq!(
        auth.issue_token(AuthPrincipal::new("alice"), remembered())
            .await
            .map(|_| ()),
        Err(AuthError::Invalid)
    );

    let remembered_session = Session::new(None, records, None);
    auth.login(&remembered_session, AuthPrincipal::new("bob"), remembered())
        .await
        .unwrap();
    let switched = auth
        .change_session_tenant(&remembered_session, Some("tenant-a".into()))
        .await
        .unwrap();
    assert!(switched.expires_at - switched.created_at > DAY);
    assert_eq!(switched.idle_seconds, 0);
    running.shutdown().await.unwrap();
}

#[test]
fn remember_lifetime_must_cover_the_session_lifetime_in_whole_seconds() {
    for (value, accepted) in [
        ("30d", true),
        ("1h", false),
        ("30d 500ms", false),
        ("2y", false),
    ] {
        let loaded = ConfigLoader::testing()
            .with_override("auth.stateful.remember_lifetime", value)
            .unwrap()
            .load()
            .unwrap()
            .config::<crate::AuthConfig>();
        assert_eq!(loaded.is_ok(), accepted, "{value}");
    }
}
