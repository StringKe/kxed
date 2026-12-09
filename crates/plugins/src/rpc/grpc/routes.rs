//! tonic service 挂进应用路由表时带上 service 名，`./app routes` 才能逐个列出。

use axum::response::IntoResponse;
use std::convert::Infallible;
use tonic::body::Body;
use tonic::server::NamedService;
use tonic::service::Routes;
use tower_service::Service;

/// tonic 生成的 server，交给 `App::axum_router`：`App::new().axum_router(GrpcRoutes::new(GreeterServer::new(service)))`。
/// 写法与 `tonic::service::Routes` 相同，另记下每个 service 的 `NamedService::NAME`，`./app routes` 为每个 service 列出一行 `/<package.Service>/*`，kind 为 `grpc`；
/// 没有登记的 service 回 HTTP 404，tonic 客户端收到 `UNIMPLEMENTED`；同一个 service 加入两次是启动错误，`config check` 同样列出。
pub struct GrpcRoutes {
    routes: Routes,
    services: Vec<&'static str>,
    duplicates: Vec<&'static str>,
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
            duplicates: Vec::new(),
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
        // tonic 对同一路径登记两次会 panic，panic 发生在应用自己的代码里，拦不成启动错误，所以先在这里挡下。
        if self.services.contains(&S::NAME) {
            self.duplicates.push(S::NAME);
            return self;
        }
        self.routes = self.routes.add_service(service);
        self.services.push(S::NAME);
        self
    }

    /// （合入的 axum Router, 已登记的 service 名, 重复加入的 service 名），供宿主路由挂载使用。
    #[doc(hidden)]
    pub fn into_parts(self) -> (axum::Router, Vec<&'static str>, Vec<&'static str>) {
        (
            self.routes.into_axum_router(),
            self.services,
            self.duplicates,
        )
    }
}
