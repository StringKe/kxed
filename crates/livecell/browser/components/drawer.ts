import type { ComponentStack, StackEntry } from '../dom/stack-manager'
import type { KxedBrowser } from '../extensions/hooks'
import { completedFor, emitInput, finishLeaveIfStalled, focusWhenShown, ownsEvent, scheduleScrollLock, trapTab, type AlpineMagics, type Component } from './alpine'

export interface DrawerOptions {
  path: string
  open?: boolean
  live?: boolean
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
        queueMicrotask(scheduleScrollLock)
      }
    },
    destroy() {
      leaveStack(false)
      scheduleScrollLock()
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
      queueMicrotask(scheduleScrollLock)
      if (now) {
        enterStack()
        self.kxedReturn = document.activeElement
        queueMicrotask(() => focusWhenShown(resolvePanel))
        return
      }
      const root = resolveOverlay()
      finishLeaveIfStalled(root)
      leaveStack(true)
      const back = self.kxedReturn?.isConnected ? (self.kxedReturn as HTMLElement) : self.$refs[TRIGGER]
      self.kxedReturn = null
      back?.focus()
    },
    kxedEscape(event) {
      if (stackEntry && !modalStack.isTop(stackEntry)) return
      if (!ownsEvent(event, resolvePanel())) return
      event.stopPropagation()
      self.kxedSet(false)
    },
    kxedTrap(event) {
      trapTab(event, resolvePanel())
    },
    kxedCompleted(event, target) {
      if (self.kxedOpen() && completedFor(event, target)) self.kxedSet(false)
    },
  }
}
