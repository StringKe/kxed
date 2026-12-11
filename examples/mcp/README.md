# mcp

演示将订单查询业务接口零胶水代码导出为 MCP（Model Context Protocol）工具服务，让 AI 客户端与 Web 前端共用同一条 JWT 认证与对象隔离流水线。

## 核心看点

- 挂载 `AuthPlugin::new()` 与 `McpPlugin::new()` 即可开启 Streamable HTTP 模式的 `POST /mcp`，接入说明见 [Procedure 的 MCP 工具导出](../../crates/plugins/docs/RPC-MCP.md)。
- 单个 `#[query(name = "order_status", get = "/orders/{order}")]` 同时对外提供 REST 路由、`/_rpc` 调用与 MCP tool，`inputSchema` 从参数类型 `ToSchema` 与文档注释自动提取，见 [Procedure 参考](../../docs/PROCEDURE.md)。
- 统一鉴权与错误映射：缺少有效 Bearer JWT 调用受保护 tool 直接返回 HTTP 401；查询他人名下订单等业务错误包装为 `isError: true` 的工具结果返回给模型。
- 通过 `#[derive(Command)]` 提供离线命令 `token issue <subject>`，不拉起网络监听即可签发本地调试凭据。

```mermaid
flowchart LR
    rest["GET /orders/{order}"] --> pipe["Procedure 流水线<br/>AuthPlugin JWT + order_status"]
    rpc["POST /_rpc/order_status"] --> pipe
    mcp["POST /mcp<br/>McpPlugin tools/call"] --> pipe
    pipe --> svc["Orders::find"]
```

## 本地运行

配置至少 32 字节（Base64 编码）的 HS256 密钥并在仓库根目录启动服务，监听 `127.0.0.1:8080`：

```bash
export KXED__AUTH__JWT__SECRET="$(printf 'local-mcp-key-local-mcp-key-0032' | base64)"
cargo run --locked -p kxed-example-mcp
```

MCP Inspector 或 Claude Code 等客户端可直接按 Streamable HTTP 连接 `http://127.0.0.1:8080/mcp`，并在请求头附带 `Authorization: Bearer <token>`。

## 验证请求

演示数据中用户 `1` 拥有订单 `42`、`43`，用户 `2` 拥有订单 `44`。另开终端导出同一把密钥并签发用户 `1` 的凭据：

```bash
export KXED__AUTH__JWT__SECRET="$(printf 'local-mcp-key-local-mcp-key-0032' | base64)"
token="$(cargo run --quiet --locked -p kxed-example-mcp -- token issue 1)"
```

依次验证 REST、`/_rpc` 与 `/mcp` 工具握手、列表及调用：

```bash
curl --fail -H "authorization: Bearer $token" http://127.0.0.1:8080/orders/42; echo
curl --fail -X POST -H "authorization: Bearer $token" -H 'content-type: application/json' \
  -d '{"order":42}' http://127.0.0.1:8080/_rpc/order_status; echo
curl --fail -X POST -H 'content-type: application/json' \
  -d '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}' \
  http://127.0.0.1:8080/mcp; echo
curl --fail -X POST -H 'content-type: application/json' \
  -d '{"jsonrpc":"2.0","id":2,"method":"tools/list"}' \
  http://127.0.0.1:8080/mcp; echo
curl --fail -X POST -H "authorization: Bearer $token" -H 'content-type: application/json' \
  -d '{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"order_status","arguments":{"order":42}}}' \
  http://127.0.0.1:8080/mcp; echo
```

预期 `tools/call` 查询订单 `42` 时返回的 `result.structuredContent` 与 `GET /orders/42` 完全一致；若将 `order` 改为用户 `2` 的 `44`，则返回 `result.isError: true`（`order 44 not found`）。

## 受限只读模式（PAT + Scope + Cedar）

仓库同时提供独立入口 `restricted`，仅使用公开 feature（`kxed = { features = ["auth", "rpc-mcp"] }`）演示 `McpPlugin::restricted(...)` 与 `.with_query::<restricted_order_status>("orders:mcp.read", r#"Shop::Action::"OrderRead""#)` 的完整接线：

- `AuthPlugin` 注册 `AuthGuard::personal_access_token("pat")` 并挂接 `CedarAuthorizer::in_memory(...)`。
- `PatAuthenticator` 校验 Bearer PAT 并投影 `PrincipalUid` 与精确 `abilities`；通配符 `*` 或缺失 scope 不得见到/调用工具，撤销 PAT 后立即返回 HTTP 401。
- 内部查询 `restricted_order_status` 通过 `ctx.require_identity().await?` 按调用者主体实施行级订单隔离。

启动受限服务（启动后会打印客户 `1` 的演示 PAT）：

```bash
cargo run --locked -p kxed-example-mcp --bin restricted
```

使用打印出的 `PAT` 验证 `tools/list`、本人订单查询与跨客户订单拒绝：

```bash
curl --fail -X POST -H "authorization: Bearer $PAT" -H 'content-type: application/json' \
  -d '{"jsonrpc":"2.0","id":1,"method":"tools/list"}' \
  http://127.0.0.1:8080/mcp; echo
curl --fail -X POST -H "authorization: Bearer $PAT" -H 'content-type: application/json' \
  -d '{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"restricted_order_status","arguments":{"order":42}}}' \
  http://127.0.0.1:8080/mcp; echo
```

运行全部自动化测试（同时覆盖平铺模式与受限 PAT/scope/Cedar/行级隔离/撤销闭环）：

```bash
cargo test --locked -p kxed-example-mcp
```

## 关键源码

| 文件 | 职责 |
| --- | --- |
| [Cargo.toml](Cargo.toml) | 启用 `kxed` 的 `auth` 与 `rpc-mcp` feature |
| [src/lib.rs](src/lib.rs)、[src/main.rs](src/main.rs) | 注入演示订单集 `Orders::demo()`，注册 `AuthPlugin` 与平铺 `McpPlugin` |
| [src/orders.rs](src/orders.rs) | 声明 `order_status` 查询 procedure 与按调用者 `sub` 隔离的查找逻辑 |
| [src/access.rs](src/access.rs) | 强制开启 JWT 校验的配置覆盖与 `token issue` 离线签发命令 |
| [src/restricted.rs](src/restricted.rs)、[src/bin/restricted.rs](src/bin/restricted.rs) | 受限只读 `McpPlugin::restricted(...)` + PAT 认证 + Cedar 策略 + 行级隔离与完整回归测试 |
| [src/tests.rs](src/tests.rs) | 验证三协议响应一致性、跨用户 404 转 tool error 与无凭据 401 |
