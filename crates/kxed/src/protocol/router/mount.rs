//! `App::axum_router` 收的路由：现成的 axum Router 只列一行 `*` 挂载，`GrpcRoutes` 按 service 逐行列出。
//! 两者都只贡献路由，不带进 fallback。

use super::Router;
use axum::Router as AxumRouter;

/// 只由 kxed 实现，模块不导出，应用不能为别的类型实现它。
#[diagnostic::on_unimplemented(
    message = "`App::axum_router` takes a `kxed::axum::Router` or a `kxed::grpc::GrpcRoutes`, not `{Self}`",
    label = "convert this into an axum Router first, for example with `into_axum_router()`"
)]
pub trait AxumMount {
    #[doc(hidden)]
    fn mount(self, router: &mut Router);
}

/// 只合入路由，丢弃它自带的 fallback：tonic `Routes::into_axum_router()` 带一个回 UNIMPLEMENTED 的 fallback，
/// 合进来会接管应用全部未匹配的 HTTP 路径。应用兜底用 `Router::fallback`。
impl AxumMount for AxumRouter {
    fn mount(self, router: &mut Router) {
        router.merge_axum(self.reset_fallback());
    }
}

#[cfg(feature = "grpc")]
impl AxumMount for crate::grpc::GrpcRoutes {
    fn mount(self, router: &mut Router) {
        use kxed_core::command::RouteInfo;

        let (routes, services, duplicates) = self.into_parts();
        if !duplicates.is_empty() {
            router.startup_errors.push(format!(
                "GrpcRoutes adds the gRPC service {} more than once; add each service once",
                duplicates.join(", ")
            ));
            return;
        }
        let rows = services.into_iter().map(RouteInfo::grpc);
        let current = router.inner.clone();
        router.graft("axum router", rows, move || current.merge(routes));
    }
}
