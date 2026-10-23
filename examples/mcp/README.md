# mcp

用 [rmcp](https://crates.io/crates/rmcp)（MCP 官方 Rust SDK）的 Streamable HTTP 服务建 axum `Router`，经 `App::axum_router` 挂到 kxed 的公网 HTTP 端口 `/mcp`。MCP 请求与业务路由 `/orders/{order}` 共用同一个端口、同一层 Auth 与准入，tool `order_status` 从请求扩展取 `AppCtx`，与 HTTP handler 调用同一个业务 service `Orders::find`。

## 运行

```bash
export KXED__AUTH__JWT__SECRET="$(printf 'local-mcp-key-local-mcp-key-0032' | base64)"
cargo run --locked -p kxed-example-mcp
```

未设置 `KXED__AUTH__JWT__SECRET` 时拒绝启动。`kxed-example-mcp token issue <uid>` 用同一把密钥签发 10 分钟有效的本机演示 token，它是 `src/access.rs` 里的离线命令，只读配置，不启动 plugin；生产环境由账户服务签发。演示数据里用户 1 有订单 42 与 43，用户 2 有订单 44。另开一个终端：

```bash
export KXED__AUTH__JWT__SECRET="$(printf 'local-mcp-key-local-mcp-key-0032' | base64)"
token="$(cargo run --quiet --locked -p kxed-example-mcp -- token issue 1)"
curl -H "authorization: Bearer $token" -H 'content-type: application/json' \
  -H 'accept: application/json, text/event-stream' \
  -d '{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"order_status","arguments":{"order":42}}}' \
  http://127.0.0.1:8080/mcp
```

响应是一条 JSON-RPC 结果，`result.structuredContent` 是订单 42，与 `curl -H "authorization: Bearer $token" http://127.0.0.1:8080/orders/42` 返回的对象相同。查订单 44（属于用户 2）时 `result.isError` 为 true，文本是 `order 44 not found`。不带 token 或 token 签名不对时 `/mcp` 返回 401，请求到不了 rmcp。

MCP 客户端（Claude Code、MCP Inspector 等）按 Streamable HTTP 连接 `http://127.0.0.1:8080/mcp`，并在请求头带 `Authorization: Bearer <token>`。

## 分步说明

### 1. 依赖

rmcp 开 `server`、`macros` 与 `transport-streamable-http-server`。rmcp 的服务端只依赖 `tower-service`，不依赖 axum，`StreamableHttpService` 用 axum 0.8 的 `Router::nest_service` 直接挂载；`schemars` 用 rmcp 再导出的 `rmcp::schemars`，不另加依赖。

```toml
kxed = { git = "https://github.com/StringKe/kxed.git", features = ["auth"] }
rmcp = { version = "3.7", default-features = false, features = ["server", "macros", "transport-streamable-http-server"] }
```

### 2. 挂进 kxed

`src/mcp.rs` 的 `router()` 建 `StreamableHttpService` 并挂在 `PATH`（`/mcp`），`src/main.rs` 交给 `App::axum_router`，与 `routes` 注册的业务路由合并到同一张 graph：

<!-- 不编译：摘自 src/mcp.rs，完整代码由 examples 门禁编译 -->
```rust,ignore
let config = StreamableHttpServerConfig::default()
    .with_legacy_session_mode(false)
    .with_json_response(true);
let service = StreamableHttpService::new(
    || Ok(OrderTools),
    Arc::new(NeverSessionManager::default()),
    config,
);
Router::new().nest_service(PATH, service)
```

示例关掉 rmcp 的会话模式：每个 POST 独立处理，不需要先发 `initialize`，也不带 `Mcp-Session-Id`，多进程部署时请求落到哪个进程结果都一样；`with_json_response(true)` 让一次性结果直接回 `application/json`，不开 SSE 长流，请求照常受 `server.http.handler_timeout` 与停机收尾约束。会话模式的会话在 rmcp 进程内存里，多进程部署要自己做粘性路由或给 rmcp 配 `session_store`。

rmcp 默认只接受 `Host` 为 `localhost`、`127.0.0.1` 或 `::1` 的请求，防 DNS rebinding；公网部署用 `StreamableHttpServerConfig::with_allowed_hosts` 写上自己的域名，否则请求被 rmcp 拒绝。

`cargo run --locked -p kxed-example-mcp -- routes` 在 `/orders/{order}` 之外列出一行 kind 为 `mount` 的 `*`，`/mcp` 下的路由不展开。

### 3. 在 tool 里取 AppCtx

rmcp 把整个 HTTP 请求的 `http::request::Parts` 放进 tool 调用的扩展里，框架准入时写进请求扩展的 `RequestContext` 在 `parts.extensions` 中，tool 用 `Extension<Parts>` 取出后构造 `AppCtx`，请求没有经过 kxed 的 pipeline 时得到错误文本而不是上下文：

<!-- 不编译：摘自 src/mcp.rs，完整代码由 examples 门禁编译 -->
```rust,ignore
let ctx = AppCtx::from_extensions(&parts.extensions).map_err(|error| error.to_string())?;
```

得到的 `AppCtx` 与 HTTP handler 收到的相同：带本次请求的认证身份，能读 `App::provide` 注入的 `Orders`。tool 与 `GET /orders/{order}` 都调 `orders::lookup`，按 JWT subject 只返回本人的订单。tool 结构体不持有业务 state：进程级 state 在启动后才就绪，请求级的身份每次调用都不同。

### 4. 错误

`Orders::find` 对别人的订单与不存在的订单都回 404 `order_missing`。tool 把 `AppErr` 的文本作为 tool 结果返回并标 `isError: true`，这是 MCP 约定的业务错误，模型能读到原因；参数解不出（例如 `order` 传了字符串）时 rmcp 同样回 `isError: true` 的 tool 结果；JSON-RPC error 只留给协议错误，例如 tool 名不存在回 `-32602`。

## 测试

```bash
cargo test --locked -p kxed-example-mcp
```

`src/tests.rs` 启动应用，经真实 TCP 连接向 `/mcp` 发 `tools/call`：用户 1 查订单 42 拿到 `structuredContent`，与 `GET /orders/42` 返回的对象相同；查用户 2 的订单 44 得到 `isError: true` 与 `order 44 not found`；不带 token 与用另一把密钥签名的 token 都回 401；`token issue` 签出的 token 能调用 tool。
