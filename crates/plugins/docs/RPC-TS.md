# TypeScript 客户端生成

> 属于 [kxed](https://crates.io/crates/kxed) 全栈 Rust 后端框架生态：[官网](https://kxed.dev) | [在线文档](https://kxed.dev/docs) | [源码仓库](https://github.com/StringKe/kxed) | [主包 crates.io](https://crates.io/crates/kxed)

为应用注册 `./app rpc ts` 命令行生成器，从后端契约描述文件生成零第三方运行时依赖、全类型安全的单文件客户端 `kxed-rpc.ts`，同时支持浏览器 `fetch`、单连接多路复用 WebSocket（含可靠订阅断线续订）与 Tauri 桌面端 IPC。本特性仅注册 CLI 子命令，无需在 `App` 上调用 `.plugin(..)`。

## 快速接入

### 第 1 步：开启特性并导出生成

在后端 `Cargo.toml` 开启主包 `kxed` 的 `rpc-ts` 特性（或独立依赖 `kxed-plugins = { version = "0.0.15-alpha", features = ["rpc-ts"] }`）：

```toml
[dependencies]
kxed = { version = "0.0.15-alpha", features = ["rpc-ts"] }
```

运行内置离线命令导出契约描述并生成前端 TypeScript 客户端（`rpc describe` 不启动 plugin、不连数据库和 Redis，stdout 仅输出纯 JSON，日志走 stderr；运行期 `ProcedureLayers` 如限流 `limits` 字段在离线模式下为空；在 CI 或提交前用 `--check` 可校验已提交客户端是否与最新后端代码同步）：

```bash
cargo run -- rpc describe > server.json
cargo run -- rpc ts server.json web/src/kxed-rpc.ts
cargo run -- rpc ts --int64 string server.json web/src/kxed-rpc.ts
cargo run -- rpc ts --check server.json web/src/kxed-rpc.ts
```

`rpc ts` 的输入与输出路径都支持 `-`（`-` 作为输入读 stdin，作为输出写 stdout，此时 `wrote -` 提示走 stderr，保证 stdout 纯净为生成的 TS 源码；`--check` 不得与输出 `-` 同用；写盘采用同目录临时文件加 `rename` 原子替换）：

```bash
cargo run -- rpc describe | cargo run -- rpc ts - -
cargo run -- rpc describe | cargo run -- rpc ts --check - web/src/kxed-rpc.ts
```

若构建 Tauri 桌面端（合并服务端与桌面端本机契约），传入 `--target desktop`：

```bash
cargo run -- rpc ts --target desktop server.json desktop.json desktop/src/kxed-rpc.ts
```

### 第 2 步：在前端调用查询、变更与实时流

生成的 `kxed-rpc.ts` 不依赖任何 npm 包，按契约分段自动组织为驼峰属性（如 `orders.create` 对应 `rpc.orders.create`）：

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

创建客户端时可按需注入四种内置传输层：

| 传输构造函数 | 适用环境与协议特性 |
| --- | --- |
| `fetchTransport(baseUrl, opts)` | 标准 HTTP/SSE 传输（`POST /_rpc/{name}`），提供 `token` 回调时发 Bearer 头，否则自动沿用同源 Cookie |
| `wsTransport(wsUrl, opts)` | 连接 `/_rpc/ws`，懒建连并在单条 WebSocket 上多路复用所有并发调用与取消帧；`delivery = "reliable"` 的订阅断线重连后自动携带最后序号 `seq`（`resume_from`）无损补发 |
| `autoTransport(ws, http)` | 优先建立 WebSocket，首次握手受阻时无缝回退至 HTTP；一旦 WebSocket 建连成功则锁定使用 WebSocket |
| `tauriTransport(core?)` | Tauri 2 桌面端 IPC 传输（调用 `invoke("kxed_rpc")`，详见 [桌面端 README](../../../desktop/README.md)） |

WebSocket 多路复用与自动回退配置示例：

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

- **流式返回与重连策略**：普通查询/变更返回 `Promise<T>`；流式契约与 `#[subscription]` 返回标准 `AsyncIterable<T>`（通过 `AbortSignal` 取消）。订阅流与查询流遇到断线自动带抖动退避重连；变更流断线直接抛出 `rpc_disconnected`，绝不自动重发副作用。
- **结构化错误 `RpcError`**：包含 `status`、`code`、表单字段错误字典 `fields` 与 `violations`，配合类型守卫 `isRpcError(e, code?)` 直接分支处理。
- **大整数精度与最小 API 版本**：Rust 的 `i128` / `u128` 始终生成为 TS `string`；`i64` / `u64` 默认生成为 TS `number`（注释标注超过 `2^53` 精度边界），若需避免分布式 ID 或大额整数精度丢失，可传 `--int64 string` 将 `i64` / `u64` 映射为 TS `string`（配合后端对应序列化约定）；每次请求携带 `X-Kxed-Api: <API_VERSION>`，低于服务端 `rpc.min_api_version` 时收到 426 `rpc_upgrade_required` 引导前端刷新升级。
