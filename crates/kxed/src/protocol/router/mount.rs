//! `App::http_router` 收的路由：现成的底层 `CoreRouter` 只列一行 `*` 挂载，`GrpcRoutes` 按 service 逐行列出。
//! 两者都只贡献路由，不带进 fallback。

use super::Router;
use kxed_core::http::Router as CoreRouter;

/// 只由 kxed 实现，模块不导出，应用不能为别的类型实现它。
#[diagnostic::on_unimplemented(
    message = "`App::http_router` takes a `kxed::http::CoreRouter` or a `kxed::grpc::GrpcRoutes`, not `{Self}`",
    label = "convert this into a CoreRouter or GrpcRoutes first"
)]
pub trait HttpMount {
    #[doc(hidden)]
    fn mount(self, router: &mut Router);
}

impl HttpMount for CoreRouter {
    fn mount(self, router: &mut Router) {
        router.merge_http(self);
    }
}

#[cfg(feature = "grpc")]
impl HttpMount for crate::grpc::GrpcRoutes {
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
        router.graft("http router", rows, move || current.merge(routes));
    }
}
