use crate::{
    AuthAudit, AuthError, AuthFuture, AuthGuard, AuthGuards, AuthPlugin, AuthPrincipal,
    AuthSessionValidator, AuthSessions, AuthStore, LoginOptions, LoginPolicy, MemoryAuthStore,
    RevokeScope, StoredAuthSession,
};
use kxed_plugin_session::{MokaStore, Session, SessionPlugin, SessionRecords};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

/// `reject` 设置后下一次 issue 返回该错误且不写入，模拟存储故障或容量拒绝。
struct RejectingStore {
    inner: MemoryAuthStore,
    reject: Mutex<Option<AuthError>>,
}

impl AuthStore for RejectingStore {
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
        match self.reject.lock().unwrap().take() {
            Some(error) => Box::pin(async move { Err(error) }),
            None => self.inner.issue(record, policy, limit, audit),
        }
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
        self.inner.revoke(subject, scope, audit)
    }
    fn prune(&self, now: i64, limit: usize) -> AuthFuture<'_, u64> {
        self.inner.prune(now, limit)
    }
}

/// 认证记录写入失败时移除本 guard 的 key；没有其他 guard 时整个 cookie session 被 flush，有则保留其他 guard 的登录。
#[tokio::test]
async fn a_failed_record_write_removes_only_this_guard_from_the_cookie_session() {
    for (error, admin_logged_in) in [
        (AuthError::Unavailable, false),
        (AuthError::Capacity, false),
        (AuthError::Unavailable, true),
    ] {
        let cookies = MokaStore::new(16, 16);
        let store = Arc::new(RejectingStore {
            inner: MemoryAuthStore::new(16).unwrap(),
            reject: Mutex::new(None),
        });
        let admin = AuthGuard::new("admin")
            .unwrap()
            .with_store(
                Arc::new(MemoryAuthStore::new(16).unwrap()),
                super::accepting(),
            )
            .with_sessions();
        let mut running = super::harness()
            .plugin(SessionPlugin::with_backend(cookies.clone()))
            .plugin(
                AuthPlugin::new()
                    .with_store(store.clone(), super::accepting())
                    .with_sessions()
                    .guard(admin),
            )
            .boot()
            .await
            .unwrap();
        let user = running.state::<AuthSessions>().unwrap();
        let admin = running
            .state::<AuthGuards>()
            .unwrap()
            .get("admin")
            .unwrap()
            .clone();
        let session = Session::new(None, Arc::new(SessionRecords::new(cookies.clone())), None);
        if admin_logged_in {
            admin
                .login(
                    &session,
                    AuthPrincipal::new("root"),
                    LoginOptions::default(),
                )
                .await
                .unwrap();
        }

        *store.reject.lock().unwrap() = Some(error);
        let result = user
            .login(
                &session,
                AuthPrincipal::new("alice"),
                LoginOptions::default(),
            )
            .await;

        assert_eq!(result, Err(error));
        assert!(session
            .get::<String>("kxed.auth.user")
            .await
            .unwrap()
            .is_none());
        assert!(user.authenticate_session(&session).await.unwrap().is_none());
        assert!(user.sessions("alice").await.unwrap().is_empty());
        let admin_identity = admin.authenticate_session(&session).await.unwrap();
        assert_eq!(admin_identity.is_some(), admin_logged_in, "{error:?}");
        assert_eq!(session.id().is_some(), admin_logged_in, "{error:?}");
        running.shutdown().await.unwrap();
    }
}

/// 登录后匿名数据一律不保留，只带各 guard 的认证 key；其他 guard 已登录与否不改变结果。
#[tokio::test]
async fn login_drops_anonymous_data_whether_or_not_another_guard_is_signed_in() {
    for admin_logged_in in [false, true] {
        let cookies = MokaStore::new(16, 16);
        let admin = AuthGuard::new("admin")
            .unwrap()
            .with_store(
                Arc::new(MemoryAuthStore::new(16).unwrap()),
                super::accepting(),
            )
            .with_sessions();
        let mut running = super::harness()
            .plugin(SessionPlugin::with_backend(cookies.clone()))
            .plugin(
                AuthPlugin::new()
                    .with_store(
                        Arc::new(MemoryAuthStore::new(16).unwrap()),
                        super::accepting(),
                    )
                    .with_sessions()
                    .guard(admin),
            )
            .boot()
            .await
            .unwrap();
        let user = running.state::<AuthSessions>().unwrap();
        let admin = running
            .state::<AuthGuards>()
            .unwrap()
            .get("admin")
            .unwrap()
            .clone();
        let session = Session::new(None, Arc::new(SessionRecords::new(cookies.clone())), None);
        if admin_logged_in {
            admin
                .login(
                    &session,
                    AuthPrincipal::new("root"),
                    LoginOptions::default(),
                )
                .await
                .unwrap();
        }
        session.insert("cart", "anonymous").await.unwrap();
        session.save().await.unwrap();

        user.login(
            &session,
            AuthPrincipal::new("alice"),
            LoginOptions::default(),
        )
        .await
        .unwrap();

        let reopened = Session::new(
            session.id(),
            Arc::new(SessionRecords::new(cookies.clone())),
            None,
        );
        for current in [&session, &reopened] {
            let cart = current.get::<String>("cart").await.unwrap();
            assert_eq!(cart, None, "admin_logged_in={admin_logged_in}");
            assert!(user.authenticate_session(current).await.unwrap().is_some());
            let admin_identity = admin.authenticate_session(current).await.unwrap();
            assert_eq!(admin_identity.is_some(), admin_logged_in);
        }
        running.shutdown().await.unwrap();
    }
}

#[derive(Default)]
struct CountingValidator {
    calls: AtomicUsize,
    reject: AtomicBool,
}

impl AuthSessionValidator for CountingValidator {
    fn valid<'a>(&'a self, _record: &'a StoredAuthSession) -> AuthFuture<'a, bool> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        Box::pin(async move { Ok(!self.reject.load(Ordering::SeqCst)) })
    }
}

/// 验证器可能是一次数据库查询：登录只校验一次新记录，换租户只校验一次当前记录与一次替换记录。
#[tokio::test]
async fn login_and_tenant_switch_consult_the_validator_once_per_record() {
    let cookies = MokaStore::new(16, 16);
    let validator = Arc::new(CountingValidator::default());
    let mut running = super::harness()
        .plugin(SessionPlugin::with_backend(cookies.clone()))
        .plugin(
            AuthPlugin::new()
                .with_store(
                    Arc::new(MemoryAuthStore::new(16).unwrap()),
                    validator.clone(),
                )
                .with_sessions(),
        )
        .boot()
        .await
        .unwrap();
    let auth = running.state::<AuthSessions>().unwrap();
    let session = Session::new(None, Arc::new(SessionRecords::new(cookies.clone())), None);

    auth.login(
        &session,
        AuthPrincipal::new("alice"),
        LoginOptions::default(),
    )
    .await
    .unwrap();
    assert_eq!(validator.calls.swap(0, Ordering::SeqCst), 1);

    let info = auth
        .change_session_tenant(&session, Some("tenant-a".into()))
        .await
        .unwrap();
    assert_eq!(info.tenant.as_deref(), Some("tenant-a"));
    assert_eq!(validator.calls.swap(0, Ordering::SeqCst), 2);

    auth.issue_token(AuthPrincipal::new("alice"), LoginOptions::default())
        .await
        .unwrap();
    assert_eq!(validator.calls.swap(0, Ordering::SeqCst), 1);
    validator.reject.store(true, Ordering::SeqCst);
    assert_eq!(
        auth.issue_token(AuthPrincipal::new("alice"), LoginOptions::default())
            .await
            .map(|_| ()),
        Err(AuthError::Unauthorized)
    );
    running.shutdown().await.unwrap();
}
