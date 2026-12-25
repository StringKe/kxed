//! 「记住我」登录：记录有效期取 `remember_lifetime` 且禁用闲置过期，会话 Cookie 携带持久到期时间；撤销与安全戳轮换照常使其失效，令牌签发拒绝该选项。

use super::AccountVersion;
use crate::auth::{
    AuthError, AuthGuard, AuthGuards, AuthPlugin, AuthPrincipal, AuthSessions, LoginOptions,
    MemoryAuthStore,
};
use crate::session::tower_sessions::Expiry;
use crate::session::{
    MemorySessionStore, PERSIST_UNTIL_KEY, Session, SessionPlugin, SessionRecords,
};
use kxed_core::ConfigLoader;
use kxed_core::testing::RunningPluginHarness;
use std::sync::Arc;
use std::sync::atomic::Ordering;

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
    assert_eq!(info.idle_secs, 0, "a remembered login never idles out");
    let Some(Expiry::AtDateTime(until)) = session.expiry() else {
        panic!("a remembered login gives the cookie a persistent expiry");
    };
    assert_eq!(until.unix_timestamp(), info.expires_at);
    let reopened = Session::new(session.id(), records.clone(), None);
    assert_eq!(
        reopened.get::<i64>(PERSIST_UNTIL_KEY).await.unwrap(),
        Some(info.expires_at)
    );
    assert!(
        auth.authenticate_session(&reopened)
            .await
            .unwrap()
            .is_some()
    );

    accounts.0.store(1, Ordering::SeqCst);
    assert!(
        auth.authenticate_session(&reopened)
            .await
            .unwrap()
            .is_none()
    );

    accounts.0.store(0, Ordering::SeqCst);
    let again = Session::new(None, records.clone(), None);
    auth.login(&again, alice(0), remembered()).await.unwrap();
    auth.revoke("alice", crate::auth::RevokeScope::All)
        .await
        .unwrap();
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
    assert_eq!(info.idle_secs, 1_800);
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
    assert_eq!(switched.idle_secs, 0);
    running.shutdown().await.unwrap();
}

/// 从认证记录推出的持久期限：session 上已写入的值与 handler 内 `session.expiry()` 都是它，提前下发的 cookie 读的就是后者。
async fn assert_persistent_until(
    session: &Session,
    records: &Arc<SessionRecords>,
    expires_at: i64,
) {
    let Some(Expiry::AtDateTime(until)) = session.expiry() else {
        panic!("the cookie keeps a persistent expiry inside the handler");
    };
    assert_eq!(until.unix_timestamp(), expires_at);
    let reopened = Session::new(session.id(), records.clone(), None);
    assert_eq!(
        reopened.get::<i64>(PERSIST_UNTIL_KEY).await.unwrap(),
        Some(expires_at)
    );
}

async fn two_guards(
    cookies: &MemorySessionStore,
) -> (RunningPluginHarness, Arc<AuthSessions>, Arc<AuthSessions>) {
    let admin = AuthGuard::new("admin")
        .unwrap()
        .with_store(MemoryAuthStore::new(16).unwrap(), super::accepting())
        .with_sessions();
    let running = super::harness()
        .plugin(SessionPlugin::backend(cookies.clone()))
        .plugin(
            AuthPlugin::new()
                .with_store(MemoryAuthStore::new(16).unwrap(), super::accepting())
                .with_sessions()
                .guard(admin),
        )
        .boot()
        .await
        .unwrap();
    let guards = running.state::<AuthGuards>().unwrap();
    let (user, admin) = (
        guards.get("user").unwrap().clone(),
        guards.get("admin").unwrap().clone(),
    );
    (running, user, admin)
}

#[tokio::test]
async fn a_plain_login_keeps_the_persistent_cookie_of_another_remembered_guard() {
    let cookies = MemorySessionStore::new(16, 16);
    let (mut running, user, admin) = two_guards(&cookies).await;
    let records = Arc::new(SessionRecords::new(cookies.clone()));
    let session = Session::new(None, records.clone(), None);
    let root = admin
        .login(&session, AuthPrincipal::new("root"), remembered())
        .await
        .unwrap();

    let next = Session::new(session.id(), records.clone(), None);
    let alice = user
        .login(&next, AuthPrincipal::new("alice"), LoginOptions::default())
        .await
        .unwrap();
    assert!(!alice.remember);
    assert_persistent_until(&next, &records, root.expires_at).await;
    assert!(admin.authenticate_session(&next).await.unwrap().is_some());
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn rotating_the_cookie_in_a_later_request_keeps_the_remembered_expiry() {
    let cookies = MemorySessionStore::new(16, 16);
    let (mut running, user, _admin) = two_guards(&cookies).await;
    let records = Arc::new(SessionRecords::new(cookies.clone()));
    let session = Session::new(None, records.clone(), None);
    let info = user.login(&session, alice(0), remembered()).await.unwrap();

    let next = Session::new(session.id(), records.clone(), None);
    assert_eq!(
        next.expiry(),
        None,
        "a new request starts from the layer default"
    );
    user.cycle_session(&next).await.unwrap();
    assert_ne!(next.id(), session.id());
    assert_persistent_until(&next, &records, info.expires_at).await;
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn a_tenant_switch_keeps_remember_however_little_lifetime_is_left() {
    let cookies = MemorySessionStore::new(16, 16);
    let (mut running, user, _admin) = two_guards(&cookies).await;
    let records = Arc::new(SessionRecords::new(cookies.clone()));
    let session = Session::new(None, records.clone(), None);
    let short = LoginOptions {
        lifetime_secs: Some(3_600),
        ..remembered()
    };
    user.login(&session, alice(0), short).await.unwrap();

    let next = Session::new(session.id(), records.clone(), None);
    let switched = user
        .change_session_tenant(&next, Some("tenant-a".into()))
        .await
        .unwrap();
    assert!(switched.remember);
    assert_eq!(switched.idle_secs, 0);
    assert_persistent_until(&next, &records, switched.expires_at).await;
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
            .config::<crate::auth::AuthConfig>();
        assert_eq!(loaded.is_ok(), accepted, "{value}");
    }
}
