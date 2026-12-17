# 调用外部 HTTP 服务

`HttpClient` 复用连接池，按请求或任务的剩余时间限制调用。测试替身 `HttpFake` 需在开发依赖中开启 `testing`。见[调用教程](../../../docs/guide/22-openapi-http-client.md)。

## 快速接入

```toml
[dependencies]
kxed = { version = "0.0.19-alpha", features = ["http-client"] }

[dev-dependencies]
kxed = { version = "0.0.19-alpha", features = ["http-client", "testing"] }
```

以下为默认超时。要覆盖默认值，将配置写入应用配置文件。

```toml
[http_client]
timeout = "10s"
connect_timeout = "3s"
```

注册 `HttpClientPlugin`，在 Procedure、任务或事件订阅中调用 `ctx.http()?`。示例假设上游按 `idempotency-key` 去重。域名和令牌为占位值，测试可用 [HttpFake](#单元测试替身httpfake)。

<!-- 不编译：应用侧经 kxed 主包接入示例 -->
```rust,ignore
use kxed::plugins::http_client::HttpClientPlugin;
use kxed::prelude::*;
use std::time::Duration;

#[derive(Serialize)]
struct ChargeReq<'a> {
    order_id: &'a str,
    amount: u64,
}

#[derive(Deserialize, Serialize, ToSchema)]
pub struct Receipt {
    pub id: String,
}

#[mutation(name = "payments.charge", post = "/api/payments/charge")]
pub async fn create_charge(ctx: &AppCtx, order_id: String, amount: u64) -> Result<Receipt, AppErr> {
    ctx.http()?
        .post("https://pay.example.com/v1/charges")
        .with_token("sk_live_example")
        .header("idempotency-key", &order_id)
        .idempotent()
        .json(&ChargeReq { order_id: &order_id, amount })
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

单次响应最多 16 MiB（`MAX_RESPONSE_BYTES`）。请求自动传递 `x-request-id` 和 `traceparent`。

示例的 `retry(3, Duration::from_millis(200))` 包含首次发送，最多再试两次，依次等 200 ms 和 400 ms。默认只发一次。按[失败分类](#失败分类与状态码)决定能否重试。

- `NotExecuted` 包括建连失败和上游 408、429、503，配置重试后可重发。
- `Indeterminate` 包括超时、传输中断和其余 5xx，仅幂等请求重发。GET、HEAD、PUT、DELETE 默认幂等。POST、PATCH 需上游支持去重，自行传入幂等键后再调用 `idempotent()`，该方法不生成键。
- `Settled` 不重试。

每次尝试取 `timeout` 和 `ctx.deadline()` 剩余时间中的较小值。若 `Retry-After` 比退避更长，按它等待。超过单次超时或剩余时间不足时停止重试。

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

最多跟随 10 次同源重定向（默认 `RedirectPolicy::SameOrigin`）。例外是同一主机从默认端口的 HTTP 升级到默认端口的 HTTPS。需要自定义时可在单次请求上调用 `.redirect(RedirectPolicy::None)` 或 `.redirect(RedirectPolicy::Limited(n))`；经指定 HTTP(S) 代理发请求用 `.proxy(url)`（按 `(proxy_url, connect_timeout, redirect)` 复用连接池，非法 URL 或与 `only_public_targets` 组合均 fail-closed 拒绝）。

### 出站节流门控与目标级熔断

- `OutboundPacer` 提供进程内多维两阶段原子节流（`PacerConstraint::MinInterval`、`TokenBucket` 含前台预留比例、`SlidingWindow`），任一维度受阻时不扣减任何维度配额；内置 429 单调推进冷却（`record_cooldown` + `parse_retry_after`）、保守 AIMD 降速恢复（`AimdConfig`）与上游配额只收紧不抬高校准（`calibrate_quota`）。
- `TargetCircuitBreaker`（`CircuitBreakerConfig` / `CircuitState`）提供保守默认阈值（连续 5 次失败熔断 30 秒、半开 1 路探测、连续 2 次成功恢复）的目标级熔断，可通过 `HttpRequest::with_circuit_breaker` 挂载，打开态直接返回 `HttpClientError::CircuitOpen`（503 `http_client_circuit_unavailable` 并透传 `Retry-After`）。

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
| 2xx 响应超 16 MiB / JSON 解码失败 | `TooLarge` / `Decode` | `Settled` | 502 | `http_client_response_too_large` / `http_client_invalid_response` |
| `only_public_targets()` 拦下私网用户输入 URL | `PrivateTarget` | `Settled` | 422 | `http_client_private_target_denied` |
| 全局 `only_public_targets` 拦下私网配置上游 / 非法请求参数 | `PrivateUpstream` / `InvalidRequest` | `Settled` | 500 | `http_client_private_upstream_denied` / `http_client_invalid_request` |
| 目标级熔断器打开或半开饱和 | `CircuitOpen` | `NotExecuted` | 503（透传 `Retry-After`） | `http_client_circuit_unavailable` |
| 单测 `HttpFake` 未匹配路由 | `Stray` | `Settled` | 500 | `http_client_fake_route_not_found` |
