# @kxed/game-web

基于 `@kxed/solid` 与 SolidJS 2.0 的小游戏外层 WebUI 壳组件库。仅承担画布挂载、安全区/加载/重连/横竖屏提示及表单、长文本等浏览器原生 DOM 场景；游戏内 HUD、按钮、面板与弹窗优先在 `@kxed/game-pixi` 中使用 PixiJS 实现，详见 [NPM-PACKAGES.md](../../../docs/how-to/NPM-PACKAGES.md#ui-实现原则优先-pixijs收敛-solidjs-dom)。

## 导出能力

- `<PixiStage />`：SSR 安全画布桥接，内置 `webglcontextlost`/`webglcontextrestored` 恢复与 `ResizeObserver` 自适应。
- `<GameShell />`：统一游戏外壳，提供安全区适配（消费 `--kxed-safe-area-*` 变量并回落 `env(safe-area-inset-*)`）、Loading 遮罩、弱网重连遮罩与横竖屏提示；默认兜底文案为英文（`DEFAULT_GAME_SHELL_MESSAGES`），支持经 `messages` 或 `@kxed/game-core` 的 `createGameI18n` 动态注入并同步 `lang`/`dir`。
- `<CountdownBar />`：基于 `Connection.serverNow()` 校准的高频倒计时组件。
- `@kxed/game-web/styles.css`：零内联样式表，内置 `--kxed-safe-area-*` 安全区规则、移动端防误触规则与印度多书写系统及乌尔都语 Naskh 系统字体栈。

## 安装

```bash
npm install @kxed/solid@0.0.19-alpha @kxed/game-web@0.0.19-alpha solid-js @solidjs/web
```

完整接入指南见仓库 [NPM-PACKAGES.md](../../../docs/how-to/NPM-PACKAGES.md)。
