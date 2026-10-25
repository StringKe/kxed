import { focusWhenShown, type AlpineMagics, type Component } from './alpine'

interface ScrollShadowState {
  start: boolean
  end: boolean
  actions: Record<string, string>
  init(): void
  destroy(): void
  sync(element: Element): void
}

// 横向滚动容器两端是否还有被遮住的内容；scrollLeft 取绝对值，RTL 下同样成立。
// 行动作列按内容定宽时，实测宽度经 x-bind:style 写成 --kxed-table-actions-width，morph 后由绑定重新写回。
export function scrollShadow(): Component<ScrollShadowState> {
  let self: ScrollShadowState & AlpineMagics
  let observer: ResizeObserver | null = null
  const measure = (element: Element) => {
    const cell = element.querySelector<HTMLElement>('th[data-kxed-table-actions]')
    if (!cell) return
    const width = `${cell.getBoundingClientRect().width}px`
    if (self.actions['--kxed-table-actions-width'] !== width) self.actions = { '--kxed-table-actions-width': width }
  }
  return {
    start: false,
    end: false,
    actions: {},
    init() {
      self = this
      const element = this.$el
      self.sync(element)
      const cell = element.querySelector('th[data-kxed-table-actions]')
      if (!cell) return
      observer = new ResizeObserver(() => measure(element))
      observer.observe(cell)
      const table = element.querySelector('table')
      if (table) observer.observe(table)
    },
    destroy() {
      observer?.disconnect()
    },
    sync(element) {
      const left = Math.abs(element.scrollLeft)
      self.start = left > 0
      self.end = left + element.clientWidth < element.scrollWidth - 1
      measure(element)
    },
  }
}

export interface SpoilerOptions {
  open?: boolean
}

interface SpoilerState {
  open: boolean
  overflow: boolean
  init(): void
}

// 折叠时内容没有溢出就不显示展开按钮；测量推迟到 $nextTick，此刻 body 的 x-ref 已登记。
export function spoiler(options: SpoilerOptions = {}): Component<SpoilerState> {
  return {
    open: options.open === true,
    overflow: true,
    init() {
      const self = this as SpoilerState & AlpineMagics
      self.$nextTick(() => {
        const body = self.$refs.body
        self.overflow = self.open || (!!body && body.scrollHeight > body.clientHeight + 1)
      })
    },
  }
}

interface SidebarState {
  sidebar: boolean
  narrow: boolean
  init(): void
  destroy(): void
  toggle(): void
  close(): void
  closeOnLink(event: Event): void
  trap(event: KeyboardEvent): void
}

const NARROW_QUERY = '(max-width: 48rem)'
const SIDEBAR_STORAGE_KEY = 'kxed-sidebar'

// 面板骨架的侧栏。宽屏下的开合是持久偏好，窄屏下侧栏是带焦点陷阱的抽屉；
// 读不到本地偏好时用根元素 data-kxed-sidebar 声明的默认值。
export function sidebar(): Component<SidebarState> {
  let self: SidebarState & AlpineMagics
  let media: MediaQueryList | null = null
  let desktopOpen = true
  const resized = (event: MediaQueryListEvent) => {
    self.narrow = event.matches
    self.sidebar = !self.narrow && desktopOpen
  }
  return {
    sidebar: true,
    narrow: false,
    init() {
      self = this
      const root = this.$el
      media = window.matchMedia(NARROW_QUERY)
      self.narrow = media.matches
      desktopOpen = (readPreference() || root.dataset.kxedSidebar) !== 'collapsed'
      self.sidebar = !self.narrow && desktopOpen
      root.dataset.kxedSidebarReady = 'true'
      media.addEventListener('change', resized)
    },
    destroy() {
      media?.removeEventListener('change', resized)
    },
    toggle() {
      self.sidebar = !self.sidebar
      if (!self.narrow) {
        desktopOpen = self.sidebar
        writePreference(self.sidebar ? 'open' : 'collapsed')
      } else if (self.sidebar) {
        self.$nextTick(() => focusWhenShown(() => self.$refs.sidebar?.querySelector<HTMLElement>('button, a[href]')))
      }
    },
    close() {
      if (!self.narrow || !self.sidebar) return
      self.sidebar = false
      self.$nextTick(() => self.$refs.toggle?.focus())
    },
    closeOnLink(event) {
      if (event.target instanceof Element && event.target.closest('a[href]')) self.close()
    },
    trap(event) {
      const panel = self.$refs.sidebar
      if (!self.narrow || !self.sidebar || !panel) return
      const controls = Array.from(panel.querySelectorAll<HTMLElement>('a[href], button, input, select, textarea, [tabindex]')).filter((element) => !(element as HTMLButtonElement).disabled && element.tabIndex >= 0 && element.getClientRects().length > 0 && !element.closest('[inert]'))
      const first = controls[0]
      const last = controls[controls.length - 1]
      if (!first) return
      const active = document.activeElement
      if (event.shiftKey && (active === first || !panel.contains(active))) {
        event.preventDefault()
        last.focus()
      } else if (!event.shiftKey && (active === last || !panel.contains(active))) {
        event.preventDefault()
        first.focus()
      }
    },
  }
}

// localStorage 在隐私模式与沙箱 iframe 里访问即抛；侧栏开合是纯 UI 偏好，读写失败时退回默认值。
function readPreference(): string | null {
  try {
    return window.localStorage.getItem(SIDEBAR_STORAGE_KEY)
  } catch {
    return null
  }
}

function writePreference(value: string) {
  try {
    window.localStorage.setItem(SIDEBAR_STORAGE_KEY, value)
  } catch {
    // 存不下时只是刷新后回到默认开合。
  }
}
