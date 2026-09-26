use super::AuthStore;
use crate::{AuthError, AuthFuture, LoginPolicy, RevokeScope, StoredAuthSession};
use std::{sync::Arc, time::Duration};

pub(crate) struct TimedAuthStore {
    pub inner: Arc<dyn AuthStore>,
    pub timeout: Duration,
}

impl TimedAuthStore {
    async fn run<T>(&self, future: AuthFuture<'_, T>) -> Result<T, AuthError> {
        tokio::time::timeout(self.timeout, future)
            .await
            .map_err(|_| AuthError::Unavailable)?
    }
}

impl AuthStore for TimedAuthStore {
    fn health(&self) -> AuthFuture<'_, ()> {
        Box::pin(self.run(self.inner.health()))
    }
    fn issue(
        &self,
        record: StoredAuthSession,
        policy: LoginPolicy,
        limit: usize,
        now: i64,
    ) -> AuthFuture<'_, ()> {
        Box::pin(self.run(self.inner.issue(record, policy, limit, now)))
    }
    fn replace<'a>(
        &'a self,
        current: &'a str,
        record: StoredAuthSession,
        now: i64,
    ) -> AuthFuture<'a, bool> {
        Box::pin(self.run(self.inner.replace(current, record, now)))
    }
    fn load<'a>(
        &'a self,
        id: &'a str,
        now: i64,
        touch: bool,
    ) -> AuthFuture<'a, Option<StoredAuthSession>> {
        Box::pin(self.run(self.inner.load(id, now, touch)))
    }
    fn list<'a>(&'a self, subject: &'a str, now: i64) -> AuthFuture<'a, Vec<StoredAuthSession>> {
        Box::pin(self.run(self.inner.list(subject, now)))
    }
    fn revoke<'a>(&'a self, subject: &'a str, scope: RevokeScope) -> AuthFuture<'a, u64> {
        Box::pin(self.run(self.inner.revoke(subject, scope)))
    }
    fn prune(&self, now: i64, limit: usize) -> AuthFuture<'_, u64> {
        Box::pin(self.run(self.inner.prune(now, limit)))
    }
}
