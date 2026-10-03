use crate::{AuthPlugin, AuthPrincipal, AuthSessions, LoginOptions, MemoryAuthStore};
use kxed_plugin_session::tower_sessions::session::Id;
use kxed_plugin_session::{
    is_authenticated, MokaStore, Session, SessionPlugin, SessionRecords, SessionStore,
};
use std::sync::Arc;

/// 登录把 cookie record 标为已登录；随后未认证请求批量建 session 只淘汰匿名池，登录态保留。
#[tokio::test]
async fn login_survives_an_anonymous_session_flood() {
    let cookies = MokaStore::new(2, 2);
    let mut running = super::harness()
        .plugin(SessionPlugin::with_backend(cookies.clone()))
        .plugin(
            AuthPlugin::new()
                .with_store(
                    Arc::new(MemoryAuthStore::new(16).unwrap()),
                    super::accepting(),
                )
                .with_sessions(),
        )
        .boot()
        .await
        .unwrap();
    let auth = running.state::<AuthSessions>().unwrap();
    let records = Arc::new(SessionRecords::new(cookies.clone()));
    let session = Session::new(None, records.clone(), None);
    session.insert("csrf", "before-login").await.unwrap();
    session.save().await.unwrap();
    assert!(!is_authenticated(&session).await.unwrap());
    auth.login(
        &session,
        AuthPrincipal::new("alice"),
        LoginOptions::default(),
    )
    .await
    .unwrap();
    assert!(is_authenticated(&session).await.unwrap());

    for _ in 0..64 {
        let anonymous = Session::new(None, records.clone(), None);
        anonymous.insert("csrf", "flood").await.unwrap();
        anonymous.save().await.unwrap();
    }
    let unknown = Id::default();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while cookies.anonymous_evicted() < 62 && std::time::Instant::now() < deadline {
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        records.load(&unknown).await.unwrap();
    }
    assert_eq!(cookies.anonymous_evicted(), 62);
    assert_eq!(cookies.evicted(), 0);
    let request = Session::new(session.id(), records.clone(), None);
    let identity = auth.authenticate_session(&request).await.unwrap().unwrap();
    assert_eq!(identity.subject(), "alice");
    assert!(auth.validate_identity(&identity).await.unwrap());

    auth.logout(&request).await.unwrap();
    assert!(records
        .load(&session.id().unwrap())
        .await
        .unwrap()
        .is_none());
    running.shutdown().await.unwrap();
}
