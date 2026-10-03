use crate::{
    AuthAudit, AuthFuture, AuthPrincipal, AuthStore, LoginOptions, LoginPolicy, MemoryAuthStore,
    RevokeScope, StatefulAuthConfig, StoredAuthSession,
};
use kxed_core::ExposeSecret;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

/// 统计 load 次数；`fresh` 时把返回记录的 last_seen_at 推到未来，模拟本秒已续期。
struct CountingStore {
    inner: MemoryAuthStore,
    loads: AtomicUsize,
    fresh: bool,
}

impl AuthStore for CountingStore {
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
        self.loads.fetch_add(1, Ordering::SeqCst);
        Box::pin(async move {
            let mut record = self.inner.load(id, now, touch).await?;
            if let Some(record) = record.as_mut().filter(|_| self.fresh) {
                record.info.last_seen_at = now + 60;
            }
            Ok(record)
        })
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

fn counting(fresh: bool) -> Arc<CountingStore> {
    Arc::new(CountingStore {
        inner: MemoryAuthStore::new(16).unwrap(),
        loads: AtomicUsize::new(0),
        fresh,
    })
}

/// 本秒已续期的记录也要在 validator 之后重读，validator 期间的撤销不能被这次认证放行。
#[tokio::test]
async fn validator_keeps_the_post_validation_reread() {
    let store = counting(true);
    let version = Arc::new(super::AccountVersion::default());
    let auth = super::validated(store.clone(), StatefulAuthConfig::default(), version);
    let token = auth
        .issue_token(
            AuthPrincipal::new("alice").with_security_stamp("0"),
            LoginOptions::default(),
        )
        .await
        .unwrap();
    store.loads.store(0, Ordering::SeqCst);
    assert!(auth
        .authenticate_token(token.token.expose_secret())
        .await
        .is_ok());
    assert_eq!(store.loads.load(Ordering::SeqCst), 2);
}
