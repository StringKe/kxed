# 收发 JSON-RPC 2.0 请求

启用 `rpc-jsonrpc` 后可以接收 JSON-RPC 2.0 调用。要[调用外部服务](#出站客户端jsonrpcclient)，再启用 `http-client`。

| 使用场景 | 入口 | 未匹配自定义方法时 |
| --- | --- | --- |
| 从主端口公开已有非流式 Procedure | `JsonRpcPlugin::new()`，默认 `POST /jsonrpc` | 回退到全局 Procedure 注册表 |
| 把同一插件移到独立端口 | `with_dedicated_listener` 或 `with_loopback_listener` | 保留原回退策略。仅开放指定方法时显式关闭回退 |
| 单独暴露内部管理方法 | [`JsonRpcRouter::new()`](#独立监听的严格-json-rpc-router) | 默认关闭回退，不公开其他 Procedure |

`JsonRpcPlugin::from_router(router)` 保留传入 Router 的配置。通过 Procedure 调用流式订阅会返回传输不支持的错误。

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
#[garde(allow_unvalidated)]
pub struct AddInput {
    pub a: i64,
    pub b: i64,
}

#[query(name = "math.add", public)]
pub async fn add(_ctx: &AppCtx, input: AddInput) -> Result<i64, AppErr> {
    Ok(input.a + input.b)
}

#[derive(Serialize, Deserialize, Validate, ToSchema)]
pub struct BalanceInput {
    #[garde(length(min = 1))]
    pub account: String,
}

#[query(name = "partner.balance", get = "/api/partner/balance")]
pub async fn partner_balance(ctx: &AppCtx, input: BalanceInput) -> Result<i64, AppErr> {
    let account = input.account;
    let client = JsonRpcClient::new(ctx.http()?, "https://rpc.partner.example/jsonrpc")
        .with_bearer_token("secret-token")
        .only_public_targets();
    let balance: i64 = client
        .call("ledger.balance", &kxed::serde_json::json!({ "account": account }))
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
| `with_require_params_field(bool)` | `false` | 开启后请求对象必须显式包含 `params` 字段；省略返回 `-32600`，显式 `null`、对象或数组可继续通过。同时开启 `with_require_object_params(true)` 时，省略返回 `-32600`，显式 `null` 或数组返回 `-32602` |
| `with_require_object_params(bool)` | `false` | 开启后 `params` 必须存在且为对象。缺失、`null` 或数组都返回 `-32602` |
| `with_strict_single(opts)` | 关闭 | 启用严格单请求模式（禁用批与通知，按 `JsonRpcStrictSingleOptions` 校验非空字符串 `id`、上限、未知/重复字段、必传 `params` 字段与鉴权顺序） |
| `with_auth_before_parse(bool)` | `false` | 设为 `true` 时先鉴权再检查 `Content-Type` 并读取、解析请求体 JSON（无凭据且无类型返回 401 而非 415） |
| `with_protocol_error_formatter(fmt)` | 无 | 按 `JsonRpcProtocolErrorCtx` 自定义协议错误的 HTTP 状态码与响应体 |
| `with_authenticator(auth)` | 无 | 自定义 `JsonRpcAuthenticator`，支持返 HTTP 错误或 JSON-RPC 错误 |
| `with_dispatcher(disp)` / `with_method_handler(name, f)` | 无 | 非 Procedure 自定义分发，通过 `JsonRpcCallCtx` 的 `params_present` 与 `raw_params()` 区分省略 `params` 与显式 `null`；`JsonRpcPlugin` 默认回退 Procedure 注册表，`JsonRpcRouter` 默认关闭回退 |
| `with_procedure_fallback(bool)` | 插件 `true` / 独立 Router `false` | 控制自定义分发未命中时是否回退到全局 Procedure 注册表 |
| `with_dedicated_listener(name, bind)` / `with_loopback_listener(name, bind)` | 主路由 | `JsonRpcPlugin` 改挂独立具名 HTTP 监听（不挂主路由，也不暴露探针端口）；`with_loopback_listener` 强制回环校验 |
| `with_bind_policy(policy)` / `with_allow_when_public_disabled(bool)` / `with_worker_only()` | `PublicEnabled` | 控制独立监听在 `public_enabled = false` 与 `server.role = worker` 下是否绑定；`AllowWhenPublicDisabled` 与 `WorkerOnly` 须配合回环地址并在停机时照常排空 |

### 独立监听的严格 JSON-RPC Router

将 `JsonRpcRouter` 转为 `HttpListenerService` 后，可用 `App::http_listener` 注册。插件也可以在 `start` 中调用 `ctx.register_http_listener`。独立监听可与主端口的 `JsonRpcPlugin` 共存，由 `TransportPlugin` 检查端口冲突、处理就绪与优雅停机。

`JsonRpcStrictSingleOptions::new()` 禁用批量和通知。默认要求 `id` 为非空、非纯空白字符串，最长 128 字节。只接受 `jsonrpc`、`method`、`params` 和 `id` 四个顶层字段，嵌套对象也会检查重复键。传 `with_max_id_bytes(None)` 取消长度限制，`Some(0)` 会导致配置检查失败。按需链式调用 `with_require_params_field(true)` 可拒绝省略 `params` 字段的请求，同时允许显式 `"params": null` 与对象参数进入分发。

严格模式默认保留原鉴权顺序。下面的配置先做来源检查，再用 `auth` 验证请求头，通过后才检查媒体类型、读取请求体并解析 JSON。`auth` 和 `handle_rtp_set` 由应用提供。该示例只在 `server.role = "worker"` 时绑定。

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

#### 为什么端口没有监听

默认 `PublicEnabled` 跟随公网主口启停。下面两种策略都要求回环地址。对 `JsonRpcPlugin` 设置策略时，先调用 `with_dedicated_listener` 或 `with_loopback_listener` 创建监听，再调用策略方法。

| 需要运行的进程 | 绑定方式 |
| --- | --- |
| 仅 `worker` | `with_worker_only()` 自动开启回环检查。`all` 和 `web` 跳过此监听 |
| 包括关闭公网主口的进程 | `with_loopback_only(true).with_allow_when_public_disabled(true)` |

#### 为什么大请求仍被拒绝

请求依次经过 HTTP 监听和 JSON-RPC 解码，两层都有限制。单独调整 HTTP 层不会更改 JSON-RPC 默认的 1 MiB 解码上限。

1. HTTP 层优先采用 `HttpListenerService::with_max_body_bytes(n)`，其次是 `server.http.listeners.<name>.max_body_bytes`，最后回退到全局 `server.http.max_body_bytes`。
2. 在 `JsonRpcRouter` 或 `JsonRpcPlugin` 上显式调用 `with_max_body_bytes(n)` 会设置解码上限，并把它同步给独立监听。主端口保持原来的 HTTP 上限。上限必须大于零。

可用[请求体边界测试](../../kxed/tests/dedicated_jsonrpc_listener/body_limits.rs)核对主口 512 KiB、独立口 2 MiB 的组合。[角色绑定测试](../../kxed/tests/dedicated_jsonrpc_listener/worker_binding.rs)覆盖关闭公网主口、非法地址和停机顺序。

### 单次调用、批量与通知

| 请求 | 响应 |
| --- | --- |
| 含 `id` 的单个对象 | 返回对应的 `result` 或 `error` |
| 默认模式的无入参 Procedure | 可省略 `params`，也可传 `null` 或 `[]`。要求对象参数时要另按方法签名适配 |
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
use kxed::serde_json::json;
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

### 对接严格单请求服务

`call` 和 `call_raw` 自动分配递增数值 `id`。服务端启用默认严格单请求选项时，改用 `call_with_id` 或 `call_raw_with_id` 传字符串。响应必须回显同一个 `id`。该字段用于匹配响应，需要幂等时另按服务契约传 `Idempotency-Key`。

<!-- 不编译：需要应用提供上下文、内部地址与凭据。 -->
```rust,ignore
use kxed::plugins::rpc::jsonrpc::{JsonRpcClient, JsonRpcStrictResponseOptions};

let client = JsonRpcClient::new(ctx.http()?, endpoint)
    .with_header("Authorization", format!("Bearer {token}"))
    .with_direct_internal_transport()
    .with_strict_response(JsonRpcStrictResponseOptions::new());
let result: kxed::serde_json::Value = client
    .call_with_id("request-42", "rtp.set", &kxed::serde_json::json!({"rate": 95}))
    .await?;
```

对单次调用，默认严格响应选项只接受 HTTP 200 成功。顶层与 `error` 不允许未知字段，所有对象不允许重复字段，`result` 和 `error` 不能并存。非 2xx 的 JSON-RPC 错误也要匹配请求 `id` 和响应结构。网关返回的普通 JSON 可通过错误访问器读取。

`with_direct_internal_transport()` 禁止重定向、跳过系统代理并禁用底层协议重试。超时、响应体预算和 `only_public_targets()` 仍然生效。需要分开控制时用 `with_redirect`、`with_no_proxy` 和 `with_protocol_retry`。参见[HTTP 客户端](HTTP-CLIENT.md)与[直连重发测试](../tests/rpc_jsonrpc/integration/direct_retry.rs)。

`notify` 只检查 HTTP 2xx。`batch` 按原始顺序返回 `Result`、`Error` 或 `Notified`，需逐项处理。整批全是通知且服务端返回 HTTP 204（或空正文）时返回全部 `Notified`；若服务端明确拒绝整批通知（如超批上限、禁用批量或禁用通知时在 HTTP 200 正文返回 `-32600` 错误），`batch` 会返回 `JsonRpcClientError::Remote` 而不是 `Notified`。两种调用都要确认服务端允许相应请求类型。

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
