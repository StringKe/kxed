use axum::Router;
use axum::extract::{MatchedPath, Request};
use std::sync::{Arc, OnceLock};

/// 准入层放进请求扩展的槽位：按 Host 分发的内层路由树在 `fallback_service` 里才匹配，外层读不到它的 `MatchedPath`，由内层回填。
#[doc(hidden)]
#[derive(Clone, Default)]
pub struct MatchedRouteSlot(Arc<OnceLock<MatchedPath>>);

impl MatchedRouteSlot {
    pub fn get(&self) -> Option<&MatchedPath> {
        self.0.get()
    }
}

/// 让挂在 fallback 之后的路由树把匹配到的模板回填给准入层，日志与指标据此带上真实路由。
#[doc(hidden)]
pub fn report_matched_route(router: Router) -> Router {
    router.layer(axum::middleware::map_request(
        |request: Request| async move {
            let extensions = request.extensions();
            if let (Some(slot), Some(path)) = (
                extensions.get::<MatchedRouteSlot>(),
                extensions.get::<MatchedPath>(),
            ) {
                let _ = slot.0.set(path.clone());
            }
            request
        },
    ))
}
