use crate::{
    AuthAudit, AuthError, AuthFuture, AuthPlugin, AuthPrincipal, AuthSessions, AuthStore,
    LoginOptions, LoginPolicy, MemoryAuthStore, RevokeScope, StoredAuthSession,
};
use kxed_core::testing::RunningPluginHarness;
use kxed_plugin_session::{is_authenticated, MokaStore, Session, SessionPlugin, SessionRecords};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::Notify;

/// `hang` 时 issue 停在写入之前；`commit_then_fail` 时 issue 写入后仍返回错误，模拟提交后超时；
/// `revoke_hang` 时按记录撤销（签发失败后的撤回）停到 `revoke_release` 放行。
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
    fn health(&self) -> AuthFuture<'_, ()> {
        self.inner.health()
    }
    fn issue<'a>(
        &'a self,
        record: StoredAuthSession,
        policy: LoginPolicy,
        limit: usize,
        audit: &'a AuthAudit,
    ) -> AuthFuture<'a, ()> {
        Box::pin(async move {
            self.entered.notify_one();
            if self.hang.load(Ordering::SeqCst) {
                std::future::pending::<()>().await;
            }
            self.inner.issue(record, policy, limit, audit).await?;
            if self.commit_then_fail.load(Ordering::SeqCst) {
                return Err(AuthError::Unavailable);
            }
            Ok(())
        })
    }
    fn replace<'a>(
        &'a self,
        current: &'a str,
        record: StoredAuthSession,
        audit: &'a AuthAudit,
    ) -> AuthFuture<'a, bool> {
        self.inner.replace(current, record, audit)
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
        Box::pin(async move {
            if matches!(scope, RevokeScope::Session(_)) {
                self.revoke_entered.notify_one();
                if self.revoke_hang.load(Ordering::SeqCst) {
                    self.revoke_release.notified().await;
                }
            }
            self.inner.revoke(subject, scope, audit).await
        })
    }
    fn prune(&self, now: i64, limit: usize) -> AuthFuture<'_, u64> {
        self.inner.prune(now, limit)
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

async fn boot(store: Arc<IssueFaults>, cookies: &MokaStore) -> RunningPluginHarness {
    super::harness()
        .plugin(SessionPlugin::with_backend(cookies.clone()))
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

fn reopened(session: &Session, cookies: &MokaStore) -> Session {
    Session::new(
        session.id(),
        Arc::new(SessionRecords::new(cookies.clone())),
        None,
    )
}

#[tokio::test]
async fn a_login_dropped_after_binding_the_cookie_leaves_no_authenticated_session() {
    let cookies = MokaStore::new(16, 16);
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
    assert!(is_authenticated(&reopened(&session, &cookies))
        .await
        .unwrap());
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
    let cookies = MokaStore::new(16, 16);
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
    assert!(!is_authenticated(&reopened(&session, &cookies))
        .await
        .unwrap());
    running.shutdown().await.unwrap();
}

/// 记录已不存在时只解除本 guard 的绑定并回到匿名池，登录后应用写入的 session 数据保留。
#[tokio::test]
async fn a_cookie_whose_record_is_gone_returns_to_the_anonymous_pool_with_its_data() {
    let cookies = MokaStore::new(16, 16);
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
    let cookies = MokaStore::new(16, 16);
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
