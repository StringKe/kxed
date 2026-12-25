# 分页、OpenAPI 与外部 HTTP

提供带分页的书目接口并导出 OpenAPI 文档。用 `HttpFake` 测试汇率查询，无需访问外部服务。

## 编写分页、文档与出站接口

新建 `Cargo.toml`。

```toml
[package]
name = "guide-openapi-http-client"
version = "0.0.19-alpha"
edition = "2024"
rust-version = "1.101.0"

[dependencies]
kxed = { version = "0.0.19-alpha", features = ["openapi", "http-client"] }

[dev-dependencies]
kxed = { version = "0.0.19-alpha", features = ["openapi", "http-client", "testing"] }
```

新建 `config/openapi.toml`，设置导出文档标题。

```toml
title = "Books API"
```

新建 `src/tests.rs`。测试向同一应用注入 `HttpFake`，检查 `/rate` 返回值和它向上游发送的请求。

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

执行 `cargo test`，确认 `tests::rate_reads_from_http_fake` 通过。测试时上游响应固定为 `{"usd":7.1}`。再运行 `cargo run`，另开终端检查分页和 OpenAPI。普通启动不会注入测试替身，以下命令只读 `/rate` 的文档，不会访问示例域名。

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

第二页跳过前两本书，得到 `Emma` 和 `Ulysses`。总共 5 本书，每页 2 本，最后一页是第 3 页。沿 `links.next` 再请求一次，应只剩 `Walden`。如果出现重复或遗漏，先核对偏移量和排序，再核对 `total` 是否用了全量记录数。

`per_page=500` 在解析查询参数时就会被拒绝，返回 400。其余三行分别确认文档标题和两条路径。若要检查客户端能否据此构造请求，还应在 `/openapi.json` 中查看 `/books` 的 GET 参数和成功响应结构。

## 列表分页

换成数据库查询时，页码分页和游标分页都需要稳定的顺序。同一时间戳可能对应多行，可再按唯一主键排序。参数和响应结构见[分页参考](../../crates/core/src/handler/pagination/README.md)。

| 分页方式 | 提取器与查询参数 | 构造方法 | 适用场景 |
| --- | --- | --- | --- |
| 页码分页 | `PageQuery`（`?page=2&per_page=20`，默认 15、上限 100） | `Collection::paged(rows, total, &page)` | 需要展示总条数与任意跳页的管理列表 |
| 游标分页 | `CursorQuery`（`?after=<游标>&limit=20`，上限 100） | `Collection::cursored(..)` | 深翻页性能敏感的无限滚动流 |

## OpenAPI 文档

对外 Procedure 会自动收录。手写路由用 `router.api(routes!(..))` 同时注册路由和文档。若业务请求成功而文档里缺少路径，检查是否只调用了普通 `router.route`。需要交互式页面时，再在 `openapi.toml` 设置 `docs_path`。

## 调用第三方 HTTP API

示例的匹配规则允许 `https://api.example.com/*`。只检查 `7.1` 无法发现请求误发到同一域名下的其他路径，所以测试还调用了 `assert_sent`，确认至少有一条记录是发给 `/rate` 的 GET 请求。要检查成功路径没有多发，可以再用 `fake.assert_sent_count(1)`。[请求记录](../../crates/plugins/src/http_client/fake/mod.rs)会分别统计每一次重试。

接入真实上游时，把示例域名替换为受信任的服务地址，按上游协议核对 `Rate` 的字段和错误响应。若 URL 来自用户输入，使用 `.only_public_targets()` 限制目标。见[HTTP 客户端](../../crates/plugins/docs/HTTP-CLIENT.md)。

小型上游响应可以在 `get` 后加 `.max_response_bytes(64 * 1024)`。收到 `TooLarge` 表示成功响应已传完但超过 64 KiB。收到 `Transfer` 表示传输中断。需要跳过错误正文时，见[响应体限制](../../crates/plugins/docs/HTTP-CLIENT.md)。

### 限制重试次数

示例的 `.retry(3, Duration::from_millis(200))` 最多尝试三次，含第一次请求。连接失败以及 `408`、`429`、`503` 可以触发重试。超时和其余 `5xx` 还要求请求具备幂等性。调用上游写接口时，要先约定幂等键并确认上游会去重。

传输层也可能自行重发，例如 HTTP/2 对端返回 `REFUSED_STREAM`。需要关闭该行为时，设置 `.protocol_retry(ProtocolRetryPolicy::Never)`。若应用层也只允许一次尝试，还需去掉 `.retry(3, …)` 或把次数改为 `1`。详见[出站 HTTP](../../crates/plugins/docs/HTTP-CLIENT.md)。

## 常见排错

| 现象 | 原因 | 解决方法 |
| --- | --- | --- |
| `routes!(a, b)` 编译报路径冲突 | 单次 `routes!` 宏只接受同一路径下的不同 HTTP 方法 | 不同 URL 路径的 handler 拆成多次 `router.api(routes!(..))` 注册 |
| 访问 `/openapi.json` 或文档页返回 `401` | `AuthPlugin` 默认要求登录拦截了文档路由 | 使用有权账号登录，仅在需要公开文档时允许匿名访问 |
| 发起请求时报 422 `http_client_private_target_denied` | 开启了 `.only_public_targets()`，目标解析到内网或回环地址 | 核对目标地址和解析结果。需要调用内部服务时使用受控的固定地址，与用户提交的 URL 分开处理 |
| 单测返回 `500` `http_client_fake_route_not_found` | 注入 `HttpFake` 后发起了未注册桩路由的请求 | 按实际请求方法与路径模板补上 `fake.route(..)` |

继续阅读 [openapi README](../../crates/plugins/docs/OPENAPI.md)、[http-client README](../../crates/plugins/docs/HTTP-CLIENT.md)。
