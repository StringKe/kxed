# @kxed/game-web

基于 `@kxed/solid` 与 SolidJS 2.0 的小游戏 WebUI 壳组件库。

## 导出能力

- `<PixiStage />`：SSR 安全画布桥接，内置 `webglcontextlost`/`webglcontextrestored` 恢复与 `ResizeObserver` 自适应。
- `<GameShell />`：统一游戏外壳，提供安全区适配、Loading 遮罩、弱网重连遮罩与横竖屏提示。
- `<CountdownBar />`：基于 `Connection.serverNow()` 校准的高频倒计时组件。
- `@kxed/game-web/styles.css`：零内联样式表。

## 安装

```bash
npm install @kxed/solid@0.0.19-alpha @kxed/game-web@0.0.19-alpha solid-js @solidjs/web
```

完整接入指南见仓库 [NPM-PACKAGES.md](../../../docs/how-to/NPM-PACKAGES.md)。
