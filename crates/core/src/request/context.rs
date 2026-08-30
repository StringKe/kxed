use super::Identity;
use crate::plugin::AppState;
use std::fmt::{Display, Formatter};
use std::sync::{Arc, OnceLock};
use std::time::Instant;
use tokio_util::sync::CancellationToken;

#[derive(Clone)]
pub struct RequestContext(Arc<RequestContextInner>);

struct RequestContextInner {
    request_id: Arc<str>,
    started_at: Instant,
    deadline: Option<Instant>,
    cancellation: Option<CancellationToken>,
    state: AppState,
    identity: OnceLock<Arc<Identity>>,
}

impl RequestContext {
    pub fn new(request_id: impl Into<Arc<str>>, state: AppState) -> Self {
        Self::with_options(request_id, state, None, None)
    }

    /// 创建由 custom host 在 request 结束时显式取消的 context。
    pub fn cancellable(request_id: impl Into<Arc<str>>, state: AppState) -> Self {
        Self::with_options(request_id, state, None, Some(CancellationToken::new()))
    }

    /// 创建带绝对 deadline 的 context。
    pub fn with_deadline(
        request_id: impl Into<Arc<str>>,
        state: AppState,
        deadline: Instant,
    ) -> Self {
        Self::with_options(request_id, state, Some(deadline), None)
    }

    /// 创建同时带 deadline 与显式 cancellation 的 context。
    pub fn cancellable_with_deadline(
        request_id: impl Into<Arc<str>>,
        state: AppState,
        deadline: Instant,
    ) -> Self {
        Self::with_options(
            request_id,
            state,
            Some(deadline),
            Some(CancellationToken::new()),
        )
    }

    #[doc(hidden)]
    pub fn with_options(
        request_id: impl Into<Arc<str>>,
        state: AppState,
        deadline: Option<Instant>,
        cancellation: Option<CancellationToken>,
    ) -> Self {
        Self(Arc::new(RequestContextInner {
            request_id: request_id.into(),
            started_at: Instant::now(),
            deadline,
            cancellation,
            state,
            identity: OnceLock::new(),
        }))
    }

    pub fn request_id(&self) -> &str {
        &self.0.request_id
    }

    pub fn started_at(&self) -> Instant {
        self.0.started_at
    }

    pub fn deadline(&self) -> Option<Instant> {
        self.0.deadline
    }

    pub fn cancellation(&self) -> Option<CancellationToken> {
        self.0.cancellation.clone()
    }

    pub fn app_state(&self) -> AppState {
        self.0.state.clone()
    }

    pub fn state<T>(&self) -> Option<Arc<T>>
    where
        T: Send + Sync + 'static,
    {
        self.0.state.get::<T>()
    }

    pub fn identity(&self) -> Option<Arc<Identity>> {
        self.0.identity.get().cloned()
    }

    pub fn has_identity(&self) -> bool {
        self.0.identity.get().is_some()
    }

    pub fn set_identity(&self, identity: Arc<Identity>) -> Result<(), IdentitySetError> {
        self.0.identity.set(identity).map_err(|_| IdentitySetError)
    }

    /// 通知 request-scoped work 停止；重复调用保持幂等。
    pub fn cancel(&self) {
        if let Some(cancellation) = &self.0.cancellation {
            cancellation.cancel();
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct IdentitySetError;

impl Display for IdentitySetError {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("request identity is already set")
    }
}

impl std::error::Error for IdentitySetError {}

impl<S> axum::extract::FromRequestParts<S> for RequestContext
where
    S: Send + Sync,
{
    type Rejection = (axum::http::StatusCode, &'static str);

    async fn from_request_parts(
        parts: &mut axum::http::request::Parts,
        _state: &S,
    ) -> Result<Self, Self::Rejection> {
        parts.extensions.get::<Self>().cloned().ok_or((
            axum::http::StatusCode::SERVICE_UNAVAILABLE,
            "framework request context is unavailable",
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identity_is_shared_and_can_only_be_set_once() {
        let deadline = Instant::now();
        let context =
            RequestContext::cancellable_with_deadline("request", AppState::default(), deadline);
        let cancellation = context.cancellation().unwrap();
        let clone = context.clone();
        let identity = Arc::new(Identity::new("subject", "session").unwrap());
        assert!(!context.has_identity());
        context.set_identity(identity.clone()).unwrap();
        assert!(clone.has_identity());
        assert!(Arc::ptr_eq(&clone.identity().unwrap(), &identity));
        assert_eq!(clone.set_identity(identity), Err(IdentitySetError));
        assert_eq!(context.request_id(), "request");
        assert_eq!(context.deadline(), Some(deadline));
        context.cancel();
        assert!(cancellation.is_cancelled());
        context.cancel();

        let deadline_only =
            RequestContext::with_deadline("deadline", AppState::default(), deadline);
        assert_eq!(deadline_only.deadline(), Some(deadline));
        assert!(deadline_only.cancellation().is_none());
    }
}
