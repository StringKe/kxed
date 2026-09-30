//! 凭据变更在 service 提交后，认证存储的撤销清理失败不能把已生效的改动报成失败：
//! 旧 session 由新安全戳失效，页面照常转到登录页。

use super::support::{Browser, Fixture};
use axum::http::StatusCode;
use kxed_plugin_auth::{
    AuthAudit, AuthError, AuthFuture, AuthStore, LoginPolicy, MemoryAuthStore, RevokeScope,
    StoredAuthSession,
};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

struct FailingRevoke {
    inner: MemoryAuthStore,
    failing: AtomicBool,
}

impl AuthStore for FailingRevoke {
    fn health(&self) -> AuthFuture<'_, ()> {
        self.inner.health()
    }

    fn issue<'a>(
        &'a self,
        session: StoredAuthSession,
        policy: LoginPolicy,
        limit: usize,
        audit: &'a AuthAudit,
    ) -> AuthFuture<'a, ()> {
        self.inner.issue(session, policy, limit, audit)
    }

    fn replace<'a>(
        &'a self,
        current: &'a str,
        session: StoredAuthSession,
        audit: &'a AuthAudit,
    ) -> AuthFuture<'a, bool> {
        self.inner.replace(current, session, audit)
    }

    fn rebind<'a>(
        &'a self,
        id: &'a str,
        from: &'a str,
        to: &'a str,
        now: i64,
    ) -> AuthFuture<'a, bool> {
        self.inner.rebind(id, from, to, now)
    }

    fn load<'a>(
        &'a self,
        id: &'a str,
        now: i64,
        touch: bool,
    ) -> AuthFuture<'a, Option<StoredAuthSession>> {
        self.inner.load(id, now, touch)
    }

    fn list<'a>(&'a self, subject: &'a str, now: i64) -> AuthFuture<'a, Vec<StoredAuthSession>> {
        self.inner.list(subject, now)
    }

    fn revoke<'a>(
        &'a self,
        subject: &'a str,
        scope: RevokeScope,
        audit: &'a AuthAudit,
    ) -> AuthFuture<'a, u64> {
        if self.failing.load(Ordering::SeqCst) {
            return Box::pin(async { Err(AuthError::Unavailable) });
        }
        self.inner.revoke(subject, scope, audit)
    }

    fn prune(&self, now: i64, limit: usize) -> AuthFuture<'_, u64> {
        self.inner.prune(now, limit)
    }
}

async fn boot() -> (Fixture, Arc<FailingRevoke>, Browser) {
    let store = Arc::new(FailingRevoke {
        inner: MemoryAuthStore::new(256).unwrap(),
        failing: AtomicBool::new(false),
    });
    let mut fixture = Fixture::with_auth_store(store.clone()).await;
    fixture.browser.login().await;
    let mut other = Browser {
        router: fixture.browser.router.clone(),
        cookie: None,
    };
    other.login().await;
    (fixture, store, other)
}

#[tokio::test]
async fn a_committed_password_change_survives_a_failed_session_revocation() {
    let (mut fixture, store, mut other) = boot().await;
    let before = fixture.viewer().await;
    let profile = fixture.browser.get("/account/profile").await;
    store.failing.store(true, Ordering::SeqCst);
    let changed = fixture
        .browser
        .post(
            "/account/password",
            &profile.csrf(),
            &[
                ("current_password", "correct-password"),
                ("password", "new-password"),
                ("password_confirmation", "new-password"),
            ],
        )
        .await;
    assert_eq!(changed.status, StatusCode::SEE_OTHER, "{}", changed.html);
    assert_eq!(changed.location.as_deref(), Some("/account/login"));
    assert!(!fixture.accounts.valid(&before).await.unwrap());
    assert!(other.get("/who").await.html.contains("\"subject\":null"));
    fixture.running.shutdown().await.unwrap();
}

#[tokio::test]
async fn a_committed_totp_change_survives_a_failed_session_revocation() {
    let (mut fixture, store, mut other) = boot().await;
    let profile = fixture.browser.get("/account/profile").await;
    let setup = fixture
        .browser
        .post(
            "/account/totp-start",
            &profile.csrf(),
            &[("current_password", "correct-password")],
        )
        .await;
    store.failing.store(true, Ordering::SeqCst);
    let confirmed = fixture
        .browser
        .post(
            "/account/totp-confirm",
            &setup.csrf(),
            &[("code", "123456")],
        )
        .await;
    assert_eq!(
        confirmed.status,
        StatusCode::SEE_OTHER,
        "{}",
        confirmed.html
    );
    assert_eq!(confirmed.location.as_deref(), Some("/account/login"));
    assert!(other.get("/who").await.html.contains("\"subject\":null"));
    fixture.running.shutdown().await.unwrap();
}
