# @kxed/game-pixi

基于 PixiJS 8、GSAP 与 SolidJS 2.0 的 2D 游戏渲染垂直扩展（可选集成 Spine 4.2）。

## 导出能力

- `ViewportAdapter`、`LayerManager`（6 层固定场景树）、`PixiStageManager`（WebGPU -> WebGL2 -> Canvas 三级降级与探测）。
- `AssetBundleManager`（资源包加载、缓存与纹理释放）、`ObjectPool` / `SpinePool`、`TimelineController`（GSAP）、`createSceneRoot`、`RollingNumber`。

## 安装

```bash
npm install @kxed/solid@0.0.19-alpha @kxed/game-core@0.0.19-alpha @kxed/game-pixi@0.0.19-alpha solid-js @solidjs/web pixi.js gsap
```

仅当使用 Spine 4.2 骨骼动画时再安装可选对等依赖 `@esotericsoftware/spine-pixi-v8`。完整接入指南见仓库 [NPM-PACKAGES.md](../../../docs/how-to/NPM-PACKAGES.md)。
