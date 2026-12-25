//! 按功能开关保护路由的 HTTP 中间件：登录请求的 scope 是 `<guard>:<subject>`，匿名请求只看全局覆盖与 `all`、`none`。

use crate::settings::flags::{Features, FeaturesError};
use kxed_core::http::extract::Request;
use kxed_core::http::middleware::{BoxHttpService, HttpService, Middleware};
use kxed_core::http::response::{IntoResponse, Response};
use kxed_core::{AppCtx, AppErr, Identity};
use std::sync::Arc;

/// 开关对当前请求关闭时回 404 `feature_denied`；认证存储不可用 503，与 `ctx.require_identity()` 相同。
/// 写作 `get(export).layer(require_feature("billing-v2"))`，放在路由组上时用 `route_layer`，未匹配的请求不经过它。
#[must_use = "a route layer does nothing until passed to `.layer(..)`"]
pub fn require_feature(feature: impl Into<Arc<str>>) -> RequireFeature {
    RequireFeature(feature.into())
}

/// [`require_feature`] 返回的中间件。
#[must_use = "a route layer does nothing until passed to `.layer(..)`"]
#[derive(Clone, Debug)]
pub struct RequireFeature(Arc<str>);

impl Middleware for RequireFeature {
    fn wrap(&self, next: BoxHttpService) -> BoxHttpService {
        let feature = self.0.clone();
        BoxHttpService::from_fn(move |request| {
            let next = next.clone();
            let feature = feature.clone();
            // 请求体不是 Sync，借用请求跨 await 会让 future 失去 Send，上下文在这里先取出。
            let ctx = AppCtx::from_extensions(request.extensions());
            async move {
                match admit(ctx, &feature).await {
                    Ok(()) => next.call(request).await,
                    Err(error) => error.into_response(),
                }
            }
        })
    }
}

/// [`RequireFeature`] 包住的服务：开关打开时调用内层，否则直接回错误响应。
#[derive(Clone, Debug)]
pub struct RequireFeatureService<S = BoxHttpService> {
    inner: S,
    feature: Arc<str>,
}

impl<S: HttpService> HttpService for RequireFeatureService<S> {
    async fn call(&self, request: Request) -> Response {
        // 请求体不是 Sync，借用请求跨 await 会让 future 失去 Send，上下文在这里先取出。
        let ctx = AppCtx::from_extensions(request.extensions());
        match admit(ctx, &self.feature).await {
            Ok(()) => self.inner.call(request).await,
            Err(error) => error.into_response(),
        }
    }
}

async fn admit(ctx: Result<AppCtx, AppErr>, feature: &str) -> Result<(), AppErr> {
    let ctx = ctx?;
    let features = ctx
        .state::<Features>()
        .ok_or(FeaturesError::NotRegistered)?;
    let scope = if ctx.identity().is_some() || ctx.is_identity_unavailable() {
        Some(scope_of(ctx.require_identity().await?.as_ref()))
    } else {
        None
    };
    if features.decide(feature, scope.as_deref()).await? {
        Ok(())
    } else {
        Err(FeaturesError::Denied(feature.to_owned()).into())
    }
}

fn scope_of(identity: &Identity) -> String {
    format!("{}:{}", identity.guard().as_str(), identity.subject())
}
