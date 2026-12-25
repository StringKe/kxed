use super::{TENANT_MISMATCH, TenantSource};
use crate::http::extract::rejection::RawPathError;
use crate::http::extract::{FromRequestParts, RawPathSegments};
use crate::http::middleware::{BoxHttpService, HttpService, Middleware};
use crate::http::response::IntoResponse;
use crate::http::{Request, Response, StatusCode, request::Parts};
use crate::{AppErr, RequestContext};
use std::sync::Arc;

/// 路径里带租户的路由组：路径参数 `param` 解码后必须等于身份的租户，否则 403 `tenant_mismatch`；没有身份 401，身份不属于任何租户 403 `tenant_required`。
/// 应用里写 `group.route_layer(tenant_route("tenant"))`；它在路由匹配之后才读得到路径参数：
/// ```
/// use kxed_core::http::{Router, get};
/// use kxed_core::tenant_route;
///
/// let orders: Router = Router::new()
///     .route("/tenants/{tenant}/orders", get(|| async { "orders" }))
///     .route_layer(tenant_route("tenant"));
/// ```
#[must_use = "a route layer does nothing until passed to `.route_layer(..)`"]
pub fn tenant_route(param: impl Into<Arc<str>>) -> TenantRoute {
    TenantRoute(param.into())
}

/// [`tenant_route`] 返回的中间件。
#[must_use = "a route layer does nothing until passed to `.route_layer(..)`"]
#[derive(Clone, Debug)]
pub struct TenantRoute(Arc<str>);

impl Middleware for TenantRoute {
    fn wrap(&self, next: BoxHttpService) -> BoxHttpService {
        BoxHttpService::new(TenantRouteService {
            inner: next,
            param: self.0.clone(),
        })
    }
}

/// [`TenantRoute`] 包住的服务：租户一致时调用内层，否则直接回错误响应。
#[derive(Clone, Debug)]
pub struct TenantRouteService<S = BoxHttpService> {
    inner: S,
    param: Arc<str>,
}

impl<S: HttpService> HttpService for TenantRouteService<S> {
    async fn call(&self, request: Request) -> Response {
        let (mut parts, body) = request.into_parts();
        match check(&mut parts, &self.param).await {
            Ok(()) => self.inner.call(Request::from_parts(parts, body)).await,
            Err(error) => error.into_response(),
        }
    }
}

async fn check(parts: &mut Parts, param: &str) -> Result<(), AppErr> {
    let tenant = parts
        .extensions
        .get::<RequestContext>()
        .ok_or_else(AppErr::request_context_unavailable)?
        .tenant_id()?;
    let params = match RawPathSegments::from_request_parts(parts, &()).await {
        Ok(params) => params,
        // 解码后不是 UTF-8 的值不可能等于任何租户。
        Err(RawPathError::InvalidUtf8InPathParam(_)) => return Err(mismatch()),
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
pub(super) fn misconfigured(param: &str) -> AppErr {
    AppErr::wiring(format_args!(
        "tenant_route({param:?}) is on a route without this path parameter"
    ))
    .with_code("tenant_invalid_route")
}
