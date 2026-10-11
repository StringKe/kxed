use axum::extract::Request;
use axum::handler::Handler;
use axum::http::Method;
use axum::response::IntoResponse;
use axum::routing::{MethodFilter, MethodRouter, Route};
use std::convert::Infallible;
use tower_layer::Layer;
use tower_service::Service;

/// 一条路径上按方法分派的 handler：`get(list).post(create)`，交给 [`Router::route`](crate::http::Router::route)。
/// 与 axum 的 `MethodRouter` 相比多记下注册了哪些方法，`routes` 命令据此列出 METHOD。
pub struct MethodRoute {
    inner: MethodRouter,
    methods: Vec<Method>,
    /// 不限方法，或方法表无从得知（[`MethodRoute::from_axum`]）：METHOD 列成 `*`。
    any: bool,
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
                    any: false,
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

/// 任何方法都交给同一个 handler，例如第三方回调 `route("/hook", any(hook))`。
/// 它也接收 GET，而 CSRF 不检查 GET 等安全方法：读 cookie 且有副作用的 handler 用 `post` 或 [`on`] 限定方法。
pub fn any<H, T>(handler: H) -> MethodRoute
where
    H: Handler<T, ()>,
    T: 'static,
{
    MethodRoute {
        inner: axum::routing::any(handler),
        methods: Vec::new(),
        any: true,
    }
}

/// 几种方法共用一个 handler：`on(MethodFilter::GET.or(MethodFilter::POST), search)`。
pub fn on<H, T>(filter: MethodFilter, handler: H) -> MethodRoute
where
    H: Handler<T, ()>,
    T: 'static,
{
    MethodRoute {
        inner: axum::routing::on(filter, handler),
        methods: methods_of(filter),
        any: false,
    }
}

/// `MethodFilter` 不公开它含哪些方法；并上某个方法后不变，说明已经含它。
fn methods_of(filter: MethodFilter) -> Vec<Method> {
    [
        (MethodFilter::GET, Method::GET),
        (MethodFilter::POST, Method::POST),
        (MethodFilter::PUT, Method::PUT),
        (MethodFilter::PATCH, Method::PATCH),
        (MethodFilter::DELETE, Method::DELETE),
        (MethodFilter::HEAD, Method::HEAD),
        (MethodFilter::OPTIONS, Method::OPTIONS),
        (MethodFilter::TRACE, Method::TRACE),
        (MethodFilter::CONNECT, Method::CONNECT),
    ]
    .into_iter()
    .filter(|(single, _)| filter.or(*single) == filter)
    .map(|(_, method)| method)
    .collect()
}

impl MethodRoute {
    /// 已有的 axum `MethodRouter`，例如 `get_service(ServeFile::new(..))` 这类 service 路由。
    /// 它注册了哪些方法从外面看不到，`routes` 命令把 METHOD 列成 `*`，路径照常列出。
    pub fn from_axum(route: MethodRouter) -> Self {
        Self {
            inner: route,
            methods: Vec::new(),
            any: true,
        }
    }

    /// 链式追加几种方法共用的 handler，见 [`on`]。
    #[must_use]
    pub fn on<H, T>(mut self, filter: MethodFilter, handler: H) -> Self
    where
        H: Handler<T, ()>,
        T: 'static,
    {
        self.inner = self.inner.on(filter, handler);
        self.methods.extend(methods_of(filter));
        self
    }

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

    /// 按注册顺序的方法表；不限方法（[`any`]、[`MethodRoute::from_axum`]）时为空，`routes` 命令显示为 `*`。
    pub fn methods(&self) -> &[Method] {
        if self.any {
            &[]
        } else {
            &self.methods
        }
    }
}
