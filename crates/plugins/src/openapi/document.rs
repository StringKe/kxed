use crate::openapi::OpenApiConfig;
use kxed_core::AppErr;
use kxed_core::http::Method;
use utoipa::openapi::path::{PathItem, Paths};
use utoipa::openapi::schema::Schema;
use utoipa::openapi::{Components, Info, OpenApi, RefOr, Server};
use utoipa::{PartialSchema, ToSchema};

/// 应用经 `Router::api` 登记的路由及其引用的 schema，路径已带上路由组前缀。
/// facade 在 plugin 启动前把它放进 AppState，[`OpenApiPlugin`](crate::openapi::OpenApiPlugin) 读它生成文档。
#[derive(Clone, Default)]
pub struct RouteDocs {
    paths: Paths,
    schemas: Vec<(String, RefOr<Schema>)>,
}

impl RouteDocs {
    /// 记下一条路由；同一路径分几次登记不同方法时合并成一个 path item。
    pub fn add(&mut self, path: &str, item: PathItem, schemas: Vec<(String, RefOr<Schema>)>) {
        let mut paths = Paths::new();
        paths.paths.insert(path.to_owned(), item);
        self.paths.merge(paths);
        self.schemas.extend(schemas);
    }

    pub fn merge(&mut self, other: RouteDocs) {
        self.paths.merge(other.paths);
        self.schemas.extend(other.schemas);
    }

    pub fn is_empty(&self) -> bool {
        self.paths.paths.is_empty()
    }

    pub fn paths(&self) -> impl Iterator<Item = &str> {
        self.paths.paths.keys().map(String::as_str)
    }
}

/// path item 上已描述的方法，`routes` 命令与路由表据此列出 METHOD。
pub fn methods(item: &PathItem) -> Vec<Method> {
    let described = [
        (Method::GET, item.get.is_some()),
        (Method::POST, item.post.is_some()),
        (Method::PUT, item.put.is_some()),
        (Method::PATCH, item.patch.is_some()),
        (Method::DELETE, item.delete.is_some()),
        (Method::HEAD, item.head.is_some()),
        (Method::OPTIONS, item.options.is_some()),
        (Method::TRACE, item.trace.is_some()),
    ];
    described
        .into_iter()
        .filter_map(|(method, present)| present.then_some(method))
        .collect()
}

/// 配置给出 `info`；应用附加的文档提供安全方案、标签、`servers` 与不经 `Router::api` 的路由，没给 `servers` 时是同源的 `/`；`AppErr` 总在 components 里，可以直接 `$ref`。
pub(crate) fn build(
    config: &OpenApiConfig,
    routes: Option<&RouteDocs>,
    extra: Option<&OpenApi>,
) -> OpenApi {
    let mut document = OpenApi::new(Info::new(&config.title, &config.version), Paths::new());
    if let Some(extra) = extra {
        document.merge(extra.clone());
    }
    if document.servers.as_ref().is_none_or(Vec::is_empty) {
        document.servers = Some(vec![Server::new("/")]);
    }
    let components = document.components.get_or_insert_with(Components::new);
    components
        .schemas
        .insert(AppErr::name().into_owned(), AppErr::schema());
    if let Some(routes) = routes {
        components.schemas.extend(routes.schemas.iter().cloned());
        document.paths.merge(routes.paths.clone());
    }
    document
}
