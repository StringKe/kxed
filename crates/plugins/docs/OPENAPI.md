# OpenAPI 与 AsyncAPI 文档

> 属于 [kxed](https://crates.io/crates/kxed) 全栈 Rust 后端框架生态：[官网](https://kxed.dev) | [在线文档](https://kxed.dev/docs) | [源码仓库](https://github.com/StringKe/kxed) | [主包 crates.io](https://crates.io/crates/kxed)

自动将所有对外 `#[query]`、`#[mutation]` 契约投影为 OpenAPI 3.1 文档（同时包含 REST 路径与 `POST /_rpc/{name}`），将 `#[subscription]` 实时订阅导出为 `/asyncapi.json`（AsyncAPI 3），支持合入手写原生 HTTP 路由并一键挂载离线同源的 Scalar API 在线调试页。实战演示见 [分页、OpenAPI 与出站 HTTP 教程](../../../docs/guide/22-openapi-http-client.md)。

## 快速接入

在 `Cargo.toml` 开启主包 `kxed` 的 `openapi` 特性（`ToSchema` 派生宏已随 `kxed::prelude::*` 导出，无需额外在依赖中添加 `utoipa`；独立组装可依赖 `kxed-plugins = { version = "0.0.17-alpha", features = ["openapi"] }`）：

```toml
[dependencies]
kxed = { version = "0.0.17-alpha", features = ["openapi"] }
```

在应用配置文件中指定文档标题与在线参考页路径（若启用了 `AuthPlugin`，将文档路径加入 `auth.anonymous_paths` 即可匿名浏览）：

```toml
[openapi]
title = "Orders API"
version = "1.0.0"
path = "/openapi.json"
docs_path = "/docs"
```

编写业务 Procedure 并注册 `OpenApiPlugin::new()`，无需手写任何路由文档宏即可自动生成完整接口规范：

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
pub async fn get_note(_ctx: &AppCtx, Id(id): Id<u64>) -> Result<Note, AppErr> {
    Ok(Note { id, title: "hello".into() })
}

#[kxed::main]
async fn main() -> kxed::Result<()> {
    App::new()
        .plugin(OpenApiPlugin::new())
        .run()
        .await
}
```

启动后访问 `http://127.0.0.1:8080/docs` 即可打开内置 Scalar 交互式文档页（静态脚本全部内置同源下发，不请求外部 CDN）。

## 核心用法

### procedure

对外暴露的 `#[query]`、`#[mutation]` 与 `#[subscription]` 自动完成双协议文档生成（标记为 `internal` 的内部契约自动排除）：

| 生成目标 | 自动映射规则 |
| --- | --- |
| REST 路径项 | 声明了 `get`/`post`/`put`/`patch`/`delete` 的契约自动拆解路径占位符为 `in: "path"`、`GET`/`DELETE` 其余字段为 `in: "query"`、写方法请求体自动剥除路径参数，函数文档注释自动写入 `description` |
| `POST /_rpc/{name}` | 完整保留输入/输出 JSON Schema、自定义成功状态码 `status`、声明的业务错误码 `errors = [..]`，流式契约标注 `text/event-stream` 与 `x-kxed-stream` |
| 错误与安全定义 | 自动为带入参契约关联 `422`、为非 `public` 契约关联 `401`（均指向统一的 `#/components/schemas/AppErr`）；`public` 契约自动标 `security: []` |
| `/asyncapi.json` | 每个带 `topic` 的 `#[subscription]` 自动生成一个 AsyncAPI 3 Channel，完整标注事件元素 Schema、投递等级 `x-kxed-delivery`（`ordered`/`lossy`/`reliable`）与支持的传输层 |

### 合入原生 HTTP 路由

少数直接操作底层 HTTP 的原生 Axum 路由，可在所在模块引入 `use kxed::plugins::openapi::{routes, utoipa};`，标注 `#[utoipa::path]` 后通过 `router.api(routes!(..))` 在同一处完成路由挂载与文档合并：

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

- **框架内置 Schema 类型**：`Collection<T>`、`PageQuery`、`CursorQuery` 与 `AppErr` 均已内置 `ToSchema` / `IntoParams`，可直接在 `#[utoipa::path]` 中引用。
- **同路径合并与全局安全方案**：一次 `routes!(a, b)` 调用内的多个 handler 必须属于同一路径（如同一资源的 `GET` 与 `POST`），不同路径请分多次调用 `router.api(routes!(..))`；全局 Bearer / Cookie 安全方案可通过 `#[derive(utoipa::OpenApi)]` 定义后传给 `OpenApiPlugin::new().with_document(ApiDoc::openapi())`。

## Config

| key | default | contract |
| --- | --- | --- |
| `openapi.path` | `/openapi.json` | OpenAPI JSON 挂载路径（`/` 开头无尾 `/`，禁止占用 `/healthz`、`/readyz`、`/metrics`） |
| `openapi.docs_path` | 不设 | 显式设置后挂载离线同源 Scalar API 参考页（同时占用 `<docs_path>/init.js` 与 `scalar.js`，自带严格 `script-src 'self'` CSP） |
| `openapi.title` | `API` | 文档 `info.title`（非空） |
| `openapi.version` | `1.0.0` | 文档 `info.version` 接口版本号（非空） |

## 规范校验（Lint）

仓库内置 [`crates/plugins/src/openapi`](../src/openapi) 规则集，业务工程可在本地校验导出的文档规范性：

```bash
npx --yes @redocly/cli@2.82.0 lint --config crates/plugins/src/openapi openapi.json
```
