# 生成 TypeScript 客户端

在 Rust 项目里运行 `rpc ts`，生成的 `kxed-rpc.ts` 无需额外 npm 包。使用 Vite 时也能[随开发服务器同步](VITE.md)。

## 生成并校验

```toml
[dependencies]
kxed = { version = "0.0.19-alpha", features = ["rpc-ts"] }
```

```bash
cargo run -- rpc describe > server.json
cargo run -- rpc ts server.json web/src/kxed-rpc.ts
cargo run -- rpc ts --check server.json web/src/kxed-rpc.ts
```

`rpc describe` 离线导出 JSON，不启动插件或连接数据库。日志写入 stderr，运行时才生效的限制（如 `limits`）不会出现在文件里。

`--check` 只比对已有文件。发现差异时重新生成客户端，并让校验命令使用相同的生成选项。

| 整数 | 默认 TypeScript 类型 | 需要精确值时 |
| --- | --- | --- |
| `i64`、`u64` | `number` | 可能超过 `Number.MAX_SAFE_INTEGER` 时，服务端以字符串传输，生成和校验都加 `--int64 string` |
| `i128`、`u128` | `string` | 保持字符串，避免转成 `number` |

### 流水线与桌面端

输入 `-` 从 stdin 读，输出 `-` 写到 stdout。磁盘文件通过同目录临时文件原子替换。`--check` 必须指定输出文件。

```bash
cargo run -- rpc describe | cargo run -- rpc ts - -
cargo run -- rpc describe | cargo run -- rpc ts --check - web/src/kxed-rpc.ts
```

Tauri 桌面端用 `--target desktop` 合并服务端与本机契约。

```bash
cargo run -- rpc ts --target desktop server.json desktop.json desktop/src/kxed-rpc.ts
```

## 调用和取消

`orders.create` 对应 `rpc.orders.create`。普通查询和变更返回 `Promise<T>`。流式过程和订阅返回 `AsyncIterable<T>`，调用 `abort.abort()` 可取消示例中的订阅。

```ts
import { createRpc, fetchTransport, isRpcError } from './kxed-rpc'

const rpc = createRpc({
  transport: fetchTransport('https://api.example.com', { token: () => session.token }),
})

const order = await rpc.orders.create({ sku: 'A-1', qty: 2 })
try {
  await rpc.orders.cancel({ id: order.id })
} catch (e) {
  if (isRpcError(e, 'order_shipped')) toast(e.message)
  else if (isRpcError(e)) form.setErrors(e.fields)
}

const abort = new AbortController()
for await (const change of rpc.orders.feed({ id: 7 }, { signal: abort.signal })) {
  apply(change)
}
```

## 传输层选型与断线续订

| 传输方式 | 使用场景 |
| --- | --- |
| `fetchTransport(baseUrl, opts)` | HTTP 和 SSE。向 `/_rpc/{name}` 发送 POST。传 `token` 时用 Bearer，否则沿用同源 Cookie |
| `wsTransport(wsUrl, opts)` | 多个调用共用 `/_rpc/ws` 连接，按需建立 |
| `autoTransport(ws, http)` | 首次握手失败时回退 HTTP。WebSocket 一旦连通，后续继续使用它 |
| `tauriTransport(core?)` | Tauri 2 桌面应用通过 `invoke("kxed_rpc")` 调用本机接口 |

```ts
import { autoTransport, createRpc, fetchTransport, wsTransport } from './kxed-rpc'

const transport = autoTransport(
  wsTransport('wss://api.example.com/_rpc/ws', { token: () => session.token }),
  fetchTransport('https://api.example.com', { token: () => session.token }),
)
const rpc = createRpc({ transport })

for await (const event of rpc.rooms.events({ roomId: 'lobby' })) {
  renderEvent(event)
}
```

## 类型映射、错误与版本保护

- 查询流和订阅遇到 `rpc_disconnected` 时退避重连。声明 `delivery = "reliable"` 的 WebSocket 订阅使用最后一个 `seq` 作为 `resume_from` 请求补发。
- 变更流断线后直接抛错。重新发起前先核对写入结果，避免重复执行。
- 用 `isRpcError(e, code?)` 判断错误。`RpcError` 提供 `status`、`code`、`fields` 和 `violations`。
- 收到 426 `rpc_upgrade_required` 时，客户端发送的 `X-Kxed-Api` 低于 `rpc.min_api_version`。更新生成文件并刷新客户端。
