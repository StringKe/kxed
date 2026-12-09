use axum::extract::Request;
use axum::handler::Handler;
use axum::http::Method;
use axum::response::IntoResponse;
use axum::routing::{MethodFilter, MethodRouter, Route};
use kxed_core::auth::{ActionSet, RouteAuthDecl};
use std::convert::Infallible;
use tower_layer::Layer;
use tower_service::Service;

/// 第二个参数为 true 时包住整条路由，否则只包已登记的方法。
type RouteLayer = Box<dyn FnOnce(MethodRouter, bool) -> MethodRouter + Send + Sync>;

/// 一条路径上按方法分派的 handler：`get(list).post(create)`，交给 [`Router::route`](crate::http::Router::route)。
/// 与 axum 的 `MethodRouter` 相比多记下注册了哪些方法，`routes` 命令据此列出 METHOD。
pub struct MethodRoute {
    inner: MethodRouter,
    methods: Vec<Method>,
    /// 不限方法，或方法表无从得知（[`MethodRoute::from_axum`]）：METHOD 列成 `*`。
    any: bool,
    /// 交给路由表时才套上：写在 `layer` 之后的方法同样被包住。
    layers: Vec<RouteLayer>,
    name: Option<String>,
    auth_decl: Option<RouteAuthDecl>,
}

/// [`Router::route`](crate::http::Router::route) 的路由参数，只有 [`MethodRoute`] 实现它；把 axum 的 `MethodRouter` 传进来时，编译报错直接写出改法。
#[diagnostic::on_unimplemented(
    message = "`Router::route` takes a kxed `MethodRoute`, not `{Self}`",
    label = "build this route with `get` or `post` from `kxed::prelude`, or `kxed::http::any` or `kxed::http::on`",
    note = "`kxed::axum::routing::get` builds an axum `MethodRouter`; use `kxed::prelude::get` instead, or wrap an existing axum route as `kxed::http::MethodRoute::from_axum(route)`"
)]
pub trait IntoMethodRoute {
    fn into_method_route(self) -> MethodRoute;
}

impl IntoMethodRoute for MethodRoute {
    fn into_method_route(self) -> MethodRoute {
        self
    }
}

macro_rules! method_routes {
    ($($name:ident => $method:ident),* $(,)?) => {
        $(
            pub fn $name<H, T>(handler: H) -> MethodRoute
            where
                H: Handler<T, ()>,
                T: 'static,
            {
                MethodRoute::new(axum::routing::$name(handler), vec![Method::$method], false)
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
    MethodRoute::new(axum::routing::any(handler), Vec::new(), true)
}

/// 几种方法共用一个 handler：`on(MethodFilter::GET.or(MethodFilter::POST), search)`。
pub fn on<H, T>(filter: MethodFilter, handler: H) -> MethodRoute
where
    H: Handler<T, ()>,
    T: 'static,
{
    MethodRoute::new(
        axum::routing::on(filter, handler),
        methods_of(filter),
        false,
    )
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
    fn new(inner: MethodRouter, methods: Vec<Method>, any: bool) -> Self {
        Self {
            inner,
            methods,
            any,
            layers: Vec::new(),
            name: None,
            auth_decl: None,
        }
    }

    /// 已有的 axum `MethodRouter`，例如 `get_service(ServeFile::new(..))` 这类 service 路由。
    /// 它注册了哪些方法从外面看不到，`routes` 命令把 METHOD 列成 `*`，路径照常列出。
    pub fn from_axum(route: MethodRouter) -> Self {
        Self::new(route, Vec::new(), true)
    }

    /// 方法表来自路由自带的描述（OpenAPI 的 path item），不经 `MethodFilter` 推断。
    #[cfg(feature = "openapi")]
    pub(crate) fn documented(route: MethodRouter, methods: Vec<Method>) -> Self {
        Self::new(route, methods, false)
    }

    /// 给这条路由起名，handler 里用 `ctx.route_url(name, &[("id", "42")])?` 生成它的路径，`./app routes` 的 NAME 列显示它。
    /// 名字在整张应用路由表里唯一，重名在启动时失败；组的前缀不进名字。
    /// ```
    /// use kxed::http::get;
    ///
    /// let mut router = kxed::http::Router::new();
    /// router.route("/orders/{id}", get(|| async { "order" }).name("orders.show"));
    /// ```
    #[must_use]
    pub fn name(mut self, name: impl Into<String>) -> Self {
        self.name = Some(name.into());
        self
    }

    pub(crate) fn route_name(&self) -> Option<&str> {
        self.name.as_deref()
    }

    /// 绑定强类型动作枚举到该路由的 `RouteAuthDecl`。
    #[must_use]
    pub fn action<A: ActionSet>(mut self, action: A) -> Self {
        self.auth_decl = Some(RouteAuthDecl::action(action));
        self
    }

    /// 绑定动作 ID 到该路由的 `RouteAuthDecl`。
    #[must_use]
    pub fn action_id(mut self, action_id: impl Into<String>) -> Self {
        self.auth_decl = Some(RouteAuthDecl::Action(action_id.into()));
        self
    }

    /// 显式声明该路由为公开端点并给出代码评审可见的理由。
    #[must_use]
    pub fn public(mut self, reason: impl Into<String>) -> Self {
        self.auth_decl = Some(RouteAuthDecl::Public {
            reason: reason.into(),
        });
        self
    }

    /// 直接设置路由授权声明。
    #[must_use]
    pub fn with_auth_decl(mut self, decl: RouteAuthDecl) -> Self {
        self.auth_decl = Some(decl);
        self
    }

    pub fn auth_decl(&self) -> Option<&RouteAuthDecl> {
        self.auth_decl.as_ref()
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

    /// 这条路由全部方法共用的中间件，与组的 `layer` 同一语义：与写在链上的位置无关，`get(a).layer(x).post(b)` 的 GET 与 POST 都经过 `x`，多个 `layer` 按书写顺序执行。
    /// 它不在未登记的方法上运行，鉴权类中间件不会把 405 改成 401；[`any`] 与 [`MethodRoute::from_axum`] 的路由没有方法表，中间件包住整条路由。
    /// ```
    /// use kxed::axum::{extract::Request, middleware::{from_fn, Next}, response::Response};
    /// use kxed::http::get;
    ///
    /// async fn no_store(request: Request, next: Next) -> Response {
    ///     next.run(request).await
    /// }
    ///
    /// let mut router = kxed::http::Router::new();
    /// router.route(
    ///     "/notes",
    ///     get(|| async { "list" }).layer(from_fn(no_store)).post(|| async { "create" }),
    /// );
    /// ```
    #[must_use]
    pub fn layer<L>(mut self, layer: L) -> Self
    where
        L: Layer<Route> + Clone + Send + Sync + 'static,
        L::Service: Service<Request, Error = Infallible> + Clone + Send + Sync + 'static,
        <L::Service as Service<Request>>::Response: IntoResponse + 'static,
        <L::Service as Service<Request>>::Future: Send + 'static,
    {
        self.layers
            .push(Box::new(move |route: MethodRouter, whole: bool| {
                if whole {
                    route.layer(layer)
                } else {
                    route.route_layer(layer)
                }
            }));
        self
    }

    /// 其余 axum `MethodRouter` 组合（`fallback` 等）；方法列表按已注册的保持不变，[`MethodRoute::layer`] 的中间件在它之后套上。
    #[must_use]
    pub fn map_axum(mut self, configure: impl FnOnce(MethodRouter) -> MethodRouter) -> Self {
        self.inner = configure(self.inner);
        self
    }

    /// 交给原生 `kxed::axum::Router::route` 时用。
    pub fn into_axum(self) -> MethodRouter {
        let whole = self.any;
        // 后套的 layer 在外层先执行，逆序套上之后先写的先执行。
        self.layers
            .into_iter()
            .rev()
            .fold(self.inner, |route, layer| layer(route, whole))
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
