import { cssMilliseconds } from '#runtime/dom/css-time'
import { dispatchFieldEvents } from '#runtime/dom/field-write'
import { nextFrame } from '#runtime/dom/frame'
import { trapTab as cycleTab } from '#runtime/dom/tab-trap'

// Alpine 往组件方法的 this 上注入的 magic。组件代码在 runtime 里运行，不受 CSP 表达式子集限制。
export interface AlpineMagics {
  $el: HTMLElement
  $refs: Record<string, HTMLElement | undefined>
  $nextTick(callback: () => void): void
  $watch(property: string, callback: (value: unknown) => void): void
  $get?(path: string): unknown
  $set?(path: string, value: unknown): void
}

type Component<State> = State & ThisType<State & AlpineMagics>

// 组件返回的对象包一层，状态类型由对象本身推断，方法里的 this 同时带上 magic。
export function component<State extends object>(state: Component<State>) {
  return state
}

// 排除项对每一种元素都生效。:disabled 覆盖禁用的 fieldset 里的控件，[disabled] 只认元素自己。
export const FOCUSABLE = ':is(a[href],button,textarea,input:not([type=hidden]),select,details > summary:first-of-type,[contenteditable]:not([contenteditable="false"]),iframe,[tabindex]):not(:disabled,[tabindex="-1"],[inert],[inert] *)'

// 收起的嵌套浮层、x-show 隐藏的元素与折叠分节里的控件都排除，焦点不会被送进看不见的控件。
export function visibleFocusables(panel: Element) {
  return Array.from(panel.querySelectorAll<HTMLElement>(FOCUSABLE)).filter(painted).filter(focusableInEditor).filter(radioStop)
}

// 可编辑区里的链接与再嵌一层的可编辑区不接受焦点，算成一站会让 Tab 停在原地。里面的按钮与输入框接受焦点，仍是一站。
function focusableInEditor(item: HTMLElement) {
  return !(item.matches('a:not([tabindex]),[contenteditable]:not([tabindex])') && item.isContentEditable && item.parentElement?.isContentEditable)
}

// 同名单选组只占一站，组内用方向键移动：焦点已在组里时是当前这个，否则是选中项，没有选中项时是第一个。
function radioStop(item: HTMLElement, _index: number, items: HTMLElement[]) {
  if (!isRadio(item) || !item.name) return true
  const group = items.filter(isRadio).filter((radio) => radio.name === item.name && radio.form === item.form)
  return item === (group.find((radio) => radio === document.activeElement) ?? group.find((radio) => radio.checked) ?? group[0])
}

function isRadio(element: HTMLElement): element is HTMLInputElement {
  return element instanceof HTMLInputElement && element.type === 'radio'
}

// 只看布局盒不够：visibility: hidden（侧栏抽屉打开的头一帧）与收起的 details 里的元素都有布局盒，却不接受焦点。
function painted(element: HTMLElement) {
  return element.checkVisibility({ visibilityProperty: true })
}

// 折叠标题与 iframe 只当 Tab 停靠点，不当打开时的落点：表单要从第一个输入框开始填。
function entries(panel: Element) {
  return visibleFocusables(panel).filter((item) => !item.matches('summary, iframe'))
}

export function focusTarget(refs: AlpineMagics['$refs'], panel: string, focus: string) {
  const element = refs[panel] ?? null
  if (focus === 'panel') return element
  if (focus === 'entry') return entryTarget(element ?? undefined) ?? null
  if (focus === 'first') return element ? entries(element)[0] || element : null
  return refs[focus] ?? null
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

// x-show 判定隐藏后要到下一帧才写 display: none，这一帧里按键已经能进来，所以待隐藏的也算收起。
export function shownByAlpine(element: HTMLElement) {
  return element.style.display !== 'none' && !(element as AlpineTransitionHost)._x_hidePromise
}

function finishAnimations(element: Element) {
  if (typeof element.getAnimations !== 'function') return
  for (const animation of element.getAnimations()) {
    if (animation.playState === 'running') animation.finish()
  }
}

export function finishStalledAnimations(element?: Element | null) {
  if (!(element instanceof HTMLElement)) return
  setTimeout(() => {
    const style = getComputedStyle(element)
    const duration = Math.max(cssMilliseconds(style, '--kxed-duration-mid'), cssMilliseconds(style, '--kxed-duration-fast'))
    setTimeout(() => finishAnimations(element), duration + 60)
  }, 0)
}

// 窗口被遮挡时 Alpine x-transition 内部的 requestAnimationFrame 可能停摆，超时后收尾同一次挂起的进出场过渡。
export function finishLeaveIfStalled(panel?: Element | null, after?: () => void) {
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
export function ownsEvent(event: Event, panel?: Element) {
  if (!panel || !(event.target instanceof Element)) return false
  const layer = event.target.closest('[role=dialog],[role=alertdialog]')
  return layer === panel || (panel.contains(event.target) && !(layer && panel.contains(layer)))
}

// 焦点丢到 body（点掉了自己的控件、元素被 morph 移除）时按键的起点是 body：模态面板仍要响应 Escape 与 Tab。
export function focusLost(event: Event) {
  return event.target === document.body || event.target === document.documentElement
}

// 打开时的落点：[data-autofocus]，否则面板内第一个可见的可聚焦元素，都没有时落在面板自己。标题栏关闭键与问号说明不算：问号一聚焦就弹出说明，会盖住弹窗标题。
export function entryTarget(panel?: HTMLElement) {
  if (!panel) return undefined
  const marked = panel.querySelector<HTMLElement>('[data-autofocus]')
  if (marked && painted(marked)) return marked
  return entries(panel).find((item) => !item.matches('.kxed-close-button, .kxed-field-tooltip')) ?? panel
}

// 只处理本面板（或焦点丢到 body）的 Tab，嵌套浮层的 Tab 交给内层。
export function trapTab(event: KeyboardEvent, panel?: HTMLElement) {
  if (panel && (ownsEvent(event, panel) || focusLost(event))) cycleTab(event, visibleFocusables(panel))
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
export function openScope(element: Element) {
  return element.parentElement?.closest('[role=menu],[role=dialog],[role=alertdialog]') ?? element.ownerDocument
}

// 选好值后由插件收起下拉：插件不在组件的 this 上，经 Alpine 取作用域。
export function closePicker(root: HTMLElement) {
  const alpine = typeof window !== 'undefined' ? (window.Alpine as { $data?: (element: Element) => { open?: unknown } | undefined } | undefined) : undefined
  const scope = alpine?.$data?.(root)
  if (scope && typeof scope.open === 'boolean') scope.open = false
}

interface CompletedDetail {
  target?: unknown
  valid?: unknown
  modalPath?: unknown
}

export function completedFor(event: Event, target: string, modalPath?: string) {
  const detail = (event as CustomEvent<CompletedDetail>).detail
  return !!detail && detail.target === target && !!detail.valid && (!modalPath || detail.modalPath === modalPath)
}

export function emitInput(element?: Element) {
  if (element) dispatchFieldEvents(element, false)
}
