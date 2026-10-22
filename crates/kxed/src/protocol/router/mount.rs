//! `App::axum_router` 收的路由：现成的 axum Router 只列一行 `*` 挂载，`GrpcRoutes` 按 service 逐行列出。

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

impl AxumMount for AxumRouter {
    fn mount(self, router: &mut Router) {
        router.merge_axum(self);
    }
}

#[cfg(feature = "grpc")]
impl AxumMount for crate::grpc::GrpcRoutes {
    fn mount(self, router: &mut Router) {
        use axum::http::Method;
        use kxed_core::command::{RouteInfo, RouteKind};

        let (routes, services) = self.into_parts();
        let rows = services.into_iter().map(|service| RouteInfo {
            methods: vec![Method::POST],
            path: format!("/{service}/*"),
            kind: RouteKind::Grpc,
            name: None,
        });
        let current = router.inner.clone();
        router.graft("axum router", rows, move || current.merge(routes));
    }
}
