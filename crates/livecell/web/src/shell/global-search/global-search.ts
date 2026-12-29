import { attachFloating, type FloatingHandle } from '#runtime/behavior/floating'
import { finishLeaveIfStalled, type AlpineMagics, type Component } from '#runtime/behavior/alpine'

export interface SearchOptions {
  open?: boolean
}

interface SearchState {
  open: boolean
  active: number
  init(): void
  destroy(): void
  show(): void
  close(): void
  focusShortcut(event: KeyboardEvent): void
  reset(): void
  next(): void
  previous(): void
  first(): void
  last(): void
  activeId(): string | null
  activate(): void
  escape(event: KeyboardEvent): void
  shortcutLabel(apple?: string, other?: string): string
}

const APPLE_PLATFORM = /Mac|iPhone|iPad|iPod/i
const OPEN_MODAL = '[data-kxed-modal-open],[aria-modal="true"]:not([hidden]):not([x-cloak]),dialog[open]'

// 本地收起记在元素上：结果到达时 morph 改写 x-data 会重建组件，服务端算出的 open 不能把用户刚关掉的面板再打开。
const dismissed = new WeakSet<Element>()

// 全局搜索框的候选高亮。候选数随服务端重渲染变化，每次按键都从 panel 里现数 role=option。
// 面板开着时 Escape 只收起面板：type=search 的默认行为会清空输入并派发 input，等于把面板重新打开。
export function search(options: SearchOptions = {}): Component<SearchState> {
  let self: SearchState & AlpineMagics
  let floating: FloatingHandle | null = null
  const optionsOf = () => Array.from(self.$refs.panel?.querySelectorAll<HTMLElement>('[role=option]') ?? [])
  const syncFloating = (open: boolean) => {
    const panel = self.$refs.panel
    if (open && panel?.classList?.contains('kxed-global-search-panel')) {
      floating?.stop(true)
      floating = attachFloating(self.$el, panel, { matchTriggerWidth: true })
      return
    }
    floating?.stop()
    floating = null
  }
  const reveal = () => {
    const item = optionsOf()[self.active]
    if (item && typeof item.scrollIntoView === 'function') item.scrollIntoView({ block: 'nearest' })
  }
  return {
    open: options.open === true,
    active: -1,
    init() {
      self = this
      const root = this.$el
      if (dismissed.has(root)) self.open = false
      if (self.open) syncFloating(true)
      self.$watch('open', (open) => {
        if (open) {
          dismissed.delete(root)
          syncFloating(true)
        } else {
          dismissed.add(root)
          syncFloating(false)
          finishLeaveIfStalled(self.$refs.panel)
        }
      })
    },
    destroy() {
      floating?.stop(true)
      floating = null
    },
    show() {
      self.open = true
    },
    close() {
      self.open = false
    },
    // 监听挂在 window 上。带 Shift 或 Alt 的组合属于浏览器或应用；有弹窗打开时搜索框在背景里，不抢焦点。
    focusShortcut(event) {
      if (event.shiftKey || event.altKey || self.$el.closest('[inert]') || document.querySelector(OPEN_MODAL)) return
      event.preventDefault()
      const input = self.$refs.input as HTMLInputElement | undefined
      input?.focus()
      input?.select()
    },
    reset() {
      self.active = -1
      self.open = true
    },
    next() {
      self.active = Math.min(self.active + 1, optionsOf().length - 1)
      reveal()
    },
    previous() {
      self.active = Math.max(self.active - 1, -1)
      reveal()
    },
    first() {
      const items = optionsOf()
      if (!self.open || items.length === 0) return
      self.active = 0
      reveal()
    },
    last() {
      const items = optionsOf()
      if (!self.open || items.length === 0) return
      self.active = items.length - 1
      reveal()
    },
    activeId() {
      return self.open && self.active >= 0 ? optionsOf()[self.active]?.id || null : null
    },
    activate() {
      optionsOf()[self.active]?.click()
    },
    escape(event) {
      if (!self.open) return
      event.preventDefault()
      event.stopPropagation()
      self.open = false
      self.active = -1
    },
    shortcutLabel(apple = '⌘K', other = 'Ctrl K') {
      const view = (self ?? this).$el?.ownerDocument?.defaultView
      const nav = view?.navigator ?? (view as (Window & { clientInformation?: Navigator }) | null)?.clientInformation
      const platform = nav?.platform || (nav?.userAgent ?? '')
      return APPLE_PLATFORM.test(platform) ? apple : other
    },
  }
}
