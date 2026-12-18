import type { ComponentStack, StackEntry } from '../dom/stack-manager'
import { attachFloating, type FloatingHandle } from '../extensions/floating'
import { completedFor, emitInput, finishLeaveIfStalled, focusTarget, focusWhenShown, scheduleScrollLock, trapTab, type AlpineMagics, type Component } from './alpine'

// 懒渲染弹窗承载开合的隐藏 input 的 x-ref 名，与 sdui modal 渲染一致。
const STATE = 'kxedModalState'

function isFloatingDisclosure(panel: HTMLElement | undefined): boolean {
  if (!panel?.classList) return false
  return panel.classList.contains('kxed-light-filter-panel') || panel.classList.contains('kxed-topnav-panel') || panel.classList.contains('kxed-overlay-panel')
}

export interface DisclosureOptions {
  open?: boolean
  trigger?: string
  panel?: string
  // 行内动作弹窗的开合路径：服务端只在 store 记为打开时渲染面板，开合经隐藏 input 立即回传换回面板。
  path?: string
}

interface DisclosureState {
  open: boolean
  init(): void
  destroy(): void
  toggle(focus?: string): void
  show(focus?: string): void
  close(): void
  dismiss(): void
  escape(event: Event): void
  release(): void
  focusOut(event: FocusEvent): void
  trap(event: KeyboardEvent): void
  completed(event: Event, target: string): void
  panelReady(): void
}

// 弹出层的开合与焦点：Popover、Popconfirm、Modal、筛选浮层与动作组共用。
// trigger 与 panel 是 x-ref 名，嵌套浮层各用自己的 ref 名，焦点不会被送到外层。
export function disclosure(modalStack: ComponentStack, options: DisclosureOptions = {}): Component<DisclosureState> {
  const trigger = options.trigger || 'trigger'
  const panel = options.panel || 'panel'
  let self: DisclosureState & AlpineMagics
  let panelEl: HTMLElement | null = null
  let modalRoot: HTMLElement | null = null
  let stackEntry: StackEntry | null = null
  let returnFocus: HTMLElement | null = null
  let floating: FloatingHandle | null = null
  let pendingFocus: string | null = null
  const path = options.path
  // 懒渲染面板随 morph 进出，可能在 Portal 里才挂上，不用 x-ref，按根的直接子元素现取。
  const resolvePanel = () => (path ? (modalRoot?.querySelector<HTMLElement>(':scope > .kxed-modal-panel') ?? undefined) : self.$refs[panel] || panelEl || undefined)
  const resolveModalRoot = () => modalRoot || resolvePanel()?.closest<HTMLElement>('.kxed-modal') || null
  const syncStore = (open: boolean) => {
    if (!path) return
    const stored = self.$get?.(path)
    if ((stored === true || stored === 'true') === open) return
    self.$set?.(path, open)
    emitInput(self.$refs[STATE])
  }
  const syncFloating = (open: boolean) => {
    const target = resolvePanel()
    if (open && isFloatingDisclosure(target)) {
      floating?.stop(true)
      floating = attachFloating(self.$refs[trigger] || self.$el, target)
      return
    }
    floating?.stop()
    floating = null
  }
  const enterStack = () => {
    panelEl = resolvePanel() ?? null
    modalRoot = resolveModalRoot()
    if (!modalRoot && panelEl?.getAttribute('aria-modal') !== 'true') return
    const element = modalRoot || panelEl
    if (!element) return
    stackEntry = modalStack.push({ element, modal: true, portal: !!modalRoot })
  }
  const leaveStack = (waitLeave: boolean) => {
    const entry = stackEntry
    stackEntry = null
    modalStack.remove(entry, waitLeave)
  }
  // 触发键在已收起的菜单里时（菜单项打开的弹窗）不可聚焦，焦点回到打开该菜单的按钮。
  const restoreTarget = () => {
    const menuTrigger = self.$el.closest('[data-livecell-menu]')?.querySelector<HTMLElement>(':scope > [aria-haspopup="menu"]')
    if (menuTrigger?.getAttribute('aria-expanded') === 'false') return menuTrigger
    return self.$refs[trigger] ?? (returnFocus?.isConnected ? returnFocus : null)
  }
  const resolveFocus = (focus: string) => {
    const el = resolvePanel()
    if (el && (path || !self.$refs[panel])) {
      const refs = { ...self.$refs, [panel]: el }
      return focusTarget(refs, panel, focus)
    }
    return focusTarget(self.$refs, panel, focus)
  }
  return {
    open: options.open === true,
    init() {
      self = this
      panelEl = self.$refs[panel] ?? null
      modalRoot = path ? self.$el.querySelector<HTMLElement>(':scope > .kxed-modal') : resolveModalRoot()
      if (self.open) {
        enterStack()
        syncFloating(true)
        queueMicrotask(scheduleScrollLock)
      }
      self.$watch('open', (value) => {
        syncStore(value === true)
        if (value) {
          enterStack()
          syncFloating(true)
        } else {
          syncFloating(false)
          finishLeaveIfStalled(modalRoot || resolvePanel())
          leaveStack(true)
        }
        queueMicrotask(scheduleScrollLock)
      })
    },
    destroy() {
      floating?.stop(true)
      floating = null
      leaveStack(false)
      scheduleScrollLock()
    },
    toggle(focus) {
      if (self.open) self.close()
      else self.show(focus)
    },
    show(focus) {
      returnFocus = typeof document !== 'undefined' && document.activeElement instanceof HTMLElement ? document.activeElement : null
      self.open = true
      // 面板还没从服务端取回：落点交给面板挂上时的 panelReady。
      if (focus && path && !resolvePanel()) pendingFocus = focus
      else if (focus) {
        queueMicrotask(() => {
          // 进场未完成时就被关掉，不再把焦点送进正在收起的面板。
          focusWhenShown(() => (self.open ? resolveFocus(focus) : null))
          finishLeaveIfStalled(modalRoot || resolvePanel(), () => self.open && resolveFocus(focus)?.focus())
        })
      }
    },
    close() {
      self.open = false
      returnFocus = null
    },
    dismiss() {
      self.open = false
      leaveStack(true)
      restoreTarget()?.focus()
      returnFocus = null
    },
    escape(event) {
      if (!self.open) return
      if (stackEntry && !modalStack.isTop(stackEntry)) return
      event.stopPropagation()
      self.dismiss()
    },
    // 点在外面时焦点可能已经落到被点的控件上，只有焦点丢到 body 或还留在收起的面板里才还给触发按钮。
    release() {
      if (!self.open) return
      self.open = false
      leaveStack(true)
      const active = document.activeElement
      const target = restoreTarget()
      returnFocus = null
      if (!active || active === document.body || resolvePanel()?.contains(active)) target?.focus()
    },
    focusOut(event) {
      const root = event.currentTarget as Element | null
      if (self.open && root && !root.contains(event.relatedTarget as Node | null)) self.open = false
    },
    trap(event) {
      trapTab(event, resolvePanel())
    },
    completed(event, target) {
      if (self.open && completedFor(event, target, path)) self.dismiss()
    },
    // 懒渲染面板挂上时（x-init）把焦点送进面板；焦点已在面板里（重挂原地 morph）时不动。
    panelReady() {
      const focus = pendingFocus || 'entry'
      pendingFocus = null
      const el = resolvePanel()
      if (!self.open || !el || el.contains(document.activeElement)) return
      queueMicrotask(() => focusWhenShown(() => (self.open ? resolveFocus(focus) : null)))
    },
  }
}
