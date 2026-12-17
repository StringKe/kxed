# @kxed/game-pixi

基于 PixiJS 8、GSAP 与 SolidJS 2.0 的 2D 游戏渲染垂直扩展（可选集成 Spine 4.2）。

## 导出能力

- `ViewportAdapter`、`LayerManager`（6 层固定场景树：`bg`/`board`/`fx`/`hud`/`modal`/`toast`）、`PixiStageManager`（WebGPU -> WebGL2 -> Canvas 三级降级与探测，入口自动引入 `pixi.js/unsafe-eval` 以兼容严格 CSP）。
- `AssetBundleManager`（资源包加载、场景作用域引用计数 `createScope`、在途加载取消与确定性回收及纹理释放）、`ObjectPool` / `SpinePool`、`TimelineController`（GSAP）、`createSceneRoot`（以 SolidJS 信号直接驱动 Pixi 节点）、`RollingNumber`。

游戏内 HUD、按钮交互、转场动效与多语言艺术字（SVG 离线烘焙图集 / MSDF / GPU Filter 管线）优先在 PixiJS 内实现，详见 [GAME-UI-MOTION-TEXT.md](../../../docs/how-to/GAME-UI-MOTION-TEXT.md)。

## 安装

```bash
npm install @kxed/solid@0.0.19-alpha @kxed/game-core@0.0.19-alpha @kxed/game-pixi@0.0.19-alpha solid-js @solidjs/web pixi.js gsap
```

仅当使用 Spine 4.2 骨骼动画时再安装可选对等依赖 `@esotericsoftware/spine-pixi-v8`。完整接入指南见仓库 [NPM-PACKAGES.md](../../../docs/how-to/NPM-PACKAGES.md)。
