use super::{Identity, IdentitySet, IdentitySetError};
use crate::plugin::AppState;
use parking_lot::Mutex;
use std::sync::{Arc, OnceLock};
use std::time::Instant;
use tokio_util::sync::CancellationToken;

#[derive(Clone)]
pub struct RequestContext(Arc<RequestContextInner>);

struct RequestContextInner {
    request_id: Arc<str>,
    started_at: Instant,
    deadline: Option<Instant>,
    cancellation: Option<Mutex<Cancellation>>,
    state: AppState,
    identities: OnceLock<IdentitySet>,
}

/// 多数请求没有人取 token：第一次 `cancellation()` 才分配，之前的 `cancel()` 只记下结果。
struct Cancellation {
    token: Option<CancellationToken>,
    cancelled: bool,
}

impl RequestContext {
    pub fn new(request_id: impl Into<Arc<str>>, state: AppState) -> Self {
        Self::with_options(request_id, state, None, None)
    }

    /// 创建由 custom host 在 request 结束时显式取消的 context。
    pub fn cancellable(request_id: impl Into<Arc<str>>, state: AppState) -> Self {
        Self::cancellable_since(request_id, state, Instant::now(), None)
    }

    /// host 已在准入时读过时钟，起点直接沿用，不再单独读一次；`deadline` 是起点加 handler 期限。
    #[doc(hidden)]
    pub fn cancellable_since(
        request_id: impl Into<Arc<str>>,
        state: AppState,
        started_at: Instant,
        deadline: Option<Instant>,
    ) -> Self {
        Self(Arc::new(RequestContextInner {
            request_id: request_id.into(),
            started_at,
            deadline,
            cancellation: Some(Mutex::new(Cancellation {
                token: None,
                cancelled: false,
            })),
            state,
            identities: OnceLock::new(),
        }))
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
            cancellation: cancellation.map(|token| {
                Mutex::new(Cancellation {
                    token: Some(token),
                    cancelled: false,
                })
            }),
            state,
            identities: OnceLock::new(),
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
        let mut cancellation = self.0.cancellation.as_ref()?.lock();
        let cancelled = cancellation.cancelled;
        let token = cancellation.token.get_or_insert_with(|| {
            let token = CancellationToken::new();
            if cancelled {
                token.cancel();
            }
            token
        });
        Some(token.clone())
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

    /// 当前路由 primary guard 的身份。
    pub fn identity(&self) -> Option<Arc<Identity>> {
        self.identities()?.primary().cloned()
    }

    pub fn identity_of(&self, guard: impl AsRef<str>) -> Option<Arc<Identity>> {
        self.identities()?.get(guard).cloned()
    }

    pub fn identities(&self) -> Option<&IdentitySet> {
        self.0.identities.get()
    }

    pub fn has_identity(&self) -> bool {
        self.identities().is_some_and(|set| !set.is_empty())
    }

    /// primary guard 的认证存储暂时不可用，身份因此缺席。
    pub fn is_identity_unavailable(&self) -> bool {
        self.identities()
            .is_some_and(IdentitySet::is_primary_unavailable)
    }

    pub fn is_identity_unavailable_of(&self, guard: impl AsRef<str>) -> bool {
        self.identities()
            .is_some_and(|set| set.is_unavailable(guard))
    }

    /// 以该身份的 guard 为 primary 设置单一身份。
    pub fn set_identity(&self, identity: Arc<Identity>) -> Result<(), IdentitySetError> {
        self.set_identities(IdentitySet::single(identity))
    }

    /// 身份在一次请求内只设置一次；既无身份也无不可用标记的空集合不占用，后续认证仍可设置。
    pub fn set_identities(&self, identities: IdentitySet) -> Result<(), IdentitySetError> {
        if identities.is_blank() {
            return Ok(());
        }
        self.0
            .identities
            .set(identities)
            .map_err(|_| IdentitySetError::AlreadySet)
    }

    /// 通知 request-scoped work 停止；重复调用保持幂等。
    pub fn cancel(&self) {
        let Some(cancellation) = &self.0.cancellation else {
            return;
        };
        let mut cancellation = cancellation.lock();
        cancellation.cancelled = true;
        if let Some(token) = &cancellation.token {
            token.cancel();
        }
    }
}

impl<S> axum::extract::FromRequestParts<S> for RequestContext
where
    S: Send + Sync,
{
    type Rejection = crate::AppErr;

    async fn from_request_parts(
        parts: &mut axum::http::request::Parts,
        _state: &S,
    ) -> Result<Self, Self::Rejection> {
        parts
            .extensions
            .get::<Self>()
            .cloned()
            .ok_or_else(crate::AppErr::request_context_unavailable)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::GuardName;

    #[test]
    fn identity_is_shared_and_can_only_be_set_once() {
        let deadline = Instant::now();
        let context =
            RequestContext::cancellable_with_deadline("request", AppState::default(), deadline);
        let cancellation = context.cancellation().unwrap();
        let clone = context.clone();
        let guard = GuardName::new("user").unwrap();
        let identity = Arc::new(Identity::new(guard.clone(), "subject", "session").unwrap());
        assert!(!context.has_identity());
        context
            .set_identities(IdentitySet::new(Some(guard)))
            .unwrap();
        assert!(!context.has_identity());
        context.set_identity(identity.clone()).unwrap();
        assert!(clone.has_identity());
        assert!(Arc::ptr_eq(&clone.identity().unwrap(), &identity));
        assert!(Arc::ptr_eq(&clone.identity_of("user").unwrap(), &identity));
        assert!(clone.identity_of("admin").is_none());
        assert_eq!(
            clone.set_identity(identity),
            Err(IdentitySetError::AlreadySet)
        );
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

    #[test]
    fn a_cancellable_context_hands_out_one_token_that_follows_cancel_in_either_order() {
        let early = RequestContext::cancellable("early", AppState::default());
        early.cancel();
        assert!(early.cancellation().unwrap().is_cancelled());

        let late = RequestContext::cancellable("late", AppState::default());
        let token = late.cancellation().unwrap();
        assert!(!token.is_cancelled());
        late.cancel();
        assert!(token.is_cancelled());
        assert!(late.cancellation().unwrap().is_cancelled());

        assert!(RequestContext::new("plain", AppState::default())
            .cancellation()
            .is_none());
    }

    #[test]
    fn unavailable_marks_are_kept_without_counting_as_an_identity() {
        let context = RequestContext::new("request", AppState::default());
        let admin = GuardName::new("admin").unwrap();
        let mut marked = IdentitySet::new(Some(admin.clone()));
        marked.mark_unavailable(admin);
        context.set_identities(marked).unwrap();
        assert!(!context.has_identity());
        assert!(context.identity().is_none());
        assert!(context.is_identity_unavailable());
        assert!(context.is_identity_unavailable_of("admin"));
        assert!(!context.is_identity_unavailable_of("user"));
    }
}
