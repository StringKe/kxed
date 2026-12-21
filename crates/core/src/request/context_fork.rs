use super::{Cancellation, Identity, IdentitySet, RequestContext, RequestContextInner};
use crate::auth::{AuthContext, PrincipalUid};
use crate::plugin::AppState;
use crate::request::deferred::Deferred;
use parking_lot::{Mutex, RwLock};
use std::any::{Any, TypeId};
use std::collections::HashMap;
use std::sync::{Arc, OnceLock};
use std::time::Instant;
use tokio_util::sync::CancellationToken;

fn clone_once<T: Clone>(slot: &OnceLock<T>) -> OnceLock<T> {
    let cloned = OnceLock::new();
    if let Some(value) = slot.get() {
        let _ = cloned.set(value.clone());
    }
    cloned
}

fn once_with<T>(value: T) -> OnceLock<T> {
    let slot = OnceLock::new();
    let _ = slot.set(value);
    slot
}

fn clone_attachments(
    attachments: &OnceLock<RwLock<HashMap<TypeId, Arc<dyn Any + Send + Sync>>>>,
) -> OnceLock<RwLock<HashMap<TypeId, Arc<dyn Any + Send + Sync>>>> {
    let cloned = OnceLock::new();
    if let Some(map) = attachments.get() {
        let _ = cloned.set(RwLock::new(map.read().clone()));
    }
    cloned
}

fn same_scoped_identity(parent: &Identity, target: &Identity) -> bool {
    parent.guard() == target.guard()
        && parent.subject() == target.subject()
        && parent.tenant() == target.tenant()
        && parent.auth_session() == target.auth_session()
        && parent.credential_id() == target.credential_id()
        && parent.impersonator() == target.impersonator()
        && parent.abilities() == target.abilities()
        && parent.scheme() == target.scheme()
        && parent.is_cookie_session() == target.is_cookie_session()
}

fn cancellation_slot(token: Option<CancellationToken>) -> Option<Mutex<Cancellation>> {
    token.map(|token| {
        let cancelled = token.is_cancelled();
        Mutex::new(Cancellation {
            token: Some(token),
            cancelled,
        })
    })
}

impl RequestContext {
    /// 构造仅用于审计/日志关联 `request_id` 的轻量上下文（不携带应用状态与身份）。
    pub fn for_audit(request_id: impl Into<Arc<str>>) -> Self {
        Self::new(request_id, AppState::default())
    }

    /// 构造后台任务执行期关联 `request_id` 与应用状态的上下文（任务身份由 `TaskCtx.actor` 单独承载）。
    pub fn for_background(request_id: impl Into<Arc<str>>, state: AppState) -> Self {
        Self::new(request_id, state)
    }

    /// 派生脱离原请求生命周期的不可取消 context，完整继承 `request_id`、身份与安全上下文。
    pub fn fork_detached(&self, state: AppState, deadline: Option<Instant>) -> Self {
        self.fork_inner(Arc::clone(&self.0.request_id), state, deadline, None)
    }

    /// 派生脱离原请求生命周期并指定新 `request_id` 的不可取消 context（如跨节点 Mesh 入站）。
    pub fn fork_detached_with_id(
        &self,
        request_id: impl Into<Arc<str>>,
        state: AppState,
        deadline: Option<Instant>,
    ) -> Self {
        self.fork_inner(request_id.into(), state, deadline, None)
    }

    /// 派生绑定新取消令牌的 context（如 WebSocket 升级后长连接），完整继承 `request_id`、身份与安全上下文。
    pub fn fork_cancellable(&self, state: AppState, cancel: CancellationToken) -> Self {
        self.fork_inner(Arc::clone(&self.0.request_id), state, None, Some(cancel))
    }

    /// 按目标身份派生子作用域（如 Procedure gate）：身份与父 primary 一致时完整保留 `principal`/`auth_context`，否则按新身份重算；始终保留请求级 `authorizer`、`deadline`、`cancellation` 与 `attachments`。
    pub fn fork_scoped_identity(&self, state: AppState, who: Option<Arc<Identity>>) -> Self {
        let RequestContextInner {
            request_id,
            started_at,
            deadline,
            cancellation: _,
            state: _,
            identities,
            principal,
            auth_context,
            authorizer,
            timezone,
            deferred: _,
            attachments,
        } = self.0.as_ref();

        let same_identity = who.as_ref().is_some_and(|target| {
            identities
                .get()
                .and_then(IdentitySet::primary)
                .is_some_and(|parent| same_scoped_identity(parent, target))
        });
        let (next_identities, next_principal, next_auth_context, next_timezone) = match who {
            Some(target) if same_identity => (
                once_with(IdentitySet::single(target)),
                clone_once(principal),
                clone_once(auth_context),
                clone_once(timezone),
            ),
            Some(target) => (
                once_with(IdentitySet::single(target)),
                OnceLock::new(),
                OnceLock::new(),
                OnceLock::new(),
            ),
            None => (
                OnceLock::new(),
                OnceLock::new(),
                OnceLock::new(),
                OnceLock::new(),
            ),
        };

        Self(Arc::new(RequestContextInner {
            request_id: Arc::clone(request_id),
            started_at: *started_at,
            deadline: *deadline,
            cancellation: cancellation_slot(self.cancellation()),
            state,
            identities: next_identities,
            principal: next_principal,
            auth_context: next_auth_context,
            authorizer: clone_once(authorizer),
            timezone: next_timezone,
            deferred: Deferred::new(false),
            attachments: clone_attachments(attachments),
        }))
    }

    /// 以显式身份三件套（`identity`/`principal`/`auth_context`）覆写并派生子作用域（如受限 MCP），保留外层请求级 `authorizer`、`cancellation` 与 `attachments`。
    pub fn fork_with_override(
        &self,
        state: AppState,
        deadline: Option<Instant>,
        identity: Arc<Identity>,
        principal: PrincipalUid,
        auth_context: AuthContext,
    ) -> Self {
        let RequestContextInner {
            request_id,
            started_at: _,
            deadline: _,
            cancellation: _,
            state: _,
            identities: _,
            principal: _,
            auth_context: _,
            authorizer,
            timezone: _,
            deferred: _,
            attachments,
        } = self.0.as_ref();

        Self(Arc::new(RequestContextInner {
            request_id: Arc::clone(request_id),
            started_at: Instant::now(),
            deadline,
            cancellation: cancellation_slot(self.cancellation()),
            state,
            identities: once_with(IdentitySet::single(identity)),
            principal: once_with(principal),
            auth_context: once_with(auth_context),
            authorizer: clone_once(authorizer),
            timezone: OnceLock::new(),
            deferred: Deferred::new(false),
            attachments: clone_attachments(attachments),
        }))
    }

    /// 全字段显式解构 `RequestContextInner`：未来新增任何字段时编译器将强制要求决定是否继承，杜绝静默漏拷。
    fn fork_inner(
        &self,
        next_request_id: Arc<str>,
        state: AppState,
        deadline: Option<Instant>,
        cancel: Option<CancellationToken>,
    ) -> Self {
        let RequestContextInner {
            request_id: _,
            started_at: _,
            deadline: _,
            cancellation: _,
            state: _,
            identities,
            principal,
            auth_context,
            authorizer,
            timezone,
            deferred: _,
            attachments,
        } = self.0.as_ref();

        Self(Arc::new(RequestContextInner {
            request_id: next_request_id,
            started_at: Instant::now(),
            deadline,
            cancellation: cancellation_slot(cancel),
            state,
            identities: clone_once(identities),
            principal: clone_once(principal),
            auth_context: clone_once(auth_context),
            authorizer: clone_once(authorizer),
            timezone: clone_once(timezone),
            deferred: Deferred::new(false),
            attachments: clone_attachments(attachments),
        }))
    }
}
