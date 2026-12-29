import { isRtl } from '#runtime/dom/direction'
import { NARROW } from '#runtime/behavior/breakpoints'
import { attachFloating, type FloatingHandle } from '#runtime/behavior/floating'
import { claimOpen, finishLeaveIfStalled, focusWhenShown, openScope, releaseOpen, type AlpineMagics, type Component } from '#runtime/behavior/alpine'

interface AppSwitcherState {
  open: boolean
  query: string
  empty: boolean
  readonly openAttr: string
  readonly hasQuery: boolean
  init(): void
  destroy(): void
  toggle(): void
  openAt(last: boolean): void
  close(): void
  dismiss(): void
  escape(event: KeyboardEvent): void
  onSearch(): void
  clearSearch(): void
  toggleFolder(event: Event): void
  panelKey(event: KeyboardEvent): void
  focusLeave(event: FocusEvent): void
}

const PANEL_GAP = 4

function isNarrow(): boolean {
  return typeof window !== 'undefined' && typeof window.matchMedia === 'function' && window.matchMedia(NARROW).matches
}

function setFolderVisual(folder: HTMLElement, expanded: boolean) {
  folder.dataset.kxedFolderOpen = expanded ? 'true' : 'false'
  const button = folder.querySelector<HTMLElement>(':scope > .kxed-fly-app-folder-trigger')
  if (button) button.setAttribute('aria-expanded', expanded ? 'true' : 'false')
  const body = folder.querySelector<HTMLElement>(':scope > .kxed-fly-app-folder-body')
  if (body) {
    if (expanded) body.removeAttribute('inert')
    else body.setAttribute('inert', '')
  }
}

// 窄屏全高面板里当前应用常落在滚动区底沿，被裁掉一半；打开时只滚面板自己的滚动区，等价 block: 'nearest'。
function revealCurrent(panel: HTMLElement | undefined) {
  const body = panel?.querySelector<HTMLElement>('.kxed-fly-app-switcher-body')
  const current = body?.querySelector<HTMLElement>('[aria-current="true"]')
  if (!body || !current) return
  const box = body.getBoundingClientRect()
  const item = current.getBoundingClientRect()
  if (item.height === 0) return
  if (item.bottom > box.bottom) body.scrollTop += item.bottom - box.bottom + PANEL_GAP
  else if (item.top < box.top) body.scrollTop -= box.top - item.top + PANEL_GAP
}

function visibleTargets(panel: HTMLElement): HTMLElement[] {
  const nodes = panel.querySelectorAll<HTMLElement>('a.kxed-fly-app-item[href], button.kxed-fly-app-folder-trigger, span.kxed-fly-app-item[role="menuitem"]')
  return Array.from(nodes).filter((el) => !el.hidden && !el.closest('[hidden], [inert]'))
}

// 多列网格里上下键要落到视觉上相邻的行，不能按 DOM 顺序走到右邻；没有更远的行时返回 null 由调用方绕回。
function verticalNeighbour(items: HTMLElement[], idx: number, dir: 1 | -1): number | null {
  const from = items[idx].getBoundingClientRect()
  let best: number | null = null
  let bestScore = Infinity
  items.forEach((item, i) => {
    const r = item.getBoundingClientRect()
    if (dir > 0 ? r.top < from.bottom - 1 : r.bottom > from.top + 1) return
    const score = Math.abs(r.top - from.top) * 10_000 + Math.abs(r.left - from.left)
    if (score < bestScore) {
      best = i
      bestScore = score
    }
  })
  return best
}

// 多层级/多模式 App 切换器：独立于 kxedMenu，支持桌面端 fixed 定位防裁切、即时客户端搜索、命中自动展开二级目录与键盘漫游。
export function appSwitcher(): Component<AppSwitcherState> {
  let self: AppSwitcherState & AlpineMagics
  const manualFolders = new Map<string, boolean>()
  let positioned = false
  let floating: FloatingHandle | null = null
  let scope: Element | Document
  // 与 kxedMenu 共用同一个占位登记：顶栏上别的下拉打开时，切换器立即隐藏，不与新面板叠着播离场过渡。
  const replace = () => {
    self.open = false
    const panel = self.$refs.panel
    if (panel) panel.style.display = 'none'
  }

  const clearNarrowPosition = (panel: HTMLElement | undefined) => {
    if (!panel) return
    panel.style.top = ''
  }

  const syncPosition = () => {
    const panel = self.$refs.panel
    const trigger = self.$refs.trigger
    if (!panel || !trigger || !self.open) return
    if (isNarrow()) {
      floating?.stop(true)
      floating = null
      clearNarrowPosition(panel)
      const sidebar = panel.closest<HTMLElement>('.kxed-panel-sidebar')
      const header = sidebar?.querySelector<HTMLElement>(':scope > .kxed-panel-sidebar-header')
      if (sidebar && header && getComputedStyle(sidebar).position !== 'static') {
        if (sidebar.scrollTop > 0) sidebar.scrollTop = 0
        const gap = Math.max(PANEL_GAP * 2, header.offsetTop)
        panel.style.top = `${Math.round(header.offsetTop + header.offsetHeight + gap)}px`
      }
      return
    }
    clearNarrowPosition(panel)
    if (!floating) floating = attachFloating(trigger, panel)
    else floating.update()
  }

  const onViewport = () => {
    if (self.open) syncPosition()
  }

  const bindViewport = () => {
    if (positioned || typeof window === 'undefined') return
    positioned = true
    window.addEventListener('resize', onViewport, { passive: true })
  }

  const unbindViewport = () => {
    if (!positioned || typeof window === 'undefined') return
    positioned = false
    window.removeEventListener('resize', onViewport)
  }

  const seedFolders = () => {
    const panel = self.$refs.panel
    if (!panel) return
    panel.querySelectorAll<HTMLElement>('[data-kxed-app-folder]').forEach((folder) => {
      const key = folder.dataset.kxedAppFolder ?? ''
      if (key && !manualFolders.has(key)) {
        manualFolders.set(key, folder.dataset.kxedFolderOpen === 'true')
      }
    })
  }

  const applyFilter = () => {
    const panel = self.$refs.panel
    if (!panel) return
    seedFolders()
    const needle = self.query.trim().toLowerCase()
    const searching = needle.length > 0
    let matchedCount = 0

    panel.querySelectorAll<HTMLElement>('[data-kxed-app-item]').forEach((item) => {
      const hay = (item.dataset.kxedAppSearch ?? '').toLowerCase()
      const matched = !searching || hay.includes(needle)
      item.hidden = !matched
      if (matched) matchedCount += 1
    })

    panel.querySelectorAll<HTMLElement>('[data-kxed-app-folder]').forEach((folder) => {
      const key = folder.dataset.kxedAppFolder ?? ''
      const hasMatch = Array.from(folder.querySelectorAll<HTMLElement>('[data-kxed-app-item]')).some((item) => !item.hidden)
      if (searching) {
        folder.hidden = !hasMatch
        setFolderVisual(folder, hasMatch)
      } else {
        folder.hidden = false
        setFolderVisual(folder, manualFolders.get(key) === true)
      }
    })

    panel.querySelectorAll<HTMLElement>('[data-kxed-app-category]').forEach((category) => {
      if (!searching) {
        category.hidden = false
        return
      }
      const hasVisible = Array.from(category.querySelectorAll<HTMLElement>('[data-kxed-app-item]')).some((item) => !item.hidden)
      category.hidden = !hasVisible
    })

    self.empty = searching && matchedCount === 0
  }

  const focusEntry = (last: boolean) => {
    const panel = self.$refs.panel
    if (!panel) return
    focusWhenShown(() => {
      const search = self.$refs.search
      if (!last && search instanceof HTMLElement && !search.hidden) return search
      const items = visibleTargets(panel)
      return items[last ? items.length - 1 : 0] || panel
    })
  }

  return {
    open: false,
    query: '',
    empty: false,
    get openAttr() {
      return this.open ? 'true' : 'false'
    },
    get hasQuery() {
      return this.query.trim().length > 0
    },
    init() {
      self = this
      scope = openScope(self.$el)
      seedFolders()
      self.$watch('query', () => {
        applyFilter()
      })
      self.$watch('open', (value) => {
        if (value) {
          bindViewport()
          syncPosition()
          self.$nextTick(() => {
            syncPosition()
            requestAnimationFrame(syncPosition)
            revealCurrent(self.$refs.panel)
          })
        } else {
          unbindViewport()
          floating?.stop()
          floating = null
          if (isNarrow()) clearNarrowPosition(self.$refs.panel)
          finishLeaveIfStalled(self.$refs.panel)
        }
      })
    },
    destroy() {
      releaseOpen(scope, replace)
      unbindViewport()
      floating?.stop(true)
      floating = null
    },
    toggle() {
      if (self.open) self.close()
      else self.openAt(false)
    },
    openAt(last) {
      claimOpen(scope, replace)
      self.open = true
      self.$nextTick(() => {
        syncPosition()
        focusEntry(last)
      })
    },
    close() {
      self.open = false
    },
    dismiss() {
      self.open = false
      self.$refs.trigger?.focus()
    },
    escape(event) {
      if (!self.open) return
      event.stopPropagation()
      if (self.query.trim().length > 0) {
        self.clearSearch()
        return
      }
      self.dismiss()
    },
    onSearch() {
      const input = self.$refs.search
      if (input instanceof HTMLInputElement) self.query = input.value
      applyFilter()
    },
    clearSearch() {
      self.query = ''
      applyFilter()
      self.$refs.search?.focus()
    },
    toggleFolder(event) {
      const target = event.currentTarget instanceof HTMLElement ? event.currentTarget : null
      const folder = target?.closest<HTMLElement>('[data-kxed-app-folder]')
      if (!folder) return
      const key = folder.dataset.kxedAppFolder ?? ''
      const next = folder.dataset.kxedFolderOpen !== 'true'
      if (key) manualFolders.set(key, next)
      setFolderVisual(folder, next)
    },
    panelKey(event) {
      if (!self.open) return
      const panel = self.$refs.panel
      if (!panel) return
      const inSearch = document.activeElement === self.$refs.search
      const key = event.key
      if (key !== 'ArrowDown' && key !== 'ArrowUp' && key !== 'ArrowLeft' && key !== 'ArrowRight' && key !== 'Home' && key !== 'End') return
      if (inSearch && key !== 'ArrowDown' && key !== 'ArrowUp') return
      const items = visibleTargets(panel)
      if (items.length === 0) return
      const idx = items.indexOf(document.activeElement as HTMLElement)
      if (idx < 0 && (key === 'ArrowLeft' || key === 'ArrowRight')) return
      event.preventDefault()
      let next = 0
      if (key === 'ArrowDown') next = idx < 0 ? 0 : (verticalNeighbour(items, idx, 1) ?? 0)
      else if (key === 'ArrowUp') next = idx < 0 ? items.length - 1 : (verticalNeighbour(items, idx, -1) ?? items.length - 1)
      else if (key === 'ArrowRight' || key === 'ArrowLeft') {
        // RTL 下网格从右向左排，右键是上一项。
        const step = (key === 'ArrowRight') === !isRtl(panel) ? 1 : -1
        next = Math.min(Math.max(idx + step, 0), items.length - 1)
      } else if (key === 'End') next = items.length - 1
      items[next]?.focus()
    },
    focusLeave(event) {
      const to = event.relatedTarget
      if (self.open && to instanceof Node && !self.$el.contains(to)) self.close()
    },
  }
}
