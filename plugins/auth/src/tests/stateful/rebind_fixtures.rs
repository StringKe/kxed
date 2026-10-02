use crate::{
    AuthAudit, AuthError, AuthFuture, AuthStore, LoginPolicy, MemoryAuthStore, RevokeScope,
    StoredAuthSession,
};
use kxed_plugin_session::tower_sessions::session::Id;
use kxed_plugin_session::tower_sessions::session_store::{self, Error};
use kxed_plugin_session::{
    LoadedRecord, MokaStore, Session, SessionBackend, SessionRecords, StoredRecord,
};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use tokio::sync::Semaphore;

/// `held` 时 rebind 停在写入之前，直到 `open` 被关闭；`entered` 是同时停在这里的改绑数。
/// `down` 时 rebind 与 revoke 直接失败，`revokes` 是 revoke 的调用次数。
pub(super) struct Gate {
    pub(super) held: AtomicBool,
    pub(super) entered: AtomicUsize,
    pub(super) open: Semaphore,
    pub(super) down: AtomicBool,
    pub(super) revokes: AtomicUsize,
}

impl Gate {
    pub(super) fn new() -> Arc<Self> {
        Arc::new(Self {
            held: AtomicBool::new(false),
            entered: AtomicUsize::new(0),
            open: Semaphore::new(0),
            down: AtomicBool::new(false),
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

/// `down` 时 delete 直接失败，其余操作照常。
#[derive(Debug)]
pub(super) struct FailingDelete {
    pub(super) inner: MokaStore,
    pub(super) down: Arc<AtomicBool>,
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

pub(super) fn open(id: Id, cookies: &MokaStore) -> Session {
    Session::new(
        Some(id),
        Arc::new(SessionRecords::new(cookies.clone())),
        None,
    )
}
