# 通过 MCP 查询自己的订单

用同一份 JWT 对照 REST、RPC 和 MCP 查询结果，再尝试读取另一位用户的订单。

接入步骤和权限规则见 [MCP 手册](../../crates/plugins/docs/RPC-MCP.md)。

## 启动

在仓库根目录设置仅供本机使用的演示密钥。

```bash
export KXED__AUTH__JWT__SECRET="$(printf 'local-mcp-key-local-mcp-key-0032' | base64)"
cargo run --locked -p kxed-example-mcp
```

MCP Inspector 或 Claude Code 等客户端可直接按 Streamable HTTP 连接 `http://127.0.0.1:8080/mcp`，并在请求头附带 `Authorization: Bearer <token>`。

## 验证

演示数据中用户 `1` 拥有订单 `42`、`43`，用户 `2` 拥有订单 `44`。另开终端导出同一把密钥并签发用户 `1` 的凭据。

```bash
export KXED__AUTH__JWT__SECRET="$(printf 'local-mcp-key-local-mcp-key-0032' | base64)"
token="$(cargo run --quiet --locked -p kxed-example-mcp -- token issue 1)"
```

依次验证 REST、`/_rpc` 与 `/mcp` 工具握手、列表及调用。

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

查询 42 时，`result.structuredContent` 应与 REST 返回一致。把 `arguments.order` 改成 44，应得到 `result.isError: true` 和 `order 44 not found`。工具调用可能在 HTTP 200 中报告业务错误，需要检查响应体。

如果签发后调用失败，确认两个终端使用的密钥相同、令牌尚未过期，重新签发后再试。上面的固定演示密钥只用于本机。结束 JWT 演示后在两个终端执行 `unset token KXED__AUTH__JWT__SECRET`。

## 受限只读模式（PAT + Scope + Cedar）

先停止前一个服务。`restricted` 入口用 PAT、精确授权范围和 Cedar 策略控制只读查询。

- 只允许含 `orders:mcp.read` 的 PAT。通配符 `*` 或缺少范围的令牌无法列出或调用工具。
- 订单按调用者隔离，撤销 PAT 后请求返回 401。

启动受限服务。启动时会打印客户 `1` 的演示 PAT，有效期一小时。服务重启后使用新打印的值。

```bash
cargo run --locked -p kxed-example-mcp --bin restricted
```

在单独的本机终端执行 `read -r PAT`，粘贴服务打印的令牌并回车。用同一个 PAT 核对工具列表、本人订单和跨客户订单。

```bash
curl --fail -X POST -H "authorization: Bearer $PAT" -H 'content-type: application/json' \
  -d '{"jsonrpc":"2.0","id":1,"method":"tools/list"}' \
  http://127.0.0.1:8080/mcp; echo
curl --fail -X POST -H "authorization: Bearer $PAT" -H 'content-type: application/json' \
  -d '{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"restricted_order_status","arguments":{"order":42}}}' \
  http://127.0.0.1:8080/mcp; echo
curl --fail -X POST -H "authorization: Bearer $PAT" -H 'content-type: application/json' \
  -d '{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"restricted_order_status","arguments":{"order":44}}}' \
  http://127.0.0.1:8080/mcp; echo
unset PAT
```

列表中只有 `restricted_order_status`。订单 42 的状态为 `shipped`，订单 44 返回工具错误。范围正确还需通过 Cedar 的主体检查。[受限入口测试](src/restricted.rs)分别验证缺少授权范围、主体无权访问、越权查单和令牌撤销。

```bash
cargo test --locked -p kxed-example-mcp
```

## 源码

[Cargo.toml](Cargo.toml) · [src/lib.rs](src/lib.rs) · [src/main.rs](src/main.rs) · [src/orders.rs](src/orders.rs) · [src/access.rs](src/access.rs) · [src/restricted.rs](src/restricted.rs) · [src/bin/restricted.rs](src/bin/restricted.rs) · [src/tests.rs](src/tests.rs)
