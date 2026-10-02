use crate::{
    AuthAudit, AuthError, AuthFuture, AuthGuard, AuthGuards, AuthPlugin, AuthPrincipal, AuthStore,
    LoginOptions, LoginPolicy, MemoryAuthStore, RevokeScope, StoredAuthSession,
};
use kxed_plugin_session::tower_sessions::session::Id;
use kxed_plugin_session::tower_sessions::session_store::{self, Error};
use kxed_plugin_session::{
    LoadedRecord, MokaStore, Session, SessionBackend, SessionPlugin, SessionRecords, SessionStore,
    StoredRecord,
};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::Semaphore;

/// `held` 时 rebind 停在写入之前，直到 `open` 被关闭；`entered` 是同时停在这里的改绑数。
/// `down` 时 rebind 与 revoke 直接失败，`revokes` 是 revoke 的调用次数。
struct Gate {
    held: AtomicBool,
    entered: AtomicUsize,
    open: Semaphore,
    down: AtomicBool,
    revokes: AtomicUsize,
}

impl Gate {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            held: AtomicBool::new(false),
            entered: AtomicUsize::new(0),
            open: Semaphore::new(0),
            down: AtomicBool::new(false),
            revokes: AtomicUsize::new(0),
        })
    }
}

struct GatedRebind {
    inner: MemoryAuthStore,
    gate: Arc<Gate>,
}

impl AuthStore for GatedRebind {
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
        self.inner.issue(record, policy, limit, audit)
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
        Box::pin(async move {
            if self.gate.down.load(Ordering::SeqCst) {
                return Err(AuthError::Unavailable);
            }
            if self.gate.held.load(Ordering::SeqCst) {
                self.gate.entered.fetch_add(1, Ordering::SeqCst);
                let _ = self.gate.open.acquire().await;
            }
            self.inner.rebind(id, from, to, now).await
        })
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
        self.gate.revokes.fetch_add(1, Ordering::SeqCst);
        if self.gate.down.load(Ordering::SeqCst) {
            return Box::pin(async { Err(AuthError::Unavailable) });
        }
        self.inner.revoke(subject, scope, audit)
    }
    fn prune(&self, now: i64, limit: usize) -> AuthFuture<'_, u64> {
        self.inner.prune(now, limit)
    }
}

fn gated(gate: &Arc<Gate>) -> Arc<GatedRebind> {
    Arc::new(GatedRebind {
        inner: MemoryAuthStore::new(16).unwrap(),
        gate: gate.clone(),
    })
}

/// `down` 时 delete 直接失败，其余操作照常。
#[derive(Debug)]
struct FailingDelete {
    inner: MokaStore,
    down: Arc<AtomicBool>,
}

#[async_trait::async_trait]
impl SessionBackend for FailingDelete {
    async fn create(&self, id: &Id, record: &StoredRecord) -> session_store::Result<bool> {
        self.inner.create(id, record).await
    }

    async fn save(&self, id: &Id, record: &StoredRecord) -> session_store::Result<()> {
        self.inner.save(id, record).await
    }

    async fn load(&self, id: &Id, max_bytes: usize) -> session_store::Result<LoadedRecord> {
        self.inner.load(id, max_bytes).await
    }

    async fn delete(&self, id: &Id) -> session_store::Result<()> {
        if self.down.load(Ordering::SeqCst) {
            return Err(Error::Backend("scripted delete outage".to_owned()));
        }
        self.inner.delete(id).await
    }
}

fn open(id: Id, cookies: &MokaStore) -> Session {
    Session::new(
        Some(id),
        Arc::new(SessionRecords::new(cookies.clone())),
        None,
    )
}

/// 两个 guard 的改绑同时在飞而不是逐个执行；调用方在改绑途中被丢弃，两个 guard 仍都迁到新 ID，旧 ID 被删除。
#[tokio::test]
async fn a_cycle_dropped_while_rebinding_still_moves_every_guard_and_deletes_the_old_id() {
    let cookies = MokaStore::new(16, 16);
    let gate = Gate::new();
    let admin_guard = AuthGuard::new("admin")
        .unwrap()
        .with_store(gated(&gate))
        .with_sessions();
    let mut running = super::harness()
        .plugin(SessionPlugin::with_backend(cookies.clone()))
        .plugin(
            AuthPlugin::new()
                .with_store(gated(&gate))
                .with_sessions()
                .guard(admin_guard),
        )
        .boot()
        .await
        .unwrap();
    let guards = running.state::<AuthGuards>().unwrap();
    let user = guards.get("user").unwrap().clone();
    let admin = guards.get("admin").unwrap().clone();
    let session = Session::new(None, Arc::new(SessionRecords::new(cookies.clone())), None);
    user.login(
        &session,
        AuthPrincipal::new("alice"),
        LoginOptions::default(),
    )
    .await
    .unwrap();
    admin
        .login(
            &session,
            AuthPrincipal::new("root"),
            LoginOptions::default(),
        )
        .await
        .unwrap();
    let old = session.id().unwrap();

    gate.held.store(true, Ordering::SeqCst);
    let cycle = tokio::spawn({
        let (admin, session) = (admin.clone(), session.clone());
        async move { admin.cycle_session(&session).await }
    });
    tokio::time::timeout(Duration::from_secs(5), async {
        while gate.entered.load(Ordering::SeqCst) < 2 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("the two guards were not rebound concurrently");
    cycle.abort();
    let _ = cycle.await;
    gate.open.close();

    let current = session.id().unwrap();
    assert_ne!(current, old);
    let records = SessionRecords::new(cookies.clone());
    tokio::time::timeout(Duration::from_secs(5), async {
        while records.load(&old).await.unwrap().is_some() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the dropped cycle left the old cookie id in place");
    for guard in [&user, &admin] {
        let identity = guard
            .authenticate_session(&open(current, &cookies))
            .await
            .unwrap();
        assert!(
            identity.is_some(),
            "{} is not on the new cookie id",
            guard.guard()
        );
    }
    running.shutdown().await.unwrap();
}

/// user 改绑失败且旧 ID 删除失败时旧 cookie 仍能认证 user；故障期间的重试失败后两侧恢复，
/// 后续重试落定，旧 cookie 不再认证 user，admin 留在新 ID 上。
#[tokio::test]
async fn a_guard_left_on_an_undeletable_old_id_stops_authenticating_once_stores_recover() {
    let cookies = MokaStore::new(16, 16);
    let delete_down = Arc::new(AtomicBool::new(false));
    let (user_gate, admin_gate) = (Gate::new(), Gate::new());
    let admin_guard = AuthGuard::new("admin")
        .unwrap()
        .with_store(gated(&admin_gate))
        .with_sessions();
    let backend = FailingDelete {
        inner: cookies.clone(),
        down: delete_down.clone(),
    };
    let mut running = super::harness()
        .plugin(SessionPlugin::with_backend(backend))
        .plugin(
            AuthPlugin::new()
                .with_store(gated(&user_gate))
                .with_sessions()
                .guard(admin_guard),
        )
        .boot()
        .await
        .unwrap();
    let guards = running.state::<AuthGuards>().unwrap();
    let user = guards.get("user").unwrap().clone();
    let admin = guards.get("admin").unwrap().clone();
    let session = Session::new(None, Arc::new(SessionRecords::new(cookies.clone())), None);
    user.login(
        &session,
        AuthPrincipal::new("alice"),
        LoginOptions::default(),
    )
    .await
    .unwrap();
    admin
        .login(
            &session,
            AuthPrincipal::new("root"),
            LoginOptions::default(),
        )
        .await
        .unwrap();
    let old = session.id().unwrap();

    user_gate.down.store(true, Ordering::SeqCst);
    delete_down.store(true, Ordering::SeqCst);
    let revokes = user_gate.revokes.load(Ordering::SeqCst);
    admin.cycle_session(&session).await.unwrap();
    let current = session.id().unwrap();
    assert_ne!(current, old);
    let stale = user.authenticate_session(&open(old, &cookies)).await;
    assert!(stale.unwrap().is_some());
    tokio::time::timeout(Duration::from_secs(5), async {
        while user_gate.revokes.load(Ordering::SeqCst) == revokes {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("no retirement retry ran while the stores were down");

    user_gate.down.store(false, Ordering::SeqCst);
    delete_down.store(false, Ordering::SeqCst);
    tokio::time::timeout(Duration::from_secs(5), async {
        while user
            .authenticate_session(&open(old, &cookies))
            .await
            .unwrap()
            .is_some()
        {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the old cookie id still authenticates the guard whose rebind failed");
    let moved = admin.authenticate_session(&open(current, &cookies)).await;
    assert!(moved.unwrap().is_some());
    running.shutdown().await.unwrap();
}
