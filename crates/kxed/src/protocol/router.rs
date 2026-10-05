use crate::{AppErr, AxumRouter, ConnCtx, Ws, WsHandler, WsRoute};
use axum::handler::Handler;
use axum::routing::MethodRouter;
use kxed_core::is_reserved_http_path;
use std::future::Future;
use std::sync::Arc;

/// 应用自己的路由表，交给 `App::routes`；与 `axum::Router`（facade 再导出为 [`AxumRouter`]）不是同一个类型。
/// plugin 侧注册 WebSocket 用 kxed-core 的 [`kxed_core::WsRoutes`]。
pub struct Router {
    pub(crate) inner: AxumRouter,
    pub(crate) ws: Vec<WsRoute>,
    pub(crate) startup_errors: Vec<String>,
}

impl Router {
    pub fn new() -> Self {
        Self {
            inner: AxumRouter::new(),
            ws: Vec::new(),
            startup_errors: Vec::new(),
        }
    }

    pub fn get<H, T>(&mut self, path: &str, handler: H) -> &mut Self
    where
        H: Handler<T, ()>,
        T: 'static,
    {
        self.route(path, axum::routing::get(handler))
    }

    pub fn post<H, T>(&mut self, path: &str, handler: H) -> &mut Self
    where
        H: Handler<T, ()>,
        T: 'static,
    {
        self.route(path, axum::routing::post(handler))
    }

    pub fn route(&mut self, path: &str, route: MethodRouter) -> &mut Self {
        if is_reserved_http_path(path) {
            self.startup_errors
                .push(format!("{path} is reserved by kxed"));
            return self;
        }
        self.inner = std::mem::take(&mut self.inner).route(path, route);
        self
    }

    pub fn from_axum(router: AxumRouter) -> Self {
        Self {
            inner: router,
            ws: Vec::new(),
            startup_errors: Vec::new(),
        }
    }

    pub fn into_axum(self) -> std::result::Result<AxumRouter, AppErr> {
        if let Some(error) = self.startup_errors.first() {
            Err(AppErr::message(error.clone()))
        } else if !self.ws.is_empty() {
            Err(AppErr::message(
                "Router::into_axum cannot discard registered WebSocket routes",
            ))
        } else {
            Ok(self.inner)
        }
    }

    /// 应用任意常规 axum `Router<()> -> Router<()>` 组合，包括 `layer`、
    /// `nest`、`merge`、`fallback` 以及最终完成 `with_state` 的 graph。
    pub fn map_axum(&mut self, configure: impl FnOnce(AxumRouter) -> AxumRouter) -> &mut Self {
        self.inner = configure(std::mem::take(&mut self.inner));
        self
    }

    pub fn merge_axum(&mut self, router: AxumRouter) -> &mut Self {
        self.map_axum(|current| current.merge(router))
    }

    pub fn nest_axum(&mut self, path: &str, router: AxumRouter) -> &mut Self {
        self.map_axum(|current| current.nest(path, router))
    }

    pub fn fallback<H, T>(&mut self, handler: H) -> &mut Self
    where
        H: Handler<T, ()>,
        T: 'static,
    {
        self.map_axum(|router| router.fallback(handler))
    }

    pub fn ws<H, Fut>(&mut self, path: &str, handler: H) -> &mut Self
    where
        H: Fn(Ws, ConnCtx) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = std::result::Result<(), AppErr>> + Send + 'static,
    {
        if is_reserved_http_path(path) {
            self.startup_errors
                .push(format!("{path} is reserved by kxed"));
            return self;
        }
        if self.ws.iter().any(|route| route.path == path) {
            self.startup_errors
                .push(format!("duplicate WebSocket route {path}"));
            return self;
        }
        let handler = Arc::new(handler);
        self.ws.push(WsRoute {
            path: path.to_string(),
            handler: WsHandler::App(Arc::new(move |socket, ctx| Box::pin(handler(socket, ctx)))),
            get: None,
        });
        self
    }
}

impl Default for Router {
    fn default() -> Self {
        Self::new()
    }
}
