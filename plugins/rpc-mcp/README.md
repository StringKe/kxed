# Procedure 的 MCP 工具导出（kxed-plugin-rpc-mcp）

> 属于 [kxed](https://crates.io/crates/kxed) 全栈 Rust 后端框架生态：[官网](https://kxed.dev) | [在线文档](https://kxed.dev/docs) | [源码仓库](https://github.com/StringKe/kxed) | [主包 crates.io](https://crates.io/crates/kxed)

无需手写任何胶水层，自动将应用的对外 `#[query]` 与 `#[mutation]` 契约暴露为符合 Model Context Protocol（MCP）规范的 Streamable HTTP 工具服务端（默认挂载 `POST /mcp`），让 Claude、Cursor 等 AI 客户端直接发现并安全调用业务接口。

## 快速接入

在 `Cargo.toml` 开启主包 `kxed` 的 `rpc-mcp` 特性（独立组装可依赖 `kxed-plugin-rpc-mcp = "0.0.1-alpha"`）：

```toml
[dependencies]
kxed = { version = "0.0.1-alpha", features = ["rpc-mcp"] }
```

在 Procedure 函数上方写好清晰的 Rust 文档注释（自动作为大模型理解工具用途的 `description`），并在 `App` 上注册 `McpPlugin::new()`（自定义挂载路径可调 `.with_path("/tools")`）：

<!-- 不编译：应用侧经 kxed 主包接入示例 -->
```rust,ignore
use kxed::plugins::rpc_mcp::McpPlugin;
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
| `tools/call` | 将 `{name, arguments}` 交由 `Session::call` 执行：业务校验或逻辑错误包装为 MCP `isError: true` 结果供模型读取修正，协议格式错误返回标准 JSON-RPC Error |

### 授权与流水线保护

与 `AuthPlugin` 同时启用时，`/mcp` 端点允许匿名执行协议握手（`initialize`、`ping`、`tools/list`）及调用标注了 `public` 的公开工具；执行受保护工具时自动提取 HTTP 请求携带的 `Authorization: Bearer <token>`（推荐使用受限 `abilities` 令牌最小化授权 AI）或 Cookie 会话，完整经过与 [gRPC 导出](../rpc-grpc/README.md#授权与校验) 及 `/_rpc` 相同的角色权限校验、对象级 `Policy`、Garde 参数验证与速率限制。
