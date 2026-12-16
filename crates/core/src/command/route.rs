use axum::http::Method;
use std::collections::HashMap;

/// 路由表里一行的类别。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum RouteKind {
    Http,
    Ws,
    /// 整棵子路由（axum 合入或静态目录），只给出前缀。
    Mount,
    /// 一个 gRPC service 下的全部方法，路径是 `/<package.Service>/*`。
    Grpc,
    /// plugin 经 `ManagementRoutes` 挂在运维端口上的 HTTP 路由。
    Management,
}

/// `routes` 命令的一行，plugin 经 [`Plugin::routes`](crate::plugin::Plugin::routes) 给出。`methods` 为空表示不限方法，显示为 `*`。
/// `name` 是应用经 `MethodRoute::name` 登记的路由名，`AppCtx::route_url` 按它反查路径。跨 crate 用 `http`、`ws`、`mount`、`grpc` 与 `management` 构造。
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct RouteInfo {
    pub methods: Vec<Method>,
    pub path: String,
    pub kind: RouteKind,
    pub name: Option<String>,
    /// 长连接或流式路径（如 WebSocket、SSE、Mesh），供 `routes --json` 输出给反代生成长超时配置。
    pub long_lived: bool,
}

impl RouteInfo {
    pub fn http(methods: impl IntoIterator<Item = Method>, path: impl Into<String>) -> Self {
        Self {
            methods: methods.into_iter().collect(),
            path: path.into(),
            kind: RouteKind::Http,
            name: None,
            long_lived: false,
        }
    }

    pub fn ws(path: impl Into<String>) -> Self {
        Self {
            methods: vec![Method::GET],
            path: path.into(),
            kind: RouteKind::Ws,
            name: None,
            long_lived: true,
        }
    }

    pub fn mount(prefix: impl Into<String>) -> Self {
        Self {
            methods: Vec::new(),
            path: prefix.into(),
            kind: RouteKind::Mount,
            name: None,
            long_lived: false,
        }
    }

    /// 只在运维端口（`server.management.bind`）提供的路由，`routes` 命令在没有配置运维端口时不列出它。
    pub fn management(methods: impl IntoIterator<Item = Method>, path: impl Into<String>) -> Self {
        Self {
            methods: methods.into_iter().collect(),
            path: path.into(),
            kind: RouteKind::Management,
            name: None,
            long_lived: false,
        }
    }

    /// 一个 gRPC service 的全部方法：路径 `/<service>/*`，方法 `POST`；`service` 是 `NamedService::NAME`，如 `pkg.Greeter`。
    pub fn grpc(service: &str) -> Self {
        Self {
            methods: vec![Method::POST],
            path: format!("/{service}/*"),
            kind: RouteKind::Grpc,
            name: None,
            long_lived: false,
        }
    }

    #[must_use]
    pub fn named(mut self, name: impl Into<String>) -> Self {
        self.name = Some(name.into());
        self
    }

    /// 标记为长连接/流式路由（如 SSE），使 `routes --json` 将其纳入 `long_lived_routes`。
    #[must_use]
    pub fn long_lived(mut self) -> Self {
        self.long_lived = true;
        self
    }
}

/// 路由名到完整路径模板，facade 组装时从应用路由表取出放进 `AppState`，`AppCtx::route_url` 读它。
#[doc(hidden)]
#[derive(Clone, Debug, Default)]
pub struct RouteNames(HashMap<String, String>);

impl RouteNames {
    pub fn new<'a>(table: impl IntoIterator<Item = &'a RouteInfo>) -> Self {
        Self(
            table
                .into_iter()
                .filter_map(|info| Some((info.name.clone()?, info.path.clone())))
                .collect(),
        )
    }

    pub fn path(&self, name: &str) -> Option<&str> {
        self.0.get(name).map(String::as_str)
    }
}
