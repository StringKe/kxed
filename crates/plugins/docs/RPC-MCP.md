# Procedure 的 MCP 工具导出

> 属于 [kxed](https://crates.io/crates/kxed) 全栈 Rust 后端框架生态：[官网](https://kxed.dev) | [在线文档](https://kxed.dev/docs) | [源码仓库](https://github.com/StringKe/kxed) | [主包 crates.io](https://crates.io/crates/kxed)

无需手写任何胶水层，自动将应用的对外 `#[query]` 与 `#[mutation]` 契约暴露为符合 Model Context Protocol（MCP）规范的 Streamable HTTP 工具服务端（默认挂载 `POST /mcp`），让 Claude、Cursor 等 AI 客户端直接发现并安全调用业务接口。

## 快速接入

在 `Cargo.toml` 开启主包 `kxed` 的 `rpc-mcp` 特性（独立组装可依赖 `kxed-plugins = { version = "0.0.19-alpha", features = ["rpc-mcp"] }`）：

```toml
[dependencies]
kxed = { version = "0.0.19-alpha", features = ["rpc-mcp"] }
```

在 Procedure 函数上方写好清晰的 Rust 文档注释（自动作为大模型理解工具用途的 `description`），并在 `App` 上注册 `McpPlugin::new()`（自定义挂载路径可调 `.with_path("/tools")`）：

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

启动后即可在支持 Streamable HTTP 的 MCP 客户端中一键接入：

```text
claude mcp add --transport http kxed https://example.com/mcp
```

## 协议方法与安全授权

### MCP 方法映射

| JSON-RPC `method` | 服务端行为 |
| --- | --- |
| `initialize` | 返回受支持的 `protocolVersion`、`capabilities.tools` 与服务信息（无状态模式） |
| `ping` | 返回空确认结果 |
| `tools/list` | 将每个对外非流式 `#[query]` 与 `#[mutation]` 导出为一个 Tool：`name` 为契约名，`description` 取函数文档注释，`inputSchema` 直接复用输入类型的 JSON Schema（`#[subscription]` 与 `internal` 契约不导出） |
| `tools/call` | 将 `{name, arguments}` 交由 `Session::call` 执行：业务校验或逻辑错误包装为 MCP `isError: true` 结果（保留 `content[0].text` 可读文本并在 `structuredContent.error` 输出机器 `code`/`status`/`fields`/`violations`/`retry_after`），协议格式错误返回标准 JSON-RPC Error |

### 授权与流水线保护

与 `AuthPlugin` 同时启用时，`/mcp` 端点允许匿名执行协议握手（`initialize`、`ping`、`tools/list`）及调用标注了 `public` 的公开工具；执行受保护工具时自动提取 HTTP 请求携带的 `Authorization: Bearer <token>`（推荐使用受限 `abilities` 令牌最小化授权 AI）或 Cookie 会话，完整经过与 [gRPC 导出](RPC-GRPC.md#授权与校验) 及 `/_rpc` 相同的角色权限校验、对象级 `Policy`、Garde 参数验证与速率限制。

## 后台治理模式

当应用对外 Procedure 数量较多或包含高危写操作时，默认的平铺导出会把全部工具 Schema 一次性灌入模型上下文，不仅消耗大量 Token，也缺乏风险分层与预演保护。调用 `McpPlugin::new().with_governance_mode()`（或 `.with_governance_config(...)`）可切换为两步受控治理模式（默认 `McpPlugin::new()` 仍保持平铺模式向后兼容）：

<!-- 不编译：应用侧启用 MCP 后台治理模式与声明治理属性示例 -->
```rust,ignore
use kxed::plugins::rpc::mcp::{McpGovernanceConfig, McpPlugin};
use kxed::prelude::*;

#[derive(Debug, Serialize, Deserialize, Validate, ToSchema)]
pub struct RefundInput {
    #[garde(range(min = 1))]
    pub order_id: i64,
    #[garde(range(min = 1))]
    pub amount_cents: i64,
}

/// 发起订单退款（支持 dry_run 演练与乐观锁版本校验）。
#[mutation(name = "orders.refund", group = "billing", risk = "high", dry_run)]
pub async fn refund_order(ctx: &AppCtx, input: RefundInput) -> Result<serde_json::Value, AppErr> {
    let expected = ctx.expected_version();
    if ctx.is_dry_run() {
        return Ok(serde_json::json!({
            "preview": true,
            "order_id": input.order_id,
            "expected_version": expected,
        }));
    }
    // 使用 expected 校验数据库乐观锁版本并落库...
    Ok(serde_json::json!({ "refunded": true, "order_id": input.order_id }))
}

#[kxed::main]
async fn main() -> kxed::Result<()> {
    let gov = McpGovernanceConfig::new()
        .with_default_search_limit(10)
        .with_max_search_limit(50)
        .with_max_execute_calls(16)
        .with_advise_dry_run_on_high_risk(true);
    App::new()
        .plugin(McpPlugin::new().with_governance_config(gov))
        .run()
        .await
}
```

### 契约治理属性与上下文访问

`#[query]` 与 `#[mutation]` 支持三个治理属性（`#[subscription]` 禁止使用 `dry_run`）：

| 属性 / 上下文方法 | 说明 |
| --- | --- |
| `group = "..."` | 非空治理分组名（如 `"billing"`、`"users"`），供 `search_tools` 精确过滤 |
| `risk = "low" \| "medium" \| "high"` | 风险档位，默认 `"low"`（对应 `ProcedureRisk::Low / Medium / High`） |
| `dry_run` | 声明该 Procedure 支持演练预检模式（兼容别名 `supports_dry_run`） |
| `ctx.is_dry_run()` | 在业务函数内读取当前调用是否处于演练模式，支持 `ctx.call` 嵌套调用自动继承 |
| `ctx.expected_version()` | 读取调用方透传的乐观锁期望版本号 `Option<i64>`，用于 CAS 防并发覆盖 |

### 两个元工具与执行护栏

启用治理模式后，`tools/list` 仅暴露 `search_tools` 与 `execute_tools` 两个元工具，并拒绝直接调用业务工具名绕过治理：

| 元工具 | 入参字段 | 服务端行为 |
| --- | --- | --- |
| `search_tools` | `query?`、`group?`、`risk?`、`include_schema?`、`limit?` | 先按关键词、分组与风险档位筛选，再逐个调用 `Session::admit_many` 按当前调用者真实权限裁剪，确保模型只能看见有权调用的工具；按需返回 `inputSchema`，并对 `risk = "high"` 且支持演练的工具附加 `dry_run_recommended: true` |
| `execute_tools` | 单条 `{ name, arguments?, dry_run?, idempotency_key?, expected_version? }` 或批量 `{ calls: [...] }` | 经 `Session::call` 统一执行，禁止嵌套调用元工具；批量携带 HTTP `Idempotency-Key` 时，每个任务签名首个隐式条目沿用原头键（兼容跨版本重试），同签名后续隐式条目按索引派生独立键，显式条目键优先；若对不支持 `dry_run` 的变更工具传 `dry_run: true`，直接返回结构化错误码 `rpc_dry_run_unsupported` 与风险提示 |

### 乐观锁冲突结构化重试指引

当业务接口经 `ctx.expected_version()` 检测到并发修改并返回 `database_version_conflict`（或任何以 `_version_conflict` 结尾的错误码，或带 `expected_version` 的 409 冲突）时，`execute_tools` 会在该条失败结果的 `error` 对象中自动补充：

- `conflict: true` 与 `retryable: true`：明确告知 AI 客户端该失败属于可重试的并发版本冲突而非参数错误。
- `expected_version` 与 `hint`：回显本次提交的期望版本，并指引模型先重新读取目标资源的最新版本号，再用更新后的 `expected_version` 重新发起 `execute_tools`。

`McpGovernanceConfig` 默认值：`default_search_limit = 10`（`DEFAULT_SEARCH_LIMIT`）、`max_search_limit = 50`（`DEFAULT_MAX_SEARCH_LIMIT`）、`max_execute_calls = 16`（`DEFAULT_MAX_EXECUTE_CALLS`）、`advise_dry_run_on_high_risk = true`。

## 受限只读模式（PAT + Scope + Cedar）

对外开放 AI 代理查询敏感业务数据时，使用 `McpPlugin::restricted(...)` 开启显式白名单只读模式（无平铺回退，且与治理模式互斥）。在 `Cargo.toml` 启用公开 feature `auth` 与 `rpc-mcp`：

```toml
[dependencies]
kxed = { version = "0.0.19-alpha", features = ["auth", "rpc-mcp"] }
```

### 核心约束

- **显式注册只读内部查询**：仅经 `.with_query::<P>(product_scope, cedar_action)` 注册的本地、非流式、非 `public`、未挂 REST 路由的 `#[query(..., internal)]` 会进入目录，启动期硬校验 `product_scope` 非空且不得为 `*`。
- **强制 Bearer PAT 认证**：`initialize` 与 `ping` 保持协议握手可达且不暴露工具；`tools/list` 与 `tools/call` 必须携带合法 Bearer PAT 并由应用实现的 `RestrictedMcpAuthenticator` 校验（忽略 Cookie 会话，缺失/过期/已撤销返回 HTTP 401，认证源故障 fail-closed 返回 HTTP 503）。
- **双重裁决与行级隔离**：单个请求先核对 PAT 的精确 `product_scope`（拒绝通配符 `*`），再构造仅含该次 `cedar_action` 且标记 `context.is_restricted_token = true` 的隔离 `RequestContext` 交由 `CedarAuthorizer` 裁决；业务查询函数通过 `ctx.require_identity().await?` 读取调用者主体并施加行级数据范围过滤。
- **单请求预算**：通过 `.with_timeout(...)`（默认 4s，`DEFAULT_RESTRICTED_TIMEOUT`）与 `.with_max_response_bytes(...)`（默认 64 KiB，`DEFAULT_RESTRICTED_MAX_RESPONSE_BYTES`）限制单次调用时长与响应体积。

### 接入示例

<!-- 不编译：应用侧启用受限只读 MCP（PAT + Scope + Cedar + 行级隔离）示例 -->
```rust,ignore
use kxed::auth::{ActionSchema, BoxFuture, EntityTypeSchema, PrincipalUid, SchemaRegistry};
use kxed::plugins::auth::{AuthError, AuthGuard, AuthGuards, AuthPlugin, CedarAuthorizer};
use kxed::plugins::rpc::mcp::{
    McpPlugin, RestrictedMcpAuthError, RestrictedMcpAuthenticator, RestrictedMcpIdentity,
    RestrictedMcpRequest,
};
use kxed::prelude::*;
use std::sync::Arc;
use std::time::Duration;

#[query(name = "restricted_order_status", internal)]
pub async fn restricted_order_status(ctx: &AppCtx, input: OrderLookup) -> Result<Order, AppErr> {
    let caller = ctx.require_identity().await?;
    ctx.require_state::<Orders>()?.find(caller.subject(), input.order)
}

struct PatAuthenticator;

impl RestrictedMcpAuthenticator for PatAuthenticator {
    fn authenticate<'a>(
        &'a self,
        ctx: &'a AppCtx,
        token: &'a str,
        _request: &'a RestrictedMcpRequest,
    ) -> BoxFuture<'a, Result<RestrictedMcpIdentity, RestrictedMcpAuthError>> {
        Box::pin(async move {
            let sessions = ctx
                .require_state::<AuthGuards>()
                .ok()
                .and_then(|guards| guards.get("pat"))
                .ok_or(RestrictedMcpAuthError::Unavailable)?;
            let verified = sessions.authenticate_token(token).await.map_err(|err| match err {
                AuthError::Unavailable => RestrictedMcpAuthError::Unavailable,
                _ => RestrictedMcpAuthError::Unauthenticated,
            })?;
            let principal = PrincipalUid::new("Shop::Customer", verified.subject())
                .map_err(|_| RestrictedMcpAuthError::Forbidden)?;
            let scopes = verified
                .abilities()
                .into_iter()
                .flatten()
                .map(|scope| scope.as_ref().to_owned());
            Ok(RestrictedMcpIdentity::new(principal, verified.credential_id().unwrap_or_default())
                .with_scopes(scopes))
        })
    }
}

// 装配 AuthPlugin（PAT 守卫 + CedarAuthorizer）与 McpPlugin::restricted(...)
let guard = AuthGuard::personal_access_token("pat")?;
let app = App::new()
    .plugin(AuthPlugin::new().guard(guard).with_authorizer(cedar_authorizer))
    .plugin(
        McpPlugin::restricted(PatAuthenticator)
            .with_query::<restricted_order_status>("orders:mcp.read", r#"Shop::Action::"OrderRead""#)
            .with_timeout(Duration::from_secs(4))
            .with_max_response_bytes(64 * 1024),
    );
```

完整可运行与自动化测试样板见 [examples/mcp](../../../examples/mcp/README.md#受限只读模式pat--scope--cedar)。
