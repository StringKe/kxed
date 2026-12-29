# 调用外部 HTTP 服务

[官方插件](README.md)

`HttpClient` 复用连接池，按请求或任务的剩余时间限制调用。测试替身 `HttpFake` 需在开发依赖中开启 `testing`。见[调用教程](../../../docs/guide/22-openapi-http-client.md)。

## 快速接入

```toml
[dependencies]
kxed = { git = "https://github.com/StringKe/kxed.git", branch = "main", features = ["http-client"] }

[dev-dependencies]
kxed = { git = "https://github.com/StringKe/kxed.git", branch = "main", features = ["http-client", "testing"] }
```

以下为默认超时。要覆盖默认值，在 `config` 目录下的 `http_client.toml` 中设置相应字段。

```toml
# config/http_client.toml
timeout = "10s"
connect_timeout = "3s"
```

注册 `HttpClientPlugin`，在 Procedure、任务或事件订阅中调用 `ctx.http()?`。示例假设上游按 `idempotency-key` 去重。域名和令牌为占位值，测试可用 [HttpFake](#单元测试替身httpfake)。

示例直接转发请求中的金额，便于展示 JSON 请求体。实际扣款前要校验订单归属和状态，从服务端订单记录读取金额与币种。

<!-- 不编译：应用侧经 kxed 主包接入示例 -->
```rust,ignore
use kxed::plugins::http_client::HttpClientPlugin;
use kxed::prelude::*;
use std::time::Duration;

#[derive(Serialize, Deserialize, Validate, ToSchema)]
pub struct ChargeReq {
    #[garde(length(min = 1))]
    pub order_id: String,
    #[garde(range(min = 1))]
    pub amount: u64,
}

#[derive(Deserialize, Serialize, ToSchema)]
pub struct Receipt {
    pub id: String,
}

#[mutation(name = "payments.charge", post = "/api/payments/charge")]
pub async fn create_charge(ctx: &AppCtx, input: ChargeReq) -> Result<Receipt, AppErr> {
    ctx.http()?
        .post("https://pay.example.com/v1/charges")
        .with_token("sk_live_example")
        .header("idempotency-key", &input.order_id)
        .idempotent()
        .json(&input)
        .timeout(Duration::from_secs(5))
        .retry(3, Duration::from_millis(200))
        .receive_json()
        .await
        .map_err(Into::into)
}

#[kxed::main]
async fn main() -> kxed::Result<()> {
    App::new()
        .plugin(HttpClientPlugin::new())
        .run()
        .await
}
```

## 请求、重试与测试

### 发起请求、重试与期限继承

| 目标 | 方法 |
| --- | --- |
| 选择请求方法 | `get`、`post`、`put`、`patch`、`delete`、`head` |
| 附认证和参数 | `with_token`、`with_basic_auth`、`header`、`query` |
| 发送 JSON、表单、Multipart 或字节 | `json`、`form`、`multipart`（`MultipartForm`/`MultipartPart`）、`body` |
| 覆盖重定向、代理、协议重试与熔断 | `redirect`（`RedirectPolicy`）、`proxy`、`no_proxy`、`protocol_retry`（`ProtocolRetryPolicy`）、`connect_timeout`、`with_circuit_breaker` |
| 只接受 2xx | `receive_json::<T>()` 解码 JSON，`receive_text()` 返回字符串 |
| 自行检查状态和响应头 | `send()` 返回 `HttpResponse`，包括未跟随的 3xx 和上游错误响应 |

单次响应最多 16 MiB（`MAX_RESPONSE_BYTES`）。请求自动传递 `x-request-id` 和 `traceparent`，调用方显式传入的同名头优先。实例总读取预算另由 `http_client.max_in_flight_response_bytes` 控制。

小文件可以用 `get(url).max_response_bytes(2 * 1024 * 1024).send().await` 限制本次请求保留的正文。该值只会收紧 16 MiB 上限。设为零时，空的成功响应仍可通过。

未设置请求上限时，2xx 超限立即返回 `TooLarge`。显式设置后，超限部分在本次尝试的剩余时间内读完并丢弃。正常结束返回 `TooLarge`，断流返回 `Transfer`，超时返回 `Timeout`。非 2xx 响应保留上限内的前缀。只需状态与响应头时，加 `skip_error_body()` 可跳过非 2xx 正文，包括未跟随的重定向。

上传文件时可用 `MultipartForm::new().text("kind", "report").file("report", "rows.csv", Some("text/csv"), bytes)`，再把表单传给 `multipart(form)`。文件参数接收的是内容字节，编码会把整个表单放入内存。自定义文件名或类型可用 `MultipartPart`。

示例的 `retry(3, Duration::from_millis(200))` 包含首次发送，最多再试两次。第一次等待落在 100 到 200 毫秒之间，第二次落在 200 到 400 毫秒之间。框架在指数退避上加随机抖动，避免大量调用方同时重试，单次退避不超过 30 秒。默认框架只尝试一次。按[失败分类](#失败分类与状态码)决定能否重试。

- `NotExecuted` 包括建连失败和上游 408、429、503，配置重试后可重发。
- `Indeterminate` 包括超时、传输中断和其余 5xx，仅幂等请求重发。GET、HEAD、PUT、DELETE、OPTIONS 和 TRACE 默认幂等。POST、PATCH 需上游支持去重，自行传入幂等键后再调用 `idempotent()`，该方法不生成键。
- `Settled` 不重试。

每次尝试取 `timeout` 和 `ctx.deadline()` 剩余时间中的较小值。若 `Retry-After` 比退避更长，按它等待。超过单次超时或剩余时间不足时停止重试。

### 限制协议重试与内部直连

`retry` 控制应用层尝试次数。底层传输默认使用 `ProtocolRetryPolicy::Default`，遇到 HTTP/2 `REFUSED_STREAM` 等协议事件仍可能重发。若上游要求一次调用只发一次，保留单次尝试，同时关闭协议重试和重定向。

<!-- 不编译：需要应用提供请求上下文、固定的内部地址和请求体。 -->
```rust,ignore
use kxed::plugins::http_client::{ProtocolRetryPolicy, RedirectPolicy};

let response = ctx.http()?.post(endpoint)
    .no_proxy()
    .redirect(RedirectPolicy::None)
    .protocol_retry(ProtocolRetryPolicy::Never)
    .json(&payload)
    .send()
    .await?;
```

`no_proxy()` 只跳过系统代理。超时或断连后仍要按业务标识查询上游结果。JSON-RPC 客户端可直接用 [`with_direct_internal_transport()`](RPC-JSONRPC.md#对接严格单请求服务) 获得上述组合。

### 重定向与 SSRF

处理用户提供的 Webhook 或资源 URL 时，先在客户端调用 `only_public_targets()`。

<!-- 不编译：参考手册片段，需结合完整应用上下文运行 -->
```rust,ignore
use kxed_core::{AppCtx, AppErr};
use kxed_plugins::http_client::AppCtxHttp;

async fn preview(ctx: AppCtx, url: &str) -> Result<String, AppErr> {
    Ok(ctx.http()?.only_public_targets().get(url).receive_text().await?)
}
```

解析结果中只要有一个非公网地址，请求就会失败。客户端用已检查的地址直连，忽略环境代理。显式调用被拒时返回 422，仅全局配置 `http_client.only_public_targets = true` 触发时返回 500。

重定向的每一跳按同一规则判定。域名在建连时检查解析结果。IP 字面量在跟随前检查，IPv6、IPv4 映射地址和十进制等写法按实际指向的地址判断。下一跳被拒时，内网请求不发出，返回的错误类型与首个地址被拒相同，不会重试。没有跟随的 3xx 仍原样返回。

| 选项 | 行为 |
| --- | --- |
| `RedirectPolicy::SameOrigin` | 默认最多跟随 10 跳。对照上一跳检查同源，另外允许同主机默认端口从 HTTP 升级为 HTTPS |
| `RedirectPolicy::None` | 不跟随重定向，使用 `send()` 读取 3xx 与 `Location` |
| `RedirectPolicy::Limited(n)` | 限制跳数，可跨源。处理不可信地址时同时调用 `only_public_targets()`，每一跳都要求公网目标 |
| `proxy(url)` | 指定 HTTP 或 HTTPS 代理。非法地址、同时要求 `no_proxy()` 或仅限公网目标时直接拒绝 |

客户端根据代理地址、是否跳过系统代理、建连超时、重定向、协议重试策略和公网限制复用连接池。切换到 `ProtocolRetryPolicy::Never` 后不会误用默认策略的连接池。参见[连接池选项](../src/http_client/client/pool.rs)和[重定向测试](../tests/http_client/integration/redirect.rs)。

### 出站节流门控与目标级熔断

`OutboundPacer` 在进程内协调多个限额。对同一请求同时检查账号、目标等维度时，用同一个实例调用 `try_acquire`。任一维度需要等待，所有维度都不扣配额。允许短时间排队时用 `wait_turn` 指定最长等待时间。

1. 用 `PacerConstraint` 选择最小间隔、令牌桶或滑动窗口。令牌桶可为前台请求预留配额。
2. 收到 429 时，用 `parse_retry_after` 解析等待时长，再调用 `record_cooldown` 延长冷却并降速。成功后调用 `record_success` 逐步恢复。`calibrate_quota` 只会收紧剩余额度。
3. 一个目标的调用共享 `Arc<TargetCircuitBreaker>`，在请求上调用 `with_circuit_breaker(breaker.clone(), target_key)`。键用于分隔上游，避免把请求编号当作目标键。

熔断器按每次尝试记录结果。5xx、429、建连失败、超时、传输中断和本地繁忙计入失败。默认连续失败 5 次打开 30 秒。半开时至多同时探测 1 次，连续成功 2 次恢复。打开或探测已满时返回 503 `http_client_circuit_unavailable`，并附带 `Retry-After`。可对照[节流与熔断测试](../tests/http_client/integration/pacer_and_custom.rs)。

### 单元测试替身（`HttpFake`）

启用 `testing` 后，给 `HttpFake` 注册预期请求并断言发送记录。未匹配的请求返回 500 `http_client_fake_route_not_found`，不会访问外网。

<!-- 不编译：参考手册片段，需结合完整应用上下文运行 -->
```rust,ignore
use kxed_plugins::http_client::{FakeResponse, HttpClient, HttpFake, Method};
use serde_json::{json, Value};

async fn reads_the_rate_from_the_fake() {
    let fake = HttpFake::new()
        .route(Method::GET, "https://api.example.com/*", |_| FakeResponse::json(&json!({ "usd": 7.1 })));
    let rate: Value = HttpClient::fake(&fake).get("https://api.example.com/rate").receive_json().await.unwrap();
    assert_eq!(rate["usd"], 7.1);
    fake.assert_sent(|sent| sent.is(Method::GET, "https://api.example.com/rate"));
}
```

用 `App::provide(fake.clone())` 或 `PluginHarness::state(fake.clone())` 验证 `ctx.http()?`。下面断言只发送一次且状态是 202。改用 `FakeResponse::timeout()` 或 `connect_failure()` 可检查重试次数。

<!-- 不编译：参考手册片段，需结合完整应用上下文运行 -->
```rust,ignore
use kxed_core::testing::PluginHarness;
use kxed_core::AppCtx;
use kxed_plugins::http_client::{AppCtxHttp, FakeResponse, HttpClientPlugin, HttpFake, Method};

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

## 配置

| 键 | 默认 | 含义 |
| --- | --- | --- |
| `http_client.timeout` | `10s` | 从建连到读完响应的上限，`10ms..=300s`。可用 `.timeout(..)` 覆盖 |
| `http_client.connect_timeout` | `3s` | DNS 解析、TCP 与 TLS 握手上限，范围 `10ms..=timeout` |
| `http_client.user_agent` | `kxed/` 加 crate 版本 | 默认 `User-Agent` 请求头 |
| `http_client.max_in_flight` | `128` | 实例出站并发上限，`1..=65536` |
| `http_client.max_in_flight_response_bytes` | `268435456`（256 MiB） | 实例读取响应体的内存预算，`16 MiB..=64 GiB` |
| `http_client.only_public_targets` | `false` | 全局[限制为公网目标](#重定向与-ssrf) |

## 失败分类与状态码

`HttpClientError` 实现 `CallFailure`。用 `?` 转成 `AppErr` 时，上游 401 映射到 502，408 和 429 映射到 503。告警日志移除查询参数，路径中的长密钥段替换为 `{N bytes}`。

| 故障情形 | 错误变体 | 重试分类 | HTTP 状态码 | 错误码 `code` |
| --- | --- | --- | --- | --- |
| DNS、TCP 建连或 TLS 握手失败 / 上游返 503 或 408 | `Connect` / `Status` | `NotExecuted` | 503 | `http_client_unavailable` |
| 发出前外层 `ctx.deadline()` 已耗尽 | `DeadlineExceeded` | `NotExecuted` | 503 | `http_client_deadline_exceeded` |
| 并发在途请求满 `max_in_flight` 等不到槽位 | `Busy` | `NotExecuted` | 503 | `http_client_busy` |
| 上游返 429 限流 | `Status` | `NotExecuted` | 503（透传 `Retry-After`） | `http_client_rate_limited` |
| 请求发出后等待响应或回包内存预算超时 | `Timeout` | `Indeterminate` | 504 | `http_client_timeout` |
| 传输中途断连 / 上游返其余 5xx | `Transfer` / `Status` | `Indeterminate` | 502 | `http_client_transfer_failed` / `http_client_server_error` |
| 上游返其余 4xx 或未跟随的跨源 3xx | `Status` | `Settled` | 502 | `http_client_rejected` |
| 2xx 响应超出保留上限 / JSON 解码失败 | `TooLarge` / `Decode` | `Settled` | 502 | `http_client_response_too_large` / `http_client_invalid_response` |
| `only_public_targets()` 拦下私网用户输入 URL | `PrivateTarget` | `Settled` | 422 | `http_client_private_target_denied` |
| 全局 `only_public_targets` 拦下私网配置上游 / 非法请求参数 | `PrivateUpstream` / `InvalidRequest` | `Settled` | 500 | `http_client_private_upstream_denied` / `http_client_invalid_request` |
| 目标级熔断器打开或半开饱和 | `CircuitOpen` | `NotExecuted` | 503（透传 `Retry-After`） | `http_client_circuit_unavailable` |
| 单测 `HttpFake` 未匹配路由 | `Stray` | `Settled` | 500 | `http_client_fake_route_not_found` |
