# @kxed/solid

面向 kxed 框架核心能力的 SolidJS 2.0（`solid-js >= 2.0.5`、`@solidjs/web >= 2.0.5`）跨端运行时基座，供 Web / PWA / iframe / Tauri / CapacitorJS / 自研 `kxed-webview` 共享。

## 模块组成

- **RPC 与 SSR 脱水（Solid 2.0 Scheme B）**：
  - `createRpcQuery`：基于 Solid 2.0 异步衍生信号，自然接入 `<Loading>`、`<Errored>` 与 `isPending(() => q.data())`（无 1.x `loading()`/`error()` 字段）；客户端水合同步命中 `<script id="__KXED_DATA__">` 脱水缓存，并按 `(tenant, viewer_id, build_id)` 严格隔离；`canonicalJson` 采用基本类型零分配快路径与 `safe-stable-stringify` 确定性序列化，并经 `CallOptions.serializedInput` 复用。
  - `createSsrHostTransport`：面向 `WebSsrPlugin` `__kxed_ssr_call` 的零重复序列化传输层，优先复用 `options.serializedInput`，空输入/空请求头直接传空串 `''` 以跳过 Rust 侧多余 JSON 解析。
  - `SsrContextProvider`（`store` 可选，省略时不额外分配冗余脱水缓存）、`ClientOnly`（基于 `onSettled`）、`createRpcMutation`、`createRpcStream`（双参 `createEffect` 清理自动中止底层流）。
- **平台适配与连接恢复**：`PlatformAdapter` / `PlatformProvider` / `usePlatform()`（宿主识别、安全区、前后台可见性、网络与低内存告警）、`Connection`（`GameConnection` 别名、`serverNow()` 时钟校准、指数退避重连与 `ReconnectOverlay`）。
- **热更新与启动健康**：`useAppUpdate()`（聚合原生 A/B 槽/底座升级、PWA SW `waiting` 激活、`426 rpc_upgrade_required` 与 `vite:preloadError` 软刷新恢复）、`UpdateBanner`、`notifyReady()`（统一向原生壳报告健康并注销原生壳残留 Service Worker）。
- **子应用桥接 SDK**：`createSubAppBridge` / `subAppTransport` / `createSubAppHost`（兼容原生 `atDocumentStart` 冻结对象 `window.$kxedSubApp` 与沙箱 `iframe` `MessageChannel`，支持 `SUBAPP_PROTOCOL_VERSION` 双向版本协商、多环境 `expectedHostOrigins` fail-closed 白名单、`handshake_ack` 初始上下文与 `whenReady(timeoutMs)` 超时回落 `standalone`、`locale_change`/`audio_change`/`account_change` 生命周期同步，以及可配置 `highRiskCapabilities` 与 Capability ACL 校验）。
- **样式与模板**：零内联样式 `styles.css`（仅包含基础 Token、`.kxed-button*`、`.kxed-reconnect-*` 与 `.kxed-update-banner*`）；`ReconnectOverlay` 默认采用英文兜底文案并支持 props 注入；`templates/solid-app/` 提供标准 SolidJS 2.0 客户端 + `WebSsrPlugin`（`await renderToStream`）服务端入口与 Vite 配置模板。
