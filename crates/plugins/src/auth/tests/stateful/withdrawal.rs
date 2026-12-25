use crate::auth::{
    AuthAudit, AuthError, AuthPlugin, AuthPrincipal, AuthSessions, AuthStore, LoginOptions,
    LoginPolicy, MemoryAuthStore, RevokeScope, StoredAuthSession,
};
use crate::session::{
    MemorySessionStore, Session, SessionPlugin, SessionRecords, is_authenticated,
};
use kxed_core::testing::RunningPluginHarness;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use tokio::sync::Notify;

/// `hang` 时 `issue` 在写入前挂起，`commit_then_fail` 时 `issue` 落盘后返回错误以模拟提交后超时，`revoke_hang` 时按会话撤销挂起至 `revoke_release` 放行。
struct IssueFaults {
    inner: MemoryAuthStore,
    hang: AtomicBool,
    commit_then_fail: AtomicBool,
    entered: Notify,
    revoke_hang: AtomicBool,
    revoke_entered: Notify,
    revoke_release: Notify,
}

impl AuthStore for IssueFaults {
    async fn health(&self) -> Result<(), AuthError> {
        self.inner.health().await
    }
    async fn issue(
        &self,
        record: StoredAuthSession,
        policy: LoginPolicy,
        limit: usize,
        audit: &AuthAudit,
    ) -> Result<(), AuthError> {
        self.entered.notify_one();
        if self.hang.load(Ordering::SeqCst) {
            std::future::pending::<()>().await;
        }
        self.inner.issue(record, policy, limit, audit).await?;
        if self.commit_then_fail.load(Ordering::SeqCst) {
            return Err(AuthError::Unavailable);
        }
        Ok(())
    }
    async fn replace(
        &self,
        current: &str,
        record: StoredAuthSession,
        audit: &AuthAudit,
    ) -> Result<bool, AuthError> {
        self.inner.replace(current, record, audit).await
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
        if matches!(scope, RevokeScope::Session(_)) {
            self.revoke_entered.notify_one();
            if self.revoke_hang.load(Ordering::SeqCst) {
                self.revoke_release.notified().await;
            }
        }
        self.inner.revoke(subject, scope, audit).await
    }
    async fn prune(&self, now: i64, limit: usize) -> Result<u64, AuthError> {
        self.inner.prune(now, limit).await
    }
}

impl IssueFaults {
    fn new() -> Self {
        Self {
            inner: MemoryAuthStore::new(16).unwrap(),
            hang: AtomicBool::new(false),
            commit_then_fail: AtomicBool::new(false),
            entered: Notify::new(),
            revoke_hang: AtomicBool::new(false),
            revoke_entered: Notify::new(),
            revoke_release: Notify::new(),
        }
    }
}

async fn boot(store: Arc<IssueFaults>, cookies: &MemorySessionStore) -> RunningPluginHarness {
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

async fn live_records(store: &IssueFaults, subject: &str) -> usize {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;
    store.list(subject, now).await.unwrap().len()
}

fn reopened(session: &Session, cookies: &MemorySessionStore) -> Session {
    Session::new(
        session.id(),
        Arc::new(SessionRecords::new(cookies.clone())),
        None,
    )
}

#[tokio::test]
async fn a_login_dropped_after_binding_the_cookie_leaves_no_authenticated_session() {
    let cookies = MemorySessionStore::new(16, 16);
    let store = Arc::new(IssueFaults::new());
    store.hang.store(true, Ordering::SeqCst);
    let mut running = boot(store.clone(), &cookies).await;
    let auth = running.state::<AuthSessions>().unwrap();
    let session = Session::new(None, Arc::new(SessionRecords::new(cookies.clone())), None);

    let login = tokio::spawn({
        let (auth, session) = (auth.clone(), session.clone());
        async move {
            auth.login(
                &session,
                AuthPrincipal::new("alice"),
                LoginOptions::default(),
            )
            .await
        }
    });
    store.entered.notified().await;
    assert!(
        is_authenticated(&reopened(&session, &cookies))
            .await
            .unwrap()
    );
    login.abort();
    let _ = login.await;

    tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, async {
        while is_authenticated(&reopened(&session, &cookies))
            .await
            .unwrap()
        {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the cancelled login left the cookie session in the authenticated pool");
    let current = reopened(&session, &cookies);
    assert_eq!(auth.authenticate_session(&current).await.unwrap(), None);
    assert_eq!(live_records(&store, "alice").await, 0);
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn an_issue_that_commits_but_reports_failure_does_not_keep_the_record() {
    let cookies = MemorySessionStore::new(16, 16);
    let store = Arc::new(IssueFaults::new());
    store.commit_then_fail.store(true, Ordering::SeqCst);
    let mut running = boot(store.clone(), &cookies).await;
    let auth = running.state::<AuthSessions>().unwrap();

    let issued = auth
        .issue_token(AuthPrincipal::new("alice"), LoginOptions::default())
        .await;
    assert!(matches!(issued, Err(AuthError::Unavailable)));
    assert_eq!(live_records(&store, "alice").await, 0);

    let session = Session::new(None, Arc::new(SessionRecords::new(cookies.clone())), None);
    let login = auth
        .login(
            &session,
            AuthPrincipal::new("alice"),
            LoginOptions::default(),
        )
        .await;
    assert!(matches!(login, Err(AuthError::Unavailable)));
    assert_eq!(live_records(&store, "alice").await, 0);
    assert!(
        !is_authenticated(&reopened(&session, &cookies))
            .await
            .unwrap()
    );
    running.shutdown().await.unwrap();
}

/// 记录已不存在时只解除本 guard 的绑定并回到匿名池，登录后应用写入的 session 数据保留。
#[tokio::test]
async fn a_cookie_whose_record_is_gone_returns_to_the_anonymous_pool_with_its_data() {
    let cookies = MemorySessionStore::new(16, 16);
    let store = Arc::new(IssueFaults::new());
    let mut running = boot(store.clone(), &cookies).await;
    let auth = running.state::<AuthSessions>().unwrap();
    let session = Session::new(None, Arc::new(SessionRecords::new(cookies.clone())), None);
    auth.login(
        &session,
        AuthPrincipal::new("alice"),
        LoginOptions::default(),
    )
    .await
    .unwrap();
    let written = reopened(&session, &cookies);
    written.insert("cart", 3_u32).await.unwrap();
    written.save().await.unwrap();
    auth.revoke("alice", RevokeScope::All).await.unwrap();

    let current = reopened(&session, &cookies);
    assert_eq!(auth.authenticate_session(&current).await.unwrap(), None);
    let after = reopened(&session, &cookies);
    assert!(!is_authenticated(&after).await.unwrap());
    assert_eq!(after.get::<u32>("cart").await.unwrap(), Some(3));
    running.shutdown().await.unwrap();
}

/// 签发出错后的撤回进行中调用被丢弃：撤回在独立 task 里照常完成，不留下无人持有的记录。
#[tokio::test]
async fn a_withdrawal_cancelled_midway_still_revokes_the_record() {
    let cookies = MemorySessionStore::new(16, 16);
    let store = Arc::new(IssueFaults::new());
    store.commit_then_fail.store(true, Ordering::SeqCst);
    store.revoke_hang.store(true, Ordering::SeqCst);
    let mut running = boot(store.clone(), &cookies).await;
    let auth = running.state::<AuthSessions>().unwrap();

    let issue = tokio::spawn({
        let auth = auth.clone();
        async move {
            auth.issue_token(AuthPrincipal::new("alice"), LoginOptions::default())
                .await
        }
    });
    store.revoke_entered.notified().await;
    assert_eq!(live_records(&store, "alice").await, 1);
    issue.abort();
    let _ = issue.await;
    store.revoke_release.notify_one();

    tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, async {
        while live_records(&store, "alice").await > 0 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the cancelled withdrawal left the issued record live");
    running.shutdown().await.unwrap();
}
