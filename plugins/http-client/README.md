# kxed-plugin-http-client

`kxed-plugin-http-client` 是官方出站 HTTP 客户端 plugin：start 时按 `http_client.*` 建一个共享连接池放进 AppState，handler、Task 与 durable 订阅里用 `ctx.http()?` 调第三方 API。失败按 `CallFailure` 分类，重试只在可重发的结局上进行，上下文带 deadline 时每次尝试的期限受剩余时间约束，并带上 `x-request-id` 与 `traceparent`。`testing` feature 带 `HttpFake`，测试里不起网络服务也能断言发出的请求。

```toml
[dependencies]
kxed-core = { git = "https://github.com/StringKe/kxed.git" }
kxed-plugin-http-client = { git = "https://github.com/StringKe/kxed.git" }

[dev-dependencies]
kxed-plugin-http-client = { git = "https://github.com/StringKe/kxed.git", features = ["testing"] }
```

kxed 还没有发布到 crates.io，依赖写成 git 依赖，写法见[仓库 README 快速开始](../../README.md#快速开始)。

应用可以直接把 `HttpClientPlugin::new()` 注册到 `kxed-core` lifecycle，也可以启用 `kxed` 的 `http-client` feature 后使用 `kxed::plugins::http_client`，`AppCtxHttp` 随 `kxed::prelude` 引入。

## 用法

`ctx.http()?` 返回绑定当前请求的 `HttpClient`，`get`、`post`、`put`、`patch`、`delete`、`head` 或 `request(method, url)` 开始一个请求，链上设置 header、query 与请求体，最后用下面三个方法之一发出：

| 方法 | 结果 |
| --- | --- |
| `.json::<T>()` | 要求 2xx，按 JSON 解析回包；4xx 与 5xx 返回 `OutboundErr::Status` |
| `.text()` | 要求 2xx，返回文本回包 |
| `.send()` | 任何状态码都返回 `HttpResponse`，只有请求没能完成时返回错误；之后可调用 `error_for_status()` |

```rust
use kxed_core::{AppCtx, AppErr};
use kxed_plugin_http_client::AppCtxHttp;
use serde::{Deserialize, Serialize};
use std::time::Duration;

#[derive(Serialize)]
struct Charge<'a> {
    order_id: &'a str,
    amount: u64,
}

#[derive(Deserialize)]
struct Receipt {
    id: String,
}

async fn charge(ctx: AppCtx, order_id: &str) -> Result<String, AppErr> {
    let receipt: Receipt = ctx
        .http()?
        .post("https://pay.example.com/v1/charges")
        .bearer("sk_live_example")
        .header("idempotency-key", order_id)
        .idempotent()
        .body_json(&Charge { order_id, amount: 4200 })
        .timeout(Duration::from_secs(5))
        .retry(3, Duration::from_millis(200))
        .json()
        .await?;
    Ok(receipt.id)
}
```

请求体用 `body_json`（JSON）、`body_form`（表单）或 `body`（字节）。回包整读进内存，上限是 `MAX_RESPONSE_BYTES`（16 MiB），超过时返回 `OutboundErr::TooLarge`；更大的文件让对方写进对象存储，或用签名 URL 直传，不经过本进程。

## 失败分类与状态码

`OutboundErr` 实现 `CallFailure`，handler 里 `?` 转成 `AppErr` 时按下表给状态码与 code。响应体只有固定文案，上游地址只写进 `warn` 日志与 `Display`，日志里的地址只到 host 与 path，不含 query。

| 结局 | 变体 | 分类 | 状态码 | code |
| --- | --- | --- | --- | --- |
| DNS、建连或 TLS 握手失败 | `Connect` | `NotExecuted` | 503 | `outbound_unavailable` |
| 发出前请求剩余时间已用完 | `DeadlineExceeded` | `NotExecuted` | 503 | `outbound_deadline_exceeded` |
| 对方回 503 | `Status` | `NotExecuted` | 503 | `outbound_unavailable` |
| 发出后超时 | `Timeout` | `Indeterminate` | 504 | `outbound_timeout` |
| 发出后连接中断或回包读取失败 | `Transfer` | `Indeterminate` | 502 | `outbound_transfer_failed` |
| 对方回其余 5xx | `Status` | `Indeterminate` | 502 | `outbound_server_error` |
| 对方回 4xx | `Status` | `Settled` | 原状态码 | `outbound_rejected` |
| 2xx 回包超过上限 | `TooLarge` | `Settled`，已执行 | 502 | `outbound_response_too_large` |
| 2xx 回包不是期望的 JSON | `Decode` | `Settled`，已执行 | 502 | `outbound_invalid_response` |
| URL、header 或请求体不合法 | `InvalidRequest` | `Settled` | 500 | `outbound_invalid_request` |
| `HttpFake::prevent_stray` 后没有路由匹配 | `Stray` | `Settled` | 500 | `outbound_stray_request` |

`OutboundErr::response()` 取回 4xx、5xx 的回包，要按上游的错误体分支时在 `?` 之前处理。调用放进带死信的 Task 或 durable 订阅时，同一个分类决定是否重试和是否进死信。

## 重试

缺省只发一次。`.retry(attempts, backoff)` 与 `CallRetry::new(attempts).backoff(backoff)` 是同一规则：`attempts` 含第一次，第 n 次失败后等 `backoff × n` 再发。是否重发只看上表的分类：`NotExecuted` 总是重发，`Indeterminate` 只在请求幂等时重发，`Settled` 不重发。GET、HEAD、OPTIONS、PUT、DELETE 按幂等处理；POST 与 PATCH 带幂等键时调用 `.idempotent()`，超时与 5xx 才会重发。重试用完后 `send()` 返回最后一次的回包或错误。

## 期限与传播

每次尝试的期限是 `.timeout(..)` 或 `http_client.timeout`。上下文的 `RequestContext` 带 deadline（`RequestContext::with_deadline` 构造）时，再与剩余时间取较短者：发出前剩余时间已用完时返回 `DeadlineExceeded`，请求不发出；下一次重试的退避等不完时停止重试。没有 deadline 的上下文（Task、Cron、lifecycle）按配置期限发出。HTTP handler 超过 `server.http.handler_timeout` 时框架丢弃 handler 的 future，进行中的出站请求随之中止。

请求带上当前请求的 `x-request-id`；启用 telemetry 时带上 W3C `traceparent`，上游的 trace 接到同一条链路。调用方用 `.header(..)` 设置了同名 header 时以调用方为准。

## 配置

```toml
# config/http_client.toml
timeout = "10s"          # 一次尝试从建连到读完回包的上限，10ms 到 300s
connect_timeout = "3s"   # 建连（含 DNS 与 TLS 握手）的上限，不超过 timeout
user_agent = "kxed/0.1.0"
```

环境变量写作 `KXED__HTTP_CLIENT__TIMEOUT=5s`。取值越界、键名拼错或 `user_agent` 不是合法 header 文本时，`config check` 与启动给出同一个配置错误。

## 测试

启用 `testing` feature 后，`HttpFake` 按方法与 URL 模式回固定回包，并记录每一次发出（重试的每一次各一条）。URL 模式与完整 URL（含 query）比较，`*` 匹配任意字符。没有路由匹配的请求照常发到网络，`prevent_stray()` 之后改为返回 `OutboundErr::Stray`。

直接接收 `HttpClient` 的 service 用 `HttpClient::fake(&fake)` 构造：

```rust
use kxed_plugin_http_client::{FakeResponse, HttpClient, HttpFake, Method};
use serde_json::{json, Value};

async fn reads_the_rate_from_the_fake() {
    let fake = HttpFake::new()
        .route(Method::GET, "https://api.example.com/*", |_| FakeResponse::json(&json!({ "usd": 7.1 })))
        .prevent_stray();
    let rate: Value = HttpClient::fake(&fake).get("https://api.example.com/rate").json().await.unwrap();
    assert_eq!(rate["usd"], 7.1);
    fake.assert_sent(|sent| sent.is(Method::GET, "https://api.example.com/rate"));
}
```

经 `ctx.http()` 调用的代码把 fake 放进 AppState：`HttpClientPlugin` 在 start 时发现 AppState 里有 `HttpFake` 就让请求先经过它。应用测试写 `App::provide(fake.clone())`，plugin 测试写 `PluginHarness::state(fake.clone())`：

```rust
use kxed_core::testing::PluginHarness;
use kxed_core::AppCtx;
use kxed_plugin_http_client::{AppCtxHttp, FakeResponse, HttpClientPlugin, HttpFake, Method};

async fn the_handler_path_uses_the_fake() {
    let fake = HttpFake::new()
        .route(Method::POST, "https://sms.example.com/send", |_| FakeResponse::text("queued").with_status(202))
        .prevent_stray();
    let mut running = PluginHarness::new()
        .state(fake.clone())
        .plugin(HttpClientPlugin::new())
        .boot()
        .await
        .unwrap();
    let ctx = AppCtx::new(running.app_state());
    let status = ctx.http().unwrap().post("https://sms.example.com/send").send().await.unwrap().status();
    assert_eq!(status.as_u16(), 202);
    fake.assert_sent_count(1);
    running.shutdown().await.unwrap();
}
```

`FakeResponse::status`、`json`、`text` 给出回包，`with_status` 与 `header` 改写它；`FakeResponse::connect_failure()` 与 `FakeResponse::timeout()` 模拟两种失败，用来测试重试与降级。断言用 `assert_sent`、`assert_not_sent`、`assert_sent_count`、`assert_nothing_sent`，`sent()` 取全部记录，`RecordedRequest` 提供 `method`、`url`、`header`、`body`、`text` 与 `json`。User-Agent 由连接池在发出时补上，不在记录里。
