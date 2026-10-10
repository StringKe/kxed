use crate::protocol::Ws;
use crate::runtime::WsRoute;
use crate::AppErr;
use axum::handler::Handler;
use axum::routing::MethodRouter;
use axum::Router as AxumRouter;
use kxed_core::{catch_route_conflict, is_reserved_http_path};
use std::future::Future;
use std::sync::Arc;

/// 应用自己的路由表，交给 `App::routes`；与 [`kxed::axum::Router`](axum::Router) 不是同一个类型。
/// plugin 侧注册 WebSocket 用 kxed-core 的 [`kxed_core::WsRoutes`]。
pub struct Router {
    pub(crate) inner: AxumRouter,
    pub(crate) ws: Vec<WsRoute>,
    pub(crate) startup_errors: Vec<String>,
}

impl Router {
    pub fn new() -> Self {
        Self::from_axum(AxumRouter::new())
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

    pub fn put<H, T>(&mut self, path: &str, handler: H) -> &mut Self
    where
        H: Handler<T, ()>,
        T: 'static,
    {
        self.route(path, axum::routing::put(handler))
    }

    pub fn patch<H, T>(&mut self, path: &str, handler: H) -> &mut Self
    where
        H: Handler<T, ()>,
        T: 'static,
    {
        self.route(path, axum::routing::patch(handler))
    }

    pub fn delete<H, T>(&mut self, path: &str, handler: H) -> &mut Self
    where
        H: Handler<T, ()>,
        T: 'static,
    {
        self.route(path, axum::routing::delete(handler))
    }

    pub fn route(&mut self, path: &str, route: MethodRouter) -> &mut Self {
        if is_reserved_http_path(path) {
            self.startup_errors
                .push(format!("{path} is reserved by kxed"));
            return self;
        }
        let current = self.inner.clone();
        self.graft(&format!("HTTP route {path}"), move || {
            current.route(path, route)
        })
    }

    /// axum 以 panic 报告重复方法、同形路径的参数名冲突与 merge 冲突，预检因此打不出报告；
    /// 在登记处收成启动错误，冲突的那次登记不生效，其余登记照常。
    fn graft(&mut self, entry: &str, build: impl FnOnce() -> AxumRouter) -> &mut Self {
        match catch_route_conflict(build) {
            Ok(router) => self.inner = router,
            Err(reason) => self
                .startup_errors
                .push(format!("conflicting {entry}: {reason}")),
        }
        self
    }

    pub fn from_axum(router: AxumRouter) -> Self {
        Self {
            inner: router,
            ws: Vec::new(),
            startup_errors: Vec::new(),
        }
    }

    pub fn into_axum(self) -> std::result::Result<AxumRouter, String> {
        if let Some(error) = self.startup_errors.into_iter().next() {
            Err(error)
        } else if !self.ws.is_empty() {
            Err("Router::into_axum cannot discard registered WebSocket routes".to_owned())
        } else {
            Ok(self.inner)
        }
    }

    /// 应用任意常规 axum `Router<()> -> Router<()>` 组合，包括 `layer`、
    /// `nest`、`merge`、`fallback` 以及最终完成 `with_state` 的 graph。
    pub fn map_axum(&mut self, configure: impl FnOnce(AxumRouter) -> AxumRouter) -> &mut Self {
        let current = self.inner.clone();
        self.graft("axum router", move || configure(current))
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

    /// handler 拿到的 `Ws` 同时是应用上下文：`push`、`emit`、`submit` 等直接在它上面调用。
    pub fn ws<H, Fut>(&mut self, path: &str, handler: H) -> &mut Self
    where
        H: Fn(Ws) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = std::result::Result<(), AppErr>> + Send + 'static,
    {
        self.ws_with_protocols(path, &[], handler)
    }

    /// 与 `ws` 相同，并在握手时回显客户端请求的、出现在 `protocols` 里的第一个子协议，
    /// handler 经 `Ws::protocol` 读到它；graphql-ws 等要求回显子协议的客户端用这个入口。
    pub fn ws_with_protocols<H, Fut>(
        &mut self,
        path: &str,
        protocols: &[&'static str],
        handler: H,
    ) -> &mut Self
    where
        H: Fn(Ws) -> Fut + Send + Sync + 'static,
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
            handler: Arc::new(move |socket| Box::pin(handler(socket))),
            get: None,
            protocols: protocols.to_vec(),
        });
        self
    }
}

impl Default for Router {
    fn default() -> Self {
        Self::new()
    }
}
