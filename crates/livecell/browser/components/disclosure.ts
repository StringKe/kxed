import { modalStack, type StackEntry } from '../dom/stack-manager'
import { attachFloating, type FloatingHandle } from '../extensions/floating'
import { completedFor, finishLeaveIfStalled, focusTarget, focusWhenShown, scheduleScrollLock, trapTab, type AlpineMagics, type Component } from './alpine'

function isFloatingDisclosure(panel: HTMLElement | undefined): boolean {
  if (!panel?.classList) return false
  if (panel.classList.contains('kxed-light-filter-panel') || panel.classList.contains('kxed-topnav-panel')) return true
  if (panel.classList.contains('kxed-overlay-panel')) {
    const placement = panel.getAttribute('data-placement') || ''
    return placement !== 'start' && placement !== 'end'
  }
  return false
}

export interface DisclosureOptions {
  open?: boolean
  trigger?: string
  panel?: string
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
}

// 弹出层的开合与焦点：Popover、Popconfirm、Modal、筛选浮层与动作组共用。
// trigger 与 panel 是 x-ref 名，嵌套浮层各用自己的 ref 名，焦点不会被送到外层。
export function disclosure(options: DisclosureOptions = {}): Component<DisclosureState> {
  const trigger = options.trigger || 'trigger'
  const panel = options.panel || 'panel'
  let self: DisclosureState & AlpineMagics
  let panelEl: HTMLElement | null = null
  let modalRoot: HTMLElement | null = null
  let stackEntry: StackEntry | null = null
  let returnFocus: HTMLElement | null = null
  let floating: FloatingHandle | null = null
  const resolvePanel = () => self.$refs[panel] || panelEl || undefined
  const resolveModalRoot = () => modalRoot || resolvePanel()?.closest<HTMLElement>('.kxed-modal') || null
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
  const resolveFocus = (focus: string) => {
    const el = resolvePanel()
    if (el && !self.$refs[panel]) {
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
      modalRoot = resolveModalRoot()
      if (self.open) {
        enterStack()
        syncFloating(true)
        queueMicrotask(scheduleScrollLock)
      }
      self.$watch('open', (value) => {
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
      if (focus) {
        queueMicrotask(() => {
          focusWhenShown(() => resolveFocus(focus))
          finishLeaveIfStalled(modalRoot || resolvePanel(), () => resolveFocus(focus)?.focus())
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
      const target = self.$refs[trigger] ?? (returnFocus?.isConnected ? returnFocus : null)
      returnFocus = null
      target?.focus()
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
      const target = self.$refs[trigger] ?? (returnFocus?.isConnected ? returnFocus : null)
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
      if (self.open && completedFor(event, target)) self.dismiss()
    },
  }
}
