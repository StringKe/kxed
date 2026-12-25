#[cfg(feature = "openapi")]
mod api;
mod auth_decl;
mod deprecation;
mod embedded;
mod group;
mod host;
mod host_config;
mod host_dispatch;
mod host_pattern;
mod host_resolve;
mod localized;
mod mount;
mod resource;
mod site_layer;
mod site_policy;
#[cfg(test)]
mod tests;
mod top_level;

use super::methods::{self, IntoMethodRoute};
use crate::AppErr;
use crate::protocol::{Socket, Ws};
use crate::server::WsRoute;
use deprecation::Deprecation;
use group::GroupLayer;
pub use group::{Grouped, RouteGroup, TopLevel};
#[cfg(any(feature = "static-files", feature = "fuzz"))]
pub(crate) use host_dispatch::extract_request_host;
pub(crate) use host_dispatch::{HostDispatch, HostDispatchSlot, normalize_host_binding};
use kxed_core::auth::RouteAuthDecl;
use kxed_core::command::RouteInfo;
use kxed_core::http::Router as CoreRouter;
use kxed_core::http::handler::Handler;
use kxed_core::{catch_route_conflict, is_reserved_http_path};
use kxed_web_site::SitePolicy;
pub(crate) use mount::HttpMount;
pub use resource::ResourceRoutes;
use site_policy::{HostRedirectRule, SitePolicyScope};
use std::future::Future;
use std::marker::PhantomData;
use std::sync::Arc;

/// 应用自己的路由表，交给 `App::routes`。
/// plugin 侧注册 WebSocket 用 kxed-core 的 [`kxed_core::WsRoutes`]。`Scope` 区分顶层与 [`Router::group`] 的闭包（[`RouteGroup`]）：
/// 只对其中一处有意义的方法只在那一处存在，写错位置是编译错误。
pub struct Router<Scope = TopLevel> {
    pub(crate) inner: CoreRouter,
    pub(crate) ws: Vec<WsRoute>,
    pub(crate) startup_errors: Vec<String>,
    table: Vec<RouteInfo>,
    pub(super) auth_decls: Vec<(String, Vec<String>, Option<RouteAuthDecl>)>,
    pub(super) last_auth_decl_count: usize,
    strict_auth_decls: bool,
    host_entries: Vec<host::HostEntry>,
    host_patterns: Vec<host::PatternHostEntry>,
    host_redirects: Vec<HostRedirectRule>,
    host_site_policies: Vec<(String, SitePolicy)>,
    /// 外层各组前缀的拼接，顶层为空。
    prefix: String,
    /// 组的在组的闭包返回后套上，顶层的在 [`Router::finish`] 套上，所以与书写位置无关。
    layers: Vec<GroupLayer>,
    /// 作用域级 HTTP 错误信封格式化器（前缀为空表示整张路由表），在传输最外层套上以覆盖 404/405、认证 401/403 与限流 429。
    pub(crate) error_formatters: Vec<(Option<String>, kxed_core::SharedErrorFormatter)>,
    /// 只有组能设，见 `RouteGroup::deprecated`。
    deprecation: Deprecation,
    site_policies: SitePolicyScope,
    trailing_slash: crate::protocol::http::TrailingSlashPolicy,
    #[cfg(feature = "openapi")]
    pub(crate) api_docs: kxed_plugins::openapi::RouteDocs,
    scope: PhantomData<fn() -> Scope>,
}

macro_rules! method_shortcuts {
    ($($method:ident),+ $(,)?) => {
        $(
            pub fn $method<H, T>(&mut self, path: &str, handler: H) -> &mut Self
            where
                H: Handler<T, ()>,
                T: 'static,
            {
                self.route(path, methods::$method(handler))
            }
        )+
    };
}

impl<Scope> Router<Scope> {
    fn scoped(prefix: String) -> Self {
        Self {
            inner: CoreRouter::new(),
            ws: Vec::new(),
            startup_errors: Vec::new(),
            table: Vec::new(),
            auth_decls: Vec::new(),
            last_auth_decl_count: 0,
            strict_auth_decls: false,
            host_entries: Vec::new(),
            host_patterns: Vec::new(),
            host_redirects: Vec::new(),
            host_site_policies: Vec::new(),
            prefix,
            layers: Vec::new(),
            error_formatters: Vec::new(),
            deprecation: Deprecation::default(),
            site_policies: SitePolicyScope::default(),
            trailing_slash: crate::protocol::http::TrailingSlashPolicy::Strict,
            #[cfg(feature = "openapi")]
            api_docs: Default::default(),
            scope: PhantomData,
        }
    }

    method_shortcuts!(get, post, put, patch, delete);

    /// 为当前路由表或 `group("/api", ..)` 作用域注册统一 HTTP 错误信封格式化器，
    /// 覆盖该前缀下的 `AppErr`、extractor 400/422、认证 401/403、限流 429 与 404/405，跳过 HTML 响应。
    pub fn error_formatter(&mut self, formatter: impl kxed_core::ErrorFormatter) -> &mut Self {
        let prefix = (!self.prefix.is_empty()).then(|| self.prefix.clone());
        self.error_formatters
            .push((prefix, kxed_core::SharedErrorFormatter::new(formatter)));
        self
    }

    /// 任何方法都交给同一个 handler，例如第三方回调；`routes` 命令把 METHOD 列成 `*`。
    /// 它也接收 GET，而 CSRF 不检查 GET 等安全方法：读 cookie 且有副作用的 handler 用 `post` 或 `on` 限定方法。
    pub fn any<H, T>(&mut self, path: &str, handler: H) -> &mut Self
    where
        H: Handler<T, ()>,
        T: 'static,
    {
        self.route(path, methods::any(handler))
    }

    /// 同一路径可分多次登记不同方法：`route("/notes", get(list).post(create))`。
    /// 已有的底层 `kxed_core::http::MethodRoute` 用 [`MethodRoute::from_core`](crate::http::MethodRoute::from_core) 包一层再传进来。
    pub fn route(&mut self, path: &str, route: impl IntoMethodRoute) -> &mut Self {
        let route = route.into_method_route();
        let Some(path) = self.full_path(path) else {
            return self;
        };
        if is_reserved_http_path(&path) {
            self.startup_errors
                .push(format!("{path} is reserved by kxed"));
            return self;
        }
        let mut info = RouteInfo::http(route.methods().iter().cloned(), path.as_str());
        if let Some(name) = route.route_name() {
            if let Some(error) = self.name_error(name, &path) {
                self.startup_errors.push(error);
                return self;
            }
            info.name = Some(name.to_owned());
        }
        let auth_decl = route.auth_decl().cloned();
        let method_names: Vec<String> = if route.methods().is_empty() {
            vec!["*".to_owned()]
        } else {
            route
                .methods()
                .iter()
                .map(|m| m.as_str().to_owned())
                .collect()
        };
        let current = self.inner.clone();
        let path_for_decl = path.clone();
        let before_len = self.table.len();
        self.graft(&format!("HTTP route {path}"), [info], || {
            current.route(&path, route.into_core())
        });
        if self.table.len() > before_len {
            self.auth_decls
                .push((path_for_decl, method_names, auth_decl));
            self.last_auth_decl_count = 1;
        } else {
            self.last_auth_decl_count = 0;
        }
        self
    }

    /// 底层路由器以 panic 报告重复方法、同形路径的参数名冲突与 merge 冲突，预检因此打不出报告；
    /// 在登记处收成启动错误，冲突的那次登记不生效，其余登记照常。
    fn graft(
        &mut self,
        entry: &str,
        rows: impl IntoIterator<Item = RouteInfo>,
        build: impl FnOnce() -> CoreRouter,
    ) -> &mut Self {
        match catch_route_conflict(build) {
            Ok(router) => {
                self.inner = router;
                self.table.extend(rows);
            }
            Err(reason) => self
                .startup_errors
                .push(format!("conflicting {entry}: {reason}")),
        }
        self
    }

    /// 现成的底层 `CoreRouter` 挂到 `path` 下，`routes` 命令只显示一行挂载；在 [`Router::group`] 里 `path` 接在组前缀之后。
    pub fn nest_http(&mut self, path: &str, router: CoreRouter) -> &mut Self {
        let Some(path) = self.full_path(path) else {
            return self;
        };
        let prefix = path.trim_end_matches('/').to_owned();
        let nested_svc = router.into_service();
        let dispatch = move |mut req: kxed_core::http::Request| {
            let svc = nested_svc.clone();
            let prefix = prefix.clone();
            async move {
                let raw = req.uri().path();
                let rest = if prefix.is_empty() {
                    raw
                } else {
                    raw.strip_prefix(&prefix).unwrap_or(raw)
                };
                let new_path = if rest.is_empty() { "/" } else { rest };
                let pq = match req.uri().query() {
                    Some(q) => format!("{new_path}?{q}"),
                    None => new_path.to_owned(),
                };
                if let Ok(parsed) = pq.parse() {
                    let mut parts = req.uri().clone().into_parts();
                    parts.path_and_query = Some(parsed);
                    if let Ok(uri) = kxed_core::http::Uri::from_parts(parts) {
                        *req.uri_mut() = uri;
                    }
                }
                svc.call(req).await
            }
        };
        let exact = path.clone();
        let wild = format!("{}/{{*rest}}", path.trim_end_matches('/'));
        let dispatch_wild = dispatch.clone();
        let current = self.inner.clone();
        self.graft(
            "http router",
            [RouteInfo::mount(path.as_str())],
            move || {
                current
                    .route(&exact, kxed_core::http::any(dispatch))
                    .route(&wild, kxed_core::http::any(dispatch_wild))
            },
        )
    }

    /// handler 拿到的 `Ws` 同时是应用上下文：`push`、`emit`、`submit` 等直接在它上面调用。
    pub fn ws<H, Fut>(&mut self, path: &str, handler: H) -> &mut Self
    where
        H: Fn(Ws) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = std::result::Result<(), AppErr>> + Send + 'static,
    {
        self.ws_with_protocols(path, &[], handler)
    }

    /// 事件式 WebSocket：连接准入、配额与排空沿用 `ws` 的路径，事件与订阅由 [`Socket`] 分发。
    pub fn socket(&mut self, path: &str, socket: Socket) -> &mut Self {
        self.ws(path, socket.into_handler())
    }

    /// 与 `ws` 相同，并在握手时回显客户端请求的、出现在 `protocols` 里的第一个子协议，handler 经 `Ws::protocol` 读到它；graphql-ws 等要求回显子协议的客户端用这个入口。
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
        let Some(path) = self.full_path(path) else {
            return self;
        };
        if is_reserved_http_path(&path) {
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
        self.table.push(RouteInfo::ws(path.as_str()));
        self.ws.push(WsRoute {
            path,
            handler: Arc::new(move |socket| Box::pin(handler(socket))),
            get: None,
            protocols: protocols.to_vec(),
        });
        self
    }

    /// 登记成功的应用路由，按登记顺序；`routes` 命令离线列出它们。
    pub(crate) fn route_table(&self) -> &[RouteInfo] {
        &self.table
    }

    /// `ctx.route_url` 按名字反查完整路径；组装时由 `App::route_names` 合并 REST 投影后放进 `AppState`。
    #[cfg(test)]
    pub(crate) fn route_names(&self) -> kxed_core::command::RouteNames {
        kxed_core::command::RouteNames::new(self.table.iter().chain(self.all_host_route_infos()))
    }

    fn all_host_route_infos(&self) -> impl Iterator<Item = &RouteInfo> {
        self.host_entries
            .iter()
            .flat_map(|entry| entry.table.iter())
            .chain(
                self.host_patterns
                    .iter()
                    .flat_map(|entry| entry.table.iter()),
            )
    }

    /// 名字为空或已被本表另一条路由占用时给出启动错误；组内的名字在并入外层时再与外层核对。
    fn name_error(&self, name: &str, path: &str) -> Option<String> {
        if name.is_empty() {
            return Some(format!("route {path} has an empty name"));
        }
        let taken = self
            .table
            .iter()
            .chain(self.all_host_route_infos())
            .find(|info| info.name.as_deref() == Some(name))?;
        Some(format!(
            "duplicate route name {name:?}: {path} and {} both use it, and ctx.route_url needs one path per name",
            taken.path
        ))
    }
}
