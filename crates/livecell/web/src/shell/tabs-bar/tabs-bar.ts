import { closeButton } from '#runtime/ui/close-button'
import type { KxedBrowser, KxedDispose } from '#runtime/behavior/contract'
import type { AlpineMagics, Component } from '#runtime/behavior/alpine'
import { scrollEdges, type ScrollEdges } from '#runtime/behavior/scroll-edges'

// 服务端渲染的「关闭」文字的 id，关闭按钮的可访问名由它与标签链接拼成。
const CLOSE_LABEL = 'kxed-panel-tabs-close'

export interface OpenedTab {
  path: string
  href: string
  title: string
}

interface TabsBarState {
  tabs: OpenedTab[]
  init(): void
  destroy(): void
  closeOthers(): void
}

// 当前页：服务端写在根节点上的路径与标题。地址栏与服务端路径一致时记下带查询串的完整地址，切回这一标签时筛选与分页还在。
export function currentTab(root: HTMLElement, location: Pick<Location, 'pathname' | 'search'>): OpenedTab {
  const path = root.dataset.kxedTabPath || location.pathname
  const href = location.pathname === path ? path + location.search : path
  return { path, href, title: root.dataset.kxedTabTitle || path }
}

// 已有的标签原位更新标题与地址，新页面排在末尾。
export function remember(tabs: OpenedTab[], current: OpenedTab): OpenedTab[] {
  const at = tabs.findIndex((tab) => tab.path === current.path)
  if (at < 0) return [...tabs, current]
  const next = tabs.slice()
  next[at] = current
  return next
}

// 服务端写在根节点上的首页标签；没有导航条目的面板没有首页。
export function homeTab(root: HTMLElement): OpenedTab | null {
  const path = root.dataset.kxedTabHome
  if (!path) return null
  return { path, href: path, title: root.dataset.kxedTabHomeTitle || path }
}

// 首页标签固定在最前且不可关闭：记录里没有就补上，有就挪到最前并取服务端给的标题。
export function pin(tabs: OpenedTab[], home: OpenedTab | null): OpenedTab[] {
  if (!home) return tabs
  const own = tabs.find((tab) => tab.path === home.path)
  return [own ? { ...own, title: home.title } : home, ...tabs.filter((tab) => tab.path !== home.path)]
}

// 关掉当前标签后去它右边的一个，没有右边就去左边的一个；只剩它自己与首页标签时不能关。
export function closing(tabs: OpenedTab[], path: string, current: string, home: string | null = null): { tabs: OpenedTab[]; go: string | null } {
  const at = tabs.findIndex((tab) => tab.path === path)
  if (at < 0 || tabs.length <= 1 || path === home) return { tabs, go: null }
  const next = tabs.filter((tab) => tab.path !== path)
  if (path !== current) return { tabs: next, go: null }
  return { tabs: next, go: (next[at] || next[at - 1]).href }
}

// 记录按面板与登录身份分开存：服务端在页面根节点上渲染不透明的身份标识，换账号后读不到上一个账号的标题与带筛选条件的地址。
export function tabsKey(base: string, viewer: string | undefined): string {
  return viewer ? `${base}:${viewer}` : base
}

// 本地记录可能被改写：浏览器把 `/\host` 解析成站外地址，只认解析后仍同源的站内路径。
function isLocalHref(href: string): boolean {
  try {
    return href.startsWith('/') && new URL(href, window.location.href).origin === window.location.origin
  } catch {
    return false
  }
}

// 本地记录读不出、格式不对或存储不可用时从空列表开始；标签栏只是浏览便利，不影响页面本身。
export function readTabs(key: string): OpenedTab[] {
  try {
    const parsed: unknown = JSON.parse(window.localStorage.getItem(key) ?? '[]')
    if (!Array.isArray(parsed)) return []
    return parsed.filter((tab): tab is OpenedTab => !!tab && typeof tab.path === 'string' && typeof tab.href === 'string' && typeof tab.title === 'string' && isLocalHref(tab.href))
  } catch {
    return []
  }
}

function writeTabs(key: string, tabs: OpenedTab[]) {
  try {
    window.localStorage.setItem(key, JSON.stringify(tabs))
  } catch {
    // 存不下时本页照常显示，刷新后只剩当前页。
  }
}

// 多标签页栏：只记录与切换地址，不保活页面实例。服务端每次渲染只给出当前页，标签列表由这里按本地记录生成；
// 换页的 morph 会清掉列表，morph.updated 之后按新的当前页重排。
export function tabsBar(kxed: KxedBrowser): Component<TabsBarState> {
  let self: TabsBarState & AlpineMagics
  let root: HTMLElement
  let dispose: KxedDispose | null = null
  let edges: ScrollEdges | null = null
  let painted = ''
  const key = () => tabsKey(root.dataset.kxedTabsKey || 'kxed-tabs', document.querySelector<HTMLElement>('[data-livecell-page]')?.dataset.livecellViewer)
  const go = (href: string) => {
    if (document.querySelector('[data-livecell-page]')) void kxed.navigate(href).catch(() => {})
    else window.location.assign(href)
  }
  const close = (path: string) => {
    const current = currentTab(root, window.location)
    const result = closing(readTabs(key()), path, current.path, homeTab(root)?.path ?? null)
    writeTabs(key(), result.tabs)
    self.tabs = result.tabs
    paint()
    if (result.go) go(result.go)
  }
  const paint = () => {
    const list = self.$refs.list
    if (!list) return
    const current = currentTab(root, window.location).path
    const home = homeTab(root)?.path
    // 页面别处的 morph 也会走到这里；标签数据没变就不重建，保住用户的滚动位置与焦点。
    const signature = JSON.stringify([self.tabs, current, home])
    if (signature === painted && list.childElementCount > 0) return
    painted = signature
    const rows = self.tabs.map((tab, index) => {
      const item = document.createElement('li')
      item.className = 'kxed-panel-tab'
      if (tab.path === home) item.dataset.kxedPinned = 'true'
      const link = document.createElement('a')
      link.className = 'kxed-panel-tab-link'
      link.id = `kxed-panel-tab-${index}`
      link.href = tab.href
      link.textContent = tab.title
      link.setAttribute('data-livecell-navigate', '')
      if (tab.path === current) {
        link.setAttribute('aria-current', 'page')
        item.dataset.kxedActive = 'true'
      }
      item.append(link)
      if (self.tabs.length > 1 && tab.path !== home) {
        // 页签栏没有 Mantine 对应件，关闭键取 CloseButton sm（22），离原来的 20 最近。
        const button = closeButton({ labelledby: `${CLOSE_LABEL} ${link.id}`, size: 'sm', className: 'kxed-panel-tab-close' })
        button.addEventListener('click', () => close(tab.path))
        item.append(button)
      }
      return item
    })
    list.replaceChildren(...rows)
    const others = self.$refs.others
    if (others) others.hidden = !self.tabs.some((tab) => tab.path !== current && tab.path !== home)
    list.querySelector('[aria-current="page"]')?.scrollIntoView({ block: 'nearest', inline: 'nearest' })
    edges?.sync()
  }
  let lastSyncKey = ''
  const sync = (force = false) => {
    const cur = currentTab(root, window.location)
    const syncKey = `${key()}|${cur.path}|${cur.title}`
    if (!force && syncKey === lastSyncKey) return
    lastSyncKey = syncKey
    self.tabs = pin(remember(readTabs(key()), cur), homeTab(root))
    writeTabs(key(), self.tabs)
    paint()
  }
  return {
    tabs: [],
    init() {
      self = this
      root = this.$el
      const host = this.$refs.edges
      const list = this.$refs.list
      if (host && list) edges = scrollEdges(host, list)
      sync(true)
      dispose = kxed.hook('morph.updated', (detail) => {
        const scope = (detail as { scope?: Element } | undefined)?.scope
        if (scope && !scope.contains(root) && !root.contains(scope)) return
        if (root.isConnected) sync()
      })
    },
    destroy() {
      dispose?.()
      dispose = null
      edges?.dispose()
      edges = null
    },
    closeOthers() {
      const current = currentTab(root, window.location).path
      const home = homeTab(root)?.path
      self.tabs = self.tabs.filter((tab) => tab.path === current || tab.path === home)
      writeTabs(key(), self.tabs)
      paint()
    },
  }
}
