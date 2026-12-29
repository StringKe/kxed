# 生成 TypeScript 客户端

[官方插件](README.md) · [客户端生成示例](../../../examples/rpc-clients/README.md)

用 `rpc describe` 导出服务端的过程描述，再用 `rpc ts` 生成 `kxed-rpc.ts`。客户端默认无需第三方运行时。使用 Vite 时也能[随开发服务器同步](VITE.md)。已有客户端可直接查[传输层选型](#传输层选型与混合路由)和[订阅超时与重连](#websocket-订阅超时与重连)。

## 生成并校验

```toml
[dependencies]
kxed = { git = "https://github.com/StringKe/kxed.git", branch = "main", features = ["rpc-ts"] }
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

`--target` 支持 `web`、`tauri`、`capacitor`、`webview` 和 `nsh`。`desktop` 是 `tauri` 的兼容别名。除 `web` 外，各目标都可以再传一份端侧描述 `local.json`。生成的客户端默认使用对应目标的传输工厂。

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
| `fetchTransport(baseUrl, opts)` | 浏览器 HTTP 与 SSE。向 `/_rpc/{name}` 发送 POST，传 `token` 时用 Bearer，否则沿用同源 Cookie。过程名整体编码成一个路径段，SSE 解析支持 CRLF 行尾 |
| `wsTransport(wsUrl, opts)` | 多个调用共用 `/_rpc/ws` 连接，按 `corr` 区分。支持[超时、续传与逐流取消](#websocket-订阅超时与重连) |
| `autoTransport(ws, http)` | WS 建连失败或握手超时时回落 HTTP；WS 一旦连通，后续固定使用它。调用帧发出后的断连直接抛给调用方，不经 HTTP 重发 |
| `ssrTransport(opts?)` | Web SSR 期间对接 `__kxed_ssr_call(name, inputJson, metaJson)` 并读写规范键脱水缓存，水合期命中 `__KXED_DATA__.calls` 后回落 `fallback`。`consumeOnce` 默认为 `true`，每条脱水数据只命中一次，之后的同名调用走 `fallback`；传 `false` 才保留缓存 |
| `tauriTransport(core?)` | Tauri 2 通过 `invoke("kxed_rpc")` 调用，支持 `kxed_rpc_cancel` 与每 32 帧 `kxed_rpc_ack` 背压 |
| `capacitorTransport(opts?)` | 调用原生 `KxedRpc` 插件（绕开移动端 WebView 跨域 Cookie/预检），支持离线 `503`、426 升级回调与 32 帧 `ackStream` |
| `webviewTransport(bridgeOrOpts?)` | 直连自研 WebView 双向通道 `window.__kxed_ipc__`，支持流式、`cancel` 与 256/32 背压确认 |
| `nshTransport(baseUrl?, opts?)` | 适配 NSH QuickJS `fetch`（优先 `res.text()` 解析）与 Bearer 凭据 |
| `subAppTransport(opts?)` | 子应用与小游戏受限传输，仅走 `kxed_sub_rpc`（`window.$kxedSubApp` 或校验 `hostOrigin` 的沙箱 `iframe` `MessageChannel`），不访问宿主的 `kxed_rpc` |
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

## WebSocket 订阅超时与重连

页面共用连接时，给单条订阅传 `AbortSignal`。调用方提前结束订阅时，传输会发出取消帧，其他订阅不受影响。只有准备关闭整个传输对象时才调用 `dispose()`。握手、首帧与第一条业务数据各有独立计时器，未配置或非正值不启动相应计时器。首帧与首条数据的计时只作用于还没交付过数据的订阅，已经收到数据的订阅续传时不再计时。

| 选项 | 从何时开始 | 超时结果 |
| --- | --- | --- |
| `connectTimeoutMs` | 创建 WebSocket 时 | 结束挂起的共享握手，报告 `rpc_ws_connect_timeout`。首次连接失败时 `autoTransport` 可回落到 HTTP |
| `streamFirstFrameTimeoutMs` | 发出该流的请求后 | 只取消未收到首帧的流，报告 `rpc_ws_first_frame_timeout` |
| `streamFirstItemBudgetMs` | 每次订阅尝试开始时，包含握手 | 第一条 `item` 超时报告 `rpc_ws_first_item_timeout`。握手仍可服务其他调用 |

例如握手用时 700 毫秒、发送后 400 毫秒才收到首条数据。即使两段分别满足 800 毫秒和 500 毫秒的限制，1000 毫秒的首条数据总预算仍会超时。单次调用可通过 `firstItemBudgetMs` 覆盖默认预算。

```ts
import { createRpc, wsTransport } from './kxed-rpc'

const transport = wsTransport('wss://api.example.com/_rpc/ws', {
  connectTimeoutMs: 800,
  streamFirstFrameTimeoutMs: 500,
  streamFirstItemBudgetMs: 1000,
  reconnect: { baseMs: 500, maxMs: 10_000 },
  onSubscriptionState({ id, name, state, attempt, lastSeq }) {
    console.info(id, name, state, attempt, lastSeq)
  },
})
const rpc = createRpc({ transport })
const abort = new AbortController()
const feed = rpc.orders.feed({ id: 7 }, {
  signal: abort.signal,
  firstItemBudgetMs: 1500,
  unsequenced: {
    onDone: 'complete',
    onTimeout: 'error',
    onRecoverableError: 'resubscribe',
    maxResubscribeAttempts: 3,
  },
})
for await (const change of feed) apply(change)
```

`onSubscriptionState` 依次报告订阅中 `subscribing`、收到数据 `active`、重连中 `reconnecting` 和关闭 `closed`。事件的 `id` 是传输内每次订阅的编号，用来区分同一过程的多条订阅。首次订阅的 `attempt` 是 0。共享连接关闭由 `onClose` 通知，可通过 `disposed` 区分主动释放。

所有续传和重订共用 `reconnect` 的指数退避，默认从 500 毫秒起、10 秒封顶，收到数据后清零。WebSocket 订阅首次建连失败一律抛出，`onRecoverableError: 'resubscribe'` 不会吞掉它。重订等待期间传输被 `dispose()` 或终局关闭时，订阅抛出对应错误。

### 可靠订阅如何续传

可靠订阅的数据带主题代际 `epoch`，主题重建后，它用来区分新旧两批相同的序号。收到 `epoch` 为 `e`、序号为 `42` 的事件后，SSE 重连发送 `Last-Event-ID: e:42`，WebSocket 重连发送 `resume_epoch: "e"` 和 `resume_from: 42`。没有 `epoch` 时只传序号。客户端收到 `topic_lagged` 会丢弃旧游标并重新订阅。需要恢复完整状态时，还应按[可靠推送手册](RELIABLE-PUSH.md#断线后恢复订阅)读取快照。

客户端只接受从 0 到 `Number.MAX_SAFE_INTEGER` 的整数序号。超出范围时抛出 `rpc_invalid_frame`，避免按舍入后的序号跳过事件。WebSocket 一旦建连成功，即使首个调用还没收到回执，也不会通过 HTTP 重发。已知是变更流时，带续订序号的异常帧会终止调用并报告 `rpc_invalid_frame`。

### 没有序号的流如何恢复

没有序号时，重新订阅可能收到重复数据或错过断线期间的变化。需要连续记录时，应使用服务端支持补发的可靠订阅。mutation 和没有过程描述的调用不按无序号策略重订，超时也不当作正常结束。

对无序号流，`wsTransport` 的 `unsequencedStream` 提供默认策略，单次调用用 `unsequenced` 逐项覆盖。

| 情况 | 可选策略 |
| --- | --- |
| 等待首帧或第一条数据超时 | `onTimeout` 对首帧超时和首条预算都生效，默认 `error`。允许空结果时可设为 `complete` |
| 收到 `done` | `onDone` 默认 `complete`。设为 `error` 抛出 `rpc_ws_stream_closed`，设为 `resubscribe` 重新订阅 |
| 断线、握手超时或其他可恢复错误 | `onRecoverableError` 设为 `error` 停止自动重连，设为 `resubscribe` 按策略重订。省略时保留外层原有重连逻辑 |

`isRecoverableError` 可调整错误判定。`maxResubscribeAttempts` 小于等于 0 或不填表示不限次数，正数才有上限，计的是整条订阅累计的重订次数，收到数据不清零。重订间隔由传输的 `reconnect` 决定。主动取消、终局关闭和释放连接都会停止重订。握手成功后、首帧发出前发生普通断线时，排队调用收到 `rpc_disconnected`。终局关闭时保留相应的关闭错误。调用 `dispose()` 后，在途调用结束，新调用返回「rpc_disposed」，需要重新创建传输对象。

可对照[握手和首帧测试](../assets/rpc-ts/client/tests/ws_timeouts.test.ts)与[首条数据预算测试](../assets/rpc-ts/client/tests/ws_budget.test.ts)核对多订阅并存、断线恢复及关闭后的行为。

## 类型映射、错误与版本保护

- 未覆盖重连策略时，查询流和订阅遇到 `rpc_disconnected`、`rpc_ws_connect_timeout` 和 503 `unavailable` 会退避重连，mutation 仍直接报错。可靠订阅需在服务端声明 `delivery = "reliable"`。
- 页面脚本 `$kxed.rpc`（`/_rpc/_client.js`）经 WebSocket 的 `await` 调用能拿到一元调用的值。它在调用帧上带 `ack_open: true`，服务端流开始推送前回 `open` 帧（见[协议帧](../../../docs/reference/SPEC.md#42-对外传输-_rpc)），无序号订阅据此在断线后按退避自动重订。mutation 和一元调用不重发。调用帧已发出、`open` 帧还没到时断线，不重订。
- `./app rpc ts` 只把运行时的类型名当作保留名，命名类型与之同名时生成失败。
- 变更流断线后直接抛错。断网时调用归属 `remote` 的过程，`hybridTransport` 和原生传输立即抛出 `503 unavailable`（`details.reason === "offline"`）。客户端不排队这些调用，联网后也不重放，避免重复写入。
- 用 `isRpcError(e, code?)` 判断错误。`RpcError` 提供 `status`、`code`、`fields`、`violations`、`details` 与 `failure`。
- 客户端发送的 `X-Kxed-Api` 低于 `rpc.min_api_version` 时，服务端返回 `426 rpc_upgrade_required`。`hybridTransport`、`ssrTransport`、`capacitorTransport`、`webviewTransport`、`nshTransport` 和 `subAppTransport` 会调用 `onUpgradeRequired` 回调，应用在回调里引导用户更新。`fetchTransport`、`wsTransport` 和 `tauriTransport` 没有这个选项，调用方从抛出的 `RpcError` 判断。
