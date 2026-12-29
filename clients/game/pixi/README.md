# @kxed/game-pixi

把 PixiJS 舞台、GSAP 时间轴和可选的 Spine 动画接到 [MasterClock](../core/README.md#主时钟) 上。页面挂载见 [最小接入示例](../../../docs/how-to/NPM-PACKAGES.md#最小接入示例)。

```bash
npm install @kxed/fluent@alpha @kxed/solid@alpha @kxed/game-core@alpha @kxed/game-pixi@alpha solid-js@^2.0.5 @solidjs/web@^2.0.5 pixi.js@^8.0.0 gsap@^3.12.0
```

需要 Spine 时另装 `@esotericsoftware/spine-pixi-v8@^4.2.0`，并核对动画资源版本。

## 初始化舞台与坐标

1. 用 `createPixiStageManager({ clock, app })` 创建舞台，等待 `init({ width, height })`。未指定 `preference` 时按探测结果依次尝试 WebGPU、WebGL、Canvas。Linux WebKitGTK、软件光栅化等环境可能从 WebGL 开始。显式指定单个后端就只尝试该项。全部失败会抛错。
2. 检查 `rendererBackend()` 和 `degraded()`，按可用能力关闭 GPU 特效。`resolution()` 受设备像素比、`maxResolution`（默认 2）和各画质上限约束。默认 `high`、`medium`、`low` 分别限制为 2、1.5、1。
3. `createLayerManager({ root: stage.stage })` 按 `bg`、`board`、`fx`、`hud`、`modal`、`toast` 排列。`createViewportAdapter()` 在扣除安全区后确定横竖屏。竖版设计尺寸为 1080 × 1920，横版为 1920 × 1080。`contain` 保留全部内容，`cover` 填满区域并可能裁剪。
4. 用 `viewport.bindContainer(root)` 绑定布局。容器尺寸变化时调用 `viewport.resize(width, height, safeArea)`，再用返回的布局调用 `screenToDesign` 或 `designToScreen`。非浏览器环境同样能读取新坐标。结束时解除绑定并调用 `viewport.dispose()`。

## 按场景持有资源

`AssetBundleManager` 可以读取 Pixi 清单，也可以用 `registerBundle` 登记单个包。场景之间共用同一个管理器，各自创建作用域。

```ts
import { createAssetBundleManager } from '@kxed/game-pixi'

const assets = createAssetBundleManager()
assets.registerBundle('common', { button: '/textures/button.webp' })

export async function useButton(show: (bundle: Record<string, unknown>) => Promise<void>) {
  const scope = assets.createScope('menu')
  try {
    const bundle = await scope.loadBundle('common')
    await show(bundle)
  } finally {
    await scope.dispose()
  }
}
```

`show` 应在场景退出且节点移除后才结束。作用域和直接调用管理器的持有者分开计数。

| 操作 | 结果与恢复 |
| --- | --- |
| `scope.loadBundle`、`scope.loadBundles` | 同一作用域重复请求同一包不会重复计数。批量请求失败时只释放本次新增的持有关系，原有资源仍可用 |
| `scope.backgroundLoad` | 预加载后续场景。退出时释放该作用域，即使底层请求还没完成 |
| `releaseBundle`、`releaseAll`、`dispose` | 最后一个持有者退出才卸载。释放全部资源后仍可复用作用域，`dispose` 则关闭作用域 |
| `isAssetBundleCancelledError(error)` | 表示载入期间已退出或资源已卸载。不要再挂载结果。其他错误按实际原因重试 |
| `assets.unloadBundle`、`unloadAll` | 前者释放直接持有的包，后者会影响全部场景。需要等待在途清理时用 `whenIdle()`，再检查 `getRefCount` 和 `getPendingBundles` |

对接 [Delivery](../../../crates/plugins/docs/DELIVERY.md) 时，由应用把已验证的资源清单转换为 `DeliveryPackManifest`。`loadDeliveryPack` 优先通过 `casPool.resolveAssetUrl` 取资源地址，未配置时按 `/_delivery/packs/<id>/assets/<path>` 拼接。只有同时提供 `shellBuild` 和 `min_shell_build` 才会检查最低版本。该层负责资源映射，验签和摘要核对由宿主完成。

## 让动画随场景退出

舞台初始化时关闭 Pixi 自动播放与共享 ticker，接管 GSAP 更新。每帧依次推进 GSAP、已注册的 Spine、`addPreRenderHook` 和渲染。默认驱动按舞台计数：首个舞台初始化时摘掉 GSAP 全局 ticker，最后一个舞台销毁时恢复。初始化没完成就销毁的舞台不会触发恢复。

- `TimelineController` 只管理已加入的时间轴。`setTimeScale` 接受有限正数。`skipAll` 推到结束并触发回调，`killAll` 直接结束。单独终止时同步 `remove`。
- `ObjectPool` 负责预热、借出和归还。使用 `SpinePool.play` 可等待句柄的 `promise` 或调用 `interrupt`。借出时调用 `stage.registerSpine`，归还时解除注册。
- `createSceneRoot` 把 Solid 订阅绑定到容器的销毁事件。`RollingNumber` 用位图文字显示滚动数字，支持 `rollTo`、`skip` 和 `setImmediate`。

对象池、滚动数字和时间轴控制器的写法如下。频繁创建又销毁的节点用对象池复用，避免掉帧。

```ts
import { createObjectPool, createRollingNumber, createTimelineController } from '@kxed/game-pixi'
import { Container } from 'pixi.js'

export function createEffects() {
  const timelines = createTimelineController()
  const sparks = createObjectPool({
    create: () => new Container(),
    reset: (node) => node.removeFromParent(),
    destroy: (node) => node.destroy(),
    initialSize: 8,
    maxSize: 64,
  })
  const score = createRollingNumber({ initialValue: 0, timelineController: timelines })
  return { timelines, sparks, score }
}
```

用 `sparks.acquire()` 借出节点，用完 `sparks.release(node)` 归还。`score.rollTo(1200)` 滚动到新分数，`score.setImmediate(0)` 直接归零。Spine 动画用 `createSpinePool`，多一个 `play` 方法。只要换算布局、不需要绑定容器时，用纯函数 `computeViewportLayout`。

## 显示多语言文字

`bindFluentText` 把一条文案绑到 `Text` 或 `BitmapText`。语言、参数或服务端发布的文案变化时原地更新，节点销毁时自动解除。

```ts
import { Text } from 'pixi.js'
import type { GameI18n } from '@kxed/game-core'
import { bindFluentText } from '@kxed/game-pixi'

export function createScoreLabel(i18n: GameI18n, score: () => number): Text {
  const label = new Text({ text: '', style: { fontSize: 32, fill: 0xffffff } })
  bindFluentText(label, { i18n, key: 'score', args: () => ({ score: score() }) })
  return label
}
```

- 默认随语言更新字体、行高和字距，从右到左的语言左右对齐互换。样式由自己管理时传 `syncStyle: false`。
- 位图文字的字体由图集决定，不随语言改变。图集里没有的文字会缺字，这类语言改用 `Text`。
- 每帧变化的数字用 `RollingNumber`，不要用它反复重排整句。

## 销毁时保留共享纹理

`stage.destroy({ removeView })` 默认移除画布。舞台只销毁调用过 `ownTexture(texture)` 的纹理及其纹理源，显示树上其余纹理（资源包、`Assets.load`、Pixi 缓存、跨舞台共用的图集或 `RenderTexture`）一律不碰。没登记的动态纹理会泄漏，需要自己销毁。

- 已登记但要留给别处使用的纹理，销毁时用 `preserveTextures` 排除。
- 舞台销毁后再调 `ownTexture` 会立即销毁传入的纹理。
- 从共享图集切出的子帧用 `ownTexture(texture, { keepSource: true })` 登记，只销毁裁切。不带这个选项会连带销毁共用的纹理源，其他场景随之黑屏。
- `destroy` 中途抛错时仍会销毁自有纹理并释放 Solid root，错误继续向上抛。

## 资源包的限制

- 一个页面只创建一个 `AssetBundleManager`。持有记录是管理器私有的，而 Pixi 的 `Assets` 是全局的，两个管理器各自卸载同一个包会互相毁掉对方的纹理。
- 同一个资源地址只能出现在一个资源包里，第二次注册会抛错。多个场景共用的公共图集放进独立的资源包，由场景分别持有。
- 资源包内容变化（哈希变了）要先卸载再重新注册，已加载的记录不会自动更新。
- 同一场景并发调用 `loadBundles` 且包有重叠时，一次失败不会取消另一次共用的包。
- 后台回收时卸载失败通过全局 `reportError` 上报。

跨舞台复用见[销毁测试](tests/stage_lifecycle.test.ts)，加载取消和语言图集见[资源测试](tests/assets_lifecycle.test.ts)。
