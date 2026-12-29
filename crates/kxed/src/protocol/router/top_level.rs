use super::Router;
use kxed_core::command::RouteInfo;
use kxed_core::http::Router as CoreRouter;
use kxed_core::http::handler::Handler;
use std::collections::HashSet;

/// 作用于整张路由表的入口只在顶层：组内没有这些方法。
impl Router {
    pub fn new() -> Self {
        Self::scoped(String::new())
    }

    pub fn from_http(router: CoreRouter) -> Self {
        let mut wrapped = Self::new();
        wrapped.merge_http(router);
        wrapped
    }

    pub fn into_http(mut self) -> std::result::Result<CoreRouter, String> {
        if let Some(error) = self.top_level_layer_error() {
            return Err(error);
        }
        self.finish();
        if let Some(error) = self.startup_errors.first() {
            Err(error.clone())
        } else if let Some(error) = self.auth_decl_error() {
            Err(error)
        } else if !self.ws.is_empty() {
            Err("Router::into_http cannot discard registered WebSocket routes".to_owned())
        } else {
            let formatters = std::mem::take(&mut self.error_formatters);
            self.into_static_http()
                .map(|router| Self::apply_error_formatters(router, formatters))
        }
    }

    pub(crate) fn has_http_routes(&self) -> bool {
        self.inner.paths().next().is_some()
    }

    /// 与组同一条规则：layer 到不了 WebSocket 路由，带 layer 的路由表不能再登记 WebSocket；没有 HTTP 路由时 layer 无处可套。
    /// 写在哪一行都一样，所以在登记完成后判定，`start` 与预检用同一个结论。
    pub(crate) fn top_level_layer_error(&self) -> Option<String> {
        if self.layers.is_empty() {
            None
        } else if !self.ws.is_empty() {
            Some("Router::layer is written on the top level and WebSocket routes are registered there with App::ws or Router::ws, and a layer never runs on a WebSocket route; move the HTTP routes and the layer into router.group(\"\", ..) and check access in the WebSocket handler".to_owned())
        } else if !self.has_http_routes() {
            Some("Router::layer is written on the top level but no HTTP routes are registered; add routes or remove the layer".to_owned())
        } else {
            None
        }
    }

    /// 把顶层 `layer` 套在此刻登记的全部 HTTP 路由上，可重复调用。
    /// 运行时组装在挂静态目录与 WebSocket 路由之前调用一次，中间件因此不包静态目录与 WebSocket；没有 HTTP 路由时没有可包的，什么也不做。
    pub(crate) fn finish(&mut self) {
        let layers = std::mem::take(&mut self.layers);
        if layers.is_empty() || !self.has_http_routes() {
            return;
        }
        // 后套的 layer 在外层先执行，逆序套上之后先写的先执行。
        let routes = std::mem::take(&mut self.inner);
        self.inner = layers
            .into_iter()
            .rev()
            .fold(routes, |router, layer| layer(router));
    }

    /// 改写整张底层路由图的出口：`merge`、`fallback` 以及最终完成 `with_state` 的路由图。
    /// 中间件用 [`Router::layer`]。合入的路由在 `routes` 命令里只显示为一行 `*` 挂载；要逐条列出的一组路由用 [`Router::group`]。
    /// 改写后多出来的路径进授权声明清单；给已有路径补的方法看不出来，不要求另写声明。
    pub fn map_http(&mut self, configure: impl FnOnce(CoreRouter) -> CoreRouter) -> &mut Self {
        let current = self.inner.clone();
        let known: HashSet<String> = current.paths().map(str::to_owned).collect();
        self.graft("http router", [RouteInfo::mount("*")], move || {
            configure(current)
        });
        let added = self.inner.paths().filter(|path| !known.contains(*path));
        let added = added.map(str::to_owned).collect();
        self.list_mounted(added);
        self
    }

    pub fn merge_http(&mut self, router: CoreRouter) -> &mut Self {
        let paths = router.paths().map(str::to_owned).collect();
        match self.inner.try_merge(router) {
            Ok(()) => {
                self.table.push(RouteInfo::mount("*"));
                self.list_mounted(paths);
            }
            Err(reason) => self
                .startup_errors
                .push(format!("conflicting http router: {reason}")),
        }
        self
    }

    pub(crate) fn apply_error_formatters(
        router: CoreRouter,
        formatters: Vec<(Option<String>, kxed_core::SharedErrorFormatter)>,
    ) -> CoreRouter {
        formatters
            .into_iter()
            .rev()
            .fold(router, |router, (prefix, formatter)| {
                kxed_core::apply_scoped_http_error_formatter(router, prefix, formatter)
            })
    }

    pub fn fallback<H, T>(&mut self, handler: H) -> &mut Self
    where
        H: Handler<T, ()>,
        T: 'static,
    {
        self.map_http(|router| router.fallback(handler))
    }
}

impl Default for Router {
    fn default() -> Self {
        Self::new()
    }
}
