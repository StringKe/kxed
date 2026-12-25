//! tonic service 挂进应用路由表时带上 service 名，`./app routes` 才能逐个列出。

use kxed_core::http::{Body, Request, Response, Router, any};
use std::convert::Infallible;
use std::future::poll_fn;
use tonic::body::Body as TonicBody;
use tonic::server::NamedService;
use tower_service::Service;

/// 将 tonic 或原生 HTTP 响应转换为 `kxed_core::http::Response`。
pub trait IntoGrpcResponse: Send + 'static {
    fn into_grpc_response(self) -> Response<Body>;
}

impl IntoGrpcResponse for Response<Body> {
    fn into_grpc_response(self) -> Response<Body> {
        self
    }
}

impl IntoGrpcResponse for Response<TonicBody> {
    fn into_grpc_response(self) -> Response<Body> {
        self.map(Body::new)
    }
}

/// tonic 生成的 server，按 `NamedService::NAME` 直接挂进原生 [`Router`]。
/// 另记下每个 service 的 `NamedService::NAME`，`./app routes` 为每个 service 列出一行 `/<package.Service>/*`，kind 为 `grpc`；
/// 没有登记的 service 回 HTTP 404，tonic 客户端收到 `UNIMPLEMENTED`；同一个 service 加入两次是启动错误，`config check` 同样列出。
pub struct GrpcRoutes {
    router: Router,
    services: Vec<&'static str>,
    duplicates: Vec<&'static str>,
}

impl GrpcRoutes {
    pub fn new<S>(service: S) -> Self
    where
        S: Service<Request<TonicBody>, Error = Infallible>
            + NamedService
            + Clone
            + Send
            + Sync
            + 'static,
        S::Response: IntoGrpcResponse,
        S::Future: Send + 'static,
    {
        let empty = Self {
            router: Router::new(),
            services: Vec::new(),
            duplicates: Vec::new(),
        };
        empty.add_service(service)
    }

    #[must_use]
    pub fn add_service<S>(mut self, service: S) -> Self
    where
        S: Service<Request<TonicBody>, Error = Infallible>
            + NamedService
            + Clone
            + Send
            + Sync
            + 'static,
        S::Response: IntoGrpcResponse,
        S::Future: Send + 'static,
    {
        if self.services.contains(&S::NAME) {
            self.duplicates.push(S::NAME);
            return self;
        }
        let path = format!("/{}/{{*rest}}", S::NAME);
        self.router = self.router.route(
            &path,
            any(move |req: Request<Body>| {
                let mut svc = service.clone();
                async move {
                    let req = req.map(TonicBody::new);
                    let _ = poll_fn(|cx| svc.poll_ready(cx)).await;
                    match svc.call(req).await {
                        Ok(res) => res.into_grpc_response(),
                        Err(infallible) => match infallible {},
                    }
                }
            }),
        );
        self.services.push(S::NAME);
        self
    }

    /// （合入的原生 Router, 已登记的 service 名, 重复加入的 service 名），供宿主路由挂载使用。
    #[doc(hidden)]
    pub fn into_parts(self) -> (Router, Vec<&'static str>, Vec<&'static str>) {
        (self.router, self.services, self.duplicates)
    }
}
