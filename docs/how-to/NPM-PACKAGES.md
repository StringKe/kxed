# 前端与小游戏 npm 包接入与发布

[操作指南](README.md)

已有 SolidJS 2 项目可以只接入 RPC，也可以加上主时钟、PixiJS 舞台和页面外壳。需要原生宿主时先读[客户端选择](../../clients/README.md)。

## 选择包

| 包 | 用途 | 除 SolidJS 外需要的依赖 |
| --- | --- | --- |
| [@kxed/solid](../../clients/solid/README.md) | RPC 查询、服务端渲染、平台状态、PWA、子应用与更新 | `@solidjs/web` |
| [@kxed/fluent](../../clients/fluent/README.md) | Fluent 文案、按需加载语言、在线更新文案 | 无，只用核心时也不需要 SolidJS |
| [@kxed/game-core](../../clients/game/core/README.md) | 时钟、声音、多语言文案、宿主桥 | `@kxed/fluent`、`@kxed/solid` |
| [@kxed/game-pixi](../../clients/game/pixi/README.md) | 渲染后端、视口、场景资源、动画与纹理释放 | `@kxed/fluent`、`@kxed/solid`、`@kxed/game-core`、`pixi.js` 和 `gsap`，Spine 可选 |
| [@kxed/game-web](../../clients/game/web/README.md) | 挂载画布、显示加载与重连状态、倒计时 | `@kxed/solid`、`@solidjs/web`，游戏核心与 Pixi 包可选 |

`clients/game` 只负责管理 npm 工作区。`@kxed/capacitor` 是私有的原生桥接包。接入这五个前端包不要求编译 Rust。

## 安装命令

包清单要求 Node.js 20 或更高版本。仓库发布工作流使用 Node.js 22。先确认当前工程的 Vite 与 Node.js 版本相容。只做业务页面时，安装第一行的三个包即可。

```bash
npm install @kxed/solid@alpha solid-js@^2.0.5 @solidjs/web@^2.0.5
npm install @kxed/fluent@alpha @kxed/game-core@alpha @kxed/game-pixi@alpha @kxed/game-web@alpha pixi.js@^8.0.0 gsap@^3.12.0
```

使用 Spine 动画时另装 `@esotericsoftware/spine-pixi-v8@^4.2.0`。`alpha` 会随发布移动。需要复现构建时保留锁文件，按各包实际版本固定依赖。可用 `npm ls @kxed/solid solid-js @solidjs/web` 检查宿主与游戏是否解析到同一套运行时。

## 最小接入示例

已配置 Solid 的 Vite 工程可以把下例放入浏览器入口 `src/main.tsx`。页面需要 `<div id="app"></div>`。TypeScript 使用 `"jsx": "preserve"` 和 `"jsxImportSource": "@solidjs/web"`。Vite 配置见[应用模板](../../clients/solid/templates/solid-app/vite.config.ts)。

```tsx
import '@kxed/solid/styles.css'
import '@kxed/game-web/styles.css'
import { render } from '@solidjs/web'
import { Application, Graphics } from 'pixi.js'
import { createPlatformAdapter } from '@kxed/solid'
import { createMasterClock } from '@kxed/game-core'
import { createPixiStageManager } from '@kxed/game-pixi'
import { GameShell, PixiStage, type PixiStageMountFn } from '@kxed/game-web'

const platform = createPlatformAdapter()

const mount: PixiStageMountFn = async (_container, size) => {
  const app = new Application()
  const clock = createMasterClock({ platform })
  const stage = createPixiStageManager({ clock, app, devicePixelRatio: size.dpr })
  const destroy = () => {
    clock.stop()
    stage.destroy()
    clock.dispose()
  }

  try {
    await stage.init({ width: size.width, height: size.height, background: 0x142236 })
    const dot = new Graphics().circle(0, 0, 14).fill(0xffbd4a)
    app.stage.addChild(dot)
    stage.addPreRenderHook((_, elapsed) => {
      dot.x = app.screen.width * (0.5 + 0.3 * Math.sin(elapsed))
      dot.y = app.screen.height / 2
    })
    clock.start()
    return {
      canvas: app.canvas,
      resize(width, height, dpr) {
        app.renderer.resize(width, height, Math.min(dpr, stage.resolution()))
      },
      destroy,
    }
  } catch (error) {
    destroy()
    throw error
  }
}

const unmount = render(() => (
  <GameShell platform={platform}>
    <PixiStage adapter={mount} onError={console.error} />
  </GameShell>
), document.getElementById('app')!)

export function closeGame() {
  unmount()
  platform.dispose()
}
```

在开发服务器打开页面，应看到深蓝画布和水平移动的圆点。调整窗口尺寸，圆点沿新的水平中线移动。切到后台再返回，位置不会一次跨过整段暂停时间。宿主离开游戏页面时调用 `closeGame()`。

画布没有出现时先检查容器宽高和 `onError`。在服务端渲染的应用中，把访问 `document` 和创建舞台的操作留在浏览器入口。切换语言、释放资源和管理转场见[小游戏 UI、动效与多语言文字](GAME-UI-MOTION-TEXT.md)。

## 维护者本地检查

在仓库根目录按依赖顺序构建。游戏工作区通过本地覆盖使用刚构建的 Fluent 和 Solid 包。

```bash
(cd clients/fluent && npm ci && npm run build && npm run typecheck && npm test && npm pack --dry-run)
(cd clients/solid && npm ci && npm run build && npm run typecheck && npm test && npm pack --dry-run)
(cd clients/game && npm ci && npm run build && npm run typecheck && npm test)
(cd clients/game/core && npm pack --dry-run)
(cd clients/game/pixi && npm pack --dry-run)
(cd clients/game/web && npm pack --dry-run)
```

检查每份 tarball 的 `dist`、`README.md` 和 `package.json`。确认入口、类型声明和样式表能从 `exports` 解析。发布依赖中不能包含 `file:`、`workspace:` 或 `link:` 引用。不要把测试、源码目录或密钥装进包。

## 版本与发布

[Publish NPM Packages](../../.github/workflows/publish-npm.yml) 使用各包自己的 `package.json` 判断版本。五个包的基础版本 `X.Y.Z` 必须一致，预发布后缀可以不同。例如同一基础版本下，`game-core` 可发布 `alpha.5`，`game-pixi` 可发布 `alpha.6`。升级某个包时还要核对依赖方的 `peerDependencies` 下限。

1. 先在工作流选择目标 `ref`，手动勾选 `dry_run`，核对构建、测试与打包清单。关闭 `dry_run` 会尝试实际发布。
2. 自动发布匹配 `npm-v0.0.*` 或 `v0.0.*` 的推送标签。去掉可选的 `npm-` 后，标签必须与至少一个包的 `v<完整版本>` 相同。
3. `dist_tag=auto` 根据 `@kxed/solid` 的版本为本次所有包选择标签。`alpha` 和 `beta` 使用同名标签，`rc` 使用 `next`，其余使用 `latest`。手动发布可以显式选择 `alpha`、`beta` 或 `latest`。
4. 发布步骤需要仓库密钥 `NPM_TOKEN`。顺序为 `fluent`、`solid`、`game-core`、`game-pixi`、`game-web`。已经存在的同名同版本包会跳过。中断后先核对各包版本和标签，再决定是否重跑。
