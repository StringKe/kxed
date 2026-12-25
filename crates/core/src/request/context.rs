use super::deferred::{AfterRefusal, Deferred};
use super::{Identity, IdentitySet, IdentitySetError};
use crate::auth::{AuthContext, Authorizer, AuthzError, PrincipalUid};
use crate::handler::AfterWork;
use crate::http::HeaderValue;
use crate::plugin::AppState;
use parking_lot::{Mutex, RwLock};
use std::any::{Any, TypeId};
use std::collections::HashMap;
use std::sync::{Arc, OnceLock};
use std::time::Instant;
use tokio_util::sync::CancellationToken;

#[derive(Clone)]
pub struct RequestContext(pub(super) Arc<RequestContextInner>);

pub(super) struct RequestContextInner {
    request_id: Arc<str>,
    started_at: Instant,
    deadline: Option<Instant>,
    cancellation: Option<Mutex<Cancellation>>,
    state: AppState,
    identities: OnceLock<IdentitySet>,
    principal: OnceLock<PrincipalUid>,
    auth_context: OnceLock<AuthContext>,
    authorizer: OnceLock<Arc<dyn Authorizer>>,
    pub(super) timezone: OnceLock<Arc<str>>,
    deferred: Deferred,
    attachments: OnceLock<RwLock<HashMap<TypeId, Arc<dyn Any + Send + Sync>>>>,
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
        Self::cancellable_since(request_id, state, Instant::now(), None, false)
    }

    /// 起点复用 host 准入阶段读取的时钟值；`deadline` 为起点加 handler 期限。
    /// `after_response` 为真时这个 context 接受 `ctx.after_response` 登记，只有业务 HTTP 请求为真。
    #[doc(hidden)]
    pub fn cancellable_since(
        request_id: impl Into<Arc<str>>,
        state: AppState,
        started_at: Instant,
        deadline: Option<Instant>,
        after_response: bool,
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
            principal: OnceLock::new(),
            auth_context: OnceLock::new(),
            authorizer: OnceLock::new(),
            timezone: OnceLock::new(),
            deferred: Deferred::new(after_response),
            attachments: OnceLock::new(),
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
            principal: OnceLock::new(),
            auth_context: OnceLock::new(),
            authorizer: OnceLock::new(),
            timezone: OnceLock::new(),
            deferred: Deferred::new(false),
            attachments: OnceLock::new(),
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

    /// 绑定当前请求作用域内的只读类型化附件（例如站群层的 `SitePolicy`），内核不耦合具体业务类型。
    pub fn attach<T: Send + Sync + 'static>(&self, value: Arc<T>) {
        let map = self
            .0
            .attachments
            .get_or_init(|| RwLock::new(HashMap::new()));
        map.write().insert(TypeId::of::<T>(), value);
    }

    /// 读取当前请求作用域内的类型化附件。
    pub fn attachment<T: Send + Sync + 'static>(&self) -> Option<Arc<T>> {
        let map = self.0.attachments.get()?;
        map.read()
            .get(&TypeId::of::<T>())
            .and_then(|value| Arc::clone(value).downcast::<T>().ok())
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

    /// 设置当前请求的 Cedar 强类型 [`PrincipalUid`]（单次请求仅允许设置一次）。
    pub fn set_principal(&self, principal: PrincipalUid) -> Result<(), AuthzError> {
        self.0
            .principal
            .set(principal)
            .map_err(|_| AuthzError::AlreadySet)
    }

    /// 读取当前请求的 [`PrincipalUid`]；若未显式设置，则回退由 primary [`Identity`] 派生。
    pub fn principal(&self) -> Option<PrincipalUid> {
        if let Some(principal) = self.0.principal.get() {
            return Some(principal.clone());
        }
        let identity = self.identity()?;
        PrincipalUid::new(identity.guard().as_str(), identity.subject()).ok()
    }

    /// 设置当前请求的 [`AuthContext`]（单次请求仅允许设置一次）。
    pub fn set_auth_context(&self, context: AuthContext) -> Result<(), AuthzError> {
        self.0
            .auth_context
            .set(context)
            .map_err(|_| AuthzError::AlreadySet)
    }

    /// 读取当前请求的 [`AuthContext`]；若未显式设置，则由 primary [`Identity`] 派生，并补齐 `request_id`。
    pub fn auth_context(&self) -> AuthContext {
        let mut ctx = if let Some(existing) = self.0.auth_context.get() {
            existing.clone()
        } else if let Some(identity) = self.identity() {
            AuthContext::from_identity(&identity)
        } else {
            AuthContext::default()
        };
        if ctx.request_id.is_none() {
            ctx.request_id = Some(self.0.request_id.to_string());
        }
        ctx
    }

    /// 在当前请求上下文中绑定覆写的 [`Authorizer`] 实例（单次请求仅允许设置一次）。
    pub fn set_authorizer(&self, authorizer: Arc<dyn Authorizer>) -> Result<(), AuthzError> {
        self.0
            .authorizer
            .set(authorizer)
            .map_err(|_| AuthzError::AlreadySet)
    }

    /// 读取当前请求绑定的 [`Authorizer`]，未显式绑定时回退读取 `AppState` 中注册的全局实例。
    pub fn authorizer(&self) -> Option<Arc<dyn Authorizer>> {
        if let Some(authorizer) = self.0.authorizer.get() {
            return Some(Arc::clone(authorizer));
        }
        self.state::<Arc<dyn Authorizer>>()
            .map(|installed| Arc::clone(&*installed))
    }

    /// 登记 handler 超过 `server.http.handler_timeout` 时仍须随 504 下发的 `Set-Cookie`，例如登录轮换出的新 session ID；
    /// 内层 future 到期被丢弃时响应处理一并丢失，期限层靠这里的取值函数补发。后一次登记取代前一次。
    pub fn register_deadline_set_cookie(
        &self,
        source: impl Fn() -> Option<HeaderValue> + Send + Sync + 'static,
    ) {
        self.0.deferred.register_set_cookie(source);
    }

    #[doc(hidden)]
    pub fn take_deadline_set_cookie(&self) -> Option<HeaderValue> {
        self.0.deferred.take_set_cookie()
    }

    pub(crate) fn push_after_response(&self, work: AfterWork) -> Result<(), AfterRefusal> {
        self.0.deferred.push_after(work)
    }

    /// 响应产生时 host 调用：关闭登记并按登记顺序返回任务，之后的登记被拒绝。
    #[doc(hidden)]
    pub fn take_after_response(&self) -> Vec<AfterWork> {
        self.0.deferred.take_after()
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

impl<S> crate::http::extract::FromRequestParts<S> for RequestContext
where
    S: Send + Sync,
{
    type Rejection = crate::AppErr;

    async fn from_request_parts(
        parts: &mut crate::http::request::Parts,
        _state: &S,
    ) -> Result<Self, Self::Rejection> {
        parts
            .extensions
            .get::<Self>()
            .cloned()
            .ok_or_else(crate::AppErr::request_context_unavailable)
    }
}

#[path = "context_fork.rs"]
mod context_fork;

#[cfg(test)]
#[path = "context_tests.rs"]
mod context_tests;
