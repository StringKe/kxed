# 通过 MCP 提供工具

[官方插件](README.md)

`McpPlugin` 默认挂在 `POST /mcp`。用 `with_path("/tools")` 可以修改路径。选择模式时，先确定哪些工具允许客户端发现。

| 场景 | 插件入口 | `tools/list` 的结果 |
| --- | --- | --- |
| 直接调用对外的查询和变更 | `McpPlugin::new()` | 每个非流式过程一个工具 |
| [先搜索再调用](#后台治理模式) | `with_governance_mode()` 或 `with_governance_config(...)` | `search_tools` 和 `execute_tools` |
| [只读访问指定数据](#受限只读模式pat--scope--cedar) | `McpPlugin::restricted(...)` | 经令牌范围与 Cedar 授权的内部查询 |

## 快速接入

默认模式和治理模式只需启用 `rpc-mcp`。

```toml
[dependencies]
kxed = { git = "https://github.com/StringKe/kxed.git", branch = "main", features = ["rpc-mcp"] }
```

函数注释用作工具说明，输入类型生成 `inputSchema`。下例公开 `orders.status`，要求 `order_id` 至少为 1。

<!-- 不编译：应用侧经 kxed 主包接入示例 -->
```rust,ignore
use kxed::plugins::rpc::mcp::McpPlugin;
use kxed::prelude::*;

#[derive(Debug, Serialize, Deserialize, Validate, ToSchema)]
pub struct OrderLookup {
    #[garde(range(min = 1))]
    pub order_id: i64,
}

/// 根据订单编号查询当前履约状态。
#[query(name = "orders.status", public)]
pub async fn order_status(_ctx: &AppCtx, input: OrderLookup) -> Result<String, AppErr> {
    Ok(format!("order {} is shipped", input.order_id))
}

#[kxed::main]
async fn main() -> kxed::Result<()> {
    App::new()
        .plugin(McpPlugin::new())
        .run()
        .await
}
```

把示例地址换成实际服务地址，在支持 Streamable HTTP 的客户端添加服务。

```text
claude mcp add --transport http kxed https://example.com/mcp
```

调用 `tools/list` 应看到 `orders.status`。通过 `tools/call` 传入以下 `params`，预期返回 `order 7 is shipped`。

```json
{"name":"orders.status","arguments":{"order_id":7}}
```

## 协议方法与安全授权

请求使用 `application/json`，正文最多 256 KiB。当前 [MCP 路由](../src/rpc/mcp/protocol.rs) 返回协议版本 `2025-06-18`。默认模式下，`initialize`、`ping`、`tools/list` 和 `public` 工具允许匿名访问。`internal`、流式过程和订阅不在默认列表内。列表里能看到受保护工具，不代表可以匿名执行。

下面给出完整的 JSON-RPC 请求。希望检查结果时需携带 `id`。省略 `id` 的通知通常只收到 HTTP 202，不能据此判定业务调用是否成功。

```json
{
  "jsonrpc": "2.0",
  "id": 1,
  "method": "tools/call",
  "params": { "name": "orders.status", "arguments": { "order_id": 7 } }
}
```

| 请求或结果 | 处理方式 |
| --- | --- |
| `initialize` | 读取 `protocolVersion`、`capabilities.tools` 和服务信息。服务无状态 |
| `ping` | 预期返回空对象 |
| `tools/call` | 传 `name` 和 `arguments`。受保护过程使用 Bearer 令牌或 Cookie，执行授权、Garde 校验和限流 |
| HTTP 401、415 或 426 | 分别检查凭据、请求类型、客户端版本 |
| JSON-RPC `error` | 修正协议格式或方法名 |
| `isError: true` | 从 `content[0].text` 读取提示，用 `structuredContent.error` 中的 `code`、`status`、`fields`、`violations` 和重试信息处理业务错误 |

## 后台治理模式

要按分组搜索、限制批量大小或预演写操作时，启用治理模式。下面的独立示例只在内存中登记 7 号测试订单的退款金额，初始可退 1000 分，版本为 3。重启后数据重置，不会向支付渠道发起请求。调用者须通过[认证](AUTH.md)并具备 `admin` 角色。

<!-- 不编译：应用侧启用 MCP 后台治理模式与声明治理属性示例 -->
```rust,ignore
use kxed::plugins::rpc::mcp::{McpGovernanceConfig, McpPlugin};
use kxed::prelude::*;
use kxed::serde_json::{json, Value};
use std::sync::Mutex;

struct TestOrder {
    remaining_cents: i64,
    version: i64,
}

#[derive(Debug, Serialize, Deserialize, Validate, ToSchema)]
pub struct RefundInput {
    #[garde(range(min = 1))]
    pub order_id: i64,
    #[garde(range(min = 1))]
    pub amount_cents: i64,
}

/// 预演或登记测试订单退款。
#[mutation(name = "orders.refund", role = "admin", group = "billing", risk = "high", dry_run)]
pub async fn refund_order(ctx: &AppCtx, input: RefundInput) -> Result<Value, AppErr> {
    if input.order_id != 7 {
        return Err(AppErr::not_found());
    }
    let expected = ctx.expected_version().ok_or_else(|| {
        AppErr::new(StatusCode::PRECONDITION_REQUIRED, "缺少 expected_version")
    })?;
    let state = ctx.require_state::<Mutex<TestOrder>>()?;
    let mut order = state.lock().map_err(|_| AppErr::internal("订单状态不可用"))?;
    if expected != order.version {
        return Err(AppErr::new(StatusCode::CONFLICT, "订单已更新")
            .with_code("order_version_conflict"));
    }
    if input.amount_cents > order.remaining_cents {
        return Err(AppErr::new(StatusCode::UNPROCESSABLE_ENTITY, "超过可退金额"));
    }
    let remaining = order.remaining_cents - input.amount_cents;
    if !ctx.is_dry_run() {
        order.remaining_cents = remaining;
        order.version += 1;
    }
    Ok(json!({
        "preview": ctx.is_dry_run(),
        "order_id": input.order_id,
        "remaining_after_cents": remaining,
        "current_version": order.version,
    }))
}

#[kxed::main]
async fn main() -> kxed::Result<()> {
    let gov = McpGovernanceConfig::new()
        .with_default_search_limit(10)
        .with_max_search_limit(50)
        .with_max_execute_calls(16)
        .with_advise_dry_run_on_high_risk(true);
    App::new()
        .provide(Mutex::new(TestOrder { remaining_cents: 1000, version: 3 }))
        .plugin(McpPlugin::new().with_governance_config(gov))
        .run()
        .await
}
```

### 搜索工具

调用 `search_tools`，客户端可传 `query`、`group`、`risk`、`include_schema` 或 `limit`。分组精确匹配，风险等级可选 `low`、`medium`、`high`。返回列表只包含当前主体有权调用的工具。

| 设置 | 默认值 | 作用 |
| --- | --- | --- |
| `default_search_limit` | 10 | 未传 `limit` 时的返回条数 |
| `max_search_limit` | 50 | 搜索上限 |
| `max_execute_calls` | 16 | 每批调用上限 |
| `advise_dry_run_on_high_risk` | `true` | 为可预演的高风险操作标记 `dry_run_recommended: true` |

### 预演与执行

`execute_tools` 接受单条调用或 `{"calls":[...]}`。治理模式下客户端把 `params.name` 设为 `execute_tools`，下面这段 JSON 放在 `params.arguments` 中。不能绕过管理工具直接调用业务名，也不能在批次内嵌套调用两个管理工具。

```json
{"name":"orders.refund","arguments":{"order_id":7,"amount_cents":800},"dry_run":true,"expected_version":3}
```

预演返回 `remaining_after_cents = 200`、`current_version = 3`。将 `dry_run` 改为 `false` 再执行，版本升到 4。此时重发版本 3 会收到 `order_version_conflict`。接入真实订单服务时，应用须检查订单归属，在数据库事务内校验版本、记录幂等键和更新金额。

- `group` 必须非空，`risk` 默认 `low`。`dry_run` 或 `supports_dry_run` 声明支持预演，订阅不能声明此属性。
- 预演时用 `ctx.is_dry_run()` 跳过写入，嵌套的 `ctx.call` 继承该标记。变更不支持预演时返回 `rpc_dry_run_unsupported`。
- 批量调用 `{"calls":[...]}` 可在顶层传 `"dry_run": true` 约束整批：省略 `dry_run` 的条目一律按预演执行；若任一条目显式写了 `"dry_run": false`，服务端会在执行任何一条之前整批拒绝（零写入）。顶层省略 `dry_run` 或传 `"dry_run": false` 时，各条目按自身 `dry_run` 设置执行。
- 批量调用时不得在顶层携带 `expected_version`、`idempotency_key` 或 `arguments`，否则会在执行前整批拒绝；这些字段必须写在 `calls` 的各个条目内。
- `ctx.expected_version()` 返回 `Option<i64>`。写入时由应用校验版本，避免覆盖并发修改。
- [批量执行器](../src/rpc/mcp/governance/execute.rs)按输入顺序逐项调用，不会因某一项失败回滚整个批次。结果包含 `succeeded`、`failed` 和逐项的 `results`。任何一项失败都会置 `isError: true`，先检查各项 `ok` 再决定是否重试。

### 幂等与冲突恢复

条目的 `idempotency_key` 优先。若请求还带有 `Idempotency-Key`，每个过程名首次未指定键的调用沿用该请求头。若该键已被同名条目使用，后续未指定键的调用按索引派生新键。

`database_version_conflict`、其他以 `_version_conflict` 结尾的错误码，或带 `expected_version` 的 409 会触发冲突提示。检查 `error.conflict`、`retryable` 和 `hint`，先读最新资源，确认操作仍适用，再更新 `expected_version` 重提。

## 受限只读模式（PAT + Scope + Cedar）

```toml
[dependencies]
kxed = { git = "https://github.com/StringKe/kxed.git", branch = "main", features = ["auth", "rpc-mcp"] }
```

此模式与治理模式互斥。`initialize` 和 `ping` 仅用于握手，`tools/list` 与 `tools/call` 必须携带 Bearer PAT。Cookie 不参与认证。

1. 由应用实现 `RestrictedMcpAuthenticator`。令牌缺失、过期或撤销时返回 HTTP 401，认证源不可用时返回 503。
2. 用 `with_query::<P>(product_scope, cedar_action)` 注册本地、非流式的 `internal` 查询。不能同时声明 `public` 或挂载 REST 路由。`product_scope` 不能为空或 `*`。
3. 先精确匹配 PAT 的范围，再仅用指定的 `cedar_action` 和 `context.is_restricted_token = true` 做 Cedar 判定。
4. 查询内用 `ctx.require_identity().await?` 取得主体，在业务库按主体过滤记录。授权通过后仍需做行级检查。

### 接入示例

沿用[可运行示例](../../../examples/mcp/README.md#受限只读模式pat--scope--cedar)的 [`PatAuthenticator` 与 `build_authorizer`](../../../examples/mcp/src/restricted.rs)，以及[订单模块](../../../examples/mcp/src/orders.rs)的 `Orders`、`Order` 和 `OrderLookup`。这里的查询输入字段为 `order`。把查询定义放在模块内，应用构建代码放进可返回错误的函数。

<!-- 不编译：应用侧启用受限只读 MCP（PAT + Scope + Cedar + 行级隔离）示例 -->
```rust,ignore
use kxed::plugins::auth::{AuthGuard, AuthPlugin};
use kxed::plugins::rpc::mcp::McpPlugin;
use kxed::prelude::*;
use std::time::Duration;

#[query(name = "restricted_order_status", internal)]
pub async fn restricted_order_status(ctx: &AppCtx, input: OrderLookup) -> Result<Order, AppErr> {
    let caller = ctx.require_identity().await?;
    ctx.require_state::<Orders>()?.find(caller.subject(), input.order)
}

let guard = AuthGuard::personal_access_token("pat")
    .map_err(|err| AppErr::internal(err.to_string()))?;
let cedar_authorizer = build_authorizer()?;
let app = App::new()
    .provide(Orders::demo())
    .plugin(AuthPlugin::new().guard(guard).with_authorizer(cedar_authorizer))
    .plugin(
        McpPlugin::restricted(PatAuthenticator)
            .with_query::<restricted_order_status>("orders:mcp.read", r#"Shop::Action::"OrderRead""#)
            .with_timeout(Duration::from_secs(4))
            .with_max_response_bytes(64 * 1024),
    );
```

### 受限查询的超时与返回大小

`with_timeout` 和 `with_max_response_bytes` 只用于受限模式。单次请求默认共享 4 秒预算，涵盖认证、授权和查询。成功响应默认最多 64 KiB，计算时包含序列化后的 JSON-RPC 外层对象。见[受限请求分派](../src/rpc/mcp/restricted/protocol.rs)和[超时测试](../src/rpc/mcp/restricted/tests/budget.rs)。

| 结果 | 如何恢复 |
| --- | --- |
| 401 或 503 | 检查 PAT 是否过期、被撤销，或令牌存储是否可用 |
| `tools/list` 返回空列表 | 核对注册查询、PAT 精确范围和 Cedar 动作。更换主体后重新发现工具 |
| 超过时间预算 | 带 `id` 的 `tools/call` 检查工具错误「rpc_timeout」，其他请求检查 HTTP 504。分别记录认证、授权和查询耗时 |
| 成功结果过大 | `tools/call` 检查工具错误「rpc_too_large」，其他请求检查 HTTP 413。缩小返回字段范围或分页 |
