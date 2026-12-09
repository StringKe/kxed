# JSON-RPC 2.0 双向桥接（RPC-JSONRPC）

> 归属 [kxed](https://crates.io/crates/kxed) 插件生态：[官网](https://kxed.dev) | [在线文档](https://kxed.dev/docs) | [源码仓库](https://github.com/StringKe/kxed) | [主包主页](https://crates.io/crates/kxed)

将应用已注册的对外非流式 `#[query]` 与 `#[mutation]` 契约自动暴露为标准 JSON-RPC 2.0 HTTP 端点（默认挂载 `POST /jsonrpc`），同时提供复用 `HttpClient` 的出站 `JsonRpcClient`，实现与存量系统、外部网关及跨语言服务的标准 JSON-RPC 2.0 双向互通。

## 快速接入

在 `Cargo.toml` 开启主包 `kxed` 的 `rpc-jsonrpc` 特性（如需使用出站 `JsonRpcClient`，一并开启 `http-client`）：

```toml
[dependencies]
kxed = { version = "0.0.19-alpha", features = ["rpc-jsonrpc", "http-client"] }
```

服务端注册 `JsonRpcPlugin::new()`，即可自动将所有非 `internal`、非流式 Procedure 暴露为 JSON-RPC 2.0 方法；业务接口中可借助 `JsonRpcClient::new(ctx.http()?, endpoint)` 调外部 JSON-RPC 服务：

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

## 服务端桥接

### 插件装配选项

| 方法 | 默认值 | 说明 |
| --- | ---: | --- |
| `JsonRpcPlugin::new()` | 路径 `/jsonrpc` | 创建默认 JSON-RPC 2.0 服务端插件 |
| `.with_path(path)` | `"/jsonrpc"` | 覆写挂载路径，必须以 `/` 开头且不以 `/` 结尾 |
| `.with_max_batch_size(n)` | `32` | 批量数组请求允许的最大条目数，必须大于 `0` |
| `.with_max_body_bytes(n)` | `1048576`（1 MiB） | 单次 HTTP 请求体字节上限，必须大于 `0` |
| `.with_method_alias(alias, proc)` | 空 | 精确别名映射，便于无缝承接既有 RPC 方法名 |
| `.with_prefix_mapping(ext, proc)` | 空 | 前缀改写映射，按最长前缀优先匹配 |

方法名解析优先级为：精确别名 -> 最长前缀映射 -> 保持原方法名。标注 `internal` 的 Procedure 不会对外暴露，调用时统一返回 `-32601`（`METHOD_NOT_FOUND`）；`#[subscription]` 流式契约不支持经 JSON-RPC 传输，调用时返回 `transport_unsupported` 对应错误。

### 协议语义与安全流水线

- **媒体类型与跨站保护**：端点仅接受 `Content-Type: application/json`（否则回 415 `unsupported_media_type`）。携带浏览器 `Origin` / `Sec-Fetch-Site` 或 Cookie 会话时执行同源与白名单校验，非法跨站请求返回 403 `rpc_cross_site_denied`。
- **完整复用 Procedure 8 步流水线**：每条请求均经 `Session::call` 执行认证（支持 `Authorization: Bearer <token>` 与 Cookie 会话）、角色与 `Policy` 授权、Garde 参数校验、限流、`Idempotency-Key` 幂等重放、`X-Kxed-Api` 版本协商与 `X-Password-Confirmation` 二次确认。
- **批量调用与 Notification**：支持单对象与 JSON 数组批量调用。空数组与超出 `max_batch_size` 的批量请求返回单条 `-32600`（`INVALID_REQUEST`）。不带 `id` 字段的请求按 Notification 静默执行：单条 Notification 或全 Notification 批量返回 `204 No Content`，混合批量中 Notification 不写入响应数组。
- **无参方法兼容**：无入参 Procedure 自动兼容客户端省略 `params`、`params: null` 以及常见于旧 RPC 客户端的空数组 `params: []`。

### 服务端错误码映射

协议层错误使用标准 JSON-RPC 2.0 保留码；`AppErr` 业务与安全错误映射到 `-32000..-32099`，并在 `error.data` 附带 `{ code, status, message, retry_after_seconds?, fields?, violations?, details? }`（不泄露 500 内部隐藏详情）：

| JSON-RPC `code` | 常量名 | 触发条件 |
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

开启 `http-client` 特性后，`JsonRpcClient` 基于现有 `HttpClient` 发起 JSON-RPC 2.0 调用，自动继承 SSRF 防护、调用方 `AppCtx::deadline()` 期限传递、分布式链路追踪头与 `HttpFake` 测试替身：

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

### 客户端错误分类

`JsonRpcClientError` 区分五类故障，并可直接通过 `?` 转为 `AppErr`：

| `JsonRpcClientError` 变体 | 转 `AppErr` 状态与错误码 | 说明 |
| --- | --- | --- |
| `Transport(HttpClientError)` | 沿用 `HttpClientError` 映射 | 网络失败、超时、SSRF 拦截或上游非 2xx 状态码 |
| `Remote(JsonRpcError)` | 502 `rpc_rejected` | 远端返回了 JSON-RPC 2.0 Error 对象，可用 `.remote_error()` 取 `code`/`message`/`data` |
| `Serialize { method, reason }` | 500 内部错误 | 本地请求参数无法序列化为 JSON |
| `Deserialize { method, reason }` | 502 `rpc_invalid` | 远端 `result` 无法解码为目标 Rust 类型 |
| `Protocol { reason }` | 502 `rpc_invalid` | 远端违反协议（版本非 `2.0`、响应 `id` 不匹配、缺少结果或重复条目） |
