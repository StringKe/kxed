import type { ComponentStack, StackEntry } from '#runtime/dom/stack-manager'
import type { KxedBrowser } from '#runtime/behavior/contract'
import { completedFor, emitInput, entryTarget, finishLeaveIfStalled, focusLost, focusWhenShown, ownsEvent, trapTab, type AlpineMagics, type Component } from '#runtime/behavior/alpine'

export interface DrawerOptions {
  path: string
  open?: boolean
  live?: boolean
  media?: string
}

interface DrawerState {
  kxedShown: boolean
  kxedReturn: Element | null
  init(): void
  destroy(): void
  kxedOpen(): boolean
  kxedSet(value: boolean): void
  kxedSync(): void
  kxedEscape(event: KeyboardEvent): void
  kxedTrap(event: KeyboardEvent): void
  kxedCompleted(event: Event, target: string): void
}

export const OPEN_DRAWER = '.kxed-drawer:has(> .kxed-drawer-backdrop):not([x-cloak], .kxed-drawer-leave)'
const PANEL = 'kxedDrawerPanel'
const TRIGGER = 'kxedDrawerTrigger'
const STATE = 'kxedDrawerState'

// 开合存在 field store：隐藏 input 承载值，set 与服务端 morph 都改它，浏览器与服务端只有一个来源。
// 成员带 kxed 前缀，抽屉内容里的表达式不会误取到抽屉自己的状态。
export function drawer(kxed: KxedBrowser, modalStack: ComponentStack, options: DrawerOptions): Component<DrawerState> {
  let self: DrawerState & AlpineMagics
  let overlayEl: HTMLElement | null = null
  let panelEl: HTMLElement | null = null
  let stackEntry: StackEntry | null = null
  const resolvePanel = () => self.$refs[PANEL] || panelEl || undefined
  const resolveOverlay = () => overlayEl || (self.$el.querySelector<HTMLElement>('.kxed-drawer') ?? resolvePanel()?.closest<HTMLElement>('.kxed-drawer') ?? null)
  const enterStack = () => {
    panelEl = resolvePanel() ?? null
    overlayEl = resolveOverlay()
    if (!overlayEl) return
    const modal = panelEl?.getAttribute('aria-modal') === 'true' || overlayEl.querySelector(':scope > .kxed-drawer-backdrop') !== null
    stackEntry = modalStack.push({ element: overlayEl, modal, portal: true })
  }
  // 打开且（若声明了 media）处于该视口宽度时才是模态：窄屏抽屉在宽屏是页面里的普通表单，不拦 Tab 与 Escape。
  const modal = () => self.kxedOpen() && (!options.media || window.matchMedia(options.media).matches)
  const leaveStack = (waitLeave: boolean) => {
    const entry = stackEntry
    stackEntry = null
    modalStack.remove(entry, waitLeave)
  }
  return {
    // 以服务端开合初始化，页面载入与 morph 都不会被当成一次打开而抢走焦点。
    kxedShown: options.open === true,
    kxedReturn: null,
    init() {
      self = this
      panelEl = self.$refs[PANEL] ?? null
      overlayEl = self.$el.querySelector<HTMLElement>('.kxed-drawer')
      if (self.kxedShown) {
        enterStack()
        queueMicrotask(() => modalStack.scheduleScrollLock())
      }
    },
    destroy() {
      leaveStack(false)
      modalStack.scheduleScrollLock()
    },
    kxedOpen() {
      const value = kxed.fields.get(options.path)
      return value === true || value === 'true'
    },
    kxedSet(value) {
      kxed.fields.set(options.path, value)
      if (options.live) emitInput(self.$refs[STATE])
    },
    // 挂在 x-effect 上：开合转变时打开聚焦面板并记下来源，关闭时把焦点还给来源，来源已被 morph 摘掉时还给触发按钮。
    kxedSync() {
      const now = self.kxedOpen()
      if (now === self.kxedShown) return
      self.kxedShown = now
      queueMicrotask(() => modalStack.scheduleScrollLock())
      if (now) {
        enterStack()
        self.kxedReturn = document.activeElement
        queueMicrotask(() => focusWhenShown(() => entryTarget(resolvePanel())))
        return
      }
      const root = resolveOverlay()
      finishLeaveIfStalled(root)
      leaveStack(true)
      const back = self.kxedReturn?.isConnected ? (self.kxedReturn as HTMLElement) : self.$refs[TRIGGER]
      self.kxedReturn = null
      back?.focus()
    },
    // 筛选弹窗与窄屏抽屉把 Escape 与 Tab 挂在 window 上：焦点丢到 body（点掉的控件被 morph 移除）后仍能关闭、仍被拉回面板。
    kxedEscape(event) {
      if (!modal() || (stackEntry && !modalStack.isTop(stackEntry))) return
      if (!ownsEvent(event, resolvePanel()) && !focusLost(event)) return
      event.stopPropagation()
      self.kxedSet(false)
    },
    kxedTrap(event) {
      if (modal()) trapTab(event, resolvePanel())
    },
    kxedCompleted(event, target) {
      if (self.kxedOpen() && completedFor(event, target)) self.kxedSet(false)
    },
  }
}
