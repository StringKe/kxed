use super::AuthStore;
use crate::{
    AuthAudit, AuthError, AuthFuture, LoginPolicy, RevokeScope, StoredAuthSession, UnavailableCause,
};
use std::sync::atomic::{AtomicU64, Ordering};
use std::{sync::Arc, time::Duration};

/// 存储超时按调用来源分开计数：请求与管理 API 的超时直接变成 503，后台清理、健康探测与旧 cookie ID 重试的超时不直接影响请求。
#[derive(Default)]
pub(crate) struct StoreTimeouts {
    request: AtomicU64,
    background: AtomicU64,
}

impl StoreTimeouts {
    pub(crate) const PATHS: [&'static str; 2] = ["request", "background"];

    pub(crate) fn count(&self, path: &str) -> u64 {
        match path {
            "request" => self.request.load(Ordering::Relaxed),
            "background" => self.background.load(Ordering::Relaxed),
            _ => 0,
        }
    }
}

tokio::task_local! {
    static DEADLINE: tokio::time::Instant;
    static BACKGROUND: ();
}

/// `future` 里经 `TimedAuthStore` 的调用都按后台计时，供请求之外的重试使用。
#[cfg(feature = "session")]
pub(crate) fn in_background<F: std::future::Future>(
    future: F,
) -> impl std::future::Future<Output = F::Output> {
    BACKGROUND.scope((), future)
}

/// 外层 `operation_timeout` 的剩余时间；存储在期限内做可放弃的附带写入时据此收紧预算。
#[cfg(feature = "storage-sql")]
pub(crate) fn remaining() -> Option<Duration> {
    DEADLINE
        .try_with(|deadline| deadline.saturating_duration_since(tokio::time::Instant::now()))
        .ok()
}

pub(crate) struct TimedAuthStore {
    pub inner: Arc<dyn AuthStore>,
    pub timeout: Duration,
    pub timeouts: Arc<StoreTimeouts>,
}

impl TimedAuthStore {
    async fn run<T>(&self, background: bool, future: AuthFuture<'_, T>) -> Result<T, AuthError> {
        let deadline = tokio::time::Instant::now() + self.timeout;
        DEADLINE
            .scope(deadline, tokio::time::timeout_at(deadline, future))
            .await
            .map_err(|_| {
                let counter = if background || BACKGROUND.try_with(|_| ()).is_ok() {
                    &self.timeouts.background
                } else {
                    &self.timeouts.request
                };
                counter.fetch_add(1, Ordering::Relaxed);
                AuthError::unavailable_by(
                    UnavailableCause::StoreTimeout,
                    format_args!("{:?}", self.timeout),
                )
            })?
    }
}

impl AuthStore for TimedAuthStore {
    fn health(&self) -> AuthFuture<'_, ()> {
        Box::pin(self.run(true, self.inner.health()))
    }
    fn issue<'a>(
        &'a self,
        record: StoredAuthSession,
        policy: LoginPolicy,
        limit: usize,
        audit: &'a AuthAudit,
    ) -> AuthFuture<'a, ()> {
        Box::pin(self.run(false, self.inner.issue(record, policy, limit, audit)))
    }
    fn replace<'a>(
        &'a self,
        current: &'a str,
        record: StoredAuthSession,
        audit: &'a AuthAudit,
    ) -> AuthFuture<'a, bool> {
        Box::pin(self.run(false, self.inner.replace(current, record, audit)))
    }
    fn rebind<'a>(
        &'a self,
        id: &'a str,
        from: &'a str,
        to: &'a str,
        now: i64,
    ) -> AuthFuture<'a, bool> {
        Box::pin(self.run(false, self.inner.rebind(id, from, to, now)))
    }
    fn load<'a>(
        &'a self,
        id: &'a str,
        now: i64,
        touch: bool,
    ) -> AuthFuture<'a, Option<StoredAuthSession>> {
        Box::pin(self.run(false, self.inner.load(id, now, touch)))
    }
    fn list<'a>(&'a self, subject: &'a str, now: i64) -> AuthFuture<'a, Vec<StoredAuthSession>> {
        Box::pin(self.run(false, self.inner.list(subject, now)))
    }
    fn revoke<'a>(
        &'a self,
        subject: &'a str,
        scope: RevokeScope,
        audit: &'a AuthAudit,
    ) -> AuthFuture<'a, u64> {
        Box::pin(self.run(false, self.inner.revoke(subject, scope, audit)))
    }
    fn prune(&self, now: i64, limit: usize) -> AuthFuture<'_, u64> {
        Box::pin(self.run(true, self.inner.prune(now, limit)))
    }
    fn is_process_local(&self) -> bool {
        self.inner.is_process_local()
    }
}
