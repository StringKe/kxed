# @kxed/game-web

用 SolidJS 挂载游戏画布、显示加载进度和重连状态。可以只使用外壳。舞台由应用提供的适配器创建，接入 PixiJS 时再按[完整示例](../../../docs/how-to/NPM-PACKAGES.md#最小接入示例)安装游戏核心和渲染包。

```bash
npm install @kxed/solid@alpha @kxed/game-web@alpha solid-js@^2.0.5 @solidjs/web@^2.0.5
```

在页面入口引入 `@kxed/solid/styles.css` 和 `@kxed/game-web/styles.css`。

## 挂载画布

`PixiStage` 接受挂载函数或带 `mount` 的适配器。默认以 `ClientOnly` 包装，服务端显示 `fallback`。挂载函数接收容器和 `{ width, height, dpr }`，返回 `{ canvas, resize, destroy }`。其中 `destroy` 必须提供。

| 场景 | 处理方式 |
| --- | --- |
| 嵌入页面 | `mode="embedded"` 跟随容器，父元素要有尺寸。默认 `fullscreen`。`maxDpr` 默认 2 |
| 容器变化 | `ResizeObserver` 报告新宽高和像素比后调用 `resize` 与 `onResize`，跳过零尺寸和相同尺寸 |
| WebGL 上下文丢失 | 触发 `onContextLost`，恢复时触发 `onContextRestored`。只有设置 `remountOnContextRestore` 才销毁旧舞台并重挂 |
| 卸载或启动失败 | 卸载时断开观察、解绑画布监听并调用 `destroy`。异步挂载在卸载后才完成也会销毁返回的句柄。挂载函数若在交回句柄前抛错，需自行释放已分配资源并用 `onError` 告知页面 |

想把挂载函数单独定义、在多处复用时，用 `createPixiStageAdapter` 包装。

```ts
import { createPixiStageAdapter } from '@kxed/game-web'

export const boardStage = createPixiStageAdapter((container, { width, height }) => {
  const canvas = document.createElement('canvas')
  canvas.width = width
  canvas.height = height
  container.appendChild(canvas)
  return { canvas, resize: () => {}, destroy: () => canvas.remove() }
})
```

自己管理画布时，`computeStageSize(rect, devicePixelRatio, maxDpr)` 算出取整后的宽高和受上限约束的像素比。

## 外壳和倒计时

`GameShell` 读取平台、连接和可选的 `i18n`。默认启用安全区样式，优先读取 `--kxed-safe-area-*`，缺省时用系统安全区。`requiredOrientation` 默认 `any`，可以指定 `portrait` 或 `landscape` 显示旋转提示。

- `loading` 打开时隐藏重连层。`loadingProgress` 大于 0 且不超过 1 时按比例转换，`1` 表示 100%。其他有限数按百分比取整并限制在 0 到 100。
- 连接交给 `connection`，重试动作通过 `onRetry` 接入。可用 `loadingSlot`、`reconnectSlot`、`orientationSlot` 自定义内容。
- 文案优先使用各标签属性，再查 `messages`、`i18n` 下的 `kxed-shell-loading`、`kxed-shell-rotate-to-portrait`、`kxed-shell-rotate-to-landscape`、`kxed-shell-reconnecting`、`kxed-shell-disconnected`、`kxed-shell-retry`，最后使用 `DEFAULT_GAME_SHELL_MESSAGES` 英文文案。外壳会跟随语言和文字方向。

`CountdownBar` 的 `targetTimeMs` 是截止时间戳。当前时间优先取 `now()`，其次是 `connection.serverNow()`，最后是 `Date.now()`。默认间隔 100 毫秒，最小 16 毫秒。剩余 5 秒进入警告态，到期调用 `onExpire`。用 `format` 选择 `seconds`、`mm:ss` 或 `ss.d`，也可提供 `formatter`。截止时间已经过去时也会触发到期回调。不用进度条、只要格式化文字时，调用 `formatCountdown(remainingMs, 'mm:ss')`。

参见[挂载与销毁](tests/pixi_stage.test.tsx)、[外壳](tests/game_shell.test.tsx)和[倒计时](tests/countdown.test.tsx)用例。
