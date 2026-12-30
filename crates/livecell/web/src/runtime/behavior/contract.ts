import type { KxedRequestBrowser, KxedResult } from '#runtime/protocol/index'

// 第三方脚本注册插件时收到的对象。它描述 runtime 对插件承诺的调用面，因此与插件合同同层；KxedClient 是它的唯一实现。
export interface KxedBrowser {
  readonly request: KxedRequestBrowser
  readonly fields: KxedFieldState
  // 深色模式控制面，同时以 Alpine magic `$theme` 暴露给页面上的切换按钮。
  readonly theme: KxedThemeControl
  send(target: string, payload?: Record<string, unknown>): Promise<KxedResult>
  navigate(url: string): Promise<KxedResult>
  // 切换界面语言，返回服务端规范化后的标签；不在可协商集合里的语言被拒绝。
  setLocale(locale: string): Promise<string>
  effect(kind: string, handler: (effect: Record<string, unknown>) => void): KxedDispose
  hook(name: string, handler: KxedHookHandler, options?: KxedHookOptions): KxedDispose
  directive(name: string, events: string[], handler: KxedDirectiveHandler): KxedDispose
  registerIsland<TInstance = unknown, TPayload = unknown>(kind: string, driver: KxedIslandDriver<TInstance, TPayload>): KxedDispose
  use(plugin: KxedPlugin): KxedDispose
}

// 字段读写的窄面，只有 get 与 set，同时以 Alpine magic `$get` / `$set` 暴露。
// 读写都不发请求：值取自已渲染控件、set 的本地暂存与服务端 store 快照。
export interface KxedFieldState {
  // 路径超出 store 结构上限或含原型污染段时返回 undefined。安全边界：调用它的 Alpine 表达式字符串由服务端 Rust 生成，绝不能拼接用户输入，拼接等于把 XSS 送进求值器。
  get(path: string): unknown
  // 同步更新绑定控件与本地暂存，暂存值随下一次动作批次与重挂回传服务端；
  // 路径被结构上限拒绝时返回 false 且不写任何一侧。禁止拼接用户输入的约束同样成立。
  set(path: string, value: unknown): boolean
}

export interface KxedPlugin {
  name: string
  setup(kxed: KxedBrowser): void | KxedDispose
}

export interface KxedHookOptions {
  priority?: number
}

export type KxedHookHandler = (detail: unknown) => void
export type KxedDirectiveHandler = (element: HTMLElement, event: Event, expression: string) => void
export type KxedDispose = () => void

export interface KxedIslandContext {
  readonly id: string
  readonly kind: string
  readonly element: HTMLElement
  readonly root: HTMLElement
  readonly events: readonly string[]
  emit(eventName: string, detail?: unknown): Promise<KxedResult>
  // 驱动在 mount / update 返回之后才发现无法渲染时调用：卸载实例并在岛屿位置显示错误。
  fail(error: unknown): void
}

// 内置岛屿的参数，字段与 Rust 端序列化出的 JSON 一一对应（sdui/widgets/chart、sdui/widgets/heatmap_overlay）。
export interface KxedChartNumberFormat {
  precision: number | null
  // 取值除以 10 的几次方才是显示的单位。
  shift: number
  prefix: string
  suffix: string
}

export interface KxedChartPayload {
  option: Record<string, unknown>
  meta: {
    sankeyLabels?: Record<string, string>
    gaugeUnit?: string
    scatterBubbleMax?: number
    // at：取值是数组时哪一位是数值。
    numberFormats?: {
      series: ({ format: KxedChartNumberFormat; at: number } | null)[]
      axes: { axis: 'xAxis' | 'yAxis'; index: number; format: KxedChartNumberFormat }[]
    }
  }
  renderer: 'canvas' | 'svg'
  theme: 'auto' | 'light' | 'dark'
  ariaLabel: string
  events: { click?: string; legendChange?: string }
}

export interface KxedHeatmapPayload {
  mode: 'click' | 'reach'
  viewportWidth: number
  viewportHeight: number
  palette: 'thermal' | 'red' | 'cool_warm'
  radius: number
  opacity: number
  showControls: boolean
  foldY?: number
  onPointClick?: string
  backdrop: { kind: 'blank' } | { kind: 'iframe'; src: string; sandbox: string; title?: string } | { kind: 'image'; src: string; alt: string }
  points: { x: number; y: number; count: number; label?: string }[]
  segments: { fromY: number; toY: number; rate: number; label?: string }[]
}

export interface KxedIslandDriver<TInstance = unknown, TPayload = unknown> {
  mount(el: HTMLElement, payload: TPayload, ctx: KxedIslandContext): TInstance
  update?(instance: TInstance, payload: TPayload, ctx: KxedIslandContext): TInstance | void
  unmount?(instance: TInstance, el: HTMLElement): void
}

export type KxedThemeMode = 'system' | 'light' | 'dark'
export type KxedThemeScheme = 'light' | 'dark'

// 页面与 Alpine 拿到的窄面。只有读当前档、读生效配色与两个切换入口，start/stop 属于 runtime 生命周期，不交给页面脚本。
export interface KxedThemeControl {
  readonly mode: KxedThemeMode
  readonly resolved: KxedThemeScheme
  set(mode: string): KxedThemeMode
  toggle(): KxedThemeMode
}
