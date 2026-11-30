# `@stringke/game-framework-pixi`

基于 `PixiJS 8`、`Spine 4.2`（`@esotericsoftware/spine-pixi-v8`）、`GSAP` 与 `SolidJS`（无 DOM 纯响应式）的通用 2D 游戏渲染与动画框架底座。支持 60 / 90 / 120 fps 单时钟渲染与动态画质降级，零具体游戏玩法耦合。

## 模块总览

- `ViewportAdapter`（`src/viewport.ts`）：支持 9:16 竖屏与 16:9 横屏设计分辨率、安全区缩放与居中计算、屏幕与设计坐标双向转换，并可响应式绑定舞台容器。
- `LayerManager`（`src/layers.ts`）：固定 6 层场景树（`bg` -> `board` -> `fx` -> `hud` -> `modal` -> `toast`），禁用 `sortableChildren`，杜绝散写 `zIndex`。
- `PixiStageManager`（`src/stage.ts`）：接入 `@stringke/game-framework-core` 的 `MasterClock` 单一主时钟，关闭 Pixi `autoStart`，每帧按 `gsap.updateRoot` -> 活跃 Spine `update(dt)` -> `preRenderHook` -> `app.render()` 顺序驱动；WebGPU 优先并自动回退 WebGL2，默认 `antialias: false`、`resolution` 上限 2，并响应 `QualityTier` 动态调整渲染分辨率。
- `AssetBundleManager`（`src/assets.ts`）：封装 `PIXI.Assets` 分包加载、并发去重、多包进度聚合、后台预加载与批量 `unload` 释放 GPU 纹理，兼容 AssetPack manifest。
- `ObjectPool` / `SpinePool`（`src/pool.ts`）：通用对象池与 Spine 专用对象池；创建实例时强制 `spine.autoUpdate = false` 纳入统一主时钟，提供可打断的 Promise 播放接口。
- `TimelineController`（`src/timeline.ts`）：GSAP 时间轴总控，支持统一 `setTimeScale(n)` 倍速、`skipAll()` 一键收口终态与 `killAll()` 批量清理。
- `createSceneRoot`（`src/reactive.ts`）：将 SolidJS `createRoot` 绑定到 Pixi `Container` 生命周期，容器销毁时自动清理全部 `createEffect` 与 `onCleanup`。
- `RollingNumber`（`src/rolling_number.ts`）：基于 `BitmapText` 与 GSAP 的数值滚动组件，支持整数与 `Money` 值对象格式化及一键收口，避免动态 `PIXI.Text` 反复重建纹理。

## 开发与校验

```bash
npm install
npm run typecheck
npm run test
npm run build
```
