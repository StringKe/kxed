# @kxed/game-pixi

把 PixiJS 舞台、GSAP 时间轴和可选的 Spine 动画接到 [MasterClock](../core/README.md#主时钟) 上。页面挂载见 [最小接入示例](../../../docs/how-to/NPM-PACKAGES.md#最小接入示例)。

```bash
npm install @kxed/solid@alpha @kxed/game-core@alpha @kxed/game-pixi@alpha solid-js@^2.0.5 @solidjs/web@^2.0.5 pixi.js@^8.0.0 gsap@^3.12.0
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

舞台初始化时关闭 Pixi 自动播放与共享 ticker，接管 GSAP 更新。每帧依次推进 GSAP、已注册的 Spine、`addPreRenderHook` 和渲染。销毁舞台时默认不恢复 GSAP 原定时器。其他页面还要使用时按需设置 `restoreGsapTickerOnDestroy`。

- `TimelineController` 只管理已加入的时间轴。`setTimeScale` 接受有限正数。`skipAll` 推到结束并触发回调，`killAll` 直接结束。单独终止时同步 `remove`。
- `ObjectPool` 负责预热、借出和归还。使用 `SpinePool.play` 可等待句柄的 `promise` 或调用 `interrupt`。借出时调用 `stage.registerSpine`，归还时解除注册。
- `createSceneRoot` 把 Solid 订阅绑定到容器的销毁事件。`RollingNumber` 用位图文字显示滚动数字，支持 `rollTo`、`skip` 和 `setImmediate`。

## 销毁时保留共享纹理

`stage.destroy()` 默认移除画布并使用 `owned` 策略。可在构造时设置 `textureDestroyPolicy`，或在销毁时传 `texturePolicy` 覆盖。布尔参数只控制是否移除画布。

| 策略 | 适用范围 |
| --- | --- |
| `owned` | 回收场景树中的动态纹理和用 `ownTexture` 登记的离屏纹理，保留资源包托管、全局缓存、内置和 `preserveTextures` 指定的资源。自行共享且未登记的纹理需显式保护 |
| `none` | 由外部管理器统一释放纹理和纹理源 |
| `all` | 请求销毁子节点使用的纹理和纹理源。只适用于没有共享者的独占舞台，不能依赖 `preserveTextures` 保护共享资源 |

跨舞台复用见[销毁测试](tests/stage_lifecycle.test.ts)，加载取消和语言图集见[资源测试](tests/assets_lifecycle.test.ts)。
