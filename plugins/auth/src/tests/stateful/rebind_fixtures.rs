use crate::{
    AuthAudit, AuthError, AuthFuture, AuthGuard, AuthGuards, AuthPlugin, AuthPrincipal,
    AuthSessions, AuthStore, LoginOptions, LoginPolicy, MemoryAuthStore, RevokeScope,
    StoredAuthSession,
};
use kxed_core::testing::{PluginHarness, RunningPluginHarness};
use kxed_plugin_session::tower_sessions::session::Id;
use kxed_plugin_session::tower_sessions::session_store::{self, Error};
use kxed_plugin_session::{
    LoadedRecord, MokaStore, Session, SessionBackend, SessionPlugin, SessionRecords, StoredRecord,
};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use tokio::sync::Semaphore;

/// `held` 时 rebind 停在写入之前，直到 `open` 被关闭；`entered` 是同时停在这里的改绑数。
/// `down` 时 rebind 与 revoke 直接失败，`revoke_held` 时 revoke 不再返回，`revokes` 是 revoke 的调用次数。
pub(super) struct Gate {
    pub(super) held: AtomicBool,
    pub(super) entered: AtomicUsize,
    pub(super) open: Semaphore,
    pub(super) down: AtomicBool,
    pub(super) revoke_held: AtomicBool,
    pub(super) revokes: AtomicUsize,
}

impl Gate {
    pub(super) fn new() -> Arc<Self> {
        Arc::new(Self {
            held: AtomicBool::new(false),
            entered: AtomicUsize::new(0),
            open: Semaphore::new(0),
            down: AtomicBool::new(false),
            revoke_held: AtomicBool::new(false),
            revokes: AtomicUsize::new(0),
        })
    }
}

pub(super) struct GatedRebind {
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
        if self.gate.revoke_held.load(Ordering::SeqCst) {
            return Box::pin(std::future::pending());
        }
        if self.gate.down.load(Ordering::SeqCst) {
            return Box::pin(async { Err(AuthError::Unavailable) });
        }
        self.inner.revoke(subject, scope, audit)
    }
    fn prune(&self, now: i64, limit: usize) -> AuthFuture<'_, u64> {
        self.inner.prune(now, limit)
    }
}

pub(super) fn gated(gate: &Arc<Gate>, capacity: usize) -> Arc<GatedRebind> {
    Arc::new(GatedRebind {
        inner: MemoryAuthStore::new(capacity).unwrap(),
        gate: gate.clone(),
    })
}

/// `down` 时 delete 直接失败，`held` 时 delete 不再返回，其余操作照常。
#[derive(Debug)]
pub(super) struct FailingDelete {
    pub(super) inner: MokaStore,
    pub(super) down: Arc<AtomicBool>,
    pub(super) held: Arc<AtomicBool>,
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
        if self.held.load(Ordering::SeqCst) {
            return std::future::pending().await;
        }
        self.inner.delete(id).await
    }
}

/// `down` 时 save 直接失败，create 照常：轮换时新 ID 仍能建成，只有之后的保存失败。
#[derive(Debug)]
pub(super) struct FailingSave {
    inner: MokaStore,
    down: Arc<AtomicBool>,
}

#[async_trait::async_trait]
impl SessionBackend for FailingSave {
    async fn create(&self, id: &Id, record: &StoredRecord) -> session_store::Result<bool> {
        self.inner.create(id, record).await
    }

    async fn save(&self, id: &Id, record: &StoredRecord) -> session_store::Result<()> {
        if self.down.load(Ordering::SeqCst) {
            return Err(Error::Backend("scripted save outage".to_owned()));
        }
        self.inner.save(id, record).await
    }

    async fn load(&self, id: &Id, max_bytes: usize) -> session_store::Result<LoadedRecord> {
        self.inner.load(id, max_bytes).await
    }

    async fn delete(&self, id: &Id) -> session_store::Result<()> {
        self.inner.delete(id).await
    }
}

/// user 与 admin 已在 `session` 上登录；plugin 的 session 后端按 `delete_down` 删除失败、按 `delete_held` 删除挂住，
/// `session` 自己的保存按 `save_down` 失败，`user_gate` 控制 user 存储 `user_store` 的改绑与撤销。
pub(super) struct TwoGuards {
    pub(super) running: RunningPluginHarness,
    pub(super) user: Arc<AuthSessions>,
    pub(super) admin: Arc<AuthSessions>,
    pub(super) user_gate: Arc<Gate>,
    pub(super) user_store: Arc<GatedRebind>,
    pub(super) cookies: MokaStore,
    pub(super) session: Session,
    pub(super) delete_down: Arc<AtomicBool>,
    pub(super) delete_held: Arc<AtomicBool>,
    pub(super) save_down: Arc<AtomicBool>,
}

pub(super) async fn two_guards(harness: PluginHarness) -> TwoGuards {
    let cookies = MokaStore::new(16, 16);
    let (user_gate, admin_gate) = (Gate::new(), Gate::new());
    let delete_down = Arc::new(AtomicBool::new(false));
    let delete_held = Arc::new(AtomicBool::new(false));
    let save_down = Arc::new(AtomicBool::new(false));
    let admin_guard = AuthGuard::new("admin")
        .unwrap()
        .with_store(gated(&admin_gate, 16), super::accepting())
        .with_sessions();
    let backend = FailingDelete {
        inner: cookies.clone(),
        down: delete_down.clone(),
        held: delete_held.clone(),
    };
    let user_store = gated(&user_gate, 16);
    let running = harness
        .plugin(SessionPlugin::with_backend(backend))
        .plugin(
            AuthPlugin::new()
                .with_store(user_store.clone(), super::accepting())
                .with_sessions()
                .guard(admin_guard),
        )
        .boot()
        .await
        .unwrap();
    let guards = running.state::<AuthGuards>().unwrap();
    let user = guards.get("user").unwrap().clone();
    let admin = guards.get("admin").unwrap().clone();
    let caller = FailingSave {
        inner: cookies.clone(),
        down: save_down.clone(),
    };
    let session = Session::new(None, Arc::new(SessionRecords::new(caller)), None);
    for (guard, subject) in [(&user, "alice"), (&admin, "root")] {
        guard
            .login(
                &session,
                AuthPrincipal::new(subject),
                LoginOptions::default(),
            )
            .await
            .unwrap();
    }
    TwoGuards {
        running,
        user,
        admin,
        user_gate,
        user_store,
        cookies,
        session,
        delete_down,
        delete_held,
        save_down,
    }
}

pub(super) fn open(id: Id, cookies: &MokaStore) -> Session {
    Session::new(
        Some(id),
        Arc::new(SessionRecords::new(cookies.clone())),
        None,
    )
}
