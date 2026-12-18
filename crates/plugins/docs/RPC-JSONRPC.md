# 收发 JSON-RPC 2.0 请求

`JsonRpcPlugin` 将对外的非流式 Procedure 挂在 `POST /jsonrpc`。只提供服务时启用 `rpc-jsonrpc` 即可。要[调用外部服务](#出站客户端jsonrpcclient)，再启用 `http-client`。

## 快速接入

```toml
[dependencies]
kxed = { version = "0.0.19-alpha", features = ["rpc-jsonrpc", "http-client"] }
```

下例同时提供加法接口和外部余额查询。运行前将示例地址和令牌换成应用配置中的值。

<!-- 不编译：应用侧经 kxed 主包接入示例 -->
```rust,ignore
use kxed::plugins::http_client::HttpClientPlugin;
use kxed::plugins::rpc::jsonrpc::{JsonRpcClient, JsonRpcPlugin};
use kxed::prelude::*;

#[derive(Debug, Serialize, Deserialize, Validate, ToSchema)]
pub struct AddInput {
    pub a: i64,
    pub b: i64,
}

#[query(name = "math.add", public)]
pub async fn add(_ctx: &AppCtx, input: AddInput) -> Result<i64, AppErr> {
    Ok(input.a + input.b)
}

#[query(name = "partner.balance", get = "/api/partner/balance")]
pub async fn partner_balance(ctx: &AppCtx, account: String) -> Result<i64, AppErr> {
    let client = JsonRpcClient::new(ctx.http()?, "https://rpc.partner.example/jsonrpc")
        .with_bearer_token("secret-token")
        .only_public_targets();
    let balance: i64 = client
        .call("ledger.balance", &serde_json::json!({ "account": account }))
        .await?;
    Ok(balance)
}

#[kxed::main]
async fn main() -> kxed::Result<()> {
    App::new()
        .plugin(HttpClientPlugin::new())
        .plugin(
            JsonRpcPlugin::new()
                .with_path("/jsonrpc")
                .with_max_batch_size(32)
                .with_method_alias("addNumbers", "math.add")
                .with_prefix_mapping("v1.", "math."),
        )
        .run()
        .await
}
```

启动后向 `/jsonrpc` 发送 `Content-Type: application/json` 的 POST 请求。

```json
{"jsonrpc":"2.0","id":1,"method":"addNumbers","params":{"a":1,"b":2}}
```

响应中的 `id` 为 1，`result` 为 3。使用 `v1.add` 或 `math.add` 会调用同一个过程。

## 服务端桥接

### 配置方法名与请求限制

按精确别名、最长前缀、原方法名的顺序解析。`internal` 方法返回 `-32601`。订阅和流式过程返回 `transport_unsupported`，请改用支持流的传输。

| 方法 | 默认值 | 约束或示例 |
| --- | --- | --- |
| `with_path(path)` | `/jsonrpc` | 以 `/` 开头，末尾不能有 `/` |
| `with_max_batch_size(n)` | 32 | 批量请求的最大条目数，须大于 0 |
| `with_max_body_bytes(n)` | 1 MiB | 整个 HTTP 请求的字节上限，须大于 0；显式设置并挂到独立 HTTP 监听时同步覆写该独立监听的准入上限，不影响主端口 |
| `with_method_alias(alias, proc)` | 无 | `addNumbers` 直接匹配 `math.add` |
| `with_prefix_mapping(ext, proc)` | 无 | 将 `v1.` 替换为 `math.` |
| `with_batch_enabled(bool)` | `true` | 设为 `false` 时数组批量请求返回 `-32600` |
| `with_notifications_enabled(bool)` | `true` | 设为 `false` 时无 `id` 通知返回 `-32600` |
| `with_require_object_params(bool)` | `false` | 设为 `true` 时非对象 `params` 返回 `-32602` |
| `with_strict_single(opts)` | 关闭 | 启用严格单请求模式（禁用批与通知，按 `JsonRpcStrictSingleOptions` 校验非空字符串 `id`、上限、未知/重复字段与鉴权顺序） |
| `with_auth_before_parse(bool)` | `false` | 设为 `true` 时先鉴权再检查 `Content-Type` 并读取、解析请求体 JSON（无凭据且无类型返回 401 而非 415） |
| `with_protocol_error_formatter(fmt)` | 无 | 按 `JsonRpcProtocolErrorCtx` 自定义协议错误的 HTTP 状态码与响应体 |
| `with_authenticator(auth)` | 无 | 自定义 `JsonRpcAuthenticator`，支持返 HTTP 错误或 JSON-RPC 错误 |
| `with_dispatcher(disp)` / `with_method_handler(name, f)` | 无 | 非 Procedure 自定义分发；`JsonRpcPlugin` 默认回退 Procedure 注册表，`JsonRpcRouter` 默认关闭回退 |
| `with_procedure_fallback(bool)` | 插件 `true` / 独立 Router `false` | 控制自定义分发未命中时是否回退到全局 Procedure 注册表 |
| `with_dedicated_listener(name, bind)` / `with_loopback_listener(name, bind)` | 主路由 | `JsonRpcPlugin` 改挂独立具名 HTTP 监听（不挂主路由，也不暴露探针端口）；`with_loopback_listener` 强制回环校验 |
| `with_bind_policy(policy)` / `with_allow_when_public_disabled(bool)` / `with_worker_only()` | `PublicEnabled` | 控制独立监听在 `public_enabled = false` 与 `server.role = worker` 下是否绑定；`AllowWhenPublicDisabled` 与 `WorkerOnly` 须配合回环地址并在停机时照常排空 |

### 独立监听的严格 JSON-RPC Router

需要将内部或管理写接口与业务主端口、探针端口完全隔离时，可直接用 `JsonRpcRouter` 构建独立 `HttpListenerService` 并挂到 `App::http_listener`（或在插件 `start` 调用 `ctx.register_http_listener`），复用同一套先鉴权后解析、严格单请求解码、协议错误格式化器与 `TransportPlugin` 生命周期（就绪探针联动、端口冲突检查与优雅关闭顺序），同时可与主端口的 `JsonRpcPlugin` 共存且方法面互不干扰：

需要单独放宽或收紧独立监听的请求体上限（例如主端口保持 `server.http.max_body_bytes = 524288`，内部回环 `/rpc` 允许 2 MiB）时，在 `JsonRpcRouter` / `JsonRpcPlugin` 上调用 `with_max_body_bytes(n)`（或在 `HttpListenerService` 上调用 `with_max_body_bytes(n)` / 配置 `server.http.listeners.<name>.max_body_bytes`）即可，不指定时沿用全局 `server.http.max_body_bytes`。需在 `server.role = worker` 或 `server.public.enabled = false`（关闭公网主口）时仅绑定内部回环监听，可链式调用 `with_worker_only()` 或 `with_allow_when_public_disabled(true)`（配合 `with_loopback_only(true)`），停机时仍由 `TransportPlugin` 按序排空：

<!-- 不编译：应用侧独立回环 JSON-RPC 监听接入示例 -->
```rust,ignore
use kxed::plugins::rpc::jsonrpc::{JsonRpcRouter, JsonRpcStrictSingleOptions};
use kxed::prelude::*;
use std::net::{Ipv4Addr, SocketAddr};

let rtp_listener = JsonRpcRouter::new()
    .with_path("/internal/rtp")
    .with_max_body_bytes(2 * 1024 * 1024)
    .with_strict_single(JsonRpcStrictSingleOptions::new().with_auth_before_parse(true))
    .with_require_object_params(true)
    .with_authenticator(auth)
    .with_method_handler("rtp.set", handle_rtp_set)
    .into_listener_service()?
    .with_bind_addr(SocketAddr::from((Ipv4Addr::LOCALHOST, 18081)))
    .with_worker_only();

App::new()
    .http_listener("rtp_admin", rtp_listener)
    .run()
    .await?;
```

### 单次调用、批量与通知

| 请求 | 响应 |
| --- | --- |
| 含 `id` 的单个对象 | 返回对应的 `result` 或 `error` |
| 无入参方法 | 可省略 `params`，也可传 `null` 或 `[]` |
| 缺少 `id` 的合法通知 | 返回 HTTP 204，无结果正文。不能据此判断业务是否成功 |
| 混合批量 | 响应数组只含需要结果的调用。整批都是通知时返回 HTTP 204 |
| 空数组或超出条数限制 | 整批返回一个 `-32600` 错误 |

请求类型不符返回 415 `unsupported_media_type`，跨站校验失败返回 403 `rpc_cross_site_denied`。受保护方法使用 Bearer 令牌或 Cookie。`Session::call` 逐项执行授权、Garde 校验和限流。

客户端可传 `X-Kxed-Api`、`X-Password-Confirmation` 和 `Idempotency-Key`。批量幂等键按条目索引派生，重试同一批时保持原顺序。

### 服务端错误码映射

先看 `error.code`，再读 `error.data` 中的业务码 `code`、`status` 和 `message`。还可能包含 `retry_after_seconds`、`fields`、`violations` 或 `details`。500 不返回隐藏详情。应用的 `SharedErrorFormatter` 可以覆盖默认格式与错误码。

| JSON-RPC `code` | 协议常量或 HTTP 状态 | 触发条件 |
| ---: | --- | --- |
| `-32700` | `PARSE_ERROR` | 请求体读取失败或非合法 JSON |
| `-32600` | `INVALID_REQUEST` | 非对象/数组帧、版本非 `"2.0"`、方法名为空、空批或超批上限 |
| `-32601` | `METHOD_NOT_FOUND` | 方法未注册或标记为 `internal` |
| `-32602` | `INVALID_PARAMS` | 参数反序列化失败（`invalid_json`）或 Garde 校验未通过（`validation_failed`） |
| `-32603` | `INTERNAL_ERROR` | 未带业务错误码的 500 内部错误（`app_error`） |
| `-32000` | 400 / 其他 4xx | 参数或请求错误 |
| `-32001` / `-32003` / `-32004` | 401 / 403 / 404 | 未认证、无权限或资源不存在 |
| `-32009` / `-32012` / `-32013` | 409 / 412 / 413 | 业务冲突、前置条件失败或载荷过大 |
| `-32022` / `-32026` / `-32029` | 422 / 426 / 429 | 语义校验失败、需升级或触发限流 |
| `-32052` / `-32053` / `-32054` / `-32050` | 502 / 503 / 504 / 其他 5xx | 上游网关失败、服务不可用或超时 |

## 出站客户端（JsonRpcClient）

注册 `HttpClientPlugin` 后，用 `ctx.http()?` 构造客户端，沿用请求期限、追踪头和目标地址检查。测试可用 `HttpFake`。

<!-- 不编译：应用侧使用 JsonRpcClient 批量调用示例 -->
```rust,ignore
use kxed::plugins::rpc::jsonrpc::{JsonRpcBatchItem, JsonRpcBatchOutcome, JsonRpcClient};
use kxed::prelude::*;
use serde_json::json;
use std::time::Duration;

async fn sync_partner(ctx: &AppCtx) -> Result<(), AppErr> {
    let client = JsonRpcClient::new(ctx.http()?, "https://rpc.partner.example/jsonrpc")
        .with_header("X-Tenant", "acme")
        .with_timeout(Duration::from_secs(5));

    // 发送 Notification（仅校验 HTTP 2xx，不期待返回体）
    client.notify("audit.ping", &json!({ "source": "kxed" })).await?;

    // 批量调用：远端乱序响应也会按请求原顺序对齐返回
    let outcomes = client
        .batch(&[
            JsonRpcBatchItem::call("math.add", json!({ "a": 1, "b": 2 })),
            JsonRpcBatchItem::notification("audit.ping", json!({})),
        ])
        .await?;
    if let Some(JsonRpcBatchOutcome::Result(sum)) = outcomes.first() {
        tracing::info!(%sum, "batch call finished");
    }
    Ok(())
}
```

- `call` / `call_raw` 自动分配递增数值 `id`；需要携带业务幂等号或显式数值 `id` 时使用 `call_with_id` / `call_raw_with_id`，响应 `id` 仍严格核对。`notify` 只检查 HTTP 2xx。
- `with_strict_response(JsonRpcStrictResponseOptions::new())` 开启严格响应校验：成功只认 HTTP 200（拒绝 201/202/204 等），递归拒绝任意层级重复字段、顶层与 `error` 对象未知字段以及 `result`/`error` 并存，并在非 2xx JSON-RPC 错误信封下同样严格核对 `id` 与 envelope。
- 内部服务直连调用可使用 `with_direct_internal_transport()`（等效于禁止重定向 `RedirectPolicy::None`、跳过系统代理 `no_proxy` 且启用 `ProtocolRetryPolicy::Never` 经 `reqwest::retry::never()` 彻底关闭 HTTP/2 `REFUSED_STREAM` 等底层协议级自动重发；该策略纳入 `HttpClient` 连接池键、与默认池隔离，同时保留既有超时、响应体预算与 `only_public_targets()` 等安全检查）；也可单独用 `with_redirect(...)`、`with_no_proxy(true)` 与 `with_protocol_retry(...)` 组合配置。
- `batch` 按原始顺序返回 `Result`、`Error` 或 `Notified`。批量请求成功时仍须逐项检查。

### 客户端错误分类

用 `?` 可直接把 `JsonRpcClientError` 转成 `AppErr`。非 2xx 且携带结构化错误体时，可通过 `.http_status()`、`.platform_code()`、`.remote_error()`、`.error_body()` 与 `.retry_after()` 同时取得 HTTP 状态码与上游结构化错误详情。

| `JsonRpcClientError` 变体 | 转 `AppErr` 状态与错误码 | 说明 |
| --- | --- | --- |
| `Transport(HttpClientError)` | 沿用 `HttpClientError` 映射 | 网络失败、超时、SSRF 拦截或熔断拒绝 |
| `HttpStatus { status, remote, body, transport }` | 沿用底层 `HttpClientError::Status` 映射（408/429/503 转 503 并透传 `Retry-After`） | 上游返回非 2xx 状态码，保留原始状态码、可选解析出的 JSON-RPC 错误对象与结构化 JSON 响应体（可用 `.http_status()` 与 `.platform_code()` 读取） |
| `Remote(JsonRpcError)` | 502 `rpc_rejected` | 远端在 HTTP 2xx 响应中返回了 JSON-RPC 2.0 Error 对象，可用 `.remote_error()` 取 `code`/`message`/`data` |
| `Serialize { method, reason }` | 500 内部错误 | 本地请求参数无法序列化为 JSON |
| `Deserialize { method, reason }` | 502 `rpc_invalid` | 远端 `result` 无法解码为目标 Rust 类型 |
| `Protocol { reason }` | 502 `rpc_invalid` | 远端违反协议（版本非 `2.0`、响应 `id` 不匹配、缺少结果或重复条目） |
