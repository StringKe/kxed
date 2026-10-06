use crate::{AuthPlugin, AuthPrincipal, AuthSessions, LoginOptions, MemoryAuthStore};
use kxed_plugin_session::{
    csrf_token, verify_csrf, CsrfError, MokaStore, Session, SessionPlugin, SessionRecords,
};
use std::sync::Arc;

/// 登录轮换 session 并清掉匿名阶段的数据：登录前渲染的表单带着旧 token 提交会被拒绝，新 token 可用。
#[tokio::test]
async fn login_discards_the_anonymous_csrf_token() {
    let cookies = MokaStore::new(16, 16);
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
    let session = Session::new(None, Arc::new(SessionRecords::new(cookies)), None);
    let anonymous = csrf_token(&session).await.unwrap();
    session.save().await.unwrap();
    verify_csrf(&session, &anonymous).await.unwrap();

    auth.login(
        &session,
        AuthPrincipal::new("alice"),
        LoginOptions::default(),
    )
    .await
    .unwrap();
    assert_eq!(
        verify_csrf(&session, &anonymous).await,
        Err(CsrfError::Rejected)
    );
    let signed_in = csrf_token(&session).await.unwrap();
    assert_ne!(signed_in, anonymous);
    verify_csrf(&session, &signed_in).await.unwrap();
    running.shutdown().await.unwrap();
}
