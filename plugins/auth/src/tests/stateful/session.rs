use crate::{
    AuthError, AuthFuture, AuthPlugin, AuthPrincipal, AuthSessionValidator, AuthSessions,
    AuthStore, LoginOptions, MemoryAuthStore, RevokeScope, StoredAuthSession,
};
use kxed_plugin_session::tower_sessions::{session::Id, session_store};
use kxed_plugin_session::{
    LoadedRecord, MokaStore, Session, SessionBackend, SessionPlugin, SessionRecords, SessionStore,
    StoredRecord,
};
use std::sync::{atomic::Ordering, Arc};

#[tokio::test]
async fn logout_does_not_allow_an_in_flight_session_save_to_restore_authentication() {
    let cookies = MokaStore::new(16, 16);
    let store = Arc::new(MemoryAuthStore::new(16).unwrap());
    let mut running = super::harness()
        .plugin(SessionPlugin::with_backend(cookies.clone()))
        .plugin(
            AuthPlugin::new()
                .with_store(store, super::accepting())
                .with_sessions(),
        )
        .boot()
        .await
        .unwrap();
    let auth = running.state::<AuthSessions>().unwrap();
    let cookie_store = Arc::new(SessionRecords::new(cookies.clone()));
    let session = Session::new(None, cookie_store.clone(), None);
    session.insert("csrf", "old-csrf").await.unwrap();
    session.save().await.unwrap();
    let anonymous_id = session.id().unwrap();
    let info = auth
        .login(
            &session,
            AuthPrincipal::new("alice"),
            LoginOptions::default(),
        )
        .await
        .unwrap();
    let id = session.id().unwrap();
    assert_ne!(anonymous_id, id);
    assert!(session.get::<String>("csrf").await.unwrap().is_none());
    let identity = auth.authenticate_session(&session).await.unwrap().unwrap();
    assert_eq!(identity.auth_session(), Some(info.id.as_str()));
    assert_ne!(info.id, id.to_string());
    let stale = Session::new(Some(id), cookie_store.clone(), None);
    assert!(auth.authenticate_session(&stale).await.unwrap().is_some());
    auth.logout(&session).await.unwrap();
    stale.insert("draft", "late response").await.unwrap();
    stale.save().await.unwrap();
    assert!(cookie_store.load(&id).await.unwrap().is_some());
    assert!(auth.authenticate_session(&stale).await.unwrap().is_none());
    assert!(!auth.validate_identity(&identity).await.unwrap());
    let reopened = Session::new(Some(id), cookie_store, None);
    assert!(auth
        .authenticate_session(&reopened)
        .await
        .unwrap()
        .is_none());
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn shared_auth_records_revoke_sessions_and_tokens_without_cookie_deletion() {
    let cookies = MokaStore::new(16, 16);
    let store = Arc::new(MemoryAuthStore::new(16).unwrap());
    let version = Arc::new(super::AccountVersion::default());
    let mut applications = Vec::new();
    for _ in 0..2 {
        applications.push(
            super::harness()
                .plugin(SessionPlugin::with_backend(cookies.clone()))
                .plugin(
                    AuthPlugin::new()
                        .with_store(store.clone(), version.clone())
                        .with_sessions(),
                )
                .boot()
                .await
                .unwrap(),
        );
    }
    let one = applications[0].state::<AuthSessions>().unwrap();
    let two = applications[1].state::<AuthSessions>().unwrap();
    let session = Session::new(None, Arc::new(SessionRecords::new(cookies.clone())), None);
    let principal = AuthPrincipal::new("alice").with_security_stamp("0");
    one.login(&session, principal.clone(), LoginOptions::default())
        .await
        .unwrap();
    let token = one
        .issue_token(principal, LoginOptions::default())
        .await
        .unwrap();
    let identity = two.authenticate_session(&session).await.unwrap().unwrap();
    assert_eq!(two.revoke("alice", RevokeScope::All).await.unwrap(), 2);
    assert!(!one.validate_identity(&identity).await.unwrap());
    assert!(SessionRecords::new(cookies.clone())
        .load(&session.id().unwrap())
        .await
        .unwrap()
        .is_some());
    assert!(one.session(&token.session.id).await.unwrap().is_none());
    one.login(
        &session,
        AuthPrincipal::new("alice").with_security_stamp("0"),
        LoginOptions::default(),
    )
    .await
    .unwrap();
    let before = session.id();
    one.change_session_tenant(&session, Some("tenant-a".into()))
        .await
        .unwrap();
    assert_ne!(before, session.id());
    assert_eq!(
        two.authenticate_session(&session)
            .await
            .unwrap()
            .unwrap()
            .tenant(),
        Some("tenant-a")
    );
    version.0.store(1, Ordering::SeqCst);
    assert!(two.authenticate_session(&session).await.unwrap().is_none());
    for application in &mut applications {
        application.shutdown().await.unwrap();
    }
}

/// 在换租户准备新记录时模拟管理员并发撤销旧记录。
struct RevokeDuringSwitch {
    store: Arc<MemoryAuthStore>,
    armed: std::sync::Mutex<Option<(String, RevokeScope)>>,
}

impl AuthSessionValidator for RevokeDuringSwitch {
    fn valid<'a>(&'a self, record: &'a StoredAuthSession) -> AuthFuture<'a, bool> {
        Box::pin(async move {
            let armed = self
                .armed
                .lock()
                .unwrap()
                .take_if(|(current, _)| *current != record.info.id);
            if let Some((_, scope)) = armed {
                let audit = super::audit(record.info.created_at);
                self.store
                    .revoke(&record.principal.subject, scope, &audit)
                    .await?;
            }
            Ok(true)
        })
    }
}

#[tokio::test]
async fn a_tenant_change_racing_a_revocation_does_not_issue_a_live_session() {
    for revoke_all in [false, true] {
        let cookies = MokaStore::new(16, 16);
        let store = Arc::new(MemoryAuthStore::new(16).unwrap());
        let validator = Arc::new(RevokeDuringSwitch {
            store: store.clone(),
            armed: std::sync::Mutex::new(None),
        });
        let mut running = super::harness()
            .plugin(SessionPlugin::with_backend(cookies.clone()))
            .plugin(
                AuthPlugin::new()
                    .with_store(store, validator.clone())
                    .with_sessions(),
            )
            .boot()
            .await
            .unwrap();
        let auth = running.state::<AuthSessions>().unwrap();
        let session = Session::new(None, Arc::new(SessionRecords::new(cookies.clone())), None);
        let info = auth
            .login(
                &session,
                AuthPrincipal::new("alice"),
                LoginOptions::default(),
            )
            .await
            .unwrap();
        let scope = if revoke_all {
            RevokeScope::All
        } else {
            RevokeScope::Session(info.id.clone())
        };
        *validator.armed.lock().unwrap() = Some((info.id, scope));
        assert_eq!(
            auth.change_session_tenant(&session, Some("tenant-a".into()))
                .await,
            Err(AuthError::Unauthorized)
        );
        assert!(auth.sessions("alice").await.unwrap().is_empty());
        assert!(auth.authenticate_session(&session).await.unwrap().is_none());
        running.shutdown().await.unwrap();
    }
}

#[derive(Clone, Debug)]
struct SlowCookieStore {
    inner: MokaStore,
    stalled: Arc<std::sync::atomic::AtomicBool>,
    loads: Arc<std::sync::atomic::AtomicUsize>,
}

impl SlowCookieStore {
    fn new() -> Self {
        Self {
            inner: MokaStore::new(16, 16),
            stalled: Arc::default(),
            loads: Arc::default(),
        }
    }
}

#[async_trait::async_trait]
impl SessionBackend for SlowCookieStore {
    async fn create(&self, id: &Id, record: &StoredRecord) -> session_store::Result<bool> {
        self.inner.create(id, record).await
    }

    async fn save(&self, id: &Id, record: &StoredRecord) -> session_store::Result<()> {
        self.inner.save(id, record).await
    }

    async fn load(&self, id: &Id, max_bytes: usize) -> session_store::Result<LoadedRecord> {
        self.loads.fetch_add(1, Ordering::SeqCst);
        if self.stalled.load(Ordering::SeqCst) {
            std::future::pending().await
        } else {
            self.inner.load(id, max_bytes).await
        }
    }

    async fn delete(&self, id: &Id) -> session_store::Result<()> {
        self.inner.delete(id).await
    }
}

#[tokio::test]
async fn http_cookie_authentication_reads_the_cookie_store_once() {
    let cookies = SlowCookieStore::new();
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
    let session = Session::new(None, Arc::new(SessionRecords::new(cookies.clone())), None);
    auth.login(
        &session,
        AuthPrincipal::new("alice"),
        LoginOptions::default(),
    )
    .await
    .unwrap();
    let request = Session::new(
        session.id(),
        Arc::new(SessionRecords::new(cookies.clone())),
        None,
    );
    cookies.loads.store(0, Ordering::SeqCst);
    let identity = auth.authenticate_session(&request).await.unwrap().unwrap();
    assert_eq!(cookies.loads.load(Ordering::SeqCst), 1);
    cookies.loads.store(0, Ordering::SeqCst);
    assert!(auth.validate_identity(&identity).await.unwrap());
    assert_eq!(cookies.loads.load(Ordering::SeqCst), 1);
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn long_connection_validation_bounds_cookie_store_reads() {
    let cookies = SlowCookieStore::new();
    let mut running = super::harness()
        .config_override("auth.stateful.operation_timeout_seconds", 1)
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
    let session = Session::new(None, Arc::new(SessionRecords::new(cookies.clone())), None);
    auth.login(
        &session,
        AuthPrincipal::new("alice"),
        LoginOptions::default(),
    )
    .await
    .unwrap();
    let identity = auth.authenticate_session(&session).await.unwrap().unwrap();
    cookies.stalled.store(true, Ordering::SeqCst);
    let result = tokio::time::timeout(
        std::time::Duration::from_secs(3),
        auth.validate_identity(&identity),
    )
    .await
    .expect("cookie validation must finish within its configured deadline");
    assert_eq!(result, Err(AuthError::Unavailable));
    cookies.stalled.store(false, Ordering::SeqCst);
    running.shutdown().await.unwrap();
}
