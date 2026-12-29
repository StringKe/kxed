# 生成 OpenAPI 和 AsyncAPI 文档

[官方插件](README.md)

`OpenApiPlugin` 从 Procedure 和标注过的原生路由生成 OpenAPI 3.1。声明了 `topic` 的订阅另有 AsyncAPI 3 文档。完整步骤见[接口文档教程](../../../docs/guide/22-openapi-http-client.md)。

## 快速接入

1. 启用 `openapi`。`kxed::prelude::*` 已导出 `ToSchema`。

```toml
[dependencies]
kxed = { git = "https://github.com/StringKe/kxed.git", branch = "main", features = ["openapi"] }
```

2. 配置文档路径。需要交互式参考页时设置 `docs_path`。

```toml
# config/openapi.toml
title = "Orders API"
version = "1.0.0"
path = "/openapi.json"
docs_path = "/docs"
```

3. 注册 `OpenApiPlugin::new()`，为返回类型派生 `ToSchema`。

<!-- 不编译：应用侧经 kxed 主包接入示例 -->
```rust,ignore
use kxed::plugins::openapi::OpenApiPlugin;
use kxed::prelude::*;

#[derive(Serialize, Deserialize, ToSchema)]
pub struct Note {
    pub id: u64,
    pub title: String,
}

/// 按主键查询单条笔记。
#[query(name = "notes.get", public, get = "/api/notes/{id}")]
pub async fn get_note(_ctx: &AppCtx, input: Id<u64>) -> Result<Note, AppErr> {
    Ok(Note { id: input.0, title: "hello".into() })
}

#[kxed::main]
async fn main() -> kxed::Result<()> {
    App::new()
        .plugin(OpenApiPlugin::new())
        .run()
        .await
}
```

启动后打开 [本机参考页](http://127.0.0.1:8080/docs)，检查 `GET /api/notes/{id}` 是否出现。Scalar 从同一站点加载脚本，详见[静态资源与版本](../assets/openapi/vendor/README.md)。

使用 `AuthPlugin` 且要允许匿名浏览时，设 `openapi.public = true`，或调用 `OpenApiPlugin::new().with_public(true)`。插件会把文档 JSON、AsyncAPI JSON、参考页和两个脚本的 GET 路径登记为匿名访问。同一路径不能再列入 `auth.required_paths`。`v0.0.19-alpha` 标签没有 `openapi.public` 和 `openapi.asyncapi_path`，AsyncAPI 固定挂在 `/asyncapi.json`。使用该标签时在 `auth.anonymous_paths` 中逐个加入文档和脚本路径。

## 发布接口文档

### procedure

`internal` 声明不会导出。函数文档注释成为 `description`。

| 查找位置 | 包含内容 |
| --- | --- |
| REST 路径 | 占位符生成路径参数。GET 和 DELETE 的其余字段放入查询参数，写操作的请求体排除路径字段 |
| `POST /_rpc/{name}` | 输入输出 Schema、成功状态 `status` 和 `errors`。流式响应带 `text/event-stream` 与 `x-kxed-stream` |
| 错误与认证 | 有输入时关联 422，非公开接口关联 401，均引用 `AppErr`。`public` 接口标记 `security: []` |
| `/asyncapi.json` | 每个带 `topic` 的订阅生成一个 Channel，包含事件 Schema、传输方式与 `x-kxed-delivery`（`ordered`、`lossy` 或 `reliable`） |

在独立 `PluginHarness` 中，文档有接口但访问返回 404 时，检查是否注册了 `ProcedurePlugin`。

### 合入原生 HTTP 路由

用 `#[utoipa::path]` 标注处理函数，再用 `router.api(routes!(...))` 同时挂载路由和文档。

<!-- 不编译：原生路由合入 OpenAPI 文档示例 -->
```rust,ignore
use kxed::plugins::openapi::{routes, utoipa, OpenApiPlugin};
use kxed::prelude::*;

#[utoipa::path(get, path = "/notes", params(PageQuery), responses(
    (status = 200, body = Collection<Note>),
    (status = 400, body = AppErr),
))]
async fn list_notes(page: PageQuery) -> Result<Collection<Note>, AppErr> {
    Ok(Collection::paged(Vec::new(), 0, &page))
}

App::new()
    .routes(|router| {
        router.api(routes!(list_notes));
    })
    .plugin(OpenApiPlugin::new());
```

- `Collection<T>`、`PageQuery`、`CursorQuery` 和 `AppErr` 可直接用作响应或参数声明。
- 一次 `routes!` 只合并同一路径的不同方法。多个路径要分别调用 `router.api`。
- 全局 Bearer 或 Cookie 方案用 `#[derive(utoipa::OpenApi)]` 定义，再传给 `OpenApiPlugin::new().with_document(ApiDoc::openapi())`。

## 配置

| 键 | 默认值 | 说明 |
| --- | --- | --- |
| `openapi.path` | `/openapi.json` | OpenAPI JSON 的 GET 路径 |
| `openapi.asyncapi_path` | `/asyncapi.json` | AsyncAPI JSON 的 GET 路径。设为空字符串时不挂载，代码里可用 `without_asyncapi()` |
| `openapi.public` | `false` | 是否把上述文档路径登记为匿名访问 |
| `openapi.docs_path` | 未设 | 开启后同时挂载 `init.js` 和 `scalar.js`，页面 CSP 为 `script-src 'self'` |
| `openapi.title` | `API` | 非空的 `info.title` |
| `openapi.version` | `1.0.0` | 非空的 `info.version` |

三个路径配置必须互不相同。每个路径以 `/` 开头，末尾不能有 `/`。只允许 ASCII 字母、数字、斜杠、点、下划线、波浪号和连字符。避免使用 `/healthz`、`/readyz` 等保留路径。

在 `openapi.toml` 中还可指定 `lang` 和 `favicon`。未指定语言时参考页的 HTML 语言为 `en`。图标地址以 `.svg` 结尾时，输出 `image/svg+xml` 类型。默认页面标题为 `API Reference`，自定义标题会附加「· API Reference」。

### 接口 JSON 能打开，参考页却是空白

检查 `docs_path` 下的 `init.js` 和带版本参数的 `scalar.js`。两份资源由应用同源提供，页面不需要在运行时访问脚本 CDN。部署在路径前缀下时，确保反向代理把文档 JSON、参考页与两个脚本都转发到同一应用。

初始化脚本关闭 Scalar 的默认字体和遥测。升级嵌入脚本后要一起更新版本参数，否则浏览器可能仍使用旧的长缓存文件。见[浏览器资源与校验值](../assets/openapi/vendor/README.md)和[页面集成测试](../tests/openapi/integration/http.rs)。

## 规范校验（Lint）

在仓库根目录下载本机示例的文档，并使用[仓库规则](../../../tools/xtask/assets/redocly.yaml)校验。其他应用按实际端口和路径调整。

```bash
curl --fail --silent --show-error http://127.0.0.1:8080/openapi.json -o openapi.json
npx --yes @redocly/cli@2.82.0 lint --config tools/xtask/assets/redocly.yaml openapi.json
```

若校验失败，按输出定位操作和字段，修正声明后重新导出。
