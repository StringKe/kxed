# 生成 TypeScript 客户端

在 Rust 项目里运行 `rpc ts`，生成的 `kxed-rpc.ts` 零第三方依赖、体积紧凑。使用 Vite 时也能[随开发服务器同步](VITE.md)。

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

### 多端目标与本地描述合并

`--target` 支持 `web`、`tauri`、`capacitor`、`webview`、`nsh`（保留 `desktop` 作为 `tauri` 的向后兼容别名）。除 `web` 外，其余目标均可可选传入第二份端侧本地描述 `local.json` 并默认绑定对应传输工厂：

```bash
cargo run -- rpc describe | cargo run -- rpc ts - -
cargo run -- rpc ts --target tauri server.json local.json tauri/src/kxed-rpc.ts
cargo run -- rpc ts --target capacitor server.json cap/src/kxed-rpc.ts
cargo run -- rpc ts --target webview server.json local.json webview/src/kxed-rpc.ts
cargo run -- rpc ts --target nsh server.json nsh/src/kxed-rpc.ts
```

- `--target nsh --nsh-signals` 额外生成 `import { signal } from 'nsh'` 与 `createNshRpcQuery` 响应式钩子；未传 `--nsh-signals` 时生成物保持零第三方依赖。
- 输入 `-` 从 stdin 读，输出 `-` 写到 stdout。磁盘文件通过同目录临时文件原子替换。`--check` 必须指定输出文件。

## 调用和取消

`orders.create` 对应 `rpc.orders.create`。普通查询和变更返回 `Promise<T>`。流式过程和订阅返回 `AsyncIterable<T>`，调用 `abort.abort()` 可取消订阅。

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

## 传输层选型与混合路由

| 传输方式 | 使用场景 |
| --- | --- |
| `fetchTransport(baseUrl, opts)` | 浏览器 HTTP 与 SSE。向 `/_rpc/{name}` 发送 POST，传 `token` 时用 Bearer，否则沿用同源 Cookie |
| `wsTransport(wsUrl, opts)` | 多个调用共用 `/_rpc/ws` 连接，按 `corr` 多路复用并支持可靠订阅续传、可选握手超时（`connectTimeoutMs`）、单流首帧超时（`streamFirstFrameTimeoutMs`）、单次订阅首条数据总预算（`streamFirstItemBudgetMs` / `CallOptions.firstItemBudgetMs`）、无 `seq` 流显式策略（`unsequencedStream` / `CallOptions.unsequenced`）、订阅重连状态回调（`onSubscriptionState`）与 `dispose()` 零幽灵发送 |
| `autoTransport(ws, http)` | 首次 WS 握手失败时回落 HTTP；WS 一旦连通，后续固定使用它 |
| `ssrTransport(opts?)` | Web SSR 期间对接 `__kxed_ssr_call(name, inputJson, metaJson)` 并读写规范键脱水缓存，水合期命中 `__KXED_DATA__.calls` 后回落 `fallback` |
| `tauriTransport(core?)` | Tauri 2 通过 `invoke("kxed_rpc")` 调用，支持 `kxed_rpc_cancel` 与每 32 帧 `kxed_rpc_ack` 背压 |
| `capacitorTransport(opts?)` | 调用原生 `KxedRpc` 插件（绕开移动端 WebView 跨域 Cookie/预检），支持离线 `503`、426 升级回调与 32 帧 `ackStream` |
| `webviewTransport(bridgeOrOpts?)` | 直连自研 WebView 双向通道 `window.__kxed_ipc__`，支持流式、`cancel` 与 256/32 背压确认 |
| `nshTransport(baseUrl?, opts?)` | 适配 NSH QuickJS `fetch`（优先 `res.text()` 解析）与 Bearer 凭据 |
| `subAppTransport(opts?)` | 子应用与小游戏受限传输，仅走 `kxed_sub_rpc`（`window.$kxedSubApp` 或校验 `hostOrigin` 的沙箱 `iframe` `MessageChannel`），绝不访问宿主 `kxed_rpc` |
| `hybridTransport(opts)` | 端侧统一混合路由器：与 Rust `RpcRouter` 等价的前缀放置、启动/登录后 `verifyPlacement()` 核对 `500 rpc_placement_conflict`、断网立即抛 `503 unavailable`（`reason = "offline"`）及 `426` 升级回调 |

```ts
import { createRpc, hybridTransport, tauriTransport, fetchTransport } from './kxed-rpc'

const transport = hybridTransport({
  local: tauriTransport(),
  remote: fetchTransport('https://api.example.com'),
  localPrefixes: ['fs.', 'device.'],
  onUpgradeRequired: () => checkAppUpdate(),
  onPlacementConflict: () => clearSession(),
})

await transport.verifyPlacement({
  localProcedures: ['fs.read', 'device.info'],
  remoteUrl: 'https://api.example.com',
})

const rpc = createRpc({ transport })
```

## 类型映射、错误与版本保护

- 查询流和订阅遇到 `rpc_disconnected` 时退避重连。声明 `delivery = "reliable"` 的 WebSocket 订阅使用最后一个 `seq` 作为 `resume_from` 请求补发。
- 变更流断线后直接抛错；断网状态下调用归属 `remote` 的过程由 `hybridTransport` / 原生传输立即抛出 `503 unavailable`（`details.reason === "offline"`），禁止隐式队列重放。
- 用 `isRpcError(e, code?)` 判断错误。`RpcError` 提供 `status`、`code`、`fields`、`violations`、`details` 与 `failure`。
- 收到 `426 rpc_upgrade_required` 时，客户端发送的 `X-Kxed-Api` 低于 `rpc.min_api_version`，触发 `onUpgradeRequired` 回调引导更新。
