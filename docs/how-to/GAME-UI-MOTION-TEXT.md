# 小游戏 UI、动效与多语言文字渲染指南

[操作指南](README.md) · [小游戏联调示例](../../examples/minigame-sandbox/README.md)

先按[最小接入示例](NPM-PACKAGES.md#最小接入示例)挂载画布。接下来把按钮、转场和语言图集接到同一套场景生命周期中。这样切到后台时动画可以暂停，快速切换语言时旧请求也不会替换新画面。

## 选择渲染位置

| 内容 | 放在哪里 | 这样做的原因 |
| --- | --- | --- |
| 背景、棋盘、角色、特效、分数、按钮、弹窗、浮动提示 | [Pixi 场景树](../../clients/game/pixi/README.md#初始化舞台与坐标) | 使用同一个视口和主时钟，缩放、遮挡和点击位置一致 |
| 画布容器、安全区、加载进度、重连、旋转屏幕提示 | [GameShell 和 PixiStage](../../clients/game/web/README.md) | 页面在渲染器尚未就绪或正在恢复时仍能给出反馈 |
| 输入法、长文本、剪贴板和宿主导航 | 浏览器或原生控件 | 保留选择文字、键盘和辅助功能 |

`LayerManager` 从底到顶依次放置 `bg`、`board`、`fx`、`hud`、`modal` 和 `toast`。业务状态可使用 Solid 信号。把更新 Pixi 属性的订阅放进 `createSceneRoot`，销毁容器时一并释放。

纯展示节点设为 `eventMode = 'none'`。按钮用 `'static'` 并设置点击区域，移动时也需要跟踪指针的节点再用 `'dynamic'`。触摸区域要在缩放后的实际设备上检查。

## 按钮的按下、释放和取消

可拉伸按钮使用 `NineSliceSprite` 保持边角形状。下例以中心为原点，使用设计坐标。传入的标签应已居中。指针在按钮外松开或取消时，只恢复比例。用户按住按钮后再放上第二根手指，也只能由最初按下的指针触发点击。

```ts
import { Container, NineSliceSprite, Rectangle, type Texture } from 'pixi.js'
import type { AudioController } from '@kxed/game-core'
import type { TimelineController } from '@kxed/game-pixi'

export interface GameButtonOptions {
  texture: Texture
  width: number
  height: number
  label: Container
  timelines: TimelineController
  audio?: AudioController
  sfxKey?: string
  onClick: () => void
}

export function createGameButton(opts: GameButtonOptions): Container {
  const root = new Container()
  const bg = new NineSliceSprite({
    texture: opts.texture,
    leftWidth: 28,
    rightWidth: 28,
    topHeight: 24,
    bottomHeight: 28,
    width: opts.width,
    height: opts.height,
    anchor: 0.5,
  })
  opts.label.eventMode = 'none'
  root.addChild(bg, opts.label)

  const hitW = Math.max(opts.width, 88)
  const hitH = Math.max(opts.height, 88)
  root.eventMode = 'static'
  root.cursor = 'pointer'
  root.hitArea = new Rectangle(-hitW / 2, -hitH / 2, hitW, hitH)

  let pressedBy: number | undefined
  let activeTl: ReturnType<TimelineController['create']> | null = null
  const animateScale = (x: number, y: number, duration: number, ease: string) => {
    if (activeTl) {
      opts.timelines.remove(activeTl)
      activeTl.kill()
    }
    activeTl = opts.timelines.create()
    activeTl.to(root.scale, { x, y, duration, ease })
  }

  root.on('pointerdown', (event) => {
    if (pressedBy !== undefined) return
    pressedBy = event.pointerId
    animateScale(1.06, 0.9, 0.08, 'power2.out')
  })
  const release = (id: number, trigger: boolean) => {
    if (pressedBy !== id) return
    pressedBy = undefined
    animateScale(1, 1, 0.22, 'back.out(2.6)')
    if (trigger) {
      if (opts.sfxKey) opts.audio?.play(opts.sfxKey, { track: 'sfx' })
      opts.onClick()
    }
  }
  root.on('pointerup', (event) => release(event.pointerId, true))
  root.on('pointerupoutside', (event) => release(event.pointerId, false))
  root.on('pointercancel', (event) => release(event.pointerId, false))

  root.once('destroyed', () => {
    if (activeTl) {
      opts.timelines.remove(activeTl)
      activeTl.kill()
    }
  })
  return root
}
```

把按钮挂到 `hud` 或 `modal`。触发后要禁止重复提交的操作，仍需由业务根据在途状态关闭输入。没有声音时检查[音频后端与解锁状态](../../clients/game/core/README.md#音频解锁和中断恢复)。

## 弹窗和转场

弹窗挂到 `modal`，用可接收事件的半透明遮罩挡住底层点击。把渐变和缩放加入同一个 `TimelineController`。`setTimeScale` 只影响受控时间轴。`skipAll` 会触发结束回调，`killAll` 会中止演出，不能假设所有完成回调都会执行。

切换场景时，在最上层显示遮罩。新资源加载完成后再替换旧节点并释放旧作用域。加载失败要保留旧场景或显示重试入口。下面的函数阻挡指针输入，键盘和手柄输入需由调用者另外暂停。整段转场期间保持时钟和时间轴控制器可用。

```ts
import { Container, Graphics } from 'pixi.js'
import type { TimelineController } from '@kxed/game-pixi'

export interface SceneTransitionOptions {
  overlayLayer: Container
  width: number
  height: number
  timelines: TimelineController
}

export async function runFadeTransition(
  opts: SceneTransitionOptions,
  swapScene: () => Promise<void> | void,
): Promise<void> {
  const curtain = new Graphics().rect(0, 0, opts.width, opts.height).fill(0x0b0f1a)
  curtain.alpha = 0
  curtain.eventMode = 'static'
  opts.overlayLayer.addChild(curtain)

  const fade = (alpha: number, duration: number) =>
    new Promise<void>((resolve) => {
      const tl = opts.timelines.create({ onComplete: resolve, onInterrupt: resolve })
      tl.to(curtain, { alpha, duration, ease: 'power2.inOut' })
    })

  try {
    await fade(1, 0.22)
    await swapScene()
  } finally {
    try {
      await fade(0, 0.26)
    } finally {
      curtain.destroy()
    }
  }
}
```

角色动画可用 `SpinePool`，短时粒子可用 `ObjectPool`。`stage.registerSpine` 关闭动画自身的自动更新，让主时钟统一推进。归还对象时要解除注册。切场卸载顺序见[场景资源](../../clients/game/pixi/README.md#按场景持有资源)。

## 按语言加载图集

| 文字 | 推荐资源 | 检查方法 |
| --- | --- | --- |
| 标题、按钮和固定提示 | 按语言把整句 SVG 排版结果烘焙成图集 | 在构建期检查文字方向、合字、上下标、长标题和边缘裁切 |
| 分数、倍率和倒计时 | 位图或多通道有符号距离场（MSDF）字体，配合 `RollingNumber` | 检查数字、负号、分隔符和小数点是否齐全，确认滚动结束值 |
| 带参数提示、要能在线改的文案 | 用 [`bindFluentText`](../../clients/game/pixi/README.md#显示多语言文字) 绑到 `Text`，字体和方向随语言更新 | 用实际设备检查完整字形、双向文字和缺字回退 |
| 玩家昵称 | 保留整句排版，用 `fontProfile()` 选字体和方向，必要时缓存生成的纹理 | 用实际设备检查完整字形、双向文字和缺字回退 |

烘焙进图集的文字不能在线修改，要改就重新出图。固定文案可在构建期从 `locales/<lang>.ftl` 取出并填入 SVG 模板。用支持文字塑形和双向排版的渲染工具导出 PNG 或 WebP，再做成独立图集。阿拉伯语、乌尔都语或印地语等整句文案应保留连写与重排。

先注册各语言的 `art-<语言>` 资源包。下例约定每包有一个别名为 `title-<语言>` 的标题纹理，避免并行加载时覆盖同名资源。

```ts
import type { Sprite, Texture } from 'pixi.js'
import type { GameI18n } from '@kxed/game-core'
import type { AssetBundleManager, AssetBundleScope } from '@kxed/game-pixi'

export function titleSwitcher(i18n: GameI18n, assets: AssetBundleManager, title: Sprite) {
  let active: AssetBundleScope | undefined
  let disposed = false
  async function switchTo(locale: string) {
    if (disposed) return false
    const next = assets.createScope(locale)
    try {
      const [prepared, art] = await Promise.all([
        i18n.prepare(locale),
        next.loadBundle<Record<string, Texture>>('art-' + locale),
      ])
      const texture = art['title-' + locale]
      if (!texture || disposed || title.destroyed || !prepared.commit()) return false
      title.texture = texture
      const previous = active
      active = next
      await previous?.dispose()
      return true
    } finally {
      if (next !== active) await next.dispose()
    }
  }
  return {
    switchTo,
    async dispose() {
      disposed = true
      title.removeFromParent()
      await active?.dispose()
    },
  }
}
```

只在提交成功后替换纹理。快速连续切换时，旧语言请求的 `commit()` 返回 `false`。资源请求失败会抛错，调用方应显示重试操作。离开页面时调用返回对象的 `dispose()`，移除节点并释放当前作用域。

## 给动态文字添加扫光

先排版，再应用滤镜。动态数字优先用位图文字，避免每帧重新生成整段文本纹理。下例针对 WebGL 和 WebGPU 分别提供着色器。使用 Canvas 后端时保留文字和渐变，跳过滤镜。

```ts
import {
  Container,
  FillGradient,
  Filter,
  Text,
  UniformGroup,
  defaultFilterVert,
} from 'pixi.js'

const sheenFragGl = `
in vec2 vTextureCoord;
out vec4 finalColor;
uniform sampler2D uTexture;
uniform float uTime;
uniform float uIntensity;

void main() {
  vec4 base = texture(uTexture, vTextureCoord);
  float band = smoothstep(0.0, 0.14, 0.14 - abs((vTextureCoord.x + vTextureCoord.y * 0.35) - fract(uTime * 0.45) * 1.6 + 0.3));
  vec3 lit = base.rgb + vec3(1.0, 0.94, 0.78) * band * uIntensity * base.a;
  finalColor = vec4(lit, base.a);
}
`

const sheenWgsl = `
struct GlobalFilterUniforms {
  uInputSize: vec4<f32>,
  uInputPixel: vec4<f32>,
  uInputClamp: vec4<f32>,
  uOutputFrame: vec4<f32>,
  uGlobalFrame: vec4<f32>,
  uOutputTexture: vec4<f32>,
};
struct SheenUniforms {
  uTime: f32,
  uIntensity: f32,
};
@group(0) @binding(0) var<uniform> gfu: GlobalFilterUniforms;
@group(0) @binding(1) var uTexture: texture_2d<f32>;
@group(0) @binding(2) var uSampler: sampler;
@group(1) @binding(0) var<uniform> sheenUniforms: SheenUniforms;

struct VSOutput {
  @builtin(position) position: vec4<f32>,
  @location(0) uv: vec2<f32>,
};

@vertex
fn mainVertex(@location(0) aPosition: vec2<f32>) -> VSOutput {
  var out: VSOutput;
  let pos = aPosition * gfu.uOutputFrame.zw + gfu.uOutputFrame.xy;
  let ndc = vec2<f32>(
    pos.x * (2.0 / gfu.uOutputTexture.x) - 1.0,
    pos.y * (2.0 * gfu.uOutputTexture.z / gfu.uOutputTexture.y) - gfu.uOutputTexture.z
  );
  out.position = vec4<f32>(ndc, 0.0, 1.0);
  out.uv = aPosition * (gfu.uOutputFrame.zw * gfu.uInputSize.zw);
  return out;
}

@fragment
fn mainFragment(@location(0) uv: vec2<f32>) -> @location(0) vec4<f32> {
  let base = textureSample(uTexture, uSampler, uv);
  let sweep = fract(sheenUniforms.uTime * 0.45) * 1.6 - 0.3;
  let band = smoothstep(0.0, 0.14, 0.14 - abs((uv.x + uv.y * 0.35) - sweep));
  let lit = base.rgb + vec3<f32>(1.0, 0.94, 0.78) * band * sheenUniforms.uIntensity * base.a;
  return vec4<f32>(lit, base.a);
}
`

export function createMetallicSheenFilter(): Filter {
  return Filter.from({
    gl: { vertex: defaultFilterVert, fragment: sheenFragGl },
    gpu: {
      vertex: { source: sheenWgsl, entryPoint: 'mainVertex' },
      fragment: { source: sheenWgsl, entryPoint: 'mainFragment' },
    },
    resolution: 'inherit',
    resources: {
      sheenUniforms: new UniformGroup({
        uTime: { value: 0, type: 'f32' },
        uIntensity: { value: 0.75, type: 'f32' },
      }),
    },
  })
}

export function createStylizedBannerText(text: string, fontFamily: string): {
  view: Container
  filter: Filter
} {
  const fill = new FillGradient({
    type: 'linear',
    start: { x: 0, y: 0 },
    end: { x: 0, y: 1 },
    colorStops: [
      { offset: 0, color: 0xfff6c4 },
      { offset: 0.55, color: 0xffb830 },
      { offset: 1, color: 0xd95b00 },
    ],
  })
  const label = new Text({
    text,
    style: {
      fontFamily,
      fontSize: 48,
      fontWeight: '800',
      fill,
      stroke: { color: 0x3b1600, width: 6, join: 'round' },
      dropShadow: { color: 0x1a0800, alpha: 0.65, distance: 4, angle: Math.PI / 2, blur: 4 },
    },
  })
  const filter = createMetallicSheenFilter()
  const view = new Container()
  view.addChild(label)
  view.filters = [filter]
  return { view, filter }
}
```

将 `view` 加入场景，用 `stage.addPreRenderHook((_, elapsed) => { filter.resources.sheenUniforms.uniforms.uTime = elapsed })` 推进时间。离开场景时先解除监听，再销毁滤镜和节点。用 `stage.ownTexture` 登记舞台专用的离屏纹理，自行跨舞台共享的纹理要[显式保留](../../clients/game/pixi/README.md#销毁时保留共享纹理)。

## 验证

1. 在按钮上按下，滑到外面松开。比例应恢复，业务动作不执行。再用第二根手指触碰，核对一次按压只产生一次动作。
2. 在加载期间退出场景。等待 `assets.whenIdle()` 后检查引用计数，其他场景仍使用的纹理应保留。
3. 连续选择两种语言，让第一次请求较晚返回。页面文字、图集和方向都应属于最后一次成功提交的语言。
4. 在 WebGL、WebGPU 和 Canvas 分别检查文字与可读性。画质降至 `low` 时可通过 `filter.enabled = false` 停用装饰性滤镜。
