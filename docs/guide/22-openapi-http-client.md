# 分页、OpenAPI 与外部 HTTP

对外 Procedure 挂上 `OpenApiPlugin` 后自动收录进 `/openapi.json`，手写原生 HTTP 路由时才需加文档注解。本篇实现分页列表、OpenAPI 文档导出、带重试的出站 HTTP 调用以及零网络 `HttpFake` 单测。

## 编写分页、文档与出站接口

工程基础见 [第一个应用](01-start.md) 与 [HTTP 路由](18-http.md)，Procedure 自动文档见 [Procedure](02-procedures.md)。

第 1 步，新建 `Cargo.toml`，启用 `openapi`、`http-client` 及测试替身所需的 `testing` 特性：

```toml
[package]
name = "guide-openapi-http-client"
version = "0.0.11-alpha"
edition = "2024"
rust-version = "1.98.1"

[dependencies]
kxed = { version = "0.0.11-alpha", features = ["openapi", "http-client"] }

[dev-dependencies]
kxed = { version = "0.0.11-alpha", features = ["openapi", "http-client", "testing"] }
```

第 2 步，新建 `config/openapi.toml`，设置导出文档标题：

```toml
title = "Books API"
```

第 3 步，新建 `src/tests.rs`，用 `HttpFake` 拦截对外部汇率接口的请求并断言返回值与出站记录（无需访问真实外网）：

```rust
use kxed::plugins::http_client::{FakeResponse, HttpFake, Method};
use kxed::testing::TestApp;

#[kxed::tokio::test]
async fn rate_reads_from_http_fake() {
    let fake = HttpFake::new().route(Method::GET, "https://api.example.com/*", |_| {
        FakeResponse::json(&kxed::serde_json::json!({ "usd": 7.1 }))
    });
    let app = TestApp::start(crate::app().provide(fake.clone())).await.unwrap();
    app.get("/rate")
        .await
        .assert_status(200)
        .assert_json_path("/usd", 7.1);
    fake.assert_sent(|sent| sent.is(Method::GET, "https://api.example.com/rate"));
    app.shutdown().await.unwrap();
}
```

第 4 步，组装分页接口 `/books`、出站汇率接口 `/rate` 与 `OpenApiPlugin`，写 `src/main.rs`：

```rust
#[cfg(test)]
mod tests;

use kxed::plugins::http_client::HttpClientPlugin;
use kxed::plugins::openapi::{routes, utoipa, OpenApiPlugin};
use kxed::prelude::*;
use std::time::Duration;

const BOOKS: [&str; 5] = ["Beloved", "Dune", "Emma", "Ulysses", "Walden"];

#[derive(Deserialize, Serialize, ToSchema)]
struct Rate {
    usd: f64,
}

/// 方法、路径、参数与响应在宏里声明一次，路由与文档共用。
#[utoipa::path(get, path = "/books", params(PageQuery), responses(
    (status = 200, body = Collection<String>),
    (status = 400, body = AppErr),
))]
async fn books(page: PageQuery) -> Result<Collection<String>, AppErr> {
    let rows = BOOKS
        .iter()
        .skip(page.offset() as usize)
        .take(page.per_page() as usize)
        .map(|s| (*s).to_owned())
        .collect();
    Ok(Collection::paged(rows, BOOKS.len() as u64, &page))
}

#[utoipa::path(get, path = "/rate", responses(
    (status = 200, body = Rate),
    (status = 502, body = AppErr),
))]
async fn rate(ctx: AppCtx) -> Result<Json<Rate>, AppErr> {
    let body: Rate = ctx
        .http()?
        .get("https://api.example.com/rate")
        .retry(3, Duration::from_millis(200))
        .receive_json()
        .await?;
    Ok(Json(body))
}

pub(crate) fn app() -> App {
    App::new()
        .plugin(OpenApiPlugin::new())
        .plugin(HttpClientPlugin::new())
        .routes(|router| {
            router.api(routes!(books));
            router.api(routes!(rate));
        })
}

#[kxed::main]
async fn main() -> kxed::Result<()> {
    app().run().await
}
```

## 验证

运行 `cargo test` 会通过 `HttpFake` 离网测通 `/rate` 接口。接着启动 `cargo run`，另开终端验证列表分页、越界页大小拦截与 OpenAPI 文档输出：

```bash exec
curl --fail --silent 'http://127.0.0.1:8080/books?page=2&per_page=2'; echo
curl --silent --output /dev/null --write-out '%{http_code}\n' 'http://127.0.0.1:8080/books?per_page=500'
curl --fail --silent http://127.0.0.1:8080/openapi.json | grep -o '"title":"Books API"'
curl --fail --silent http://127.0.0.1:8080/openapi.json | grep -o '"/books"'
curl --fail --silent http://127.0.0.1:8080/openapi.json | grep -o '"/rate"'
```

预期输出：

```text output
{"data":["Emma","Ulysses"],"meta":{"page":2,"per_page":2,"total":5,"last_page":3},"links":{"first":"/books?per_page=2&page=1","last":"/books?per_page=2&page=3","prev":"/books?per_page=2&page=1","next":"/books?per_page=2&page=3"}}
400
"title":"Books API"
"/books"
"/rate"
```

- 第 1 行返回标准 `data`、`meta`、`links` 分页结构，翻页链接自动保留 `per_page=2`。
- 第 2 行 `per_page=500` 超出单页上限 `100` 返回 `400`；后 3 行验证 `/openapi.json` 收录了文档标题和两条原生路由。

## 列表分页

框架内置页码分页与游标分页两种响应包装（字段合同见 [SPEC 能力边界](../SPEC.md#11-能力边界)）：

| 分页方式 | 提取器与查询参数 | 构造方法 | 适用场景 |
| --- | --- | --- | --- |
| 页码分页 | `PageQuery`（`?page=2&per_page=20`，默认 15、上限 100） | `Collection::paged(rows, total, &page)` | 需要展示总条数与任意跳页的管理列表 |
| 游标分页 | `CursorQuery`（`?after=<游标>&limit=20`，上限 100） | `Collection::cursored(..)` | 深翻页性能敏感的无限滚动流 |

- **非法参数与数据库衔接**：越界或非整数分页参数统一返回 `400` `invalid_page` 并指出 `parameter`；SeaORM 查询可直接链式调用 `.paginate_json(&db, &page)`（见 [关系数据库](05-database.md#增删改查与分页)）。

## OpenAPI 文档

- **Procedure 免注解收录**：对外 `#[query]`、`#[mutation]`、`#[subscription]` 自动进入 `/openapi.json`，路径参数、查询参数与成功状态码全部自动推导。
- **原生路由分组规则**：`router.api(routes!(..))` 放在 `router.group("/v1", ..)` 内会自动继承前缀；单次 `routes!(..)` 只接受同一路径下的不同方法（如 `routes!(show, update, destroy)`），不同路径须拆成多次 `router.api(..)`。
- **自定义类型与调试页**：业务结构体派生 `prelude` 导出的 `ToSchema`（见 [openapi README](../../crates/plugins/docs/OPENAPI.md)）；配置 `openapi.docs_path` 可启用 Scalar 在线调试页（接入 `AuthPlugin` 时需将其加入 `auth.anonymous_paths`）。

## 调用第三方 HTTP API

通过 `ctx.http()?` 可在 handler、Task 与 durable 订阅里安全调用外部服务（完整用法见 [http-client README](../../crates/plugins/docs/HTTP-CLIENT.md)）：

- **超时、链路与安全重试**：自动继承当前请求或任务的剩余截止时间并透传 `x-request-id` 与 `traceparent`；`.retry(attempts, backoff)` 默认只重发确定未执行故障与幂等方法（`GET`/`HEAD`/`PUT`/`DELETE`），带幂等键的 `POST`/`PATCH` 显式加 `.idempotent()` 才会对超时重发。
- **防 SSRF 保护**：默认只跟随同源重定向；当请求 URL 来自用户输入时，链式调 `ctx.http()?.only_public_targets()` 在 DNS 解析层阻断回环、内网与云元数据地址（命中返 `422` `http_client_private_target_denied`）。
- **单测替身 `HttpFake`**：通过 `app.provide(fake.clone())` 注入后，`ctx.http()?` 自动命中内存桩路由；未匹配的意外请求直接返 `500` `http_client_fake_route_not_found`，防止单测误打真实外网。

## 常见排错

| 现象 | 原因 | 解决方法 |
| --- | --- | --- |
| `routes!(a, b)` 编译报路径冲突 | 单次 `routes!` 宏只接受同一路径下的不同 HTTP 方法 | 不同 URL 路径的 handler 拆成多次 `router.api(routes!(..))` 注册 |
| 访问 `/openapi.json` 或文档页返回 `401` | `AuthPlugin` 默认要求登录拦截了文档路由 | 将 `/openapi.json` 与 `openapi.docs_path` 加入 `auth.anonymous_paths` |
| `ctx.http()` 返回 `422` `http_client_private_target_denied` | 启用了 `.only_public_targets()` 但目标解析到内网或回环地址 | 调用自有内网服务不加该检查，仅对用户输入 URL 开启 |
| 单测返回 `500` `http_client_fake_route_not_found` | 注入 `HttpFake` 后发起了未注册桩路由的请求 | 按实际请求方法与路径模板补上 `fake.route(..)` |

## 参考

- [openapi README](../../crates/plugins/docs/OPENAPI.md)：OpenAPI 配置项、AsyncAPI 与 Scalar 调试页
- [http-client README](../../crates/plugins/docs/HTTP-CLIENT.md)：失败分类、状态码映射与 `HttpFake` 故障注入
- [账户注册与登录接口](08-accounts.md)：基于内建账户表定制 JSON 注册、登录与两步验证路由
