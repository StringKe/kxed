# 前端与小游戏 npm 包接入与发布

本指南说明如何在独立前端工程或小游戏工程中安装 kxed 官方前端包，以及维护者如何构建、核对并发布新版本。

## 1. 发布包清单与依赖顺序

kxed 在 npmjs.org 的 `@kxed` 组织下公开发布 4 个纯前端 ESM 包（零 Rust 工具链依赖），按依赖从底到顶分为四层：

| 顺序 | 包名 | 仓库目录 | 核心能力 | 主要对等依赖 |
| --- | --- | --- | --- | --- |
| 1 | `@kxed/solid` | `clients/solid` | SolidJS 2.0 跨端底座：RPC、SSR 脱水、`PlatformAdapter`、`Connection`、热更新与 `SubApp` 桥接 | `solid-js@^2.0.5`、`@solidjs/web@^2.0.5` |
| 2 | `@kxed/game-core` | `clients/game/core` | 2D 游戏主时钟 `MasterClock`（60/90/120fps 与 `QualityTier`）及三轨 `AudioController` | `@kxed/solid`、`solid-js@^2.0.5` |
| 3 | `@kxed/game-pixi` | `clients/game/pixi` | PixiJS 8 舞台管理、6 层场景树、视口适配、资源包缓存、对象池、`SpinePool` 与 GSAP 时间轴 | `@kxed/solid`、`@kxed/game-core`、`pixi.js@^8.0.0`、`gsap@^3.12.0`、`solid-js@^2.0.5`（`@esotericsoftware/spine-pixi-v8@^4.2.0` 可选） |
| 4 | `@kxed/game-web` | `clients/game/web` | `<PixiStage />`、`<GameShell />`、`<CountdownBar />` 与零内联样式 `styles.css` | `@kxed/solid`、`solid-js@^2.0.5`、`@solidjs/web@^2.0.5`（`@kxed/game-core`、`@kxed/game-pixi` 可选） |

`clients/game` 根目录仅作为仓库内 npm workspaces 聚合容器（`private: true`），不单独发布；`clients/capacitor` 与 `@kxed/vite-plugin` 不属于纯前端小游戏最小依赖集合。

## 2. 外部工程安装与使用

4 个包均发布在公开 npmjs.org 源（`https://registry.npmjs.org/`），安装时无需配置私有 `.npmrc` 或访问令牌。

### 安装命令

安装完整小游戏前端四件套（预发布阶段请指定 `alpha` 标签或显式版本号）：

```bash
npm install \
  @kxed/solid@alpha \
  @kxed/game-core@alpha \
  @kxed/game-pixi@alpha \
  @kxed/game-web@alpha \
  solid-js@^2.0.5 \
  @solidjs/web@^2.0.5 \
  pixi.js@^8.0.0 \
  gsap@^3.12.0
```

若使用 pnpm 或 bun，将 `npm install` 替换为 `pnpm add` 或 `bun add`。若项目无需 Spine 4.2 骨骼动画，不必安装 `@esotericsoftware/spine-pixi-v8`；需要时额外安装即可：

```bash
npm install @esotericsoftware/spine-pixi-v8@^4.2.0
```

若外部工程仅使用逻辑时钟与音频（不接入 Solid Web 壳组件），只需安装 `@kxed/solid`、`@kxed/game-core` 与 `solid-js`。

### 最小接入示例

应用入口引入基础样式与组件，并配置 TypeScript 的 `jsxImportSource` 为 `@solidjs/web`：

```tsx
import '@kxed/solid/styles.css'
import '@kxed/game-web/styles.css'
import { Application } from 'pixi.js'
import { render } from '@solidjs/web'
import { createPlatformAdapter } from '@kxed/solid'
import { createAudioController, createMasterClock } from '@kxed/game-core'
import { createPixiStageManager } from '@kxed/game-pixi'
import { GameShell, PixiStage } from '@kxed/game-web'

const platform = createPlatformAdapter()
const clock = createMasterClock({ platform })
const audio = createAudioController({ platform })

function MiniGameApp() {
  return (
    <GameShell platform={platform} requiredOrientation="landscape">
      <PixiStage
        adapter={async (_container, size) => {
          const app = new Application()
          const stage = createPixiStageManager({ clock, app })
          await stage.init({ width: size.width, height: size.height })
          clock.start()
          return {
            canvas: app.canvas,
            resize: (w, h, dpr) => app.renderer.resize(w, h, dpr),
            destroy: () => {
              clock.stop()
              stage.destroy()
              audio.dispose()
            },
          }
        }}
      />
    </GameShell>
  )
}

render(() => <MiniGameApp />, document.getElementById('app')!)
```

### UI 实现原则：优先 PixiJS，收敛 SolidJS DOM

游戏场景下的 UI 优先使用 PixiJS 在画布内渲染，不把游戏内界面堆在 DOM 叠层中：

| 类别 | 推荐实现 | 原因与对应原语 |
| --- | --- | --- |
| 游戏内 HUD、分数/滚数、按钮、背包/结算面板、游戏内弹窗与浮层提示 | `@kxed/game-pixi`（PixiJS 场景树） | 与棋盘/特效共用同一设计分辨率、坐标变换与单时钟帧循环，避免 DOM 与 Canvas 对齐错位、动画割裂与频繁重排；使用 `LayerManager` 的 `hud`/`modal`/`toast` 层、`ViewportAdapter`、`RollingNumber` 与 `TimelineController`，并通过 `createSceneRoot` 直接用 SolidJS 信号驱动 Pixi 节点 |
| 画布挂载壳、安全区/Loading/弱网重连/横竖屏提示，以及表单输入、系统剪贴板、长文本协议与宿主外层导航 | `@kxed/game-web` / SolidJS DOM | 这些属于浏览器容器或系统原生交互，保持薄壳形态；不在此层复制游戏内 HUD 或复杂动效弹窗 |

### TypeScript 与 Vite 要求

1. Node.js 20 或以上；`solid-js` 与 `@solidjs/web` 需为 `2.0.5` 及以上版本。
2. `tsconfig.json` 中设置 `"jsx": "preserve"` 与 `"jsxImportSource": "@solidjs/web"`。
3. Vite 工程需启用 `@solidjs/vite-plugin`（3.x），无需把 `@kxed/*` 加入 `ssr.noExternal` 或源码二次编译白名单，直接使用预编译的 ESM 产物即可。

## 3. 版本策略与同步规则

- 4 个前端包与主仓库 `Cargo.toml` 共享同一套 `0.0.<N>-alpha` 版本号，四包锁步同版本发布。
- 预发布版本在 npmjs.org 上使用 `--tag alpha`（后续 beta 阶段使用 `--tag beta`），避免未稳定版本覆盖默认 `latest` 标签。
- 跨包对等依赖声明为 `^0.0.<N>-alpha`，在 npm semver 语义下仅匹配同一预发布元组，确保 `@kxed/solid` 在宿主与游戏包之间保持单一实例。
- 用户可见变更统一记录在根目录 [CHANGELOG.md](../../CHANGELOG.md)。

## 4. 维护者本地打包验证与发布

### 本地预检与打包清单核对

```bash
(cd clients/solid && npm ci && npm run build && npm run typecheck && npm test && npm pack --dry-run)
(cd clients/game && npm ci && npm run build && npm run typecheck && npm test)
(cd clients/game/core && npm pack --dry-run)
(cd clients/game/pixi && npm pack --dry-run)
(cd clients/game/web && npm pack --dry-run)
```

核对每份 tarball 清单仅包含 `dist/`、`README.md` 与 `package.json`，不包含 `src/`、测试文件、本地 `file:` 依赖或密钥。

### CI 发布工作流

仓库使用 [.github/workflows/publish-npm.yml](../../.github/workflows/publish-npm.yml) 发布这 4 个包：

1. 在仓库 Secrets 中配置具有 `@kxed` 组织写权限的 npm Granular Access Token（密钥名 `NPM_TOKEN`）。
2. 触发方式支持两类：手动执行 `Publish NPM Packages` 工作流（可先勾选 `dry_run` 做预检，再关闭 `dry_run` 正式发布），或推送 `npm-v0.0.<N>-alpha` / `v0.0.<N>-alpha` 标签自动触发。
3. 工作流按 `@kxed/solid` -> `@kxed/game-core` -> `@kxed/game-pixi` -> `@kxed/game-web` 顺序发布，并自动跳过 npmjs.org 上已存在的同版本号，支持中断后安全重跑。
