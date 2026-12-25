//! 凭据变更在 service 提交后，认证存储的撤销清理失败不能把已生效的改动报成失败：此前签发的 session 由新安全戳失效，页面照常转到登录页。

use super::support::{Browser, Fixture};
use crate::auth::{
    AuthAudit, AuthError, AuthStore, LoginPolicy, MemoryAuthStore, RevokeScope, StoredAuthSession,
};
use kxed_core::http::StatusCode;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

struct FailingRevoke {
    inner: MemoryAuthStore,
    failing: AtomicBool,
}

impl AuthStore for FailingRevoke {
    async fn health(&self) -> Result<(), AuthError> {
        self.inner.health().await
    }

    async fn issue(
        &self,
        session: StoredAuthSession,
        policy: LoginPolicy,
        limit: usize,
        audit: &AuthAudit,
    ) -> Result<(), AuthError> {
        self.inner.issue(session, policy, limit, audit).await
    }

    async fn replace(
        &self,
        current: &str,
        session: StoredAuthSession,
        audit: &AuthAudit,
    ) -> Result<bool, AuthError> {
        self.inner.replace(current, session, audit).await
    }

    async fn rebind(&self, id: &str, from: &str, to: &str, now: i64) -> Result<bool, AuthError> {
        self.inner.rebind(id, from, to, now).await
    }

    async fn load(
        &self,
        id: &str,
        now: i64,
        touch: bool,
    ) -> Result<Option<StoredAuthSession>, AuthError> {
        self.inner.load(id, now, touch).await
    }

    async fn list(&self, subject: &str, now: i64) -> Result<Vec<StoredAuthSession>, AuthError> {
        self.inner.list(subject, now).await
    }

    async fn revoke(
        &self,
        subject: &str,
        scope: RevokeScope,
        audit: &AuthAudit,
    ) -> Result<u64, AuthError> {
        if self.failing.load(Ordering::SeqCst) {
            return Err(AuthError::Unavailable);
        }
        self.inner.revoke(subject, scope, audit).await
    }

    async fn prune(&self, now: i64, limit: usize) -> Result<u64, AuthError> {
        self.inner.prune(now, limit).await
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
    assert!(!fixture.accounts.is_session_valid(&before).await.unwrap());
    assert!(other.get("/who").await.html.contains("\"subject\":null"));
    fixture.running.shutdown().await.unwrap();
}

/// 改密后被退出的登录页说明一次为什么要重新登录，之后不再显示。
#[tokio::test]
async fn the_login_page_after_a_password_change_says_so_once() {
    let mut fixture = Fixture::boot().await;
    fixture.browser.login().await;
    let profile = fixture.browser.get("/account/profile").await;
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
    assert_eq!(changed.location.as_deref(), Some("/account/login"));
    let notice = "Password changed. Sign in with your new password.";
    says_once(&mut fixture.browser, notice).await;
    fixture.running.shutdown().await.unwrap();
}

/// 登录页显示一次结果提示，再打开时不再显示。
async fn says_once(browser: &mut Browser, notice: &str) {
    let login = browser.get("/account/login").await;
    assert_eq!(login.status, StatusCode::OK, "{}", login.html);
    assert!(login.html.contains(notice), "{}", login.html);
    let again = browser.get("/account/login").await;
    assert!(!again.html.contains(notice), "{}", again.html);
}

/// 启用、停用验证器与主动退出和改密一样，被送回的登录页说明一次结果。
#[tokio::test]
async fn the_login_page_after_a_totp_change_or_a_sign_out_says_so_once() {
    let mut fixture = Fixture::boot().await;
    fixture.browser.login().await;
    let profile = fixture.browser.get("/account/profile").await;
    let start = [("current_password", "correct-password")];
    let setup = fixture
        .browser
        .post("/account/totp-start", &profile.csrf(), &start)
        .await;
    let code = [("code", "123456")];
    let enabled = fixture
        .browser
        .post("/account/totp-confirm", &setup.csrf(), &code)
        .await;
    assert_eq!(enabled.location.as_deref(), Some("/account/profile"));
    let profile = fixture.browser.get("/account/profile").await;
    assert_eq!(profile.status, StatusCode::OK, "{}", profile.html);
    assert!(
        profile.html.contains(
            "Two-factor authentication enabled. Save your one-time recovery codes below."
        ),
        "{}",
        profile.html
    );
    assert!(
        profile
            .html
            .contains("<li class=\"kxed-recovery-code\"><!--kx:t-->recovery-code<!--/kx:t--></li>"),
        "{}",
        profile.html
    );
    let again = fixture.browser.get("/account/profile").await;
    assert!(
        !again
            .html
            .contains("<li class=\"kxed-recovery-code\"><!--kx:t-->recovery-code<!--/kx:t--></li>"),
        "{}",
        again.html
    );
    assert!(!again.html.contains("data-kxed-recovery-codes-once"));

    let disable = [("current_password", "correct-password"), ("code", "123456")];
    let disabled = fixture
        .browser
        .post("/account/totp-disable", &again.csrf(), &disable)
        .await;
    assert_eq!(disabled.location.as_deref(), Some("/account/login"));
    says_once(
        &mut fixture.browser,
        "Two-factor authentication disabled. Sign in again with your password.",
    )
    .await;

    fixture.browser.login().await;
    let profile = fixture.browser.get("/account/profile").await;
    let signed_out = fixture
        .browser
        .post("/account/logout", &profile.csrf(), &[])
        .await;
    assert_eq!(signed_out.location.as_deref(), Some("/account/login"));
    says_once(&mut fixture.browser, "You have signed out.").await;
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
