# @kxed/solid

通用跨端 SolidJS 前端基座（供 Web / PWA / iframe / Tauri / CapacitorJS / 自研 `kxed-webview` 共享）。

## 模块组成

- **RPC 与 SSR 脱水**：`createRpcQuery`（自动写入/复用 `<script id="__KXED_DATA__">` 脱水缓存，并按 `(tenant, viewer_id, build_id)` 严格隔离）、`createRpcMutation`、`createRpcStream`（`onCleanup` 自动 Abort 与取消底层流）、`SsrContextProvider`、`ClientOnly`。
- **热更新与启动健康**：`useAppUpdate()`（聚合原生 A/B 槽/底座升级、PWA SW `waiting` 激活、`426 rpc_upgrade_required` 与 `vite:preloadError` 软刷新恢复）、`notifyReady()`（统一向原生壳报告健康并注销原生壳残留 Service Worker）。
- **子应用桥接 SDK**：`createSubAppBridge` / `subAppTransport` / `createSubAppHost`（兼容原生 `atDocumentStart` 冻结对象 `window.$kxedSubApp` 与沙箱 `iframe` `MessageChannel`，强制经受限 `kxed_sub_rpc` 与 Capability ACL 校验）。
- **跨端基础设施**：`PlatformAdapter` / `usePlatform()`、`Connection`（`GameConnection` 别名 + `serverNow()` + `ReconnectOverlay`）、`Money`（`bigint` 零浮点误差与多币种格式化）、`StateMachine`、`VirtualList`、`OverlayModal`、`createI18n` 与零内联样式 `styles.css`。
- **模板**：`templates/solid-app/` 提供标准 SolidJS 客户端 + `WebSsrPlugin` (`render(req)`) 服务端入口与 Vite 配置模板。
