import type { ComponentStack, StackEntry } from '#runtime/dom/stack-manager'
import { attachFloating, type FloatingHandle } from '#runtime/behavior/floating'
import { completedFor, emitInput, finishLeaveIfStalled, focusTarget, focusWhenShown, trapTab, component, type AlpineMagics } from '#runtime/behavior/alpine'
import { focusPlace, type FocusPlace } from '#runtime/behavior/focus-keeper'

// 懒渲染弹窗承载开合的隐藏 input 的 x-ref 名，与 sdui modal 渲染一致。
const STATE = 'kxedModalState'

// 懒渲染面板打开时各控件的值，关闭时比对判断改没改过。不靠脏标记：live 字段回传后标记就被确认清掉，草稿却已在服务端；
// 不靠 input 事件：有的选择器直接写 store。挂在面板元素上而不是组件闭包里：打开后的重绘会重新初始化组件，morph 保留面板元素。
const baselines = new WeakMap<HTMLElement, string>()

function panelValues(panel: HTMLElement) {
  const controls = panel.querySelectorAll<HTMLInputElement | HTMLSelectElement | HTMLTextAreaElement>('input, select, textarea')
  return JSON.stringify(
    Array.from(controls, (control) => {
      if (control instanceof HTMLSelectElement) return Array.from(control.selectedOptions, (option) => option.value)
      if (control instanceof HTMLInputElement && (control.type === 'checkbox' || control.type === 'radio')) return [control.value, control.checked]
      return control.value
    }),
  )
}

function isFloatingDisclosure(panel?: HTMLElement) {
  if (!panel?.classList) return false
  return panel.classList.contains('kxed-light-filter-panel') || panel.classList.contains('kxed-topnav-panel') || panel.classList.contains('kxed-overlay-panel')
}

export interface DisclosureOptions {
  open?: boolean
  trigger?: string
  panel?: string
  // 行内动作弹窗的开合路径：服务端只在 store 记为打开时渲染面板，开合经隐藏 input 立即回传换回面板。
  path?: string
  // 没有触发键的弹窗：服务端渲染出来就打开，不再渲染就关掉。
  openOnMount?: boolean
}

// 弹出层的开合与焦点：Popover、Popconfirm、Modal、筛选浮层与动作组共用。
// trigger 与 panel 是 x-ref 名，嵌套浮层各用自己的 ref 名，焦点不会被送到外层。
export function disclosure(modalStack: ComponentStack, options: DisclosureOptions = {}) {
  const trigger = options.trigger ?? 'trigger'
  const panel = options.panel ?? 'panel'
  let self: ReturnType<typeof disclosure> & AlpineMagics
  let panelEl: HTMLElement | null = null
  let modalRoot: HTMLElement | null = null
  let stackEntry: StackEntry | null = null
  let returnPlace: FocusPlace | null = null
  let floating: FloatingHandle | null = null
  let pendingFocus: string | null = null
  const path = options.path
  // 懒渲染面板随 morph 进出，可能在 Portal 里才挂上，不用 x-ref，按根的直接子元素现取。
  const resolvePanel = () => (path ? (modalRoot?.querySelector<HTMLElement>(':scope > .kxed-modal-panel') ?? undefined) : (self.$refs[panel] ?? panelEl ?? undefined))
  const resolveModalRoot = () => {
    if (modalRoot) return modalRoot
    const found = resolvePanel()?.closest<HTMLElement>('.kxed-modal')
    // 弹窗里的气泡面板往上也找得到 .kxed-modal，那是外层弹窗的根：拿它进栈，收起气泡时就把外层弹窗的登记撤掉了。
    return found && self.$el.contains(found) ? found : null
  }
  const formDirty = () => {
    const el = resolvePanel()
    const baseline = el && baselines.get(el)
    return baseline !== undefined && panelValues(el!) !== baseline
  }
  // 打开要向服务端取面板，必须立即回传；没改过就关掉只在本地收起，开合随下一次动作批次或重挂送达。
  // 改过的表单关掉照旧回传，服务端借这次关闭丢掉草稿，下次打开不会带着取消掉的改动。
  const syncStore = (open: boolean) => {
    if (!path) return
    const stored = self.$get?.(path)
    if ((stored === true || stored === 'true') === open) return
    const dirty = !open && formDirty()
    self.$set?.(path, open)
    // 面板已在 DOM 里（服务端仍记着打开）就从此刻起比对，否则等 panelReady 挂上面板。
    const current = open ? resolvePanel() : undefined
    if (current) baselines.set(current, panelValues(current))
    if (open || dirty) emitInput(self.$refs[STATE])
  }
  const syncFloating = (open: boolean) => {
    const target = resolvePanel()
    if (open && isFloatingDisclosure(target)) {
      floating?.stop(true)
      floating = attachFloating(self.$refs[trigger] ?? self.$el, target, { gap: 8 })
      return
    }
    floating?.stop()
    floating = null
  }
  const enterStack = () => {
    panelEl = resolvePanel() ?? null
    modalRoot = resolveModalRoot()
    if (!modalRoot && panelEl?.getAttribute('aria-modal') !== 'true') return
    const element = modalRoot ?? panelEl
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
    return self.$refs[trigger] ?? returnPlace?.()
  }
  const resolveFocus = (focus: string) => {
    const el = resolvePanel()
    if (el && (path || !self.$refs[panel])) {
      const refs = { ...self.$refs, [panel]: el }
      return focusTarget(refs, panel, focus)
    }
    return focusTarget(self.$refs, panel, focus)
  }
  return component({
    open: options.open === true,
    init() {
      self = this
      panelEl = self.$refs[panel] ?? null
      modalRoot = path ? self.$el.querySelector<HTMLElement>(':scope > .kxed-modal') : resolveModalRoot()
      if (self.open) {
        enterStack()
        syncFloating(true)
      }
      self.$watch('open', (value) => {
        syncStore(value === true)
        if (value) {
          enterStack()
          syncFloating(true)
        } else {
          syncFloating(false)
          finishLeaveIfStalled(modalRoot ?? resolvePanel())
          leaveStack(true)
        }
      })
      // 等产生它的那次动作结算：动作自己的弹窗先收起、把焦点还给触发键，本弹窗才记得住焦点该还到哪里。
      if (options.openOnMount) self.$nextTick(() => self.show('entry'))
    },
    destroy() {
      floating?.stop(true)
      floating = null
      leaveStack(false)
      const place = returnPlace
      if (!options.openOnMount || !self.open || !place) return
      const root = self.$el
      // 组件原地重建时根还在页面上，焦点不动。
      queueMicrotask(() => {
        if (!root.isConnected && (!document.activeElement || document.activeElement === document.body)) place()?.focus()
      })
    },
    toggle(focus?: string) {
      if (self.open) self.close()
      else self.show(focus)
    },
    show(focus?: string) {
      returnPlace = typeof document !== 'undefined' && document.activeElement instanceof HTMLElement ? focusPlace(document.activeElement) : null
      self.open = true
      // $watch 的回调晚于下面的微任务：上次离场还没结束就重开时弹窗仍可见，要先搬进 body，否则焦点落下后又因搬动丢失。
      enterStack()
      // 面板还没从服务端取回：落点交给面板挂上时的 panelReady。
      if (focus && path && !resolvePanel()) pendingFocus = focus
      else if (focus) {
        queueMicrotask(() => {
          // 进场未完成时就被关掉，不再把焦点送进正在收起的面板。
          focusWhenShown(() => (self.open ? resolveFocus(focus) : null))
          finishLeaveIfStalled(modalRoot ?? resolvePanel(), () => self.open && resolveFocus(focus)?.focus())
        })
      }
    },
    close() {
      self.open = false
      returnPlace = null
    },
    dismiss() {
      self.open = false
      leaveStack(true)
      restoreTarget()?.focus()
      returnPlace = null
    },
    escape(event: Event) {
      if (!self.open) return
      if (stackEntry && !modalStack.isTop(stackEntry)) return
      // 几层弹窗都在 window 上听 Escape：本层一退栈，排在后面的下一层就成了栈顶，会跟着一起关。
      event.stopImmediatePropagation()
      if (modalStack.allowsEscape(stackEntry)) self.dismiss()
    },
    // 点在外面时焦点可能已经落到被点的控件上，只有焦点丢到 body 或还留在收起的面板里才还给触发按钮。
    release() {
      if (!self.open) return
      self.open = false
      leaveStack(true)
      const active = document.activeElement
      const target = restoreTarget()
      returnPlace = null
      if (!active || active === document.body || resolvePanel()?.contains(active)) target?.focus()
    },
    focusOut(event: FocusEvent) {
      const root = event.currentTarget as Element | null
      if (self.open && root && !root.contains(event.relatedTarget as Node | null)) self.open = false
    },
    trap(event: KeyboardEvent) {
      trapTab(event, resolvePanel())
    },
    completed(event: Event, target: string) {
      if (self.open && completedFor(event, target, path)) self.dismiss()
    },
    // 懒渲染面板挂上时（x-init）把焦点送进面板；焦点已在面板里（重挂原地 morph）时不动。
    panelReady() {
      const focus = pendingFocus ?? 'entry'
      pendingFocus = null
      const el = resolvePanel()
      if (self.open && el && !baselines.has(el)) baselines.set(el, panelValues(el))
      if (!self.open || !el || el.contains(document.activeElement)) return
      queueMicrotask(() => focusWhenShown(() => (self.open ? resolveFocus(focus) : null)))
    },
  })
}
