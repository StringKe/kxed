# @kxed/game (`{core,pixi,web}`)

基于 `@kxed/solid` 构建的纯粹 PixiJS 8 + Spine 4.2 + GSAP 2D 游戏渲染垂直扩展（所有跨端底座 `PlatformAdapter` / `Connection` / `ReconnectOverlay` / `ClientOnly` 均统一收归 `@kxed/solid`，零重复实现）。

## 子包划分

- `clients/game/core` (`@kxed/game-core`)：`MasterClock`（60/90/120fps `dt` 主时钟 + `QualityTier` 动态降级，订阅 `@kxed/solid` `PlatformAdapter` 切后台挂起与低内存降级）、`AudioController`（`bgm`/`sfx`/`voice` 三轨、可配置指针触发时机、忽略长按 `keydown` `repeat` 与托管/主动共享原生事件及 `Touch` 去重的手势解锁、首次 `resume()` 悬挂时新手势按代号重启解锁及切后台静音恢复）、`createGameBridge` 与 `createGameI18n`（启动词条分段加载、`prepare`/`commit` 原子切换与全系统字体栈）。
- `clients/game/pixi` (`@kxed/game-pixi`)：`ViewportAdapter`、`LayerManager`（6 层固定场景树）、`PixiStageManager`（WebGPU -> WebGL2 -> Canvas 三级自动降级并导出 `RendererBackendKind`，含 Linux WebKitGTK/DMA-BUF 降级探测，销毁默认仅回收本舞台拥有的动态纹理并保留受 `AssetBundleManager` 托管的共享纹理）、`AssetBundleManager`（对接 `DeliveryPlugin` `packs/<pack-id>` 与 CAS 共享池，支持 `createScope` 场景引用计数、在途取消确定性回收与 `unload` 释放 GPU 纹理）、`ObjectPool` / `SpinePool`（Spine 4.2）、`TimelineController`（GSAP）、`createSceneRoot`、`RollingNumber`。
- `clients/game/web` (`@kxed/game-web`)：`<PixiStage />`（兼容 `<ClientOnly>` SSR、`webglcontextlost`/`webglcontextrestored` 恢复与 `ResizeObserver`）、`<GameShell />`、`<CountdownBar />` 与零内联样式 `styles.css`。

## UI、动效与文字分工原则

游戏内 UI（HUD、按钮、结算面板、弹窗与提示）、交互/切场动效及多语言艺术字优先在 `@kxed/game-pixi` 的 PixiJS + GSAP（`TimelineController`）与 GPU 渲染管线内完成；`@kxed/game-web` 仅承担最外层画布壳、安全区/重连/横竖屏提示及表单/长文本等原生 DOM 场景。完整规范与推荐实现见 [GAME-UI-MOTION-TEXT.md](../../docs/how-to/GAME-UI-MOTION-TEXT.md)。
