#[cfg(feature = "openapi")]
mod api;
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

use super::methods::{self, IntoMethodRoute};
use crate::protocol::{Socket, Ws};
use crate::server::WsRoute;
use crate::AppErr;
use axum::handler::Handler;
use axum::Router as AxumRouter;
use deprecation::Deprecation;
use group::GroupLayer;
pub use group::{Grouped, RouteGroup, TopLevel};
#[cfg(feature = "static-files")]
pub(crate) use host_dispatch::extract_request_host;
pub(crate) use host_dispatch::{normalize_host_binding, HostDispatch, HostDispatchSlot};
use kxed_core::auth::{ActionSet, RouteAuthDecl};
use kxed_core::command::RouteInfo;
use kxed_core::{catch_route_conflict, is_reserved_http_path};
pub(crate) use mount::AxumMount;
pub use resource::ResourceRoutes;
use site_policy::{HostRedirectRule, SitePolicyScope};
use std::future::Future;
use std::marker::PhantomData;
use std::sync::Arc;

/// 应用自己的路由表，交给 `App::routes`；与 [`kxed::axum::Router`](axum::Router) 不是同一个类型。
/// plugin 侧注册 WebSocket 用 kxed-core 的 [`kxed_core::WsRoutes`]。`Scope` 区分顶层与 [`Router::group`] 的闭包（[`RouteGroup`]）：
/// 只对其中一处有意义的方法只在那一处存在，写错位置是编译错误。
pub struct Router<Scope = TopLevel> {
    pub(crate) inner: AxumRouter,
    pub(crate) ws: Vec<WsRoute>,
    pub(crate) startup_errors: Vec<String>,
    table: Vec<RouteInfo>,
    pub(super) auth_decls: Vec<(String, Vec<String>, Option<RouteAuthDecl>)>,
    pub(super) last_auth_decl_count: usize,
    strict_auth_decls: bool,
    host_entries: Vec<host::HostEntry>,
    host_patterns: Vec<host::PatternHostEntry>,
    host_redirects: Vec<HostRedirectRule>,
    /// 外层各组前缀的拼接，顶层为空。
    prefix: String,
    /// 组的在组的闭包返回后套上，顶层的在 [`Router::finish`] 套上，所以与书写位置无关。
    layers: Vec<GroupLayer>,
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
            inner: AxumRouter::new(),
            ws: Vec::new(),
            startup_errors: Vec::new(),
            table: Vec::new(),
            auth_decls: Vec::new(),
            last_auth_decl_count: 0,
            strict_auth_decls: false,
            host_entries: Vec::new(),
            host_patterns: Vec::new(),
            host_redirects: Vec::new(),
            prefix,
            layers: Vec::new(),
            deprecation: Deprecation::default(),
            site_policies: SitePolicyScope::default(),
            trailing_slash: crate::protocol::http::TrailingSlashPolicy::Strict,
            #[cfg(feature = "openapi")]
            api_docs: Default::default(),
            scope: PhantomData,
        }
    }

    method_shortcuts!(get, post, put, patch, delete);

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
    /// 已有的 axum `MethodRouter`（service 路由等）用 [`MethodRoute::from_axum`](crate::http::MethodRoute::from_axum) 包一层再传进来。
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
            route.methods().iter().map(|m| m.as_str().to_owned()).collect()
        };
        let current = self.inner.clone();
        let path_for_decl = path.clone();
        let before_len = self.table.len();
        self.graft(&format!("HTTP route {path}"), [info], || {
            current.route(&path, route.into_axum())
        });
        if self.table.len() > before_len {
            self.auth_decls.push((path_for_decl, method_names, auth_decl));
            self.last_auth_decl_count = 1;
        } else {
            self.last_auth_decl_count = 0;
        }
        self
    }

    /// axum 以 panic 报告重复方法、同形路径的参数名冲突与 merge 冲突，预检因此打不出报告；
    /// 在登记处收成启动错误，冲突的那次登记不生效，其余登记照常。
    fn graft(
        &mut self,
        entry: &str,
        rows: impl IntoIterator<Item = RouteInfo>,
        build: impl FnOnce() -> AxumRouter,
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

    /// 现成的 axum Router 挂到 `path` 下，`routes` 命令只显示一行挂载；在 [`Router::group`] 里 `path` 接在组前缀之后。
    pub fn nest_axum(&mut self, path: &str, router: AxumRouter) -> &mut Self {
        let Some(path) = self.full_path(path) else {
            return self;
        };
        let current = self.inner.clone();
        self.graft("axum router", [RouteInfo::mount(path.as_str())], || {
            current.nest(&path, router)
        })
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

    /// 为刚注册的 HTTP 路由绑定强类型 [`ActionSet`] 授权声明。
    pub fn action<A: ActionSet>(&mut self, action: A) -> &mut Self {
        self.with_auth_decl(RouteAuthDecl::action(action))
    }

    /// 为刚注册的 HTTP 路由绑定动作 ID 授权声明。
    pub fn action_id(&mut self, action_id: impl Into<String>) -> &mut Self {
        self.with_auth_decl(RouteAuthDecl::Action(action_id.into()))
    }

    /// 显式将刚注册的 HTTP 路由标记为公开端点（必须提供非空理由）。
    pub fn public(&mut self, reason: impl Into<String>) -> &mut Self {
        self.with_auth_decl(RouteAuthDecl::Public {
            reason: reason.into(),
        })
    }

    /// 为刚注册的 HTTP 路由设置 [`RouteAuthDecl`]（支持单路由及 `embedded_assets` 等一次注册多条路由的辅助方法）。
    pub fn with_auth_decl(&mut self, decl: RouteAuthDecl) -> &mut Self {
        let count = self.last_auth_decl_count.min(self.auth_decls.len());
        if count > 0 {
            let start = self.auth_decls.len() - count;
            for (_, _, slot) in &mut self.auth_decls[start..] {
                *slot = Some(decl.clone());
            }
        } else {
            self.startup_errors.push(
                "Router::action/public/with_auth_decl called before registering any HTTP route"
                    .to_owned(),
            );
        }
        self
    }

    /// 启用启动期严格路由授权声明校验：任何未绑定 `Action(...)` 或 `Public { reason }` 的 HTTP 端点将阻止启动。
    pub fn require_route_auth_decls(&mut self) -> &mut Self {
        self.strict_auth_decls = true;
        self
    }

    /// 返回全部 HTTP 路由的授权声明清单，供权限矩阵导出与启动期校验使用。
    pub fn route_auth_decls(&self) -> &[(String, Vec<String>, Option<RouteAuthDecl>)] {
        &self.auth_decls
    }

    /// 严格校验当前路由表中的每一条 HTTP 路由均具备合法的 [`RouteAuthDecl`]。
    pub fn validate_route_auth_decls(&self) -> std::result::Result<(), Vec<String>> {
        let mut errors = Vec::new();
        for (path, methods, decl) in &self.auth_decls {
            let label = format!("{} {path}", methods.join("|"));
            match decl {
                Some(RouteAuthDecl::Action(id)) if id.trim().is_empty() => {
                    errors.push(format!("HTTP route `{label}` has an empty Action id"));
                }
                Some(RouteAuthDecl::Public { reason }) if reason.trim().is_empty() => {
                    errors.push(format!(
                        "HTTP route `{label}` is declared Public with an empty reason"
                    ));
                }
                Some(_) => {}
                None => {
                    errors.push(format!(
                        "HTTP route `{label}` is missing RouteAuthDecl (call .action(...) or .public(reason))"
                    ));
                }
            }
        }
        if errors.is_empty() {
            Ok(())
        } else {
            Err(errors)
        }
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

/// 作用于整张路由表的入口只在顶层：axum graph 不认组的前缀，组内没有这些方法。
impl Router {
    pub fn new() -> Self {
        Self::scoped(String::new())
    }

    pub fn from_axum(router: AxumRouter) -> Self {
        let mut wrapped = Self::new();
        wrapped.merge_axum(router);
        wrapped
    }

    pub fn into_axum(mut self) -> std::result::Result<AxumRouter, String> {
        if let Some(error) = self.top_level_layer_error() {
            return Err(error);
        }
        self.finish();
        if let Some(error) = self.startup_errors.first() {
            Err(error.clone())
        } else if !self.ws.is_empty() {
            Err("Router::into_axum cannot discard registered WebSocket routes".to_owned())
        } else {
            self.into_static_axum()
        }
    }

    /// 与组同一条规则：layer 到不了 WebSocket 路由，带 layer 的路由表不能再登记 WebSocket；没有 HTTP 路由时 layer 无处可套。
    /// 写在哪一行都一样，所以在登记完成后判定，`start` 与预检用同一个结论。
    pub(crate) fn top_level_layer_error(&self) -> Option<String> {
        if self.layers.is_empty() {
            None
        } else if !self.ws.is_empty() {
            Some("Router::layer is written on the top level and WebSocket routes are registered there with App::ws or Router::ws, and a layer never runs on a WebSocket route; move the HTTP routes and the layer into router.group(\"\", ..) and check access in the WebSocket handler".to_owned())
        } else if !self.inner.has_routes() {
            Some("Router::layer is written on the top level but no HTTP routes are registered; add routes or remove the layer".to_owned())
        } else {
            None
        }
    }

    /// 把顶层 `layer` 套在此刻登记的全部 HTTP 路由上，可重复调用。
    /// 运行时组装在挂静态目录与 WebSocket 路由之前调用一次，中间件因此不包静态目录与 WebSocket；没有 HTTP 路由时没有可包的，什么也不做。
    pub(crate) fn finish(&mut self) {
        if self.strict_auth_decls {
            if let Err(errors) = self.validate_route_auth_decls() {
                self.startup_errors.extend(errors);
            }
        }
        let layers = std::mem::take(&mut self.layers);
        if layers.is_empty() || !self.inner.has_routes() {
            return;
        }
        // 后套的 layer 在外层先执行，逆序套上之后先写的先执行。
        let routes = std::mem::take(&mut self.inner);
        self.inner = layers
            .into_iter()
            .rev()
            .fold(routes, |router, layer| layer(router));
    }

    /// 改写整张 axum graph 的出口，闭包拿到的是 `kxed::axum::Router`：`nest`、`merge`、`fallback` 以及最终完成 `with_state` 的 graph。
    /// 中间件用 [`Router::layer`]。
    /// 合入的路由在 `routes` 命令里只显示为一行 `*` 挂载；要逐条列出的一组路由用 [`Router::group`]。
    pub fn map_axum(&mut self, configure: impl FnOnce(AxumRouter) -> AxumRouter) -> &mut Self {
        let current = self.inner.clone();
        self.graft("axum router", [RouteInfo::mount("*")], move || {
            configure(current)
        })
    }

    pub fn merge_axum(&mut self, router: AxumRouter) -> &mut Self {
        self.map_axum(|current| current.merge(router))
    }

    pub fn fallback<H, T>(&mut self, handler: H) -> &mut Self
    where
        H: Handler<T, ()>,
        T: 'static,
    {
        self.map_axum(|router| router.fallback(handler))
    }
}

impl Default for Router {
    fn default() -> Self {
        Self::new()
    }
}
