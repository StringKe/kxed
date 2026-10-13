use super::{TenantSource, TENANT_MISMATCH};
use crate::{AppErr, RequestContext};
use axum::extract::rejection::RawPathParamsRejection;
use axum::extract::{FromRequestParts, RawPathParams, Request};
use axum::http::{request::Parts, StatusCode};
use axum::response::{IntoResponse, Response};
use std::convert::Infallible;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};
use tower::{Layer, Service};

/// 路径里带租户的路由组：路径参数 `param` 解码后必须等于身份的租户，否则 403 `tenant_mismatch`；没有身份 401，身份不属于任何租户 403 `tenant_required`。
/// 应用里写 `group.layer(tenant_route("tenant"))`；它在路由匹配之后才读得到路径参数，所以只能作为 route layer：
/// ```
/// use kxed_core::tenant_route;
///
/// let orders: axum::Router = axum::Router::new()
///     .route("/tenants/{tenant}/orders", axum::routing::get(|| async { "orders" }))
///     .route_layer(tenant_route("tenant"));
/// ```
#[must_use = "a route layer does nothing until passed to `.layer(..)`"]
pub fn tenant_route(param: impl Into<Arc<str>>) -> TenantRoute {
    TenantRoute(param.into())
}

/// [`tenant_route`] 返回的 layer。
#[must_use = "a route layer does nothing until passed to `.layer(..)`"]
#[derive(Clone, Debug)]
pub struct TenantRoute(Arc<str>);

impl<S> Layer<S> for TenantRoute {
    type Service = TenantRouteService<S>;

    fn layer(&self, inner: S) -> Self::Service {
        TenantRouteService {
            inner,
            param: self.0.clone(),
        }
    }
}

/// [`TenantRoute`] 包住的 service：租户一致时调用内层，否则直接回错误响应。
#[derive(Clone, Debug)]
pub struct TenantRouteService<S> {
    inner: S,
    param: Arc<str>,
}

impl<S> Service<Request> for TenantRouteService<S>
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
        let param = self.param.clone();
        Box::pin(async move {
            let (mut parts, body) = request.into_parts();
            match check(&mut parts, &param).await {
                Ok(()) => ready.call(Request::from_parts(parts, body)).await,
                Err(error) => Ok(error.into_response()),
            }
        })
    }
}

async fn check(parts: &mut Parts, param: &str) -> Result<(), AppErr> {
    let tenant = parts
        .extensions
        .get::<RequestContext>()
        .ok_or_else(AppErr::request_context_unavailable)?
        .tenant_id()?;
    let params = match RawPathParams::from_request_parts(parts, &()).await {
        Ok(params) => params,
        // 解码后不是 UTF-8 的值不可能等于任何租户。
        Err(RawPathParamsRejection::InvalidUtf8InPathParam(_)) => return Err(mismatch()),
        Err(_) => return Err(misconfigured(param)),
    };
    let claimed = params.iter().find(|(name, _)| *name == param);
    match claimed {
        Some((_, value)) if value == tenant.as_str() => Ok(()),
        Some(_) => Err(mismatch()),
        None => Err(misconfigured(param)),
    }
}

fn mismatch() -> AppErr {
    AppErr::new(StatusCode::FORBIDDEN, "tenant mismatch").with_code(TENANT_MISMATCH)
}

/// 路由模板里没有这个参数是代码错误：放行会让整组路由失去比对，所以回 500 而不是当作一致。
fn misconfigured(param: &str) -> AppErr {
    tracing::error!(
        param,
        "tenant_route is on a route without this path parameter"
    );
    AppErr::new(
        StatusCode::INTERNAL_SERVER_ERROR,
        "invalid tenant route declaration",
    )
    .with_code("invalid_tenant_route")
}
