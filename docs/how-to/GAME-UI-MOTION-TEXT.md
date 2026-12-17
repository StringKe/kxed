# 小游戏 UI、动效与多语言文字渲染指南

本指南约定基于 `@kxed/game-core`、`@kxed/game-pixi` 与 `@kxed/game-web` 开发 2D 游戏时的 UI 分层、按钮交互、场景切换动效及多语言艺术字渲染方案。核心原则：**游戏内 UI 与动效全部留在 PixiJS 渲染管线内，SolidJS DOM 仅保留外层容器薄壳；多语言标题与重点字走预生成艺术字或 GPU 渲染管线特效，告别普通平面文字改色描边。**

## 1. UI 分层：优先 PixiJS，收敛 SolidJS DOM

游戏界面与棋盘、角色、特效共用一套设计分辨率与帧循环。用 HTML/CSS 叠在 Canvas 上画按钮、血条和弹窗，会导致多端坐标错位、层级穿插失控、动效脱离主时钟与频繁触发浏览器重排。

| 界面类别 | 归属层 | 推荐原语与做法 |
| --- | --- | --- |
| 棋盘、角色、特效、HUD、分数、按钮、背包/结算面板、游戏内弹窗、浮层提示 | `@kxed/game-pixi`（PixiJS 场景树） | 挂入 `LayerManager` 的 `bg` -> `board` -> `fx` -> `hud` -> `modal` -> `toast` 固定层级；配合 `ViewportAdapter` 统一设计坐标；用 `createSceneRoot` 让 SolidJS Signal 直接驱动 Pixi 节点属性 |
| 画布挂载、安全区、加载/弱网重连/横竖屏提示、表单输入、剪贴板、长文本协议与宿主外层导航 | `@kxed/game-web` / SolidJS DOM | 仅保留 `<PixiStage />`、`<GameShell />` 与浏览器原生输入场景，不在 DOM 层复制游戏内 HUD 或动效弹窗 |

### 响应式状态绑定与事件纪律

- **状态在 Solid，渲染在 Pixi**：游戏状态继续用 SolidJS `createSignal` 管理，但在 Pixi 容器内使用 `createSceneRoot(container, () => { createEffect(...) })` 订阅信号并更新 Pixi 节点，容器销毁时自动清理全部 Effect，无需为了响应式而退回 DOM。
- **精细控制 `eventMode`**：纯展示节点与静态文本一律设为 `eventMode = 'none'`；按钮等可交互节点设为 `eventMode = 'static'` 并显式设置 `hitArea`（移动端触控热区建议不小于 88×88 设计像素）；仅拖动元素使用 `eventMode = 'dynamic'`。

## 2. 按钮、交互、弹窗与场景切换动效

禁止在游戏内使用 HTML+CSS 的 `transition` 或 `@keyframes` 编写按钮反馈、弹窗进出或切场动画。所有游戏内动效必须接入 `MasterClock` 与 `TimelineController`（GSAP）或 Spine 4.2（`SpinePool`），确保切后台自动暂停、Turbo 倍速（`setTimeScale`）同步生效且支持一键收口终态（`skipAll()`）。

### 2.1 可拉伸按钮与按压回弹（`NineSliceSprite` + `TimelineController`）

游戏按钮应使用 `NineSliceSprite` 保持圆角与描边在任意宽度（尤其多语言长短差异）下不失真，通过 `pointerdown` / `pointerup` / `pointerupoutside` / `pointercancel` 闭环处理按压挤压回弹，并联动 `AudioController` 播放点击音效：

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

  let pressed = false
  let activeTl: ReturnType<TimelineController['create']> | null = null
  const animateScale = (x: number, y: number, duration: number, ease: string) => {
    activeTl?.kill()
    activeTl = opts.timelines.create()
    activeTl.to(root.scale, { x, y, duration, ease })
  }

  root.on('pointerdown', () => {
    pressed = true
    animateScale(1.06, 0.9, 0.08, 'power2.out')
  })
  const release = (trigger: boolean) => {
    if (!pressed) return
    pressed = false
    animateScale(1, 1, 0.22, 'back.out(2.6)')
    if (trigger) {
      if (opts.sfxKey) opts.audio?.play('sfx', opts.sfxKey)
      opts.onClick()
    }
  }
  root.on('pointerup', () => release(true))
  root.on('pointerupoutside', () => release(false))
  root.on('pointercancel', () => release(false))

  return root
}
```

### 2.2 面板弹窗、HUD 数值与飘字动效

- **面板与弹窗**：挂载到 `LayerManager.get('modal')`，底层铺一块 `eventMode = 'static'` 的半透明 `Graphics` 遮罩阻断透传点击；内容容器由 `TimelineController.create()` 驱动「遮罩淡入 + 面板 `scale: 0.85 -> 1`（`back.out(1.7)`）+ 内部奖励项错峰（stagger）进场」；关闭或切场前调用 `tl.kill()` 或 `skipAll()`。
- **高频数值**：分数、金币与连击数统一使用 `RollingNumber`（基于 `BitmapText` + `TimelineController`），叠加轻微 `scale` 脉冲，禁止每帧修改普通 `Text.text` 触发反复 Canvas 光栅化。
- **复杂角色/庆祝动效**：中奖爆屏、连击徽章与引导手势优先使用 Spine 4.2（`SpinePool`）或对象池粒子（`ObjectPool`），由 `PixiStageManager.registerSpine()` 按单时钟统一推进。

### 2.3 场景切换转场（PixiJS 渲染管线内转场）

场景切换严禁依赖路由切换 DOM 遮罩或 CSS 淡入淡出。转场应作为 PixiJS 顶层容器（挂在 `toast` 之上或独立转场层），严格遵循六步闭环：**锁输入 -> 退场动画 -> 卸载旧场景与旧资源包 -> 加载新场景资源包 -> 挂载新场景 -> 进场动画并解锁输入**。

```ts
import { Container, Graphics } from 'pixi.js'
import type { TimelineController } from '@kxed/game-pixi'

export interface SceneTransitionOptions {
  overlayLayer: Container
  width: number
  height: number
  timelines: TimelineController
}

export async function runIrisTransition(
  opts: SceneTransitionOptions,
  swapScene: () => Promise<void> | void,
): Promise<void> {
  const curtain = new Graphics().rect(0, 0, opts.width, opts.height).fill(0x0b0f1a)
  curtain.alpha = 0
  curtain.eventMode = 'static'
  opts.overlayLayer.addChild(curtain)

  const fadeIn = opts.timelines.create()
  await new Promise<void>((resolve) => {
    fadeIn.to(curtain, { alpha: 1, duration: 0.22, ease: 'power2.in', onComplete: resolve })
  })

  try {
    await swapScene()
  } finally {
    const fadeOut = opts.timelines.create()
    await new Promise<void>((resolve) => {
      fadeOut.to(curtain, { alpha: 0, duration: 0.26, ease: 'power2.out', onComplete: resolve })
    })
    curtain.destroy()
  }
}
```

需要更强游戏表现力时，可将纯色幕布替换为圆形/菱形遮罩（`Graphics` + `mask` 做 Iris Wipe）、斜切百叶窗或 Spine 过场动画，生命周期与锁输入语义保持不变。

## 3. 多语言艺术字与 GPU 渲染管线文字

游戏内大字标题、按钮文案、结算横幅与暴击飘字直接写 `new Text({ style: { fill, stroke } })` 会带来两类硬伤：一是视觉廉价，只有平面填色和单层描边，缺少立体厚度、材质渐变、高光与动态流光；二是跨语言风险高——按字符切分的位图字体直接渲染阿拉伯语、乌尔都语（RTL 连写）或印地语等印度书写系统（Indic 合字与上下标）会出现断连和错位。

按文案变更频率与视觉层级，统一采用**三级文字渲染策略**：

| 文字类别 | 典型场景 | 推荐管线 | 核心收益 |
| --- | --- | --- | --- |
| L1 静态/有限集合艺术字 | 游戏 Logo、主按钮（PLAY / RETRY）、大字播报（WIN / BIG WIN / LEVEL UP）、活动徽章 | **构建期工具链多语言艺术字**（SVG 模板 -> 离线烘焙纹理/图集 -> 按语言分包） | 完整排版引擎在构建期完成 RTL/Indic shaping；多层立体挤出、金属渐变、内发光与纹理叠底品质拉满；运行时仅渲染普通 `Sprite`，零字体包体积与断连风险 |
| L2 高频动态数字与固定符号 | 分数、金币、倒计时、倍率、暴击伤害数字（`0-9 + - . , % x K M`） | **预烘焙艺术数字图集或 MSDF `BitmapFont`** + `RollingNumber` | 仅约 20 个字形即可制作高质量艺术字；MSDF 支持任意缩放不模糊；单 Draw Call 合批，零每帧 Canvas 重绘 |
| L3 运行时可变多语言文本 | 玩家昵称、动态任务描述、带参数系统提示 | **原生/HarfBuzz 塑形 + `FillGradient`/离线纹理缓存 + PixiJS GPU `Filter`/`Mesh` 特效** | 准确支持任意语言与双向文本；通过片元着色器赋予流光、渐变色带、外发光、溶解或几何弯曲，告别单调平面字 |

### 3.1 L1：基于 SVG 模板的多语言艺术字工具链

对标题、按钮和结算横幅，推荐建立「文案字典 + SVG 艺术字模板 -> 离线烘焙纹理图集」构建流水线，而不是在运行时硬拼样式：

1. **定义可参数化 SVG 模板**：用 `<linearGradient>`、多层 `<feDropShadow>`/`<feGaussianBlur>`、立体位移投影、内高光描边与图案填充（`<pattern>`）描述艺术字风格；文案、字号自适应规则与 `dir="rtl"` 由占位符注入。
2. **构建期按语言批量烘焙**：在构建脚本中读取 `locales/<lang>.json`，通过完整排版引擎（无头浏览器/Playwright、Skia 或 HarfBuzz + Resvg）完成复杂书写系统的合字与双向塑形，导出 2x 高清 PNG/WebP 并打包为各语言独立的 Spritesheet 图集（例如 `art-text-en`、`art-text-hi`、`art-text-ur`）。
3. **运行时按语言分包加载**：将语言艺术字图集注册到 `AssetBundleManager`，为当前语言建立独立场景作用域（`createScope`），并通过 `Promise.all([i18n.prepare(nextLocale), nextScope.loadBundle(artBundle)])` 并行预加载；确认 `prepared.commit()` 生效后再 `dispose()` 旧语言作用域释放 GPU 纹理，并在 Pixi 场景中直接用 `Sprite` 渲染，可自由叠加 Spine 光效或流光着色器。

### 3.2 L2：高频数字与 MSDF 艺术位图字体

数字、倍率与拉丁短标识应避免普通 `Text`：

- 风格化艺术数字（如立体宝石/金属数字）由美术或工具预先烘焙为 BMFont 图集；需要大幅缩放弹跳的暴击字/标题数字使用 MSDF（Multi-channel Signed Distance Field）字体图集。
- 运行时通过 `Assets.load('fonts/score-msdf.fnt')` 加载，配合 `@kxed/game-pixi` 的 `RollingNumber` 与 `TimelineController` 实现高帧率滚动与弹跳。
- 严禁把拆字型 `BitmapText` 直接用于阿拉伯语、乌尔都语或印地语等需要上下文连写/重排的整句文案。

### 3.3 L3：PixiJS 8 GPU 渲染管线文字特效（Shader / Filter / Mesh）

当多语言文本必须在运行时动态拼接（如 `{player} +500`）又要求游戏级质感时，应结合 `@kxed/game-core` 的 `createGameI18n()` 与 PixiJS 8 GPU 管线：

1. **先做正确排版与基础材质**：从 `i18n.fontProfile()` 读取当前语言的系统字体栈（`GAME_SYSTEM_FONT_STACKS` 覆盖印度多书写系统与乌尔都语 Naskh）和行高，配合 `FillGradient` 生成渐变底色；对不每帧改动的长文本可用 `renderer.generateTexture()` 烘焙为复用 `Texture`。
2. **用双后端 GPU `Filter` 叠加实时质感**：通过 `Filter.from` 同时提供 WebGL2 GLSL 与 WebGPU WGSL（`@kxed/game-pixi` 入口已自动引入 `pixi.js/unsafe-eval`，在严格 CSP 宿主下可安全运行），在片元着色器中做金属扫光（sheen）、色带映射（gradient ramp）、外发光或能量溶解；若需要拱形排列或 3D 翻牌变形，可将烘焙纹理交给 `Mesh` 做顶点变形。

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
  let ndc = vec2<f32>(pos.x * gfu.uOutputTexture.x * 2.0 - 1.0, pos.y * gfu.uOutputTexture.y * gfu.uOutputTexture.z * 2.0 - gfu.uOutputTexture.z);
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

**GPU 滤镜性能护栏**：

- 优先把同一个 `Filter` 挂在聚合父容器上，避免对数十个零散文本节点各自挂载独立滤镜导致频繁切换 Framebuffer。
- 将 `resolution: 'inherit'` 传给滤镜，避免高分屏（DPR=2/3）文字发糊；当 `MasterClock.qualityTier()` 降级为 `'low'` 时通过 `filter.enabled = false` 关闭非必要扫光/发光特效。
- 通过 `PixiStageManager.addPreRenderHook((_, elapsed) => { filter.resources.sheenUniforms.uniforms.uTime = elapsed })` 在单时钟下推进 `uTime`，不要额外起 `requestAnimationFrame`。

## 4. 评审拦截清单（反模式）

以下做法在游戏实现与评审中直接判不通过：

| 反模式 | 问题 | 正确做法 |
| --- | --- | --- |
| 用 SolidJS JSX + CSS 在 Canvas 上叠按钮、HUD、结算弹窗 | 与画布分辨率脱节、动画不同步、多端遮挡错位 | 迁入 `LayerManager` 的 `hud`/`modal`/`toast`，用 `createSceneRoot` 绑定状态 |
| 用 CSS `transition` / `@keyframes` 做按钮缩放、弹窗或转场 | 脱离 `MasterClock` 与 `TimelineController`，无法统一暂停/倍速/跳帧 | 全部改为 `TimelineController`（GSAP）或 Spine 4.2 驱动 Pixi 节点 |
| 标题、按钮、结算大字只用普通 `Text` 改颜色加描边 | 质感粗糙、重复光栅化、多语言排版难控 | 静态重点字走 SVG 艺术字工具链离线烘焙分包；动态文字走 `FillGradient` + GPU `Filter`/`Mesh` 管线 |
| 直接拿拆字 `BitmapText` 渲染阿语/乌尔都语/印地语整句 | 破坏上下文连写与合字重排，字形断裂 | 固定词走构建期整词艺术字贴图；动态句走 `GAME_SYSTEM_FONT_STACKS` 浏览器/HarfBuzz shaping + GPU 特效 |
