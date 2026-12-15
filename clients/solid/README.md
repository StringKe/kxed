# @kxed/solid

通用跨端 SolidJS 2.0（`solid-js >= 2.0.5`、`@solidjs/web >= 2.0.5`）前端基座，供 Web / PWA / iframe / Tauri / CapacitorJS / 自研 `kxed-webview` 共享。

## 模块组成

- **RPC 与 SSR 脱水（Solid 2.0 Scheme B）**：
  - `createRpcQuery`：基于 Solid 2.0 异步衍生信号，自然接入 `<Loading>`、`<Errored>` 与 `isPending(() => q.data())`（无 1.x `loading()`/`error()` 字段）；客户端水合同步命中 `<script id="__KXED_DATA__">` 脱水缓存，并按 `(tenant, viewer_id, build_id)` 严格隔离；单次计算 `canonicalInput` 并经 `CallOptions.serializedInput` 复用，避免重复序列化。
  - `createSsrHostTransport`：面向 `WebSsrPlugin` `__kxed_ssr_call` 的零重复序列化传输层，优先复用 `options.serializedInput`，空输入/空请求头直接传空串 `''` 以跳过 Rust 侧多余 JSON 解析。
  - `SsrContextProvider`（`store` 可选，省略时不额外分配冗余脱水缓存）、`ClientOnly`（基于 `onSettled`）、`createRpcMutation`、`createRpcStream`（双参 `createEffect` 清理自动中止底层流）。
- **热更新与启动健康**：`useAppUpdate()`（聚合原生 A/B 槽/底座升级、PWA SW `waiting` 激活、`426 rpc_upgrade_required` 与 `vite:preloadError` 软刷新恢复）、`notifyReady()`（统一向原生壳报告健康并注销原生壳残留 Service Worker）。
- **子应用桥接 SDK**：`createSubAppBridge` / `subAppTransport` / `createSubAppHost`（兼容原生 `atDocumentStart` 冻结对象 `window.$kxedSubApp` 与沙箱 `iframe` `MessageChannel`，强制经受限 `kxed_sub_rpc` 与 Capability ACL 校验）。
- **跨端基础设施**：`PlatformAdapter` / `usePlatform()`、`Connection`（`GameConnection` 别名 + `serverNow()` + `ReconnectOverlay`）、`Money`（`bigint` 零浮点误差与多币种格式化）、`StateMachine`、`VirtualList`、`OverlayModal`、`createI18n` 与零内联样式 `styles.css`。
- **模板**：`templates/solid-app/` 提供标准 SolidJS 2.0 客户端 + `WebSsrPlugin`（`await renderToStream`）服务端入口与 Vite 配置模板。
