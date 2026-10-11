//! 路由分组：一组路由共用路径前缀与中间件，逐条进路由表，`routes` 命令照常列出方法与完整路径。

use super::Router;
use axum::extract::Request;
use axum::response::IntoResponse;
use axum::routing::Route;
use axum::Router as AxumRouter;
use kxed_core::catch_route_conflict;
use kxed_core::command::RouteKind;
use std::convert::Infallible;
use tower_layer::Layer;
use tower_service::Service;

pub(super) type GroupLayer = Box<dyn FnOnce(AxumRouter) -> AxumRouter + Send + Sync>;

impl Router {
    /// 一组路由共用前缀与中间件：`group("/admin", |admin| { admin.get("/users", users).layer(from_fn(audit)); })`。
    /// 闭包拿到的仍是 kxed `Router`，路径接在 `prefix` 之后，组里的 `"/"` 就是 `prefix` 本身；只为共用中间件时 `prefix` 写 `""`。
    /// 组可以嵌套；`map_axum`、`merge_axum` 与 `fallback` 只在最外层调用。
    pub fn group(&mut self, prefix: &str, configure: impl FnOnce(&mut Router)) -> &mut Self {
        if !(prefix.is_empty() || (prefix.starts_with('/') && !prefix.ends_with('/'))) {
            self.startup_errors.push(format!(
                "route group prefix {prefix:?} must be empty or start with '/' and not end with '/', for example \"/admin\""
            ));
            return self;
        }
        let mut group = Router {
            grouped: true,
            prefix: format!("{}{prefix}", self.prefix),
            ..Router::new()
        };
        match catch_route_conflict(|| configure(&mut group)) {
            Ok(()) => self.absorb(group),
            Err(reason) => {
                self.startup_errors
                    .push(format!("route group {} panicked: {reason}", group.label()));
                self
            }
        }
    }

    /// 只在 [`Router::group`] 的闭包里调用：中间件套在这一组的全部 HTTP 路由上（含嵌套的组），与写在组内的位置无关，
    /// 多个 `layer` 按书写顺序执行。它不在未匹配的请求上运行，鉴权类中间件不会把 404 改成 401。
    pub fn layer<L>(&mut self, layer: L) -> &mut Self
    where
        L: Layer<Route> + Clone + Send + Sync + 'static,
        L::Service: Service<Request> + Clone + Send + Sync + 'static,
        <L::Service as Service<Request>>::Response: IntoResponse + 'static,
        <L::Service as Service<Request>>::Error: Into<Infallible> + 'static,
        <L::Service as Service<Request>>::Future: Send + 'static,
    {
        if !self.grouped {
            self.startup_errors.push(
                "Router::layer wraps the routes of a Router::group; for every route call map_axum(|routes| routes.layer(..)) after the routes"
                    .to_owned(),
            );
            return self;
        }
        self.layers.push(Box::new(move |router: AxumRouter| {
            router.route_layer(layer)
        }));
        self
    }

    /// 组内路径接在前缀之后；`"/"` 与空串指组的根，即前缀本身。
    /// 漏写前导 `/` 的路径拼上前缀后仍以 `/` 开头，axum 不会拒绝，所以在这里收成启动错误并返回 `None`。
    pub(super) fn full_path(&mut self, path: &str) -> Option<String> {
        if self.prefix.is_empty() {
            Some(path.to_owned())
        } else if path.is_empty() || path == "/" {
            Some(self.prefix.clone())
        } else if path.starts_with('/') {
            Some(format!("{}{path}", self.prefix))
        } else {
            self.startup_errors.push(format!(
                "route group {}: path {path:?} must start with '/', for example \"/{path}\"",
                self.prefix
            ));
            None
        }
    }

    pub(super) fn top_level_only(&mut self, methods: &str) -> &mut Self {
        self.startup_errors.push(format!(
            "{methods} are not available inside route group {}: an axum graph ignores the group prefix; call them on the top-level router, or mount an axum Router in the group with nest_axum",
            self.label()
        ));
        self
    }

    fn label(&self) -> String {
        if self.prefix.is_empty() {
            "\"\"".to_owned()
        } else {
            self.prefix.clone()
        }
    }

    /// 组的中间件只包 axum 路由；WebSocket 路由另由 runtime 挂载，中间件到不了它，带鉴权中间件的组因此拒绝登记 WebSocket。
    fn absorb(&mut self, group: Router) -> &mut Self {
        let label = group.label();
        let Router {
            inner,
            ws,
            startup_errors,
            mut table,
            layers,
            ..
        } = group;
        self.startup_errors.extend(startup_errors);
        if !layers.is_empty() && !ws.is_empty() {
            self.startup_errors.push(format!(
                "route group {label} has a layer and WebSocket routes, and a group layer never runs on a WebSocket route; register the WebSocket route outside the group and check access in its handler"
            ));
            return self;
        }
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
        // 后套的 layer 在外层先执行，逆序套上之后先写的先执行。
        let merged = catch_route_conflict(move || {
            let wrapped = layers
                .into_iter()
                .rev()
                .fold(inner, |router, layer| layer(router));
            current.merge(wrapped)
        });
        match merged {
            Ok(router) => {
                self.inner = router;
                self.table.extend(table);
            }
            Err(reason) => self
                .startup_errors
                .push(format!("conflicting route group {label}: {reason}")),
        }
        self
    }
}
