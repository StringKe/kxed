# Capacitor 移动端接入

已有 Capacitor 应用可以通过原生插件调用 kxed、接收资源更新和打开独立子页面。`@kxed/capacitor` 是仓库内的私有 TypeScript 包。把[桥接包](packages/capacitor/)、[iOS 插件](ios/Sources/KxedCapacitorPlugin/)和 [Android 插件](android/src/main/java/dev/kxed/capacitor/)接入宿主工程。

## 启动和登录

1. 参考 [启动示例](example/src/main.ts) 调用 `initCapacitorShell`，提供服务地址、`appId`、渠道、验签公钥与运行时版本。需要 WebSocket 时传入 `wsUrl`。原生环境默认清理当前来源残留的 Service Worker 和缓存，结果见 `swCleanup`。安装示例依赖前，先在 `packages/capacitor` 里运行 `npm ci && npm run build`，因为示例经 `file:` 引用它的构建产物。
2. `loginContracts` 默认匹配 `['auth.login', 'login']`，`logoutContracts` 默认匹配 `['auth.logout', 'logout']`。应用自定义过程名时传入相应数组。令牌由平台存储管理。
3. 将 `shell.transport` 交给客户端。新页面能正常工作后再调用 `shell.notifyReady()`，检查 `confirmed`、`activeSlot` 和 `build`。

## 选择执行位置

`capacitorTransport` 经 `KxedRpc` 发出普通调用或流请求，支持幂等键、API 版本和取消信号。离线请求得到 `503 unavailable`，取消得到 `499 rpc_cancelled`。流按调用编号路由，消费端每 32 帧确认一次，未确认窗口为 256 帧。

`capacitorHybridTransport` 接收 `remote`、`localPrefixes`、`internalProcedures` 和本地执行器。没有 `remote` 时全部在本地执行。有远端时只把内部过程和匹配前缀的过程留在本地。

| 要处理的问题 | 操作 |
| --- | --- |
| 同名过程在本地和远端冲突 | 用 `verifyRemote(describe, localDeclaredProcedures)` 检查。遇到 `rpc_placement_conflict` 时修正声明或前缀 |
| 本地调用找不到执行器 | 依次检查 `localExecutors`、`nativeExecutors`、`uniffiBridge` 和 `wasmWorker`。映射优先精确名称，再用以点结尾的最长前缀。没有匹配项时返回 `local_procedure_not_found` |
| 移动端要执行 Rust 逻辑 | 用进程内 UniFFI 桥。配置回环 HTTP 监听会被拒绝 |
| 接口要求升级 | `initCapacitorShell` 在 `426` 或 `rpc_upgrade_required` 后发起更新检查。原调用仍以失败结束，升级后再决定是否重试 |

本地执行 Rust 逻辑有两种办法，编译成 WASM 放在 Web Worker 里，或编译成原生库经 UniFFI 在进程内调用。下例把两者接到混合传输上。`remote`、`worker` 与 `bridge` 由应用提供。

```ts
import {
  capacitorHybridTransport,
  type CapacitorHybridOptions,
  type HybridTransport,
} from '@kxed/capacitor'

export function createTransport(
  remote: CapacitorHybridOptions['remote'],
  wasmWorker: CapacitorHybridOptions['wasmWorker'],
): HybridTransport {
  return capacitorHybridTransport({ remote, wasmWorker, localPrefixes: ['pricing.'] })
}
```

返回的 `HybridTransport` 多两个方法。`placement(name)` 返回 `local` 或 `remote`，用来确认某个过程实际在哪里执行。`verifyRemote` 检查两端的声明是否冲突。需要单独使用执行器时调用 `createWasmWorkerExecutor`（单次调用缺省 15 秒超时，用完调用 `dispose`）或 `createUniffiExecutor`。

## 更新和子页面

`KxedUpdaterClient` 调用原生更新插件，`OtaUpdaterStateMachine` 提供独立的 TypeScript 更新逻辑。服务端使用 [Delivery](../../crates/plugins/docs/DELIVERY.md) 生成资源。检查清单签名、吊销序号、最低运行时版本和文件摘要后再激活。运行时版本不足时先升级应用。最低运行时版本按 SemVer 2.0 比较，`0.0.19-alpha.1` 低于 `0.0.19`。

`OtaUpdaterStateMachine` 的 `remote` 只交原始字节，不交解析好的对象：

| 方法 | 返回 | 状态机的校验 |
| --- | --- | --- |
| `fetchLatestJson` | `latest.json` 原始字节 | 用 `fetchLatestSignature` 的签名验证这份字节，之后只从这份字节解析清单 |
| `fetchRevocations` | `revocations.json` 原始字节和 `revocations.json.sig` 的内容；服务端返回 404 时返回 `null` | 用同一把公钥验签，字段按服务端的 snake_case 读取。签名不符时拒绝更新。`app_id` 和构造时传入的 `appId` 不同时以 `revocation_app_mismatch` 拒绝。两种拒绝都不推进已记录的序号。见过吊销表之后再拿到 `null`，以 `revocation_list_missing` 拒绝 |
| `fetchBundle` | `package.url` 指向的整包原始字节，也就是服务端发布的 zip | 字节的 SHA-256 必须等于已签名清单里的 `package.sha256`，否则以 `bundle_sha256_mismatch` 拒绝，不解包 |

`package.sha256` 是整包的摘要，和 Android、iOS、Rust 端的校验方式一致，可以和原生端共用同一个 channel。解包由宿主实现：构造时传入 `unpackBundle(bytes)`，返回 `{ path, bytes }` 条目列表。状态机自己计算每个条目的 SHA-256，不信任任何未签名的摘要。任一条目路径为空、含 `..` 或 `.` 段、含空段或 `\`、以 `/` 开头时，以 `unsafe_asset_path` 拒绝；含 `sw.js` 时以 `forbidden_service_worker_in_native_bundle` 拒绝。拒绝发生在写入 CAS 和槽位之前。

资源按摘要复用，每次下载整包，解包后内容已在 CAS 中的条目不再重复存储，然后暂存在备用槽。切槽后默认等待启动确认 10 秒，未确认时回退并标记失败构建。

按需包使用 `installPack(packId)`：原生端自己下载 `pack.json` 和签名，验签、查吊销表后按签名里的 `url`、`size` 和 `sha256` 下载整包，JS 不经手清单内容。原生端的 `baseUrl` 必须是 `https://`，只有回环地址允许 `http://`。下载有大小上限，状态写盘失败直接报错。`asset-manifest.json` 列出却不在整包里的文件直接报错。原生端只在 `revocations.json` 验签通过后使用吊销表，按包摘要、分包 id 和签发密钥吊销都生效，序号和缺失的处理与上表一致。

通过 `cleanupLru` 回收旧资源。排查更新时同时检查活动槽、待确认槽和原生端的失败记录。

`KxedSubWebViewClient.openFromPack` 从已验证的分包清单提取入口、权限和允许连接的来源。传入当前吊销表及 `handlers`，先检查能力，再通过宿主原生界面确认高风险操作。没有确认回调时拒绝此类请求。自己实现打开子页面的流程时，先调用 `assertPackNotRevoked(pack, revocations)`，分包被吊销时它抛 `sub_pack_revoked`。不传吊销表时它直接通过。关闭时等待返回句柄的 `dispose()`，释放监听和子窗口。打开失败时监听已经移除，不会拿到 `dispose`。吊销表按服务端字段读取，`revoked_packages` 按摘要吊销，`revoked_packs` 按分包 id 或摘要吊销。

`window.$kxedSubApp.call` 每次调用都有期限，默认 30 秒。`buildSubAppBootstrapScript` 和 `KxedSubWebViewClient.openFromPack` 都接受 `callTimeoutMs`，Android 与 iOS 插件注入的脚本行为相同。宿主一直不回复时以 `504 sub_rpc_timeout` 结束，之后到达的回复被丢弃。调用时传入的 `signal` 在等待期间也生效，中止时以 `499 rpc_cancelled` 结束。要等用户操作的能力（例如支付）需调大 `callTimeoutMs`，否则子页面可能先看到超时，宿主端却已经执行完成。

## 本地检查

从 `clients/capacitor` 运行以下命令。第一行只验证 TypeScript 层。第二行检查仓库内的配置和 Android 清单，Node 需能直接加载 TypeScript 文件。

```bash
(cd packages/capacitor && npm ci && npm run build && npm run check && npm test)
node scripts/cap-preflight.mjs --config capacitor.config.ts --android-manifest android/src/main/AndroidManifest.xml
```

在宿主执行 `cap sync` 前，再用 `--web-dir`、`--android-manifest` 和 `--ios-plist` 传入实际构建目录、应用清单和属性列表。先确认路径存在，脚本会跳过不存在的产物。`--strip --out <文件>` 可另写移除开发字段的 JSON，之后检查宿主使用的确实是这份配置。

预检通过时打印 `[cap-preflight] OK`。若发现 `server.url`、`cleartext`、`devUrl`、`dev_origin`、空的内容安全策略或原生壳中的 `sw.js`，先分开开发和发布配置，再重新构建。最终在设备上检查登录、断网恢复、子页面拒权和未确认版本回退。
