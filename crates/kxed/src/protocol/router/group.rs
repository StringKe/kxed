//! 路由分组：一组路由共用路径前缀与中间件，逐条进路由表，`routes` 命令照常列出方法与完整路径。

use super::Router;
use super::site_policy::SitePolicyScope;
use axum::Router as AxumRouter;
use axum::extract::Request;
use axum::response::IntoResponse;
use axum::routing::Route;
use kxed_core::catch_route_conflict;
use kxed_core::command::RouteKind;
use std::convert::Infallible;
use tower_layer::Layer;
use tower_service::Service;

pub(super) type GroupLayer = Box<dyn FnOnce(AxumRouter) -> AxumRouter + Send + Sync>;

/// 顶层路由表的标记，见 [`Router`]。
pub enum TopLevel {}

/// 组内路由表的标记，见 [`RouteGroup`]。
pub enum Grouped {}

/// [`Router::group`] 的闭包拿到的路由表。登记路由与 [`Router::layer`] 的写法与顶层相同；
/// `map_axum`、`merge_axum` 与 `fallback` 作用于整张路由表，只在顶层的 [`Router`] 上。
pub type RouteGroup = Router<Grouped>;

impl<Scope> Router<Scope> {
    /// 一组路由共用前缀与中间件：`group("/admin", |admin| { admin.layer(from_fn(audit)).route("/users", get(users)); })`。
    /// 路径接在 `prefix` 之后，组里的 `"/"` 就是 `prefix` 本身；只为共用中间件时 `prefix` 写 `""`。组可以嵌套。
    pub fn group(&mut self, prefix: &str, configure: impl FnOnce(&mut RouteGroup)) -> &mut Self {
        if !(prefix.is_empty() || (prefix.starts_with('/') && !prefix.ends_with('/'))) {
            self.startup_errors.push(format!(
                "route group prefix {prefix:?} must be empty or start with '/' and not end with '/', for example \"/admin\""
            ));
            return self;
        }
        let mut group = RouteGroup::scoped(format!("{}{prefix}", self.prefix));
        match catch_route_conflict(|| configure(&mut group)) {
            Ok(()) => self.absorb(group),
            Err(reason) => {
                self.startup_errors
                    .push(format!("route group {} panicked: {reason}", group.label()));
                self
            }
        }
    }

    /// 路径一律以 `/` 开头；组内的 `"/"` 与空串指组的根，即前缀本身。
    /// 漏写前导 `/` 时组里拼上前缀后 axum 不会拒绝，顶层则由 axum panic 成一条冲突报错：两处在这里收成同一句启动错误并返回 `None`。
    pub(super) fn full_path(&mut self, path: &str) -> Option<String> {
        let grouped = !self.prefix.is_empty();
        if grouped && (path.is_empty() || path == "/") {
            return Some(self.prefix.clone());
        }
        if path.starts_with('/') {
            return Some(format!("{}{path}", self.prefix));
        }
        let place = if grouped {
            format!("route group {}: ", self.prefix)
        } else {
            String::new()
        };
        self.startup_errors.push(format!(
            "{place}path {path:?} must start with '/', for example \"/{path}\""
        ));
        None
    }

    fn label(&self) -> String {
        if self.prefix.is_empty() {
            "\"\"".to_owned()
        } else {
            self.prefix.clone()
        }
    }
}

pub(super) struct FinalizedGroup {
    pub(super) inner: AxumRouter,
    pub(super) ws: Vec<crate::server::WsRoute>,
    pub(super) table: Vec<kxed_core::command::RouteInfo>,
    pub(super) error_formatters: Vec<(Option<String>, kxed_core::SharedErrorFormatter)>,
    pub(super) site_policies: SitePolicyScope,
    #[cfg(feature = "openapi")]
    pub(super) api_docs: kxed_plugins::openapi::RouteDocs,
}

impl<Scope> Router<Scope> {
    /// 校验子组内的弃用头、中间件与 WebSocket 约束并套上组级中间件；失败时把诊断写入 `startup_errors` 并返回 `None`。
    pub(super) fn finalize_group(
        &mut self,
        group: RouteGroup,
        label: &str,
    ) -> Option<FinalizedGroup> {
        let Router {
            inner,
            ws,
            startup_errors,
            table,
            mut layers,
            error_formatters,
            deprecation,
            site_policies,
            #[cfg(feature = "openapi")]
            api_docs,
            ..
        } = group;
        let registered_cleanly = startup_errors.is_empty();
        self.startup_errors.extend(startup_errors);
        for info in &table {
            if let Some(error) = info
                .name
                .as_deref()
                .and_then(|name| self.name_error(name, &info.path))
            {
                self.startup_errors.push(error);
            }
        }
        if deprecation.is_set() {
            if !ws.is_empty() {
                self.startup_errors.push(format!(
                    "route group {label} is deprecated and has WebSocket routes, and the Deprecation and Sunset headers never reach a WebSocket route; register the WebSocket route outside the group"
                ));
                return None;
            }
            if table.is_empty() {
                if registered_cleanly {
                    self.startup_errors.push(format!(
                        "route group {label} is deprecated but has no routes; add routes to the group or remove deprecated and sunset"
                    ));
                }
                return None;
            }
            match deprecation.layer() {
                // 排在最前就套在最外层：组内中间件的拒绝响应同样带弃用头。
                Ok(layer) => layers.insert(0, layer),
                Err(reason) => {
                    self.startup_errors
                        .push(format!("route group {label}: {reason}"));
                    return None;
                }
            }
        }
        if !layers.is_empty() && !ws.is_empty() {
            self.startup_errors.push(format!(
                "route group {label} has a layer and WebSocket routes, and a group layer never runs on a WebSocket route; register the WebSocket route outside the group and check access in its handler"
            ));
            return None;
        }
        // axum 对没有路由的 route_layer 以 panic 拒绝，这里提前拦截并仅在组内路由注册无错时追加诊断，避免重复报错。
        if !layers.is_empty() && table.is_empty() {
            if registered_cleanly {
                self.startup_errors.push(format!(
                    "route group {label} has a layer but no routes; add routes to the group or remove the layer"
                ));
            }
            return None;
        }
        // 后套的 layer 在外层先执行，逆序套上之后先写的先执行。
        let wrapped = match catch_route_conflict(move || {
            layers
                .into_iter()
                .rev()
                .fold(inner, |router, layer| layer(router))
        }) {
            Ok(router) => router,
            Err(reason) => {
                self.startup_errors
                    .push(format!("conflicting route group {label}: {reason}"));
                return None;
            }
        };
        Some(FinalizedGroup {
            inner: wrapped,
            ws,
            table,
            error_formatters,
            site_policies,
            #[cfg(feature = "openapi")]
            api_docs,
        })
    }

    /// 组的中间件只包 axum 路由；WebSocket 路由另由 runtime 挂载，中间件到不了它，带 layer 的组因此拒绝登记 WebSocket。
    /// 顶层同一条规则，见 [`Router::top_level_layer_error`]。
    fn absorb(&mut self, group: RouteGroup) -> &mut Self {
        let label = group.label();
        let group_prefix = group.prefix.clone();
        let Some(finalized) = self.finalize_group(group, &label) else {
            return self;
        };
        let FinalizedGroup {
            inner,
            ws,
            mut table,
            error_formatters,
            site_policies,
            #[cfg(feature = "openapi")]
            api_docs,
        } = finalized;
        self.error_formatters.extend(error_formatters);
        for route in ws {
            if self.ws.iter().any(|known| known.path == route.path) {
                self.startup_errors
                    .push(format!("duplicate WebSocket route {}", route.path));
                table.retain(|info| info.kind != RouteKind::Ws || info.path != route.path);
            } else {
                self.ws.push(route);
            }
        }
        let current = self.inner.clone();
        match catch_route_conflict(move || current.merge(inner)) {
            Ok(router) => {
                self.inner = router;
                self.table.extend(table);
                let same_prefix = group_prefix == self.prefix;
                self.site_policies
                    .absorb_group(same_prefix, &group_prefix, site_policies);
                #[cfg(feature = "openapi")]
                self.api_docs.merge(api_docs);
            }
            Err(reason) => self
                .startup_errors
                .push(format!("conflicting route group {label}: {reason}")),
        }
        self
    }
}

impl<Scope> Router<Scope> {
    /// 将中间件应用到本组及其子组的 HTTP 路由。顶层中间件先运行，同层按书写顺序执行。
    /// 未匹配的路径、`fallback` 和插件路由不经过此层。路由表含 WebSocket 或不含 HTTP 路由时启动失败。
    /// 以下示例只给报表组的响应添加禁止缓存的标头。
    /// ```
    /// use kxed::axum::{extract::Request, middleware::{from_fn, Next}, response::Response};
    /// use kxed::prelude::*;
    ///
    /// async fn no_store(request: Request, next: Next) -> Response {
    ///     let mut response = next.run(request).await;
    ///     response.headers_mut().insert("cache-control", "no-store".parse().unwrap());
    ///     response
    /// }
    ///
    /// let mut router = kxed::http::Router::new();
    /// router.group("/reports", |reports| {
    ///     reports
    ///         .layer(from_fn(no_store))
    ///         .route("/summary", get(|| async { "summary" }));
    /// });
    /// ```
    pub fn layer<L>(&mut self, layer: L) -> &mut Self
    where
        L: Layer<Route> + Clone + Send + Sync + 'static,
        L::Service: Service<Request> + Clone + Send + Sync + 'static,
        <L::Service as Service<Request>>::Response: IntoResponse + 'static,
        <L::Service as Service<Request>>::Error: Into<Infallible> + 'static,
        <L::Service as Service<Request>>::Future: Send + 'static,
    {
        self.layers.push(Box::new(move |router: AxumRouter| {
            router.route_layer(layer)
        }));
        self
    }
}
