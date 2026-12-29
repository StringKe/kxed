# @kxed/solid

在 SolidJS 2 页面里调用 kxed 过程、复用服务端查询结果，并接入浏览器或原生宿主。包提供接口和状态管理。业务过程的名称、输入和传输来自[生成的 TypeScript 客户端](../../crates/plugins/docs/RPC-TS.md)。

```bash
npm install @kxed/solid@alpha solid-js@^2.0.5 @solidjs/web@^2.0.5
```

按需引入 `@kxed/solid/styles.css`。用 [Solid 应用模板](templates/solid-app/) 查看 Vite、客户端和服务端入口。把模板复制到 Rust 工程的前端目录后，先启用 `vite` 特性，在工程根目录运行 `cargo run -- vite plugin <前端目录>/kxed-vite.ts` 导出插件，再安装依赖。模板的浏览器备用传输只发普通请求，需要订阅时传入支持流的 `Transport`。

## 在组件里读写数据

把 `Transport` 传给应用根部的 `RpcProvider`，也可以像下例这样直接交给查询。`notes.count` 对应 [kxed 快速开始](../../README.md#快速开始) 的查询。

```tsx
import { createRpcQuery, type Transport } from '@kxed/solid'

export function NoteCount(props: { transport: Transport }) {
  const count = createRpcQuery<Record<string, never>, number>({
    name: 'notes.count',
    input: {},
    transport: props.transport,
  })
  return <output>{count.data()}</output>
}
```

| 任务 | 使用方法与失败处理 |
| --- | --- |
| 查询 | 在 `<Loading>`、`<Errored>` 边界内读 `data()`，用 `isPending(() => count.data())` 判断等待状态。`refetch()` 重新请求，`mutate(value)` 只修改本地结果。SSR 脱水数据只消费一次，重新挂载的同名查询会重新请求。多个组件同时挂载同名同参查询时，只有第一个命中脱水数据 |
| 写入 | `createRpcMutation` 的 `mutateAsync` 在失败时抛错。`mutate` 则返回 `undefined`，要读取 `error()`。可用 `abort` 中止，`reset` 清空状态 |
| 订阅 | `createRpcStream` 暴露 `status()`、`latest()`、`items()` 和 `error()`。持续推送时设置 `maxItems` 限制保留条数。`stop` 停止，`restart` 重开，组件清理会中止底层流。输入变化触发重新订阅时，先清空旧条目 |
| 认证失效 | `401` 或认证过期会清除客户端脱水缓存并触发 `onAuthError`。收到 `426` 或 `rpc_upgrade_required` 时通过 `onUpgradeRequired` 通知更新逻辑 |

写入和订阅的写法如下。`RpcProvider` 里的组件不用再传 `transport`，组件要读公共设置时用 `useRpc()`。

```ts
import { createRpcMutation, createRpcStream } from '@kxed/solid'

export function useOrders() {
  const save = createRpcMutation<{ title: string }, { id: number }>({
    name: 'orders.create',
    idempotencyKey: () => crypto.randomUUID(),
  })
  const events = createRpcStream<void, { status: string }>({
    name: 'orders.events',
    maxItems: 100,
  })
  return { save, events }
}
```

`idempotencyKey` 写进 `idempotency-key` 请求头，服务端据此识别重复提交。给函数时每次调用取一个新值，同一次提交要重试时应传固定值。`maxItems` 不设时条目一直累积。

## 让首屏复用服务端查询

可运行的主包示例见 [Solid SSR 与 PWA](../../crates/kxed/examples/web-ssr-solid/README.md)。[服务端入口](../../crates/kxed/examples/web-ssr-solid/web/src/entry-server.tsx)负责生成首屏，[浏览器入口](../../crates/kxed/examples/web-ssr-solid/web/src/entry-client.tsx)接管。清单和脚本响应见 [Web 站点参考](../../crates/web-site/README.md#发布-web-manifest-和-service-worker)。

1. 服务端每个请求单独创建 `createSsrDehydrationStore({ context })`，把 `store` 与同一份 `context` 传给 `SsrContextProvider`。`createSsrHostTransport` 经 [Web SSR](../../crates/plugins/docs/WEB-SSR.md) 的 `__kxed_ssr_call` 调用。省略 `store` 时，Provider 不会自动创建缓存。
2. 用 `createSsrDehydrationScript(store, cspNonce)` 把可公开结果嵌入 HTML。它移除上下文的 `serverOnly`，不会替业务筛选查询结果。敏感数据不要放进页面。
3. 浏览器用 `readSsrDehydration()` 读取 `__KXED_DATA__`。只有 `tenant`、`viewerId`、`buildId`、过程名和规范化输入一致才复用结果。切换身份时刷新上下文并调用 `clearClientDehydrationCache()`。
4. 首屏重复请求时先检查作用域和输入。`canonicalJson` 规范化对象键的顺序，`CallOptions.serializedInput` 允许传输复用已序列化的输入。只在浏览器运行的组件放入 `ClientOnly`。

## 连接、平台与更新

- `createPlatformAdapter` 识别宿主、操作系统与显示模式。通过 `PlatformProvider` 和 `usePlatform` 读取安全区、可见性、网络与低内存事件。退出应用时释放手动创建的适配器。
- `createConnection({ transport, syncClock })` 管理连接状态。`serverNow()` 基于时钟样本校准。断线后调用 `reconnect(probe)`，让探测函数在失败时抛错。默认最多 5 次，间隔从 300 毫秒起，指数退避至 5 秒。`reconnect.probeTimeoutMs`（默认 10000）限制单次探测的时长，超时按失败处理。`onRecover` 可恢复业务订阅。写入是否重试由业务确定。
- `usePwaInstall` 收集安装提示，用户点击后调用 `promptInstall()`。`useWebPush` 处理通知权限、VAPID 公钥、订阅与退订。没有注册 Service Worker 时，订阅直接报错。订阅成功后仍需把序列化的结果提交给业务服务端。
- `useAppUpdate` 区分原生资源包、运行时升级、等待激活的 Service Worker 和预加载错误。`UpdateBanner` 展示状态。在用户可以操作页面后调用 `notifyReady`。原生模式会尝试注销当前来源残留的 Service Worker。`sessionStorage` 不可用时，预加载错误不会触发自动刷新。
- 使用仓库的 [Tauri 宿主](../tauri/README.md)时显式提供 `NativeUpdaterBridge`。Solid 默认的 `kxed_updater_notify_ready`、`kxed_updater_check` 和 `kxed_updater_apply` 与该宿主的命令不同。

下例将启动确认接到 Tauri 宿主。`invoke` 由应用注入。检查和应用更新需另接宿主的下载、验签与激活入口。

```ts
import { notifyReady } from '@kxed/solid'

export async function confirmBoot(invoke: (name: string) => Promise<unknown>) {
  return notifyReady({
    bridge: {
      async notifyReady() {
        await invoke('kxed_ota_notify_ready')
      },
    },
  })
}
```

### 断线遮罩

`ReconnectOverlay` 在连接处于重连中或已断开时盖住页面。它读 `createConnection` 返回的对象。`createGameConnection` 是 `createConnection` 的另一个名字。

```tsx
import { ReconnectOverlay, type Connection } from '@kxed/solid'

export function Offline(props: { connection: Connection }) {
  return (
    <ReconnectOverlay
      connection={props.connection}
      reconnectLabel="网络不稳定，正在重连"
      disconnectedLabel="连接已断开"
      retryLabel="重新连接"
      onRetry={() => void props.connection.reconnect()}
    />
  )
}
```

三个文案缺省是英文。「重新连接」按钮只在已断开且传了 `onRetry` 时出现。遮罩样式来自 `@kxed/solid/styles.css`。

### 安装、推送与更新提示

```tsx
import { Show } from 'solid-js'
import { UpdateBanner, useAppUpdate, usePwaInstall, useWebPush } from '@kxed/solid'

export function AppShell(props: { vapidPublicKey: string }) {
  const install = usePwaInstall()
  const push = useWebPush(props.vapidPublicKey)
  const update = useAppUpdate({ checkIntervalMs: 60 * 60 * 1000 })

  return (
    <>
      <UpdateBanner update={update} />
      <Show when={install.canInstall()}>
        <button onClick={() => void install.promptInstall()}>安装应用</button>
      </Show>
      <Show when={push.supported}>
        <button onClick={() => void push.subscribe()}>开启通知</button>
      </Show>
    </>
  )
}
```

- `canInstall()` 只在浏览器给出安装提示后为真。不支持安装提示的浏览器里按钮不出现。
- `subscribe` 会返回订阅内容，要自己发给服务端保存。浏览器要求在用户点击中申请通知权限。
- `useAppUpdate` 缺省监听 Service Worker 更新，切回前台时再检查一次。定时检查默认关闭，用 `checkIntervalMs` 打开。

### 其他导出

| 用途 | 导出 |
| --- | --- |
| 错误判断 | `isRpcError`、`getRpcErrorCode`、`getRpcErrorStatus` |
| 平台识别 | `detectPlatform`、`detectOs`、`detectDisplayMode`、`subscribeDisplayMode`、`createDocumentVisibilitySource` |
| SSR 上下文 | `useSsrContext`、`sanitizeSsrContext`、`scopeMatches`、`buildRpcCacheKey`、`buildSsrCallKey` |
| 推送订阅格式 | `serializePushSubscription`、`urlBase64ToUint8Array`、`uint8ArrayToUrlBase64` |

## 嵌入子应用

宿主用 `createSubAppHost` 注册允许的过程和能力，提供受限的 `executeSubRpc`。子应用用 `createSubAppBridge` 连接原生的 `window.$kxedSubApp` 或 iframe 的 `MessageChannel`，用 `subAppTransport` 调用过程。

iframe 要显式指定 `expectedHostOrigin` 或 `expectedHostOrigins`，例如 `https://app.example.com`。不接受星号和带路径的地址。`whenReady()` 默认等待 5 秒，超时回到 `standalone`，此时不能调用宿主。协议不兼容时处理 `subapp_protocol_unsupported`。握手完成后再读取语言、静音、用户和安全区，订阅后续变化。`SubAppPlayerInfo.avatarNo` 只保留正整数内置头像编号；`SubAppLifecycleEvent` 支持宿主推送 `reward_granted`（`placement`、`assistToken`、`grantToken` 与可选 `playSessionId`）。

宿主对 `call`、`stream` 和 `capability` 三种消息使用同一套 ACL 和高危能力确认。`onConfirmCapability(name, payload)` 对 `call` 和 `stream` 收到的 `payload` 是过程的 `input`。不符合过程名字符集的调用名（如 `storage./../x`）返回 403 `subapp_permission_denied`。宿主只把子应用传来的 `idempotency-key` 请求头交给 `executeSubRpc` 和 `streamSubRpc`，其他请求头一律丢弃。

默认要求宿主确认的能力见 `DEFAULT_HIGH_RISK_CAPABILITIES`。传入 `highRiskCapabilities` 会替换整份列表。即使有确认回调也要先匹配权限。退出页面时释放桥和消息监听，销毁子应用 port 客户端会结束等待中的流读取。

在本目录运行 `npm ci && npm run build && npm run typecheck && npm test`。构建同时生成浏览器和服务端入口。
