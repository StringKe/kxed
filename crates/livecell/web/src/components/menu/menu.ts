import { attachFloating, type FloatingHandle } from '#runtime/behavior/floating'
import { menuItems, ROOT } from './menu-keys'
import { claimOpen, completedFor, finishLeaveIfStalled, focusWhenShown, openScope, releaseOpen, type AlpineMagics, type Component } from '#runtime/behavior/alpine'

export interface MenuOptions {
  trigger?: string
  panel?: string
}

interface MenuState {
  open: boolean
  init(): void
  destroy(): void
  toggle(): void
  openAt(last: boolean): void
  close(): void
  dismiss(): void
  escape(event: KeyboardEvent): void
  tab(event: KeyboardEvent): void
  select(event: Event): void
  completed(event: Event, target: string): void
}

interface SubmenuState {
  sub: boolean
  init(): void
  destroy(): void
  enter(): void
  leave(): void
  expand(event: Event): void
  escape(event: KeyboardEvent): void
  back(event: KeyboardEvent): void
}

// 键盘打开：向上落末项，向下落当前项（aria-checked 或 aria-current 标出），没有当前项落首项。
function focusEdge(menu: Element | null | undefined, last: boolean) {
  if (!(menu instanceof HTMLElement)) return
  focusWhenShown(() => {
    const items = menuItems(menu)
    if (last) return items[items.length - 1] || menu
    return items.find((item) => item.getAttribute('aria-checked') === 'true' || item.getAttribute('aria-current') === 'true') ?? items[0] ?? menu
  })
}

// 弹窗与确认气泡关闭后菜单跟着收起；气泡在菜单面板里，只能盯触发键的展开状态。
function followConfirm(trigger: Element, panel: HTMLElement, onClosed: () => void) {
  panel.setAttribute('data-confirming', '')
  let opened = trigger.getAttribute('aria-expanded') === 'true'
  const observer = new MutationObserver(() => {
    const expanded = trigger.getAttribute('aria-expanded') === 'true'
    if (expanded) opened = true
    else if (opened) {
      observer.disconnect()
      panel.removeAttribute('data-confirming')
      onClosed()
    }
  })
  observer.observe(trigger, { attributes: true, attributeFilter: ['aria-expanded'] })
}

// 按键起点属于本菜单（触发按钮、根面板或子菜单）时才处理。菜单项里的确认弹窗也在锚点 DOM 内，不做这层判定时弹窗里的 Escape 或 Tab 会连菜单一起收起，弹窗随之被隐藏。
function ownsKey(event: Event) {
  const root = event.currentTarget
  if (!(event.target instanceof Element) || !(root instanceof Element)) return false
  const layer = event.target.closest(`[role=dialog],[role=alertdialog],[role=menu],${ROOT}`)
  return layer === root || (layer?.getAttribute('role') === 'menu' && layer.closest(ROOT) === root)
}

// 开合状态归 Alpine，同层菜单项之间的方向键漫游与首字母跳转在 runtime 的 menu 扩展里。
export function menu(options: MenuOptions = {}): Component<MenuState> {
  const trigger = options.trigger ?? 'trigger'
  const panel = options.panel ?? 'panel'
  let self: MenuState & AlpineMagics
  let scope: Element | Document
  let floating: FloatingHandle | null = null
  const replace = () => {
    self.close()
    // 上一个菜单可能还在退场。切换时立即隐藏，普通收起仍由 x-show 播完动画。
    const previous = self.$refs[panel]
    if (previous) previous.style.display = 'none'
  }
  return {
    open: false,
    init() {
      self = this
      scope = openScope(self.$el)
      self.$watch('open', (value) => {
        const panelEl = self.$refs[panel]
        if (value) {
          floating?.stop(true)
          floating = attachFloating(self.$refs[trigger] ?? self.$el, panelEl, { gap: 8 })
          self.$nextTick(() => floating?.update())
          return
        }
        floating?.stop()
        floating = null
        finishLeaveIfStalled(panelEl)
      })
    },
    destroy() {
      releaseOpen(scope, replace)
      floating?.stop(true)
      floating = null
    },
    // 点击打开时焦点落在面板上，不预选任何项；方向键再进入菜单项。
    toggle() {
      if (self.open) {
        self.open = false
        return
      }
      claimOpen(scope, replace)
      self.open = true
      self.$nextTick(() => {
        if (self.open) focusWhenShown(() => self.$refs[panel])
      })
    },
    openAt(last) {
      claimOpen(scope, replace)
      self.open = true
      self.$nextTick(() => {
        if (self.open) focusEdge(self.$refs[panel], last)
      })
    },
    close() {
      self.open = false
    },
    dismiss() {
      self.open = false
      self.$refs[trigger]?.focus()
    },
    escape(event) {
      if (!self.open || !ownsKey(event)) return
      event.stopPropagation()
      self.dismiss()
    },
    // Tab 按浏览器默认顺序离开菜单，菜单同时收起。
    tab(event) {
      if (self.open && ownsKey(event)) self.open = false
    },
    // 子菜单触发项只展开子菜单。弹窗项收起菜单（弹窗已移出面板，不受影响，关闭后焦点回到菜单按钮）；确认气泡项在面板里，面板只隐藏自己，气泡关闭时菜单一并收起。
    select(event) {
      const item = event.target instanceof Element ? event.target.closest('[role^=menuitem]') : null
      const panelEl = self.$refs[panel]
      if (!self.open || !item || !panelEl?.contains(item) || item.getAttribute('aria-haspopup') === 'menu') return
      if (item.getAttribute('aria-haspopup') === 'dialog') followConfirm(item, panelEl, () => self.dismiss())
      else if (item.parentElement?.querySelector(':scope > .kxed-modal')) self.open = false
      else self.dismiss()
    },
    completed(event, target) {
      if (self.open && completedFor(event, target)) self.dismiss()
    },
  }
}

// 子菜单的触发项与面板是相邻兄弟；根菜单收起时子菜单一并复位，下次打开不会带着上次展开的子菜单。
export function submenu(): Component<SubmenuState> {
  let self: SubmenuState & AlpineMagics & { open?: boolean }
  let floating: FloatingHandle | null = null
  const resolvePair = () => {
    const trigger = self.$el.querySelector<HTMLElement>(':scope > [role="menuitem"]') ?? (self.$el.children[0] as HTMLElement | undefined)
    const panel = self.$el.querySelector<HTMLElement>(':scope > [role="menu"]') ?? (self.$el.children[1] as HTMLElement | undefined)
    return { trigger, panel: panel && panel !== trigger ? panel : undefined }
  }
  const owned = (event: Event) => event.target instanceof Element && event.target.closest('[role=dialog],[role=alertdialog],[role=menu]') === event.currentTarget
  const backToTrigger = (event: Event) => {
    self.sub = false
    ;((event.currentTarget as Element).previousElementSibling as HTMLElement | null)?.focus()
  }
  return {
    sub: false,
    init() {
      self = this
      self.$watch('open', (value) => {
        if (!value) self.sub = false
      })
      self.$watch('sub', (value) => {
        const { trigger, panel } = resolvePair()
        if (value && trigger && panel) {
          floating?.stop(true)
          floating = attachFloating(trigger, panel, { preferPlacement: 'end', preferAlign: 'start', gap: 0 })
          self.$nextTick(() => floating?.update())
          return
        }
        floating?.stop()
        floating = null
        finishLeaveIfStalled(panel)
      })
    },
    destroy() {
      floating?.stop(true)
      floating = null
    },
    enter() {
      self.sub = true
    },
    leave() {
      self.sub = false
    },
    expand(event) {
      const panel = (event.currentTarget as Element | null)?.nextElementSibling
      self.sub = true
      self.$nextTick(() => focusEdge(panel, false))
    },
    escape(event) {
      if (!self.sub || !owned(event)) return
      event.stopPropagation()
      backToTrigger(event)
    },
    back(event) {
      if (!owned(event)) return
      event.preventDefault()
      backToTrigger(event)
    },
  }
}
