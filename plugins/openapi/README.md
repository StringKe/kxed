# kxed-plugin-openapi

`kxed-plugin-openapi` 是官方 OpenAPI plugin，基于 utoipa 6 生成 OpenAPI 3.1 文档，挂在 `openapi.path`，设了 `openapi.docs_path` 时另挂 Scalar API 参考页。路由与文档在同一处登记，不用在路由表和 `#[openapi(paths(..))]` 里各维护一份。

```toml
[dependencies]
kxed = { git = "https://github.com/StringKE/kxed.git", features = ["openapi"] }
```

kxed 还没有发布到 crates.io，依赖写成 git 依赖，写法见[仓库 README 快速开始](../../README.md#快速开始)。应用不必直接依赖 `utoipa`：`#[utoipa::path]`、`#[derive(utoipa::ToSchema)]` 与 `#[derive(utoipa::OpenApi)]` 展开的代码只引用 `utoipa::` 路径，所在模块写一行 `use kxed::plugins::openapi::utoipa;` 即可。

## 用法

handler 上写 `#[utoipa::path]`，路径与方法只写在这里；路由表用 `router.api(routes!(..))` 登记，同一条登记同时挂路由、进文档，`routes` 命令照常列出方法与路径。在 `router.group("/v1", ..)` 里登记时，文档路径同样带上组前缀。

<!-- 不编译：写的是 facade 路径，plugin crate 不依赖 facade；同一用法由 crates/kxed/tests/integration/openapi_routes.rs 编译 -->
```rust,ignore
use kxed::plugins::openapi::{routes, utoipa, OpenApiPlugin};
use kxed::prelude::*;

#[derive(Serialize, utoipa::ToSchema)]
struct Note {
    id: u64,
    title: String,
}

#[utoipa::path(get, path = "/notes", params(PageQuery), responses(
    (status = 200, body = Collection<Note>),
    (status = 400, body = AppErr),
))]
async fn list(page: PageQuery) -> Result<Collection<Note>, AppErr> {
    Ok(Collection::paged(Vec::new(), 0, &page))
}

App::new()
    .routes(|router| {
        router.api(routes!(list));
    })
    .plugin(OpenApiPlugin::new());
```

框架类型自带 schema，直接写进 `#[utoipa::path]`：

| 类型 | 写法 | 文档里的形状 |
| --- | --- | --- |
| `Collection<T>` | `body = Collection<T>` | `{data, meta, links}`，`meta` 是页码分页或游标分页两种之一 |
| `PageQuery` | `params(PageQuery)` | 查询参数 `page`（从 1 开始）与 `per_page`（1 到 100，缺省 15） |
| `CursorQuery` | `params(CursorQuery)` | 查询参数 `after`（上一页的 `meta.next_cursor`）与 `limit` |
| `AppErr` | `body = AppErr` | `#/components/schemas/AppErr`：`error`、`message`、`fields` 与 `violations`；没有 code、detail 与字段错误的响应是纯文本 message |

`routes!` 收集同一路径上的 handler，例如 `routes!(show, update, destroy)`，不同路径分开写：`router.api(routes!(index, show))` 里两个 handler 的路径不同时启动报错，因为 utoipa-axum 把一次 `routes!` 的 handler 合成同一个方法路由。单条路由要加中间件时把它放进 `router.group(..)`，`layer` 写在组上。安全方案、标签与不经 `Router::api` 的路径写在 `#[derive(utoipa::OpenApi)]` 的文档里，用 `OpenApiPlugin::new().with_document(ApiDoc::openapi())` 并入，`info` 仍取配置。写了 `router.api` 却没注册 `OpenApiPlugin` 时，启动写一条 warn，路由照常响应，只是不生成文档。

WebSocket、业务 TCP 与 UDP 不在 OpenAPI 描述范围内。参考页使用仓库内 vendor 的 Scalar 构建，版本与校验值见 [assets/vendor/README.md](assets/vendor/README.md)，脚本与初始化都同源提供，不访问外网；页面响应自带只放行 `script-src 'self'` 的 CSP，SecurityPlugin 只给没有 CSP 的响应补默认值。文档在 start 时生成一次。`auth.default_policy` 缺省要求身份，文档要公开时把 `openapi.path` 与参考页路径写进 `auth.anonymous_paths`，注册了 `AuthorizationPlugin` 时同样写进 `authorization.public_paths`。

## Config

| key | default | contract |
| --- | --- | --- |
| `openapi.path` | `/openapi.json` | 以 `/` 开头、不以 `/` 结尾，只含字母、数字与 `/._~-`；不能是 `/healthz`、`/readyz`、`/metrics` |
| `openapi.docs_path` | 不设 | 设了才挂 API 参考页，另占 `<docs_path>/init.js` 与 `<docs_path>/scalar.js`；写法要求同 `path`，且不能等于 `path` |
| `openapi.title` | `API` | 文档 `info.title`，不能为空 |
| `openapi.version` | `1.0.0` | 文档 `info.version`，是接口版本，不能为空 |

配置错误在 section 读取时判定，`config check` 预检与 start 报同一条错误。环境变量按 `KXED__OPENAPI__DOCS_PATH` 这样的双下划线分层。

API 文档在本地用 `cargo doc --locked -p kxed-plugin-openapi --open` 生成。
