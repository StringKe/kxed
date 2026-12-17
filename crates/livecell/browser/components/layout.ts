import type { ComponentStack, StackEntry } from '../dom/stack-manager'
import { entryTarget, finishLeaveIfStalled, finishStalledAnimations, focusWhenShown, nextFrame, scheduleScrollLock, type AlpineMagics, type Component } from './alpine'

interface ScrollShadowState {
  start: boolean
  end: boolean
  actions: Record<string, string>
  init(): void
  destroy(): void
  sync(element: Element): void
}

function entryInlineSize(entry: ResizeObserverEntry): number {
  const box = Array.isArray(entry.borderBoxSize) ? entry.borderBoxSize[0] : entry.borderBoxSize
  return box?.inlineSize ?? entry.contentRect.width
}

// 横向滚动容器两端是否还有被遮住的内容；scrollLeft 取绝对值，RTL 下同样成立。
// 行动作列按内容定宽时，实测宽度经 x-bind:style 写成 --kxed-table-actions-width，morph 后由绑定重新写回。
export function scrollShadow(): Component<ScrollShadowState> {
  let self: ScrollShadowState & AlpineMagics
  let observer: ResizeObserver | null = null
  let hasScrolled = false
  let containerWidth = 0
  const childWidths = new Map<Element, number>()
  const setActionsWidth = (width: number) => {
    const value = `${width}px`
    if (self.actions['--kxed-table-actions-width'] !== value) self.actions = { '--kxed-table-actions-width': value }
  }
  const needsActionsWidth = (element: Element) => Boolean(element.querySelector('[style*="--kxed-table-actions-width"]'))
  const measure = (element: Element) => {
    if (!needsActionsWidth(element)) return
    const cell = element.querySelector<HTMLElement>('th[data-kxed-table-actions]')
    if (cell) setActionsWidth(cell.getBoundingClientRect().width)
  }
  return {
    start: false,
    end: false,
    actions: {},
    init() {
      self = this
      const element = self.$el
      const refresh = () => {
        measure(element)
        self.sync(element)
      }
      // 图片、字体晚到会改变表格宽度：有 ResizeObserver 时直接读 entry 几何尺寸，避免在同帧内触发额外同步 RecalcStyle + Layout。
      // 仅当表中存在引用 --kxed-table-actions-width 的末端固定列时才写入该继承变量，避免在 .kxed-table-scroll 上写未使用的自定义属性导致整表数千节点二次 UpdateLayoutTree。
      if (typeof ResizeObserver === 'function') {
        const trackActions = needsActionsWidth(element)
        const actionsCell = trackActions ? element.querySelector('th[data-kxed-table-actions]') : null
        observer = new ResizeObserver((entries) => {
          for (const entry of entries) {
            const target = entry.target
            if (target === element) containerWidth = entry.contentRect.width
            else if (actionsCell && target === actionsCell) setActionsWidth(entryInlineSize(entry))
            else childWidths.set(target, entryInlineSize(entry))
          }
          if (hasScrolled) {
            self.sync(element)
            return
          }
          let maxChild = 0
          for (const width of childWidths.values()) if (width > maxChild) maxChild = width
          self.start = false
          self.end = containerWidth > 0 && containerWidth < maxChild - 2
        })
        observer.observe(element)
        for (const child of Array.from(element.children)) observer.observe(child)
        if (actionsCell) observer.observe(actionsCell)
        const table = element.querySelector('table')
        if (table && table.parentElement !== element) observer.observe(table)
      } else {
        refresh()
      }
    },
    destroy() {
      observer?.disconnect()
      childWidths.clear()
    },
    sync(element) {
      hasScrolled = true
      const left = Math.abs(element.scrollLeft)
      self.start = left > 1.5
      self.end = left + element.clientWidth < element.scrollWidth - 2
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
  desktop: boolean
  narrow: boolean
  ready: boolean
  init(): void
  destroy(): void
  toggle(): void
  close(): void
  closeOnLink(event: Event): void
  trap(event: KeyboardEvent): void
}

const NARROW_QUERY = '(max-width: 48rem)'
const SIDEBAR_STORAGE_KEY = 'kxed-sidebar'

// 面板骨架的侧栏：宽屏的折叠偏好（desktop，写在 data-kxed-sidebar，读不到时用其服务端默认值）与窄屏的抽屉（sidebar，写在 data-kxed-drawer）分开，跨断点不互相当成折叠。
// ready 经 x-bind 绑到 data-kxed-sidebar-ready 打开宽度过渡，morph 换掉根节点属性后由绑定写回；
// 推迟一帧，首帧从服务端默认值切到本地偏好时不播动画。
export function sidebar(modalStack: ComponentStack): Component<SidebarState> {
  let self: SidebarState & AlpineMagics
  let media: MediaQueryList | null = null
  let stackEntry: StackEntry | null = null
  let revealObservers: Array<MutationObserver | ResizeObserver> = []
  const enterStack = () => {
    const element = self.$refs.sidebar ?? self.$el
    if (!element || stackEntry) return
    stackEntry = modalStack.push({ element, modal: true, portal: false, manageZIndex: false })
  }
  const leaveStack = () => {
    const entry = stackEntry
    stackEntry = null
    modalStack.remove(entry, false)
  }
  // 视口跨过窄屏断点是自动换形态，不是用户折叠：关过渡两帧，侧栏与分组标题直接落在新形态，不播收窄动画。
  // 连续两次跨断点时，前一次的恢复可能和后一次的形态变化落进同一次样式计算，所以只让最后一次的恢复生效。
  let resizeGeneration = 0
  const resized = (event: MediaQueryListEvent) => {
    const generation = ++resizeGeneration
    self.ready = false
    self.narrow = event.matches
    self.sidebar = !self.narrow && self.desktop
    if (!self.narrow || !self.sidebar) leaveStack()
    scheduleScrollLock()
    nextFrame(() =>
      nextFrame(() => {
        if (generation === resizeGeneration) self.ready = true
      }),
    )
  }
  return {
    sidebar: true,
    desktop: true,
    narrow: false,
    ready: false,
    init() {
      self = this
      const root = this.$el
      media = window.matchMedia(NARROW_QUERY)
      self.narrow = media.matches
      self.desktop = (readPreference(storageKey(root)) || root.dataset.kxedSidebar) !== 'collapsed'
      self.sidebar = !self.narrow && self.desktop
      nextFrame(() => {
        self.ready = true
      })
      media.addEventListener('change', resized)
      // 分组的展开在子组件 init 里，等它们落定再量；直接 scrollIntoView 会连整页一起滚，所以只改侧栏自己的 scrollTop。
      // 站内导航只换 aria-current、窗口缩矮只改侧栏高度，两者都不重跑 init，所以持续观察。
      const reveal = () => revealCurrent(root.querySelector<HTMLElement>('.kxed-panel-sidebar'))
      self.$nextTick(reveal)
      const aside = root.querySelector<HTMLElement>('.kxed-panel-sidebar')
      if (aside) {
        revealObservers = [new MutationObserver(reveal), new ResizeObserver(reveal)]
        revealObservers[0].observe(aside, { subtree: true, attributes: true, attributeFilter: ['aria-current'] })
        revealObservers[1].observe(aside)
      }
    },
    destroy() {
      for (const observer of revealObservers) observer.disconnect()
      revealObservers = []
      media?.removeEventListener('change', resized)
      leaveStack()
      scheduleScrollLock()
    },
    toggle() {
      self.sidebar = !self.sidebar
      if (!self.narrow) {
        self.desktop = self.sidebar
        writePreference(storageKey(self.$el), self.sidebar ? 'open' : 'collapsed')
      } else {
        const backdrop = self.$el.querySelector('.kxed-panel-backdrop')
        finishStalledAnimations(self.$refs.sidebar)
        finishLeaveIfStalled(backdrop)
        if (self.sidebar) {
          enterStack()
          queueMicrotask(() => focusWhenShown(() => (self.$refs.sidebar ? entryTarget(self.$refs.sidebar) : null)))
        } else {
          leaveStack()
        }
        queueMicrotask(scheduleScrollLock)
      }
    },
    close() {
      if (!self.narrow || !self.sidebar) return
      if (stackEntry && !modalStack.isTop(stackEntry)) return
      self.sidebar = false
      leaveStack()
      finishStalledAnimations(self.$refs.sidebar)
      finishLeaveIfStalled(self.$el.querySelector('.kxed-panel-backdrop'))
      queueMicrotask(() => {
        self.$refs.toggle?.focus()
        scheduleScrollLock()
      })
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

// 先在中段滚动区里对齐，再在整个侧栏里对齐：页头页尾占满高度时中段被压没，只能靠侧栏整体滚。
function revealCurrent(aside: HTMLElement | null | undefined) {
  const current = aside?.querySelector<HTMLElement>('[aria-current="page"]')
  if (!aside || !current) return
  for (const scroller of [current.closest<HTMLElement>('.kxed-panel-sidebar-body'), aside]) if (scroller) revealIn(scroller, current)
}

// 等价于 block: 'nearest'：已在可见区不动，否则滚到最近的边。
function revealIn(scroller: HTMLElement, current: HTMLElement) {
  if (scroller.clientHeight === 0) return
  const box = scroller.getBoundingClientRect()
  const item = current.getBoundingClientRect()
  if (item.bottom > box.bottom) scroller.scrollTop += item.bottom - box.bottom
  else if (item.top < box.top) scroller.scrollTop -= box.top - item.top
}

// 服务端按面板写 data-kxed-sidebar-key，缺省面板与几套面板共域名时各记各的折叠偏好。
const storageKey = (root: HTMLElement) => root.dataset.kxedSidebarKey || SIDEBAR_STORAGE_KEY
const groupsKey = (group: HTMLElement) => `${storageKey(group.closest<HTMLElement>('[data-kxed-sidebar-key]') ?? group)}-groups`

function readGroups(group: HTMLElement): Record<string, boolean> {
  try {
    return JSON.parse(readPreference(groupsKey(group)) || '{}') as Record<string, boolean>
  } catch {
    return {}
  }
}

interface NavGroupState {
  expanded: boolean
  collapsed: boolean
  openState: 'true' | 'false'
  init(): void
  toggle(): void
}

// 侧栏分组的开合按面板记在本地：导航树随页面 morph 重建，不记就回到服务端默认。
// 含当前页的分组总是展开，否则用户点开的页面会藏在收起的分组里。
export function navGroup(): Component<NavGroupState> {
  // 开合由分组头里的按钮触发，那时 $el 是按钮而不是分组根，所以根在 init 时留下。
  let group: HTMLElement
  const name = () => group.dataset.kxedGroup || ''
  const sync = (self: NavGroupState, next: boolean) => {
    self.expanded = next
    self.collapsed = !next
    self.openState = next ? 'true' : 'false'
  }
  return {
    expanded: true,
    collapsed: false,
    openState: 'true',
    init() {
      const self = this as NavGroupState & AlpineMagics
      group = self.$el
      const stored = readGroups(group)[name()]
      const holdsCurrent = !!group.querySelector('[aria-current="page"], [data-kxed-trail]')
      sync(self, holdsCurrent || (typeof stored === 'boolean' ? stored : group.dataset.kxedGroupOpen !== 'false'))
    },
    toggle() {
      const self = this as NavGroupState
      sync(self, !self.expanded)
      writePreference(groupsKey(group), JSON.stringify({ ...readGroups(group), [name()]: self.expanded }))
    },
  }
}

// localStorage 在隐私模式与沙箱 iframe 里访问即抛；侧栏开合是纯 UI 偏好，读写失败时退回默认值。
function readPreference(key: string): string | null {
  try {
    return window.localStorage.getItem(key)
  } catch {
    return null
  }
}

function writePreference(key: string, value: string) {
  try {
    window.localStorage.setItem(key, value)
  } catch {
    // 存不下时只是刷新后回到默认开合。
  }
}
