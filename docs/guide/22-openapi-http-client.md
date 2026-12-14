# 分页、OpenAPI 与外部 HTTP

提供带分页的书目接口并导出 OpenAPI 文档。用 `HttpFake` 测试汇率查询，无需访问外部服务。

## 编写分页、文档与出站接口

新建 `Cargo.toml`。

```toml
[package]
name = "guide-openapi-http-client"
version = "0.0.19-alpha"
edition = "2024"
rust-version = "1.98.1"

[dependencies]
kxed = { version = "0.0.19-alpha", features = ["openapi", "http-client"] }

[dev-dependencies]
kxed = { version = "0.0.19-alpha", features = ["openapi", "http-client", "testing"] }
```

新建 `config/openapi.toml`，设置导出文档标题。

```toml
title = "Books API"
```

新建 `src/tests.rs`，用 `HttpFake` 拦截对外部汇率接口的请求并断言返回值与出站记录（无需访问真实外网）。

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

新建 `src/main.rs`，组装分页接口 `/books`、出站汇率接口 `/rate` 与 `OpenApiPlugin`。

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

执行 `cargo test` 验证汇率接口。再运行 `cargo run`，另开终端检查分页与 OpenAPI 文档。

```bash exec
curl --fail --silent 'http://127.0.0.1:8080/books?page=2&per_page=2'; echo
curl --silent --output /dev/null --write-out '%{http_code}\n' 'http://127.0.0.1:8080/books?per_page=500'
curl --fail --silent http://127.0.0.1:8080/openapi.json | grep -o '"title":"Books API"'
curl --fail --silent http://127.0.0.1:8080/openapi.json | grep -o '"/books"'
curl --fail --silent http://127.0.0.1:8080/openapi.json | grep -o '"/rate"'
```

预期输出如下。

```text output
{"data":["Emma","Ulysses"],"meta":{"page":2,"per_page":2,"total":5,"last_page":3},"links":{"first":"/books?per_page=2&page=1","last":"/books?per_page=2&page=3","prev":"/books?per_page=2&page=1","next":"/books?per_page=2&page=3"}}
400
"title":"Books API"
"/books"
"/rate"
```

`per_page=500` 超过上限，应返回 `400`。核对文档里是否有 `/books`。

## 列表分页

框架内置页码分页与游标分页两种响应包装（字段合同见 [SPEC 能力边界](../reference/SPEC.md#11-能力边界)）：

| 分页方式 | 提取器与查询参数 | 构造方法 | 适用场景 |
| --- | --- | --- | --- |
| 页码分页 | `PageQuery`（`?page=2&per_page=20`，默认 15、上限 100） | `Collection::paged(rows, total, &page)` | 需要展示总条数与任意跳页的管理列表 |
| 游标分页 | `CursorQuery`（`?after=<游标>&limit=20`，上限 100） | `Collection::cursored(..)` | 深翻页性能敏感的无限滚动流 |

## OpenAPI 文档

对外 Procedure 会自动收录。手写路由用 `router.api(routes!(..))`，请求和响应类型派生 `ToSchema`。文档页路径由 `openapi.docs_path` 指定。

## 调用第三方 HTTP API

调用 `ctx.http()?` 发请求。URL 来自用户时使用 `.only_public_targets()`。测试里通过 `HttpFake` 模拟成功和失败响应，见[HTTP 客户端](../../crates/plugins/docs/HTTP-CLIENT.md)。

## 常见排错

| 现象 | 原因 | 解决方法 |
| --- | --- | --- |
| `routes!(a, b)` 编译报路径冲突 | 单次 `routes!` 宏只接受同一路径下的不同 HTTP 方法 | 不同 URL 路径的 handler 拆成多次 `router.api(routes!(..))` 注册 |
| 访问 `/openapi.json` 或文档页返回 `401` | `AuthPlugin` 默认要求登录拦截了文档路由 | 使用有权账号登录，仅在需要公开文档时允许匿名访问 |
| `ctx.http()` 返回 `422` `http_client_private_target_denied` | 启用了 `.only_public_targets()` 但目标解析到内网或回环地址 | 调用自有内网服务不加该检查，仅对用户输入 URL 开启 |
| 单测返回 `500` `http_client_fake_route_not_found` | 注入 `HttpFake` 后发起了未注册桩路由的请求 | 按实际请求方法与路径模板补上 `fake.route(..)` |

继续阅读 [openapi README](../../crates/plugins/docs/OPENAPI.md)、[http-client README](../../crates/plugins/docs/HTTP-CLIENT.md)。
