use crate::auth::{AuthPlugin, AuthPrincipal, AuthSessions, LoginOptions, MemoryAuthStore};
use crate::session::{
    csrf_token, verify_csrf, CsrfError, MemorySessionStore, Session, SessionPlugin, SessionRecords,
};
use std::sync::Arc;

/// 登录轮换会话并清空匿名阶段数据：登录前渲染表单携带的匿名阶段令牌提交被拒，轮换后生成的新令牌可用。
#[tokio::test]
async fn login_discards_the_anonymous_csrf_token() {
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
