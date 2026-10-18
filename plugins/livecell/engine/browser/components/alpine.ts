// Alpine 往组件方法的 this 上注入的 magic。组件代码在 runtime 里运行，不受 CSP 表达式子集限制。
export interface AlpineMagics {
  $el: HTMLElement
  $refs: Record<string, HTMLElement | undefined>
  $nextTick(callback: () => void): void
  $watch(property: string, callback: (value: unknown) => void): void
}

export type Component<State> = State & ThisType<State & AlpineMagics>

export const FOCUSABLE = 'a[href],button:not([disabled]),textarea:not([disabled]),input:not([disabled]):not([type=hidden]),select:not([disabled]),[tabindex]:not([tabindex="-1"])'

// 收起的嵌套浮层与 x-show 隐藏的元素没有布局盒，按 getClientRects 排除，焦点不会被送进看不见的控件。
export function visibleFocusables(panel: Element): HTMLElement[] {
  return Array.from(panel.querySelectorAll<HTMLElement>(FOCUSABLE)).filter((item) => item.getClientRects().length > 0)
}

export function focusTarget(refs: AlpineMagics['$refs'], panel: string, focus: string): HTMLElement | null {
  const element = refs[panel] || null
  if (focus === 'panel') return element
  if (focus === 'first') return element ? visibleFocusables(element)[0] || element : null
  return refs[focus] || null
}

// x-transition 进场要到下一帧才去掉面板的 display: none，此前 focus() 不生效。$nextTick 可能早于这一帧，
// 所以目标还没有布局盒时逐帧重取再聚焦；进场被取消时最多等 FOCUS_FRAMES 帧。
const FOCUS_FRAMES = 4

export function focusWhenShown(pick: () => HTMLElement | null | undefined, frames = FOCUS_FRAMES) {
  const element = pick()
  if (!element) return
  if (element.getClientRects().length > 0 || frames === 0) element.focus()
  else requestAnimationFrame(() => focusWhenShown(pick, frames - 1))
}

// 事件起点最近的对话框就是本面板时才处理按键：嵌套浮层的 keydown 会冒泡，不判定归属时内层 Escape 会连外层一起关掉。
export function ownsEvent(event: Event, panel: Element | undefined): boolean {
  return !!panel && event.target instanceof Element && event.target.closest('[role=dialog],[role=alertdialog]') === panel
}

// Tab 焦点陷阱：面板内可见的可聚焦元素首尾相接。
export function trapTab(event: KeyboardEvent, panel: HTMLElement | undefined) {
  if (!ownsEvent(event, panel)) return
  event.preventDefault()
  const items = visibleFocusables(panel)
  if (items.length === 0) return
  const at = items.indexOf(document.activeElement as HTMLElement)
  const next = event.shiftKey ? (at <= 0 ? items.length - 1 : at - 1) : at < 0 || at === items.length - 1 ? 0 : at + 1
  items[next].focus()
}

export interface CompletedDetail {
  target?: unknown
  valid?: unknown
}

export function completedFor(event: Event, target: string) {
  const detail = (event as CustomEvent<CompletedDetail>).detail
  return !!detail && detail.target === target && !!detail.valid
}

export function emitInput(element: Element | undefined) {
  element?.dispatchEvent(new Event('input', { bubbles: true }))
}
