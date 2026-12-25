use crate::auth::{AuthPlugin, AuthPrincipal, AuthSessions, LoginOptions, MemoryAuthStore};
use crate::session::tower_sessions::session::Id;
use crate::session::{
    MemorySessionStore, Session, SessionPlugin, SessionRecords, SessionStore, is_authenticated,
};
use std::sync::Arc;

/// 登录把 cookie record 标为已登录；随后未认证请求批量建 session 只淘汰匿名池，登录态保留。
#[tokio::test]
async fn login_survives_an_anonymous_session_flood() {
    let cookies = MemorySessionStore::new(2, 2);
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
    let deadline = std::time::Instant::now() + kxed_core::testing::EVENT_LIMIT;
    while cookies.anonymous_evict_total() < 62 && std::time::Instant::now() < deadline {
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        records.load(&unknown).await.unwrap();
    }
    assert_eq!(cookies.anonymous_evict_total(), 62);
    assert_eq!(cookies.evict_total(), 0);
    let request = Session::new(session.id(), records.clone(), None);
    let identity = auth.authenticate_session(&request).await.unwrap().unwrap();
    assert_eq!(identity.subject(), "alice");
    assert!(auth.is_identity_valid(&identity).await.unwrap());

    auth.logout(&request).await.unwrap();
    assert!(
        records
            .load(&session.id().unwrap())
            .await
            .unwrap()
            .is_none()
    );
    running.shutdown().await.unwrap();
}
