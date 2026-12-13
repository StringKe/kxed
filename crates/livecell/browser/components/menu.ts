import { attachFloating, type FloatingHandle } from '../extensions/floating'
import { menuItems } from '../extensions/menu'
import { completedFor, finishLeaveIfStalled, focusWhenShown, type AlpineMagics, type Component } from './alpine'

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
  expand(event: Event): void
  escape(event: KeyboardEvent): void
  back(event: KeyboardEvent): void
}

const lastMenu = new WeakMap<Element | Document, () => void>()

function focusEdge(menu: Element | null | undefined, last: boolean) {
  if (!(menu instanceof HTMLElement)) return
  focusWhenShown(() => {
    const items = menuItems(menu)
    return items[last ? items.length - 1 : 0] || menu
  })
}

// 按键起点属于本菜单（触发按钮、根面板或子菜单）时才处理。菜单项里的确认弹窗也在锚点 DOM 内，不做这层判定时弹窗里的 Escape 或 Tab 会连菜单一起收起，弹窗随之被隐藏。
function ownsKey(event: Event) {
  const root = event.currentTarget
  if (!(event.target instanceof Element) || !(root instanceof Element)) return false
  const layer = event.target.closest('[role=dialog],[role=alertdialog],[role=menu],[data-livecell-menu]')
  return layer === root || (layer?.getAttribute('role') === 'menu' && layer.closest('[data-livecell-menu]') === root)
}

// 开合状态归 Alpine，同层菜单项之间的方向键漫游与首字母跳转在 runtime 的 menu 扩展里。
export function menu(options: MenuOptions = {}): Component<MenuState> {
  const trigger = options.trigger || 'trigger'
  const panel = options.panel || 'panel'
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
      scope = self.$el.parentElement?.closest('[role=menu],[role=dialog],[role=alertdialog]') || self.$el.ownerDocument
      self.$watch('open', (value) => {
        const panelEl = self.$refs[panel]
        if (value) {
          floating?.stop(true)
          floating = attachFloating(self.$refs[trigger] || self.$el, panelEl)
          self.$nextTick(() => floating?.update())
          return
        }
        floating?.stop()
        floating = null
        finishLeaveIfStalled(panelEl)
      })
    },
    destroy() {
      if (lastMenu.get(scope) === replace) lastMenu.delete(scope)
      floating?.stop(true)
      floating = null
    },
    toggle() {
      if (self.open) self.open = false
      else self.openAt(false)
    },
    openAt(last) {
      const previous = lastMenu.get(scope)
      if (previous !== replace) {
        previous?.()
        lastMenu.set(scope, replace)
      }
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
    // 子菜单触发项只展开子菜单；带确认弹窗的项保持菜单打开，否则弹窗会随面板一起被隐藏。
    select(event) {
      const item = event.target instanceof Element ? event.target.closest('[role=menuitem]') : null
      if (!self.open || !item || !self.$refs[panel]?.contains(item) || item.hasAttribute('aria-haspopup') || item.parentElement?.querySelector(':scope > .kxed-modal')) return
      self.dismiss()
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
    const trigger = self.$el.querySelector<HTMLElement>(':scope > [role="menuitem"]') || (self.$el.children[0] as HTMLElement | undefined)
    const panel = self.$el.querySelector<HTMLElement>(':scope > [role="menu"]') || (self.$el.children[1] as HTMLElement | undefined)
    return { trigger, panel: panel && panel !== trigger ? panel : undefined }
  }
  const owned = (event: Event) => event.target instanceof Element && event.target.closest('[role=dialog],[role=alertdialog],[role=menu]') === event.currentTarget
  const leave = (event: Event) => {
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
          floating = attachFloating(trigger, panel, { preferPlacement: 'end', preferAlign: 'start' })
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
    expand(event) {
      const panel = (event.currentTarget as Element | null)?.nextElementSibling
      self.sub = true
      self.$nextTick(() => focusEdge(panel, false))
    },
    escape(event) {
      if (!self.sub || !owned(event)) return
      event.stopPropagation()
      leave(event)
    },
    back(event) {
      if (!owned(event)) return
      event.preventDefault()
      leave(event)
    },
  }
}
