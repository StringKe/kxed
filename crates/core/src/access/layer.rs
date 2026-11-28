//! 按角色或权限保护路由的 tower layer，判定与 handler 里的 `ctx.require_role` 同一份。

use crate::{AppCtx, AppErr};
use axum::extract::Request;
use axum::response::{IntoResponse, Response};
use std::convert::Infallible;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};
use tower::{Layer, Service};

/// 要求当前身份带有 `role`：没有身份 401 `unauthorized`，缺少角色 403 `forbidden`，认证存储不可用 503，与 `ctx.require_role(role)` 相同。
/// 应用里写 `admin.layer(require_role("admin"))`，放在路由组、顶层路由表或单条路由上；它是普通 tower layer，未匹配的请求不经过它：
/// ```
/// use kxed_core::access::require_role;
///
/// let admin: axum::Router = axum::Router::new()
///     .route("/users", axum::routing::get(|| async { "users" }))
///     .route_layer(require_role("admin"));
/// ```
#[must_use = "a route layer does nothing until passed to `.layer(..)`; inside a handler write `ctx.require_role(..).await?`"]
pub fn require_role(role: impl Into<Arc<str>>) -> RequireAccess {
    RequireAccess(Arc::new(Requirement::Role(role.into())))
}

/// 要求当前身份带有 `permission`（按 [`Grants::has_permission`](super::Grants::has_permission) 匹配通配），失败的响应同 [`require_role`]。
#[must_use = "a route layer does nothing until passed to `.layer(..)`; inside a handler write `ctx.require_permission(..).await?`"]
pub fn require_permission(permission: impl Into<Arc<str>>) -> RequireAccess {
    RequireAccess(Arc::new(Requirement::Permission(permission.into())))
}

/// [`require_role`] 与 [`require_permission`] 返回的 layer。
#[must_use = "a route layer does nothing until passed to `.layer(..)`"]
#[derive(Clone, Debug)]
pub struct RequireAccess(Arc<Requirement>);

#[derive(Debug)]
enum Requirement {
    Role(Arc<str>),
    Permission(Arc<str>),
}

impl Requirement {
    async fn check(&self, ctx: Result<AppCtx, AppErr>) -> Result<(), AppErr> {
        let ctx = ctx?;
        match self {
            Self::Role(role) => ctx.require_role(role).await,
            Self::Permission(permission) => ctx.require_permission(permission).await,
        }
    }
}

impl<S> Layer<S> for RequireAccess {
    type Service = RequireAccessService<S>;

    fn layer(&self, inner: S) -> Self::Service {
        RequireAccessService {
            inner,
            requirement: self.0.clone(),
        }
    }
}

/// [`RequireAccess`] 包住的 service：放行时调用内层，拒绝时直接回错误响应。
#[derive(Clone, Debug)]
pub struct RequireAccessService<S> {
    inner: S,
    requirement: Arc<Requirement>,
}

impl<S> Service<Request> for RequireAccessService<S>
where
    S: Service<Request, Response = Response, Error = Infallible> + Clone + Send + 'static,
    S::Future: Send + 'static,
{
    type Response = Response;
    type Error = Infallible;
    type Future = Pin<Box<dyn Future<Output = Result<Response, Infallible>> + Send>>;

    fn poll_ready(&mut self, context: &mut Context<'_>) -> Poll<Result<(), Infallible>> {
        self.inner.poll_ready(context)
    }

    fn call(&mut self, request: Request) -> Self::Future {
        let clone = self.inner.clone();
        let mut ready = std::mem::replace(&mut self.inner, clone);
        let requirement = self.requirement.clone();
        // 请求体不是 Sync，借用请求跨 await 会让 future 失去 Send，上下文在这里先取出。
        let ctx = AppCtx::from_extensions(request.extensions());
        Box::pin(async move {
            match requirement.check(ctx).await {
                Ok(()) => ready.call(request).await,
                Err(error) => Ok(error.into_response()),
            }
        })
    }
}
