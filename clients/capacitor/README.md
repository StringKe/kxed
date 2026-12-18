# Capacitor 移动端接入

已有 Capacitor 应用可以通过原生插件调用 kxed、接收资源更新和打开独立子页面。`@kxed/capacitor` 是仓库内的私有 TypeScript 包。把[桥接包](packages/capacitor/)、[iOS 插件](ios/Sources/KxedCapacitorPlugin/)和 [Android 插件](android/src/main/java/dev/kxed/capacitor/)接入宿主工程。

## 启动和登录

1. 参考 [启动示例](example/src/main.ts) 调用 `initCapacitorShell`，提供服务地址、`appId`、渠道、验签公钥与运行时版本。需要 WebSocket 时传入 `wsUrl`。原生环境默认清理当前来源残留的 Service Worker 和缓存，结果见 `swCleanup`。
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

## 更新和子页面

`KxedUpdaterClient` 调用原生更新插件，`OtaUpdaterStateMachine` 提供独立的 TypeScript 更新逻辑。服务端使用 [Delivery](../../crates/plugins/docs/DELIVERY.md) 生成资源。检查清单签名、吊销序号、最低运行时版本和文件摘要后再激活。运行时版本不足时先升级应用。

资源按摘要复用，下载完成后暂存在备用槽。切槽后默认等待启动确认 10 秒，未确认时回退并标记失败构建。按需包使用 `installPack`，通过 `cleanupLru` 回收旧资源。排查更新时同时检查活动槽、待确认槽和原生端的失败记录。

`KxedSubWebViewClient.openFromPack` 从已验证的分包清单提取入口、权限和允许连接的来源。传入当前吊销表及 `handlers`，先检查能力，再通过宿主原生界面确认高风险操作。没有确认回调时拒绝此类请求。关闭时等待返回句柄的 `dispose()`，释放监听和子窗口。

## 本地检查

从 `clients/capacitor` 运行以下命令。第一行只验证 TypeScript 层。第二行检查仓库内的配置和 Android 清单，Node 需能直接加载 TypeScript 文件。

```bash
(cd packages/capacitor && npm ci && npm run build && npm run check && npm test)
node scripts/cap-preflight.mjs --config capacitor.config.ts --android-manifest android/src/main/AndroidManifest.xml
```

在宿主执行 `cap sync` 前，再用 `--web-dir`、`--android-manifest` 和 `--ios-plist` 传入实际构建目录、应用清单和属性列表。先确认路径存在，脚本会跳过不存在的产物。`--strip --out <文件>` 可另写移除开发字段的 JSON，之后检查宿主使用的确实是这份配置。

预检通过时打印 `[cap-preflight] OK`。若发现 `server.url`、`cleartext`、`devUrl`、`dev_origin`、空的内容安全策略或原生壳中的 `sw.js`，先分开开发和发布配置，再重新构建。最终在设备上检查登录、断网恢复、子页面拒权和未确认版本回退。
