import { nextFrame } from '#runtime/dom/frame'
import type { ComponentStack, StackEntry } from '#runtime/dom/stack-manager'
import { trapTab as cycleTab } from '#runtime/dom/tab-trap'
import { component, entryTarget, finishLeaveIfStalled, finishStalledAnimations, focusWhenShown, visibleFocusables, type AlpineMagics } from '#runtime/behavior/alpine'
import { NARROW } from '#runtime/behavior/breakpoints'
import { watchAttributes } from '#runtime/behavior/watch-attributes'

const SIDEBAR_STORAGE_KEY = 'kxed-sidebar'

// 面板骨架的侧栏：宽屏的折叠偏好（desktop，写在 data-kxed-sidebar，读不到时用其服务端默认值）与窄屏的抽屉（sidebar，写在 data-kxed-drawer）分开，跨断点不互相当成折叠。
// ready 经 x-bind 绑到 data-kxed-sidebar-ready 打开宽度过渡，morph 换掉根节点属性后由绑定写回；
// 推迟一帧，首帧从服务端默认值切到本地偏好时不播动画。
export function sidebar(modalStack: ComponentStack) {
  let self: ReturnType<typeof sidebar> & AlpineMagics
  const lifetime = new AbortController()
  let stackEntry: StackEntry | null = null
  let observers: Array<MutationObserver | ResizeObserver> = []
  const enterStack = () => {
    const element = self.$refs.sidebar ?? self.$el
    if (!element || stackEntry) return
    stackEntry = modalStack.push({ element, modal: true, manageZIndex: false, keep: self.$el.querySelector(':scope > .kxed-panel-backdrop') ?? undefined })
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
    nextFrame(() =>
      nextFrame(() => {
        if (generation === resizeGeneration) self.ready = true
      }),
    )
  }
  return component({
    sidebar: true,
    desktop: true,
    narrow: false,
    ready: false,
    labelRevision: 0,
    init() {
      self = this
      const root = this.$el
      const media = window.matchMedia(NARROW)
      self.narrow = media.matches
      self.desktop = (readPreference(storageKey(root)) || root.dataset.kxedSidebar) !== 'collapsed'
      self.sidebar = !self.narrow && self.desktop
      nextFrame(() => {
        self.ready = true
      })
      media.addEventListener('change', resized, { signal: lifetime.signal })
      // 分组的展开在子组件 init 里，等它们落定再量；直接 scrollIntoView 会连整页一起滚，所以只改侧栏自己的 scrollTop。
      // 站内导航只换 aria-current、窗口缩矮只改侧栏高度，两者都不重跑 init，所以持续观察。
      const reveal = () => revealCurrent(root.querySelector<HTMLElement>('.kxed-panel-sidebar'))
      self.$nextTick(reveal)
      const aside = root.querySelector<HTMLElement>('.kxed-panel-sidebar')
      if (aside) {
        const resize = new ResizeObserver(reveal)
        resize.observe(aside)
        const relabel = () => {
          self.labelRevision += 1
        }
        observers = [watchAttributes(aside, ['aria-current'], reveal), resize, watchAttributes(aside, ['data-kxed-collapse-label', 'data-kxed-expand-label'], relabel)]
      }
    },
    destroy() {
      for (const observer of observers) observer.disconnect()
      observers = []
      lifetime.abort()
      leaveStack()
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
      }
    },
    close() {
      if (!self.narrow || !self.sidebar) return
      if (stackEntry && !modalStack.isTop(stackEntry)) return
      self.sidebar = false
      leaveStack()
      finishStalledAnimations(self.$refs.sidebar)
      finishLeaveIfStalled(self.$el.querySelector('.kxed-panel-backdrop'))
      queueMicrotask(() => self.$refs.toggle?.focus())
    },
    closeOnLink(event: Event) {
      if (event.target instanceof Element && event.target.closest('a[href]')) self.close()
    },
    trap(event: KeyboardEvent) {
      const panel = self.$refs.sidebar
      if (!self.narrow || !self.sidebar || !panel) return
      cycleTab(event, visibleFocusables(panel))
    },
    toggleLabel(button: HTMLElement) {
      void self.labelRevision
      return (self.sidebar ? button.dataset.kxedCollapseLabel : button.dataset.kxedExpandLabel) ?? ''
    },
  })
}

// 先在中段滚动区里对齐，再在整个侧栏里对齐：页头页尾占满高度时中段被压没，只能靠侧栏整体滚。
function revealCurrent(aside?: HTMLElement | null) {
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

function readGroups(group: HTMLElement) {
  try {
    return JSON.parse(readPreference(groupsKey(group)) ?? '{}') as Record<string, boolean>
  } catch {
    return {}
  }
}

// 侧栏分组的开合按面板记在本地：导航树随页面 morph 重建，不记就回到服务端默认。
// 含当前页的分组总是展开，否则用户点开的页面会藏在收起的分组里。
export function navGroup() {
  // 开合由分组头里的按钮触发，那时 $el 是按钮而不是分组根，所以根在 init 时留下。
  let group: HTMLElement
  const lifetime = new AbortController()
  const name = () => group.dataset.kxedGroup ?? ''
  const sync = (self: ReturnType<typeof navGroup>, next: boolean) => {
    self.expanded = next
    self.openState = next ? 'true' : 'false'
  }
  return component({
    expanded: true,
    openState: 'true',
    compact: false,
    // 图标栏形态：分组头收掉，收起的分组由样式一律露出条目。desktop 与 narrow 读外层 kxedSidebar 的，这里声明会盖住它；
    // 固定侧栏没有外层作用域，折叠只写在面板根上。
    get rail() {
      const shell = this as object as { desktop?: boolean; narrow?: boolean; compact: boolean }
      if (shell.desktop === undefined) return !shell.compact && group.closest<HTMLElement>('[data-kxed-sidebar]')?.dataset.kxedSidebar === 'collapsed'
      return !shell.desktop && !shell.narrow
    },
    // 只决定分组体的 inert，图标栏里露出的条目必须能操作。
    get collapsed(): boolean {
      return !this.expanded && !this.rail
    },
    init() {
      const self = this
      group = self.$el
      const media = window.matchMedia(NARROW)
      self.compact = media.matches
      media.addEventListener('change', () => (self.compact = media.matches), { signal: lifetime.signal })
      const stored = readGroups(group)[name()]
      const holdsCurrent = !!group.querySelector('[aria-current="page"], [data-kxed-trail]')
      sync(self, holdsCurrent || (typeof stored === 'boolean' ? stored : group.dataset.kxedGroupOpen !== 'false'))
    },
    destroy() {
      lifetime.abort()
    },
    toggle() {
      const self = this
      sync(self, !self.expanded)
      writePreference(groupsKey(group), JSON.stringify({ ...readGroups(group), [name()]: self.expanded }))
    },
  })
}

// localStorage 在隐私模式与沙箱 iframe 里访问即抛；侧栏开合是纯 UI 偏好，读写失败时退回默认值。
function readPreference(key: string) {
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
