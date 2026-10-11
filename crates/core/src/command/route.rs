use axum::http::Method;

/// 路由表里一行的类别。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum RouteKind {
    Http,
    Ws,
    /// 整棵子路由（axum 合入或静态目录），只给出前缀。
    Mount,
}

/// `routes` 命令的一行，plugin 经 [`Plugin::routes`](crate::plugin::Plugin::routes) 给出。`methods` 为空表示不限方法，显示为 `*`。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RouteInfo {
    pub methods: Vec<Method>,
    pub path: String,
    pub kind: RouteKind,
}

impl RouteInfo {
    pub fn http(methods: impl IntoIterator<Item = Method>, path: impl Into<String>) -> Self {
        Self {
            methods: methods.into_iter().collect(),
            path: path.into(),
            kind: RouteKind::Http,
        }
    }

    pub fn ws(path: impl Into<String>) -> Self {
        Self {
            methods: vec![Method::GET],
            path: path.into(),
            kind: RouteKind::Ws,
        }
    }

    pub fn mount(prefix: impl Into<String>) -> Self {
        Self {
            methods: Vec::new(),
            path: prefix.into(),
            kind: RouteKind::Mount,
        }
    }
}
