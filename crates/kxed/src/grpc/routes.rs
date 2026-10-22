//! tonic service 挂进应用路由表时带上 service 名，`./app routes` 才能逐个列出。

use axum::response::IntoResponse;
use std::convert::Infallible;
use tonic::body::Body;
use tonic::server::NamedService;
use tonic::service::Routes;
use tower_service::Service;

/// tonic 生成的 server，交给 `App::axum_router`：`App::new().axum_router(GrpcRoutes::new(GreeterServer::new(service)))`。
/// 写法与 `tonic::service::Routes` 相同，另记下每个 service 的 `NamedService::NAME`，`./app routes` 为每个 service 列出一行
/// `/<package.Service>/*`，kind 为 `grpc`；没有登记的 service 回 HTTP 404，tonic 客户端收到 `UNIMPLEMENTED`。
pub struct GrpcRoutes {
    routes: Routes,
    services: Vec<&'static str>,
}

impl GrpcRoutes {
    pub fn new<S>(service: S) -> Self
    where
        S: Service<axum::http::Request<Body>, Error = Infallible>
            + NamedService
            + Clone
            + Send
            + Sync
            + 'static,
        S::Response: IntoResponse,
        S::Future: Send + 'static,
    {
        // `Routes::new` 自带回 UNIMPLEMENTED 的 fallback，合进应用后会接管全部未匹配的 HTTP 路径。
        let empty = Self {
            routes: Routes::from(axum::Router::new()),
            services: Vec::new(),
        };
        empty.add_service(service)
    }

    #[must_use]
    pub fn add_service<S>(mut self, service: S) -> Self
    where
        S: Service<axum::http::Request<Body>, Error = Infallible>
            + NamedService
            + Clone
            + Send
            + Sync
            + 'static,
        S::Response: IntoResponse,
        S::Future: Send + 'static,
    {
        self.routes = self.routes.add_service(service);
        self.services.push(S::NAME);
        self
    }

    pub(crate) fn into_parts(self) -> (axum::Router, Vec<&'static str>) {
        (self.routes.into_axum_router(), self.services)
    }
}
