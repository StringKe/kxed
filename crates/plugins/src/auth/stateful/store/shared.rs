use super::AuthStore;
use crate::auth::{AuthAudit, AuthError, LoginPolicy, RevokeScope, StoredAuthSession};
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

type Boxed<'a, T> = Pin<Box<dyn Future<Output = Result<T, AuthError>> + Send + 'a>>;

/// 返回 `impl Future` 的 trait 不能做成 trait object，guard 与 cookie 认证经这一层装箱持有存储。
trait ErasedAuthStore: Send + Sync + 'static {
    fn health(&self) -> Boxed<'_, ()>;
    fn issue<'a>(
        &'a self,
        session: StoredAuthSession,
        policy: LoginPolicy,
        limit: usize,
        audit: &'a AuthAudit,
    ) -> Boxed<'a, ()>;
    fn replace<'a>(
        &'a self,
        current: &'a str,
        session: StoredAuthSession,
        audit: &'a AuthAudit,
    ) -> Boxed<'a, bool>;
    fn rebind<'a>(&'a self, id: &'a str, from: &'a str, to: &'a str, now: i64) -> Boxed<'a, bool>;
    fn load<'a>(
        &'a self,
        id: &'a str,
        now: i64,
        touch: bool,
    ) -> Boxed<'a, Option<StoredAuthSession>>;
    fn list<'a>(&'a self, subject: &'a str, now: i64) -> Boxed<'a, Vec<StoredAuthSession>>;
    fn revoke<'a>(
        &'a self,
        subject: &'a str,
        scope: RevokeScope,
        audit: &'a AuthAudit,
    ) -> Boxed<'a, u64>;
    fn prune(&self, now: i64, limit: usize) -> Boxed<'_, u64>;
    fn is_process_local(&self) -> bool;
}

impl<S: AuthStore> ErasedAuthStore for S {
    fn health(&self) -> Boxed<'_, ()> {
        Box::pin(AuthStore::health(self))
    }
    fn issue<'a>(
        &'a self,
        session: StoredAuthSession,
        policy: LoginPolicy,
        limit: usize,
        audit: &'a AuthAudit,
    ) -> Boxed<'a, ()> {
        Box::pin(AuthStore::issue(self, session, policy, limit, audit))
    }
    fn replace<'a>(
        &'a self,
        current: &'a str,
        session: StoredAuthSession,
        audit: &'a AuthAudit,
    ) -> Boxed<'a, bool> {
        Box::pin(AuthStore::replace(self, current, session, audit))
    }
    fn rebind<'a>(&'a self, id: &'a str, from: &'a str, to: &'a str, now: i64) -> Boxed<'a, bool> {
        Box::pin(AuthStore::rebind(self, id, from, to, now))
    }
    fn load<'a>(
        &'a self,
        id: &'a str,
        now: i64,
        touch: bool,
    ) -> Boxed<'a, Option<StoredAuthSession>> {
        Box::pin(AuthStore::load(self, id, now, touch))
    }
    fn list<'a>(&'a self, subject: &'a str, now: i64) -> Boxed<'a, Vec<StoredAuthSession>> {
        Box::pin(AuthStore::list(self, subject, now))
    }
    fn revoke<'a>(
        &'a self,
        subject: &'a str,
        scope: RevokeScope,
        audit: &'a AuthAudit,
    ) -> Boxed<'a, u64> {
        Box::pin(AuthStore::revoke(self, subject, scope, audit))
    }
    fn prune(&self, now: i64, limit: usize) -> Boxed<'_, u64> {
        Box::pin(AuthStore::prune(self, now, limit))
    }
    fn is_process_local(&self) -> bool {
        AuthStore::is_process_local(self)
    }
}

/// 类型擦除且可克隆的 [`AuthStore`] 共享包装，支持在多处共享同一存储或在运行期按配置选择后端实现。
#[derive(Clone)]
pub struct SharedAuthStore(Arc<dyn ErasedAuthStore>);

impl SharedAuthStore {
    /// 将任意 [`AuthStore`] 实现包装为类型擦除句柄。
    pub fn new(store: impl AuthStore) -> Self {
        Self(Arc::new(store))
    }
}

impl AuthStore for SharedAuthStore {
    async fn health(&self) -> Result<(), AuthError> {
        ErasedAuthStore::health(&*self.0).await
    }
    async fn issue(
        &self,
        session: StoredAuthSession,
        policy: LoginPolicy,
        limit: usize,
        audit: &AuthAudit,
    ) -> Result<(), AuthError> {
        crate::auth::stateful::request_cache::invalidate();
        let result = ErasedAuthStore::issue(&*self.0, session, policy, limit, audit).await;
        crate::auth::stateful::request_cache::invalidate();
        result
    }
    async fn replace(
        &self,
        current: &str,
        session: StoredAuthSession,
        audit: &AuthAudit,
    ) -> Result<bool, AuthError> {
        crate::auth::stateful::request_cache::invalidate();
        let result = ErasedAuthStore::replace(&*self.0, current, session, audit).await;
        crate::auth::stateful::request_cache::invalidate();
        result
    }
    async fn rebind(&self, id: &str, from: &str, to: &str, now: i64) -> Result<bool, AuthError> {
        crate::auth::stateful::request_cache::invalidate();
        let result = ErasedAuthStore::rebind(&*self.0, id, from, to, now).await;
        crate::auth::stateful::request_cache::invalidate();
        result
    }
    async fn load(
        &self,
        id: &str,
        now: i64,
        touch: bool,
    ) -> Result<Option<StoredAuthSession>, AuthError> {
        ErasedAuthStore::load(&*self.0, id, now, touch).await
    }
    async fn list(&self, subject: &str, now: i64) -> Result<Vec<StoredAuthSession>, AuthError> {
        ErasedAuthStore::list(&*self.0, subject, now).await
    }
    async fn revoke(
        &self,
        subject: &str,
        scope: RevokeScope,
        audit: &AuthAudit,
    ) -> Result<u64, AuthError> {
        crate::auth::stateful::request_cache::invalidate();
        let result = ErasedAuthStore::revoke(&*self.0, subject, scope, audit).await;
        crate::auth::stateful::request_cache::invalidate();
        result
    }
    async fn prune(&self, now: i64, limit: usize) -> Result<u64, AuthError> {
        crate::auth::stateful::request_cache::invalidate();
        let result = ErasedAuthStore::prune(&*self.0, now, limit).await;
        crate::auth::stateful::request_cache::invalidate();
        result
    }
    fn is_process_local(&self) -> bool {
        ErasedAuthStore::is_process_local(&*self.0)
    }
}
