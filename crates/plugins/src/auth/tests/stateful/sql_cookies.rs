//! PostgreSQL、MySQL 与 TiDB 上的 Cookie 登录轮换：两个插件实例共享 `SessionStore` 与认证记录表，一方轮换 Cookie ID、切换租户或登出后另一方立即按新状态认证。

use super::sql_shared::{cleanup, connect, namespace};
use crate::auth::{AuthPlugin, AuthPrincipal, AuthSessions, LoginOptions, SqlAuthStore};
use crate::session::{MemorySessionStore, Session, SessionPlugin, SessionRecords};
use kxed_core::testing::RunningPluginHarness;
use sea_orm::DatabaseConnection;
use std::sync::Arc;

async fn process(
    database: &DatabaseConnection,
    namespace: &str,
    cookies: &MemorySessionStore,
) -> RunningPluginHarness {
    let store = SqlAuthStore::new(database.clone(), namespace)
        .await
        .unwrap();
    super::harness()
        .plugin(SessionPlugin::backend(cookies.clone()))
        .plugin(
            AuthPlugin::new()
                .with_store(store, super::accepting())
                .with_sessions(),
        )
        .boot()
        .await
        .unwrap()
}

fn cookie(cookies: &MemorySessionStore, session: &Session) -> Session {
    Session::new(
        session.id(),
        Arc::new(SessionRecords::new(cookies.clone())),
        None,
    )
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires KXED_TEST_AUTH_DATABASE_URL pointing to an isolated PostgreSQL, MySQL or TiDB test database"]
async fn shared_database_cookie_rotation_tenant_switch_and_logout_are_seen_by_every_process() {
    let (one, two) = (connect().await, connect().await);
    let namespace = namespace("cookies");
    let cookies = MemorySessionStore::new(64, 64);
    let mut first_process = process(&one, &namespace, &cookies).await;
    let mut second_process = process(&two, &namespace, &cookies).await;
    let first = first_process.state::<AuthSessions>().unwrap();
    let second = second_process.state::<AuthSessions>().unwrap();

    let session = Session::new(None, Arc::new(SessionRecords::new(cookies.clone())), None);
    let info = first
        .login(
            &session,
            AuthPrincipal::new("alice"),
            LoginOptions::default(),
        )
        .await
        .unwrap();
    let signed_in = cookie(&cookies, &session);
    let identity = second
        .authenticate_session(&signed_in)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(identity.auth_session(), Some(info.id.as_str()));

    first.cycle_session(&session).await.unwrap();
    assert_ne!(session.id(), signed_in.id());
    let stale = Session::new(
        signed_in.id(),
        Arc::new(SessionRecords::new(cookies.clone())),
        None,
    );
    assert!(second.authenticate_session(&stale).await.unwrap().is_none());
    let rotated = cookie(&cookies, &session);
    let identity = second
        .authenticate_session(&rotated)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(identity.auth_session(), Some(info.id.as_str()));

    let switched = second
        .change_session_tenant(&rotated, Some("acme".to_owned()))
        .await
        .unwrap();
    assert_ne!(switched.id, info.id);
    assert!(first.session(&info.id).await.unwrap().is_none());
    let listed = first.sessions("alice").await.unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].tenant.as_deref(), Some("acme"));
    let current = cookie(&cookies, &rotated);
    let identity = first.authenticate_session(&current).await.unwrap().unwrap();
    assert_eq!(identity.tenant(), Some("acme"));

    first.logout(&current).await.unwrap();
    assert!(
        second
            .authenticate_session(&cookie(&cookies, &rotated))
            .await
            .unwrap()
            .is_none()
    );
    assert!(second.sessions("alice").await.unwrap().is_empty());

    first_process.shutdown().await.unwrap();
    second_process.shutdown().await.unwrap();
    cleanup(&one, &namespace).await;
    one.close().await.unwrap();
    two.close().await.unwrap();
}
