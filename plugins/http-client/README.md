# kxed-plugin-http-client

`kxed-plugin-http-client` 是官方出站 HTTP 客户端 plugin：start 时按 `http_client.*` 建一个共享连接池放进 AppState，handler、Task 与 durable 订阅里用 `ctx.http()?` 调第三方 API。失败按 `CallFailure` 分类，重试只在可重发的结局上进行，每次尝试的期限受 handler 期限或 Task 期限的剩余时间约束，并带上 `x-request-id` 与 `traceparent`。`testing` feature 带 `HttpFake`，测试里不起网络服务也能断言发出的请求。

```toml
[dependencies]
kxed-core = { git = "https://github.com/StringKe/kxed.git" }
kxed-plugin-http-client = { git = "https://github.com/StringKe/kxed.git" }

[dev-dependencies]
kxed-plugin-http-client = { git = "https://github.com/StringKe/kxed.git", features = ["testing"] }
```

kxed 还没有发布到 crates.io，依赖写成 git 依赖，写法见[仓库 README 快速开始](../../README.md#快速开始)。

应用可以直接把 `HttpClientPlugin::new()` 注册到 `kxed-core` lifecycle，也可以启用 `kxed` 的 `http-client` feature 后使用 `kxed::plugins::http_client`，`AppCtxHttp` 随 `kxed::prelude` 引入。本文代码按直接依赖写；只依赖 `kxed` 时写 `use kxed::plugins::http_client::HttpClientPlugin;`，测试里写 `use kxed::plugins::http_client::{FakeResponse, HttpFake, Method};` 并在 `[dev-dependencies]` 的 `kxed` 上开 `testing`，换算规则见[官方插件总表的经 facade 使用](../README.md#经-facade-使用)。可运行的应用与测试是 [full-backend 示例](../../examples/full-backend/README.md#分页列表对象级授权与出站-http) 的 `GET /rates/usd`。

## 用法

`ctx.http()?` 返回绑定当前请求的 `HttpClient`，`get`、`post`、`put`、`patch`、`delete`、`head` 或 `request(method, url)` 开始一个请求，链上设置 header、query 与请求体，最后用下面三个方法之一发出：

| 方法 | 结果 |
| --- | --- |
| `.receive_json::<T>()` | 要求 2xx，按 JSON 解析回包；其余状态（含没有跟随的 3xx）返回 `HttpClientError::Status` |
| `.receive_text()` | 要求 2xx，返回文本回包 |
| `.send()` | 任何状态码都返回 `HttpResponse`，只有请求没能完成时返回错误；之后可调用 `error_for_status()` 或 `json::<T>()` |

请求体用 `json(&value)`、`form(&value)` 或 `body(bytes)` 设置，认证用 `with_token(token)` 或 `with_basic_auth(user, password)`，与测试请求 `TestRequest` 同名；回包用 `receive_*` 或 `send()` 取得，`receive_json::<T>()` 接收 JSON。`HttpResponse::json::<T>()` 只解析已经收到的回包，不检查状态码。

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
        .with_token("sk_live_example")
        .header("idempotency-key", order_id)
        .idempotent()
        .json(&Charge { order_id, amount: 4200 })
        .timeout(Duration::from_secs(5))
        .retry(3, Duration::from_millis(200))
        .receive_json()
        .await?;
    Ok(receipt.id)
}
```

回包整读进内存，上限是 `MAX_RESPONSE_BYTES`（16 MiB）。2xx 回包超过上限时返回 `HttpClientError::TooLarge`；其余状态的回包截到上限，结局照常按状态码分类；更大的文件让对方写进对象存储，或用签名 URL 直传，不经过本进程。

本进程同时在途的出站请求不超过 `http_client.max_in_flight`（缺省 128），正在读入的回包字节合计不超过 `http_client.max_in_flight_response_bytes`（缺省 256MiB，至少是单个回包上限 16MiB）。声明了 `Content-Length` 的回包在读正文前一次取足预算，没声明的按到达的块逐块取，读完归还；预算在本次尝试的期限内等不到时返回 `HttpClientError::Timeout`（504 `http_client_timeout`，请求已发出，按 `Indeterminate` 处理）。读完的回包交给调用方后不再计入，handler 长时间持有大回包时内存按应用自己的持有量估算。名额占满时后来的请求在本次尝试的期限内排队，等不到返回 `HttpClientError::Busy`，请求没有发出，按 `NotExecuted` 重试或转 503。名额在回包读完后归还，重试之间的退避不占名额。上限按进程计，N>1 时每个进程各有一份，集群总在途数是进程数乘以它。

## 重定向与 SSRF

客户端只在同一 origin（scheme、host、port 都相同）内跟随重定向，另外放行同一 host 从 `http` 升到 `https` 默认端口，一条链至多跟随 10 次。跨 origin 的 3xx 不跟随，`send()` 原样返回它（`header("location")` 读目标），`receive_json` 与 `receive_text` 返回 `HttpClientError::Status`。上游因此不能先回一个公网地址、再 302 到内网或云元数据地址。

缺省不检查目标地址：本地开发常连 `localhost`，服务之间也常走内网地址，这与 Laravel `Http` 的缺省一致。URL 来自用户输入时（webhook 回调地址、头像或链接预览抓取），攻击者可以直接填 `http://169.254.169.254/`、内网管理端口，或一个解析到内网的域名，这时用 `only_public_targets()` 发出：

```rust
use kxed_core::{AppCtx, AppErr};
use kxed_plugin_http_client::AppCtxHttp;

async fn preview(ctx: AppCtx, url: &str) -> Result<String, AppErr> {
    Ok(ctx.http()?.only_public_targets().get(url).receive_text().await?)
}
```

- 域名在建连用的 DNS resolver 里判定，解析结果就是连接用的地址，两次解析之间改指内网的 DNS 记录（DNS rebinding）无效；`https` 仍按域名校验证书。解析结果里有一个地址不是公网就整体拒绝。
- IP 字面量（含 `http://2130706433/` 这类整数写法与 `[::ffff:127.0.0.1]`）在发出前判定。
- 拒绝的段以 IANA special-purpose 地址表里不可全局路由的条目为准：回环、私网、链路本地（含 `169.254.169.254` 元数据地址）、ULA、CGNAT `100.64.0.0/10`（含阿里云元数据 `100.100.100.200`）、`0.0.0.0/8`、`192.0.0.0/24`、文档段（`192.0.2.0/24`、`198.51.100.0/24`、`203.0.113.0/24`、`2001:db8::/32`、`3fff::/20`）、基准测试段 `198.18.0.0/15`、保留段 `240.0.0.0/4`（含广播）、多播、`100::/64`、`2001::/23`（含 Teredo `2001::/32`）、本地 NAT64 `64:ff9b:1::/48`、SRv6 `5f00::/16`、废弃的 IPv4 兼容 `::/96`（含 `::1` 与 `::`）与站点本地 `fec0::/10`。
- IPv4 映射（`::ffff:0:0/96`）、NAT64 `64:ff9b::/96` 与 6to4 `2002::/16` 按内嵌的 IPv4 判定，`::ffff:8.8.8.8` 放行，`::ffff:127.0.0.1` 拒绝。
- 被拒时返回 `HttpClientError::PrivateTarget`，请求没有发出，不重试，转 422 `http_client_private_target_denied`。
- 只放行公网的请求不经过 `HTTP_PROXY` 等环境变量代理，直接连接目标：经代理时 resolver 只看到代理地址，判定不了目标。
- 重定向仍只在同一 origin 内跟随，每一跳新建的连接重新解析并判定。

整个进程只调用第三方公网 API 时，设 `http_client.only_public_targets = true`，`ctx.http()` 的全部请求都按同一套规则过滤：没有显式调用 `only_public_targets()` 的请求被拒时返回 `HttpClientError::PrivateUpstream`，转 500 `http_client_private_upstream_denied`，因为这时多半是配置里写的上游或服务间调用解析到了内网，是部署问题；内网调用多的进程不要打开它。打开它之后，URL 来自用户输入的调用仍显式写 `only_public_targets()`，被拒时得到 422，客户端据此区分两种来源。另外：

- host 能按业务白名单或可信域名后缀比较时（支付、短信回调），先比较 host 再发出，比地址过滤更严。
- 抓取放到 Task 里执行，用 `.timeout(..)` 缩短期限，回包上限沿用 16 MiB 或在应用侧更早截断。
- 跨 origin 的跳转需要继续时，对 `location` 重复上面的检查，再用 `only_public_targets()` 发一次请求。

## 失败分类与状态码

`HttpClientError` 实现 `CallFailure`，handler 里 `?` 转成 `AppErr` 时按下表给状态码与 code。响应体只有固定文案，上游地址只写进 `warn` 日志与 `Display`，日志里的地址只到 host 与路径模板，不含 query：32 字节以内、被 `-`、`_`、`.` 分开的每个词都像英文词的小写词段（不超过 15 个字母，5 个字母以上的词至少五分之一是元音、连续辅音不超过 4 个，`y` 计作元音），20 位以内的数字 id，与 8 字节以内、字母与数字只切换一次的 `v1`、`sha256` 这类短段原样保留；其余路径段只记长度，例如 `POST hooks.slack.com/services/{9 bytes}/{9 bytes}/{24 bytes}`。webhook 路径里的令牌多是长串、大小写混合或字母数字交错，`qwhzkfmrtpxbnlvd`、`abcdefghijklmno-pqrstuvwxyzabcd` 与字母和数字多次交错的十六进制串都按令牌处理，`getUser` 这类驼峰段同样只记长度。这是按词形的判定，碰巧像英文词的全小写令牌段仍会原样进日志，`deadbeef` 这类全字母、`20251021` 这类全数字与字母数字只切换一次的 8 字节以内十六进制串也会原样保留，上游允许时把令牌放在 header 或请求体里。

| 结局 | 变体 | 分类 | 状态码 | code |
| --- | --- | --- | --- | --- |
| DNS、建连或 TLS 握手失败 | `Connect` | `NotExecuted` | 503 | `http_client_unavailable` |
| 发出前 `AppCtx::deadline()` 已用完 | `DeadlineExceeded` | `NotExecuted` | 503 | `http_client_deadline_exceeded` |
| 在途请求已达 `max_in_flight`，本次尝试的期限内没等到名额 | `Busy` | `NotExecuted` | 503 | `http_client_busy` |
| 对方回 503 或 408 | `Status` | `NotExecuted` | 503 | `http_client_unavailable` |
| 对方回 429 | `Status` | `NotExecuted` | 503，带对方的 `Retry-After` | `http_client_rate_limited` |
| 发出后超时，含读回包时等不到 `max_in_flight_response_bytes` 预算 | `Timeout` | `Indeterminate` | 504 | `http_client_timeout` |
| 发出后连接中断或回包读取失败 | `Transfer` | `Indeterminate` | 502 | `http_client_transfer_failed` |
| 对方回其余 5xx | `Status` | `Indeterminate` | 502 | `http_client_server_error` |
| 对方回其余 4xx（含 401、403、404），或 `receive_*` 收到没有跟随的 3xx | `Status` | `Settled` | 502 | `http_client_rejected` |
| 2xx 回包超过上限 | `TooLarge` | `Settled`，已执行 | 502 | `http_client_response_too_large` |
| 2xx 回包不是期望的 JSON | `Decode` | `Settled`，已执行 | 502 | `http_client_invalid_response` |
| 非 2xx 回包被 `json()` 解析失败 | `Decode`（带该回包的状态码） | 按同一状态的 `Status` 分类：4xx `Settled` 且未执行，5xx 同 `Status` | 同对应的 `Status`，不带对方的 `Retry-After` | `http_client_invalid_response` |
| URL、header 或请求体不合法 | `InvalidRequest` | `Settled` | 500 | `http_client_invalid_request` |
| 经 `only_public_targets()` 发出、目标不是公网地址 | `PrivateTarget` | `Settled`，未发出 | 422 | `http_client_private_target_denied` |
| 只由 `http_client.only_public_targets` 过滤、目标不是公网地址 | `PrivateUpstream` | `Settled`，未发出 | 500 | `http_client_private_upstream_denied` |
| 测试里 `HttpFake` 没有路由匹配 | `Stray` | `Settled` | 500 | `http_client_fake_route_not_found` |

`PrivateTarget` 转 422：显式调用 `only_public_targets()` 说明 URL 来自用户提交，被拒说明提交的值不可用。`PrivateUpstream` 转 500：只由全局开关拒绝的请求没有声明 URL 来自用户，多半是配置的上游解析到了内网，排查时按 code `http_client_private_upstream_denied` 与 `warn` 日志里的 host 定位。上游的 4xx 是本服务调用第三方失败，不是调用方的请求有错，所以统一转 502，前端不会把上游的 401 当成自己未登录。`HttpClientError::status()` 与 `response()` 取回上游的状态码与回包，要按上游的错误体分支（例如把 422 转成自己的字段错误）时在 `?` 之前处理。`Decode` 的原因只有错误类别与行列，不带上游字段值。调用放进带死信的 Task 或 durable 订阅时，同一个分类决定是否重试和是否进死信。

## 重试

缺省只发一次。`.retry(attempts, backoff)` 与 `CallRetry::new(attempts).backoff(backoff)` 是同一规则：`attempts` 含第一次，第 n 次失败后等 `backoff × n` 再发；对方回的 `Retry-After`（秒数或 HTTP 日期，`HttpResponse::retry_after()` 读取）更长时等它，比一次尝试的期限还长时不再重发，留给 Task 级重试。是否重发只看上表的分类：`NotExecuted` 总是重发，`Indeterminate` 只在请求幂等时重发，`Settled` 不重发。GET、HEAD、OPTIONS、PUT、DELETE 按幂等处理；POST 与 PATCH 带幂等键时调用 `.idempotent()`，超时与 5xx 才会重发。重试用完后 `send()` 返回最后一次的回包或错误。

## 期限与传播

每次尝试的期限是 `.timeout(..)` 或 `http_client.timeout`，再与 `AppCtx::deadline()` 的剩余时间取较短者：发出前剩余时间已用完时返回 `DeadlineExceeded`，请求不发出；下一次重试的退避等不完时停止重试，返回最后一次的结果。HTTP handler 的截止时刻是准入时刻加 `server.http.handler_timeout`，Task 与 durable 订阅是提交时的 `.deadline(..)` 或 `.timeout(..)`，没有期限的上下文（Cron 之外未设期限的 Task、lifecycle）按配置期限发出。

请求带上当前请求的 `x-request-id`；启用 telemetry 时带上 W3C `traceparent`，上游的 trace 接到同一条链路。调用方用 `.header(..)` 设置了同名 header 时以调用方为准。

## 配置

| 键 | 缺省 | 范围与含义 |
| --- | --- | --- |
| `http_client.timeout` | `10s` | `10ms` 到 `300s`；一次尝试从建连到读完回包的上限，`.timeout(..)` 按调用覆盖 |
| `http_client.connect_timeout` | `3s` | `10ms` 到 `timeout`；建连（含 DNS 与 TLS 握手）的上限 |
| `http_client.user_agent` | `kxed/` 加 crate 版本 | 非空的合法 header 文本 |
| `http_client.max_in_flight` | `128` | `1` 到 `65536`；本进程同时在途的出站请求上限，含读回包的时间 |
| `http_client.max_in_flight_response_bytes` | `268435456`（256MiB） | `16777216`（16MiB）到 `68719476736`（64GiB）；本进程正在读入的回包字节合计上限 |
| `http_client.only_public_targets` | `false` | `true` 时全部请求只发往公网地址，没有显式 `only_public_targets()` 的请求被拒时是 500 `http_client_private_upstream_denied`，见[重定向与 SSRF](#重定向与-ssrf) |

环境变量写作 `KXED__HTTP_CLIENT__TIMEOUT=5s`。取值越界、键名拼错、`only_public_targets` 不是 bool 或 `user_agent` 不是合法 header 文本时，`config check` 与启动给出同一个配置错误。

## 测试

启用 `testing` feature 后，`HttpFake` 按方法与 URL 模式回固定回包，并记录每一次发出（重试的每一次各一条）。URL 模式与完整 URL（含 query）比较，`*` 匹配任意字符。没有路由匹配的请求返回 `HttpClientError::Stray`，测试不会碰到真实网络；只替换部分上游、其余要连本机测试服务时调用 `allow_stray()`。`only_public_targets()` 与 `http_client.only_public_targets` 下，命中路由的请求直接拿到 fake 回包，不判定地址；`allow_stray()` 放出去的请求照常判定，指向本机测试服务的会返回 `HttpClientError::PrivateTarget` 或 `PrivateUpstream`。

直接接收 `HttpClient` 的 service 用 `HttpClient::fake(&fake)` 构造：

```rust
use kxed_plugin_http_client::{FakeResponse, HttpClient, HttpFake, Method};
use serde_json::{json, Value};

async fn reads_the_rate_from_the_fake() {
    let fake = HttpFake::new()
        .route(Method::GET, "https://api.example.com/*", |_| FakeResponse::json(&json!({ "usd": 7.1 })));
    let rate: Value = HttpClient::fake(&fake).get("https://api.example.com/rate").receive_json().await.unwrap();
    assert_eq!(rate["usd"], 7.1);
    fake.assert_sent(|sent| sent.is(Method::GET, "https://api.example.com/rate"));
}
```

经 `ctx.http()` 调用的代码把 fake 放进 AppState：`HttpClientPlugin` 在 start 时发现 AppState 里有 `HttpFake` 就让请求先经过它。应用测试写 `App::provide(fake.clone())`，handler 里的 `ctx.http()` 同样经过它（facade 用例 `crates/kxed/tests/integration/http_client_outbound.rs`）；plugin 测试写 `PluginHarness::state(fake.clone())`：

```rust
use kxed_core::testing::PluginHarness;
use kxed_core::AppCtx;
use kxed_plugin_http_client::{AppCtxHttp, FakeResponse, HttpClientPlugin, HttpFake, Method};

async fn the_handler_path_uses_the_fake() {
    let fake = HttpFake::new()
        .route(Method::POST, "https://sms.example.com/send", |_| FakeResponse::text("queued").with_status(202));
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
