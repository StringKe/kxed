use crate::plugin::{PluginError, PluginResult};
use crate::{AppErr, AxumRouter, ConnCtx, RequestContext, Ws, WsGetFn, WsRoute};
use axum::handler::Handler;
use axum::response::Response;
use axum::routing::MethodRouter;
use parking_lot::Mutex;
use std::future::Future;
use std::sync::Arc;

pub struct Router {
    pub(crate) inner: AxumRouter,
    pub(crate) ws: Vec<WsRoute>,
    pub(crate) startup_errors: Vec<String>,
}

#[derive(Clone, Default)]
pub struct PluginRoutes {
    inner: Arc<Mutex<PluginRouteState>>,
}

#[derive(Default)]
struct PluginRouteState {
    sealed: bool,
    websocket: Vec<WsRoute>,
}

impl PluginRoutes {
    pub fn ws<H, Fut>(&self, path: &str, handler: H) -> PluginResult
    where
        H: Fn(Ws, ConnCtx) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = std::result::Result<(), AppErr>> + Send + 'static,
    {
        self.register_ws(path, handler, None)
    }

    pub fn ws_with_get<H, Fut, G, GetFut>(&self, path: &str, handler: H, get: G) -> PluginResult
    where
        H: Fn(Ws, ConnCtx) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = std::result::Result<(), AppErr>> + Send + 'static,
        G: Fn(RequestContext) -> GetFut + Send + Sync + 'static,
        GetFut: Future<Output = Response> + Send + 'static,
    {
        let get = Arc::new(get);
        self.register_ws(
            path,
            handler,
            Some(Arc::new(move |request| Box::pin(get(request)))),
        )
    }

    fn register_ws<H, Fut>(&self, path: &str, handler: H, get: Option<WsGetFn>) -> PluginResult
    where
        H: Fn(Ws, ConnCtx) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = std::result::Result<(), AppErr>> + Send + 'static,
    {
        if is_reserved_http_path(path) {
            return Err(PluginError::message(format!("{path} is reserved by kxed")));
        }
        let mut state = self.inner.lock();
        if state.sealed {
            return Err(PluginError::message(
                "kxed plugin protocol routes are already sealed",
            ));
        }
        if state
            .websocket
            .iter()
            .any(|registered| registered.path == path)
        {
            return Err(PluginError::message(format!(
                "duplicate plugin WebSocket route {path}"
            )));
        }
        let handler = Arc::new(handler);
        state.websocket.push(WsRoute {
            path: path.to_string(),
            handler: Arc::new(move |socket, ctx| Box::pin(handler(socket, ctx))),
            get,
        });
        Ok(())
    }

    pub(crate) fn seal(&self) -> PluginResult<Vec<WsRoute>> {
        let mut state = self.inner.lock();
        if state.sealed {
            return Err(PluginError::message(
                "kxed plugin protocol routes were already sealed",
            ));
        }
        state.sealed = true;
        Ok(std::mem::take(&mut state.websocket))
    }
}

const RESERVED_HTTP_PATHS: [&str; 3] = ["/healthz", "/readyz", "/metrics"];

fn is_reserved_http_path(path: &str) -> bool {
    RESERVED_HTTP_PATHS.contains(&path)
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
        let handler = Arc::new(handler);
        self.ws.push(WsRoute {
            path: path.to_string(),
            handler: Arc::new(move |socket, ctx| Box::pin(handler(socket, ctx))),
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

#[cfg(test)]
mod plugin_route_tests {
    use super::*;

    #[test]
    fn plugin_websocket_routes_are_unique_and_sealed_once() {
        let routes = PluginRoutes::default();
        routes
            .ws("/_plugin", |_socket, _ctx| async { Ok(()) })
            .expect("register plugin route");
        assert!(routes
            .ws("/_plugin", |_socket, _ctx| async { Ok(()) })
            .is_err());

        let registered = routes.seal().expect("seal plugin routes");
        assert_eq!(registered.len(), 1);
        assert_eq!(registered[0].path, "/_plugin");
        assert!(routes
            .ws("/_late", |_socket, _ctx| async { Ok(()) })
            .is_err());
        assert!(routes.seal().is_err());
    }

    #[test]
    fn plugin_websocket_routes_reject_operations_paths() {
        let routes = PluginRoutes::default();
        assert!(routes
            .ws("/healthz", |_socket, _ctx| async { Ok(()) })
            .is_err());
    }
}
