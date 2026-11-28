use crate::handler::AppErr;
use crate::plugin::{PluginError, PluginResult};
use crate::transport::Ws;
use crate::RequestContext;
use axum::response::Response;
use futures_util::future::BoxFuture;
use parking_lot::Mutex;
use std::future::Future;
use std::sync::Arc;

pub type WsHandlerFn =
    Arc<dyn Fn(Ws) -> BoxFuture<'static, std::result::Result<(), AppErr>> + Send + Sync>;
pub type WsGetFn = Arc<dyn Fn(RequestContext) -> BoxFuture<'static, Response> + Send + Sync>;

/// 一条已注册的 plugin WebSocket 路由。`get` 是同路径上的 HTTP GET 降级响应。
pub struct WsRoute {
    pub path: String,
    pub handler: WsHandlerFn,
    pub get: Option<WsGetFn>,
    /// 按服务端偏好排列的子协议；握手回显客户端请求中第一个出现在这里的项。
    pub protocols: Vec<&'static str>,
}

/// plugin 注册 WebSocket 路由的入口。以 framework state 提供，host 在全部 `start` 之后、第一个 `ready` 之前 seal 一次，之后再注册一律拒绝，避免路由表在运行期被改写；路由因此只能在 `build` 或 `start` 注册。
#[derive(Clone, Default)]
pub struct WsRoutes {
    inner: Arc<Mutex<WsRouteState>>,
}

#[derive(Default)]
struct WsRouteState {
    sealed: bool,
    websocket: Vec<WsRoute>,
}

impl WsRoutes {
    pub fn ws<H, Fut>(&self, path: &str, handler: H) -> PluginResult
    where
        H: Fn(Ws) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = std::result::Result<(), AppErr>> + Send + 'static,
    {
        self.register_ws(path, handler, None, Vec::new())
    }

    pub fn ws_with_get<H, Fut, G, GetFut>(&self, path: &str, handler: H, get: G) -> PluginResult
    where
        H: Fn(Ws) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = std::result::Result<(), AppErr>> + Send + 'static,
        G: Fn(RequestContext) -> GetFut + Send + Sync + 'static,
        GetFut: Future<Output = Response> + Send + 'static,
    {
        self.register_ws(
            path,
            handler,
            Some(Arc::new(move |request| Box::pin(get(request)))),
            Vec::new(),
        )
    }

    /// 与 `ws_with_get` 相同，并在握手时回显客户端请求的、出现在 `protocols` 里的第一个子协议。
    pub fn ws_with_protocols_and_get<H, Fut, G, GetFut>(
        &self,
        path: &str,
        protocols: &[&'static str],
        handler: H,
        get: G,
    ) -> PluginResult
    where
        H: Fn(Ws) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = std::result::Result<(), AppErr>> + Send + 'static,
        G: Fn(RequestContext) -> GetFut + Send + Sync + 'static,
        GetFut: Future<Output = Response> + Send + 'static,
    {
        self.register_ws(
            path,
            handler,
            Some(Arc::new(move |request| Box::pin(get(request)))),
            protocols.to_vec(),
        )
    }

    fn register_ws<H, Fut>(
        &self,
        path: &str,
        handler: H,
        get: Option<WsGetFn>,
        protocols: Vec<&'static str>,
    ) -> PluginResult
    where
        H: Fn(Ws) -> Fut + Send + Sync + 'static,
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
            handler: Arc::new(move |socket| Box::pin(handler(socket))),
            get,
            protocols,
        });
        Ok(())
    }

    /// host 在全部 `start` 之后、第一个 `ready` 之前调用一次，取走已注册的路由；再次调用返回错误。
    pub fn seal(&self) -> PluginResult<Vec<WsRoute>> {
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

pub const RESERVED_HTTP_PATHS: [&str; 3] = ["/healthz", "/readyz", "/metrics"];

pub fn is_reserved_http_path(path: &str) -> bool {
    RESERVED_HTTP_PATHS.contains(&path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plugin_websocket_routes_are_unique_and_sealed_once() {
        let routes = WsRoutes::default();
        routes
            .ws("/_plugin", |_socket| async { Ok(()) })
            .expect("register plugin route");
        assert!(routes.ws("/_plugin", |_socket| async { Ok(()) }).is_err());

        let registered = routes.seal().expect("seal plugin routes");
        assert_eq!(registered.len(), 1);
        assert_eq!(registered[0].path, "/_plugin");
        assert!(routes.ws("/_late", |_socket| async { Ok(()) }).is_err());
        assert!(routes.seal().is_err());
    }

    #[test]
    fn plugin_websocket_routes_reject_operations_paths() {
        let routes = WsRoutes::default();
        assert!(routes.ws("/healthz", |_socket| async { Ok(()) }).is_err());
    }
}
