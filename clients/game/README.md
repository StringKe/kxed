# @kxed/game (`{core,pixi,web}`)

基于 `@kxed/solid` 构建的纯粹 PixiJS 8 + Spine 4.2 + GSAP 2D 游戏渲染垂直扩展（所有跨端底座 `PlatformAdapter` / `Connection` / `ReconnectOverlay` / `ClientOnly` 均统一收归 `@kxed/solid`，零重复实现）。

## 子包划分

- `clients/game/core` (`@kxed/game-core`)：`MasterClock`（60/90/120fps `dt` 主时钟 + `QualityTier` 动态降级，订阅 `@kxed/solid` `PlatformAdapter` 切后台挂起与低内存降级）与 `AudioController`（`bgm`/`sfx`/`voice` 三轨、首次手势解锁与切后台静音恢复）。
- `clients/game/pixi` (`@kxed/game-pixi`)：`ViewportAdapter`、`LayerManager`（6 层固定场景树）、`PixiStageManager`（WebGPU -> WebGL2 -> Canvas 三级自动降级并导出 `RendererBackendKind`，含 Linux WebKitGTK/DMA-BUF 降级探测）、`AssetBundleManager`（对接 `DeliveryPlugin` `packs/<pack-id>` 与 CAS 共享池，支持 `unload` 释放 GPU 纹理）、`ObjectPool` / `SpinePool`（Spine 4.2）、`TimelineController`（GSAP）、`createSceneRoot`、`RollingNumber`。
- `clients/game/web` (`@kxed/game-web`)：`<PixiStage />`（兼容 `<ClientOnly>` SSR、`webglcontextlost`/`webglcontextrestored` 恢复与 `ResizeObserver`）、`<GameShell />`、`<CountdownBar />` 与零内联样式 `styles.css`。

## UI 分工原则

游戏内 UI（HUD、按钮、结算面板、游戏内弹窗与提示）优先在 `@kxed/game-pixi` 中基于 `LayerManager`（`hud`/`modal`/`toast` 层）与 `createSceneRoot` 渲染；`@kxed/game-web` 仅承担最外层画布壳、安全区/重连/横竖屏提示及表单/长文本等原生 DOM 场景。完整说明见 [NPM-PACKAGES.md](../../docs/how-to/NPM-PACKAGES.md#ui-实现原则优先-pixijs收敛-solidjs-dom)。
