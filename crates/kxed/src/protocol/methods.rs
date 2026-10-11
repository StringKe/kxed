use axum::extract::Request;
use axum::handler::Handler;
use axum::http::Method;
use axum::response::IntoResponse;
use axum::routing::{MethodRouter, Route};
use std::convert::Infallible;
use tower_layer::Layer;
use tower_service::Service;

/// 一条路径上按方法分派的 handler：`get(list).post(create)`，交给 [`Router::route`](crate::http::Router::route)。
/// 与 axum 的 `MethodRouter` 相比多记下注册了哪些方法，`routes` 命令据此列出 METHOD。
pub struct MethodRoute {
    inner: MethodRouter,
    methods: Vec<Method>,
}

macro_rules! method_routes {
    ($($name:ident => $method:ident),* $(,)?) => {
        $(
            pub fn $name<H, T>(handler: H) -> MethodRoute
            where
                H: Handler<T, ()>,
                T: 'static,
            {
                MethodRoute {
                    inner: axum::routing::$name(handler),
                    methods: vec![Method::$method],
                }
            }
        )*

        impl MethodRoute {
            $(
                #[must_use]
                pub fn $name<H, T>(mut self, handler: H) -> Self
                where
                    H: Handler<T, ()>,
                    T: 'static,
                {
                    self.inner = self.inner.$name(handler);
                    self.methods.push(Method::$method);
                    self
                }
            )*
        }
    };
}

method_routes!(
    get => GET,
    post => POST,
    put => PUT,
    patch => PATCH,
    delete => DELETE,
    head => HEAD,
    options => OPTIONS,
);

impl MethodRoute {
    /// 只作用于这条路由的中间件，例如 `get(export).layer(from_fn(no_store))`。
    #[must_use]
    pub fn layer<L>(mut self, layer: L) -> Self
    where
        L: Layer<Route> + Clone + Send + Sync + 'static,
        L::Service: Service<Request> + Clone + Send + Sync + 'static,
        <L::Service as Service<Request>>::Response: IntoResponse + 'static,
        <L::Service as Service<Request>>::Error: Into<Infallible> + 'static,
        <L::Service as Service<Request>>::Future: Send + 'static,
    {
        self.inner = self.inner.layer(layer);
        self
    }

    /// 其余 axum `MethodRouter` 组合（`route_layer`、`fallback` 等）；方法列表按已注册的保持不变。
    #[must_use]
    pub fn map_axum(mut self, configure: impl FnOnce(MethodRouter) -> MethodRouter) -> Self {
        self.inner = configure(self.inner);
        self
    }

    /// 交给原生 `kxed::axum::Router::route` 时用。
    pub fn into_axum(self) -> MethodRouter {
        self.inner
    }

    pub fn methods(&self) -> &[Method] {
        &self.methods
    }
}
