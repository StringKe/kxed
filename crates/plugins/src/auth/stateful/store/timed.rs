use super::{AuthStore, SharedAuthStore};
use crate::auth::{
    AuthAudit, AuthError, AuthStoreOrigin, LoginPolicy, RevokeScope, StoredAuthSession,
    UnavailableCause,
};
use std::future::Future;
use std::sync::atomic::{AtomicU64, Ordering};
use std::{sync::Arc, time::Duration};

/// 存储超时按调用来源分开计数：请求与管理 API 的超时直接映射为 503，后台清理、健康探测与前序 Cookie ID 重试的超时不直接影响请求。
#[derive(Default)]
pub(crate) struct StoreTimeouts {
    request: AtomicU64,
    background: AtomicU64,
}

impl StoreTimeouts {
    pub(crate) fn count(&self, source: AuthStoreOrigin) -> u64 {
        match source {
            AuthStoreOrigin::Request => self.request.load(Ordering::Relaxed),
            AuthStoreOrigin::Background => self.background.load(Ordering::Relaxed),
        }
    }
}

tokio::task_local! {
    static DEADLINE: tokio::time::Instant;
    static BACKGROUND: ();
}

/// `future` 里经 `TimedAuthStore` 的调用都按后台计时，供请求之外的重试使用。
#[cfg(feature = "auth-session")]
pub(crate) fn in_background<F: std::future::Future>(
    future: F,
) -> impl std::future::Future<Output = F::Output> {
    BACKGROUND.scope((), future)
}

/// 外层 `operation_timeout` 的剩余时间；存储在期限内做可放弃的附带写入时据此收紧预算。
#[cfg(any(feature = "auth-sql", all(feature = "auth", feature = "seaorm")))]
pub(crate) fn remaining() -> Option<Duration> {
    DEADLINE
        .try_with(|deadline| deadline.saturating_duration_since(tokio::time::Instant::now()))
        .ok()
}

pub(crate) struct TimedAuthStore {
    pub inner: SharedAuthStore,
    pub timeout: Duration,
    pub timeouts: Arc<StoreTimeouts>,
}

impl TimedAuthStore {
    async fn run<T>(
        &self,
        background: bool,
        future: impl Future<Output = Result<T, AuthError>>,
    ) -> Result<T, AuthError> {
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
                AuthError::unavailable_detailed(
                    UnavailableCause::StoreTimeout,
                    format_args!("exceeded {} ms", self.timeout.as_millis()),
                )
            })?
    }
}

impl AuthStore for TimedAuthStore {
    async fn health(&self) -> Result<(), AuthError> {
        self.run(true, self.inner.health()).await
    }
    async fn issue(
        &self,
        record: StoredAuthSession,
        policy: LoginPolicy,
        limit: usize,
        audit: &AuthAudit,
    ) -> Result<(), AuthError> {
        let issued = self.inner.issue(record, policy, limit, audit);
        self.run(false, issued).await
    }
    async fn replace(
        &self,
        current: &str,
        record: StoredAuthSession,
        audit: &AuthAudit,
    ) -> Result<bool, AuthError> {
        self.run(false, self.inner.replace(current, record, audit))
            .await
    }
    async fn rebind(&self, id: &str, from: &str, to: &str, now: i64) -> Result<bool, AuthError> {
        self.run(false, self.inner.rebind(id, from, to, now)).await
    }
    async fn load(
        &self,
        id: &str,
        now: i64,
        touch: bool,
    ) -> Result<Option<StoredAuthSession>, AuthError> {
        self.run(false, self.inner.load(id, now, touch)).await
    }
    async fn list(&self, subject: &str, now: i64) -> Result<Vec<StoredAuthSession>, AuthError> {
        self.run(false, self.inner.list(subject, now)).await
    }
    async fn revoke(
        &self,
        subject: &str,
        scope: RevokeScope,
        audit: &AuthAudit,
    ) -> Result<u64, AuthError> {
        self.run(false, self.inner.revoke(subject, scope, audit))
            .await
    }
    async fn prune(&self, now: i64, limit: usize) -> Result<u64, AuthError> {
        self.run(true, self.inner.prune(now, limit)).await
    }
    fn is_process_local(&self) -> bool {
        self.inner.is_process_local()
    }
}
