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

/// 只合入路由，丢弃它自带的 fallback：外部 `CoreRouter` 的 fallback（如 gRPC 路由的 UNIMPLEMENTED）
/// 合进来会接管应用全部未匹配的 HTTP 路径，或与应用自身的 fallback 冲突。
/// 应用的 fallback 用 `Router::fallback` 登记。
impl HttpMount for CoreRouter {
    fn mount(self, router: &mut Router) {
        router.merge_http(self.reset_fallback());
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

#[cfg(test)]
mod tests {
    use super::*;
    use kxed_core::http::{Body, Request, StatusCode, get, to_bytes};

    #[tokio::test]
    async fn http_mount_drops_subrouter_fallback_and_keeps_app_fallback() {
        let mut router = Router::new();
        router.fallback(|| async { (StatusCode::NOT_FOUND, "app-fallback") });

        let sub = CoreRouter::new()
            .route("/mounted", get(|| async { "mounted-ok" }))
            .fallback(|| async { (StatusCode::IM_A_TEAPOT, "sub-fallback") });

        HttpMount::mount(sub, &mut router);

        let service = router
            .into_http()
            .expect("mounting router with fallback must not conflict with app fallback");

        let hit = service
            .call_oneshot(Request::get("/mounted").body(Body::empty()).unwrap())
            .await;
        assert_eq!(hit.status(), StatusCode::OK);
        let hit_body = to_bytes(hit.into_body(), 1024).await.unwrap();
        assert_eq!(&hit_body[..], b"mounted-ok");

        let miss = service
            .call_oneshot(Request::get("/unknown").body(Body::empty()).unwrap())
            .await;
        assert_eq!(miss.status(), StatusCode::NOT_FOUND);
        let miss_body = to_bytes(miss.into_body(), 1024).await.unwrap();
        assert_eq!(&miss_body[..], b"app-fallback");
    }
}
