# kxed-webview

自行管理窗口和原生桥时，用这个包把 WebView 连接到[客户端核心](../core/README.md)。桌面入口使用 wry 和 tao 管理网页与窗口。移动端按平台实现资源请求和 IPC 回调。

## 连接主窗口

1. 创建 `ClientHost`、`HostCapabilityRegistry`，按需传入 `OtaManager`。使用 `host::WEBVIEW_CAPABILITIES` 声明 WebView 的传输能力。原生功能以 `HostCapabilityProvider` 注册。
2. 由 `IpcDispatcher` 接收请求。调用 `dispatch_raw` 时传入宿主读取的窗口标签和来源，并提供响应回调。`bridge_init_script` 生成主窗口启动脚本，页面通过 `window.__kxed_ipc__` 收发消息。
3. 桌面端用 `DesktopShellConfig::new` 指定标题与数据目录，再启动 `DesktopShell::run`。默认入口为 `kxed-app://localhost/index.html`。从 `serve_webview_request` 返回资源、内容类型和内容安全策略。

| 请求 | 处理方式 |
| --- | --- |
| `call` | 按 `callId` 关联 `resolve`、`reject` 或 `frame`，可带 `idempotencyKey`、`confirmation` 和 `stream` |
| `ack`、`cancel` | 按窗口和调用编号确认已消费的帧或取消调用 |
| `capability` | 从主窗口调用宿主已注册的能力与操作 |
| `ota_notify_ready` | 新页面启动后通知宿主，另检查待确认槽是否清空 |
| `sub_call` | 主通道拒绝并返回 `subapp_channel_isolated`，应交给子窗口的独立通道 |

## 隔离子窗口与移动端

桌面端用 `MultiWebviewContainer::open_child` 创建子窗口。`WebviewSubAppManager` 管理子应用，子窗口资产走 `protocol::serve_subapp_request`，只接收本应用的 `subapp-<app_id>` 主机名。关闭时调用 `close_child`。

- iOS 用 [KxedWebViewController](ios/Sources/KxedWebView/KxedWebViewController.swift) 接入 `KxedRustCoreBinding`，由 WKWebView 的自定义协议与消息处理器连接宿主。
- Android 实现 [KxedRustBridge](android/src/main/kotlin/dev/kxed/webview/KxedCoreBridge.kt)，将主壳和子应用的消息分别转交 Rust。子应用的 HTTPS 资产域名需匹配 `subapp-<app_id>.kxed.local`。
- `KxedMobileCore` 提供 Rust 层的 IPC 与资源解析。`ffi` 中的 C 接口只包含更新管理器、读取资产、释放和健康确认。完整 IPC 仍需要应用实现平台绑定。长时间订阅要使用能逐帧发送和确认的回调，避免等全部消息返回后再消费。

## 排查启动问题

Linux 出现白屏时检查 `LinuxWebKitProbe::detect()` 的结果与原因。可用 `KXED_WEBKIT_DISABLE_DMABUF=1` 验证 DMA-BUF 兼容性，或用 `KXED_WEBKIT_SOFTWARE_RASTER=1` 尝试软件渲染。后者也会禁止合成。

从仓库根目录运行 `cargo test --locked --manifest-path clients/Cargo.toml -p kxed-webview --test webview_core`。用例覆盖[消息、资源协议、隔离与渲染探测](tests/webview_core.rs)。移动端还需在应用中检查平台桥和触摸交互。
