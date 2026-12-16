import { cssMilliseconds } from './timers'

// Alpine 往组件方法的 this 上注入的 magic。组件代码在 runtime 里运行，不受 CSP 表达式子集限制。
export interface AlpineMagics {
  $el: HTMLElement
  $refs: Record<string, HTMLElement | undefined>
  $nextTick(callback: () => void): void
  $watch(property: string, callback: (value: unknown) => void): void
  $get?(path: string): unknown
  $set?(path: string, value: unknown): void
}

export type Component<State> = State & ThisType<State & AlpineMagics>

export const FOCUSABLE = 'a[href],button:not([disabled]),textarea:not([disabled]),input:not([disabled]):not([type=hidden]),select:not([disabled]),[tabindex]:not([tabindex="-1"])'

// 桌面浏览器窗口被遮挡时 requestAnimationFrame 会被挂起，34ms 兜底让后台标签页与遮挡窗口照常推进状态。
export function nextFrame(callback: () => void) {
  if (typeof requestAnimationFrame !== 'function') {
    setTimeout(callback, 0)
    return
  }
  let done = false
  const timer = setTimeout(() => {
    if (done) return
    done = true
    callback()
  }, 34)
  requestAnimationFrame(() => {
    if (done) return
    done = true
    clearTimeout(timer)
    callback()
  })
}

// 收起的嵌套浮层与 x-show 隐藏的元素没有布局盒，按 getClientRects 排除，焦点不会被送进看不见的控件。
export function visibleFocusables(panel: Element): HTMLElement[] {
  return Array.from(panel.querySelectorAll<HTMLElement>(FOCUSABLE)).filter(painted)
}

// visibility: hidden 的元素有布局盒却不接受焦点：侧栏抽屉打开的头一帧还没切到 visible 时，按布局盒判断会把焦点丢给隐藏元素。
function painted(element: HTMLElement): boolean {
  return element.getClientRects().length > 0 && getComputedStyle(element).visibility !== 'hidden'
}

export function focusTarget(refs: AlpineMagics['$refs'], panel: string, focus: string): HTMLElement | null {
  const element = refs[panel] || null
  if (focus === 'panel') return element
  if (focus === 'entry') return entryTarget(element || undefined) || null
  if (focus === 'first') return element ? visibleFocusables(element)[0] || element : null
  return refs[focus] || null
}

// x-transition 进场要到下一帧才去掉面板的 display: none，此前 focus() 不生效。$nextTick 可能早于这一帧，所以目标还没有布局盒时逐帧重取再聚焦；进场被取消时最多等 FOCUS_FRAMES 帧。
const FOCUS_FRAMES = 4

export function focusWhenShown(pick: () => HTMLElement | null | undefined, frames = FOCUS_FRAMES) {
  const element = pick()
  if (!element) return
  if (painted(element) || frames === 0) element.focus()
  else nextFrame(() => focusWhenShown(pick, frames - 1))
}

type AlpineTransitionHost = HTMLElement & {
  _x_transitioning?: { finish(): void }
  _x_hidePromise?: Promise<(() => void) | undefined>
  _x_hideChildren?: unknown
}

function finishAnimations(element: Element) {
  if (typeof element.getAnimations !== 'function') return
  for (const animation of element.getAnimations()) {
    if (animation.playState === 'running') animation.finish()
  }
}

export function finishStalledAnimations(element: Element | null | undefined) {
  if (!(element instanceof HTMLElement)) return
  setTimeout(() => {
    const style = getComputedStyle(element)
    const duration = Math.max(cssMilliseconds(style, '--kxed-duration-mid'), cssMilliseconds(style, '--kxed-duration-fast'))
    setTimeout(() => finishAnimations(element), duration + 60)
  }, 0)
}

// 窗口被遮挡时 Alpine x-transition 内部的 requestAnimationFrame 可能停摆，超时后收尾同一次挂起的进出场过渡。
export function finishLeaveIfStalled(panel: Element | null | undefined, after?: () => void) {
  if (!(panel instanceof HTMLElement)) return
  setTimeout(() => {
    const target = panel as AlpineTransitionHost
    const tracked = target._x_transitioning
    if (!tracked) return
    const style = getComputedStyle(panel)
    const duration = Math.max(cssMilliseconds(style, '--kxed-duration-mid'), cssMilliseconds(style, '--kxed-duration-fast'))
    setTimeout(() => {
      if (target._x_transitioning !== tracked) return
      finishAnimations(panel)
      tracked.finish()
      const hide = target._x_hidePromise
      if (hide) {
        delete target._x_hidePromise
        delete target._x_hideChildren
        void hide.then((apply) => apply?.())
      }
      after?.()
    }, duration + 80)
  }, 0)
}

// 事件起点在本面板内、且中间没有更内层的对话框时才处理按键：嵌套浮层的 keydown 会冒泡，不判定归属时内层 Escape 会连外层一起关掉。
// 面板自己不是 dialog（窄屏筛选抽屉是 role=search 的表单）时同样成立。
export function ownsEvent(event: Event, panel: Element | undefined): boolean {
  if (!panel || !(event.target instanceof Element)) return false
  const layer = event.target.closest('[role=dialog],[role=alertdialog]')
  return layer === panel || (panel.contains(event.target) && !(layer && panel.contains(layer)))
}

// 焦点丢到 body（点掉了自己的控件、元素被 morph 移除）时按键的起点是 body：模态面板仍要响应 Escape 与 Tab。
export function focusLost(event: Event): boolean {
  return event.target === document.body || event.target === document.documentElement
}

// 打开时的落点：[data-autofocus]，否则面板内第一个可见的可聚焦元素（标题栏的关闭键不算），都没有时落在面板自己。
export function entryTarget(panel: HTMLElement | undefined): HTMLElement | undefined {
  if (!panel) return undefined
  const marked = panel.querySelector<HTMLElement>('[data-autofocus]')
  if (marked && painted(marked)) return marked
  return visibleFocusables(panel).find((item) => !item.classList.contains('kxed-close-button')) ?? panel
}

// Tab 焦点陷阱：面板内可见的可聚焦元素首尾相接；焦点已在面板外时（含 body）拉回面板首尾。
export function trapTab(event: KeyboardEvent, panel: HTMLElement | undefined) {
  if (!panel || !(ownsEvent(event, panel) || focusLost(event))) return
  event.preventDefault()
  const items = visibleFocusables(panel)
  if (items.length === 0) return
  const at = items.indexOf(document.activeElement as HTMLElement)
  const next = event.shiftKey ? (at <= 0 ? items.length - 1 : at - 1) : at < 0 || at === items.length - 1 ? 0 : at + 1
  items[next].focus()
}

// 同一作用域里一次只开一个下拉：后开的占位，前一个立即收起并隐藏，不播离场过渡。
const lastOpened = new WeakMap<Element | Document, () => void>()

export function claimOpen(scope: Element | Document, replace: () => void) {
  const previous = lastOpened.get(scope)
  if (previous === replace) return
  previous?.()
  lastOpened.set(scope, replace)
}

export function releaseOpen(scope: Element | Document, replace: () => void) {
  if (lastOpened.get(scope) === replace) lastOpened.delete(scope)
}

// 嵌在菜单或对话框里的下拉各占一层，顶层下拉共用 document。
export function openScope(element: Element): Element | Document {
  return element.parentElement?.closest('[role=menu],[role=dialog],[role=alertdialog]') || element.ownerDocument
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

export { scheduleScrollLock, syncScrollLock } from '../dom/scroll-lock'
