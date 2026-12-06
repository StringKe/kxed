import { finishLeaveIfStalled, focusWhenShown, type AlpineMagics, type Component } from './alpine'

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
}

const NARROW_MEDIA = '(max-width: 48rem)'
const VIEWPORT_MARGIN = 8
const PANEL_GAP = 4

function isNarrow(): boolean {
  return typeof window !== 'undefined' && typeof window.matchMedia === 'function' && window.matchMedia(NARROW_MEDIA).matches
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

function visibleTargets(panel: HTMLElement): HTMLElement[] {
  const nodes = panel.querySelectorAll<HTMLElement>(
    'a.kxed-fly-app-item[href], button.kxed-fly-app-folder-trigger, span.kxed-fly-app-item[role="menuitem"]',
  )
  return Array.from(nodes).filter((el) => !el.hidden && !el.closest('[hidden], [inert]'))
}

// 多层级/多模式 App 切换器：独立于 kxedMenu，支持桌面端 fixed 定位防裁切、即时客户端搜索、命中自动展开二级目录与键盘漫游。
export function appSwitcher(): Component<AppSwitcherState> {
  let self: AppSwitcherState & AlpineMagics
  const manualFolders = new Map<string, boolean>()
  let positioned = false

  const clearPosition = (panel: HTMLElement | undefined) => {
    if (!panel) return
    panel.style.top = ''
    panel.style.left = ''
    panel.style.right = ''
    panel.style.maxHeight = ''
  }

  const syncPosition = () => {
    const panel = self.$refs.panel
    const trigger = self.$refs.trigger
    if (!panel || !trigger || !self.open) return
    if (isNarrow()) {
      clearPosition(panel)
      const sidebar = panel.closest<HTMLElement>('.kxed-panel-sidebar')
      const header = sidebar?.querySelector<HTMLElement>(':scope > .kxed-panel-sidebar-header')
      if (sidebar && header && getComputedStyle(sidebar).position !== 'static') {
        if (sidebar.scrollTop > 0) sidebar.scrollTop = 0
        const gap = Math.max(PANEL_GAP * 2, header.offsetTop)
        panel.style.top = `${Math.round(header.offsetTop + header.offsetHeight + gap)}px`
      }
      return
    }
    const rect = trigger.getBoundingClientRect()
    const top = Math.max(VIEWPORT_MARGIN, Math.round(rect.bottom + PANEL_GAP))
    const availableHeight = Math.max(160, Math.floor(window.innerHeight - top - VIEWPORT_MARGIN * 2))
    panel.style.top = `${top}px`
    panel.style.maxHeight = `${availableHeight}px`
    const rtl = getComputedStyle(trigger).direction === 'rtl'
    if (rtl) {
      panel.style.left = ''
      panel.style.right = `${Math.max(VIEWPORT_MARGIN, Math.round(window.innerWidth - rect.right))}px`
    } else {
      panel.style.right = ''
      const width = panel.offsetWidth || 280
      const maxLeft = Math.max(VIEWPORT_MARGIN, window.innerWidth - width - VIEWPORT_MARGIN)
      panel.style.left = `${Math.min(Math.max(VIEWPORT_MARGIN, Math.round(rect.left)), maxLeft)}px`
    }
  }

  const onViewport = () => {
    if (self.open) syncPosition()
  }

  const bindViewport = () => {
    if (positioned || typeof window === 'undefined') return
    positioned = true
    window.addEventListener('resize', onViewport, { passive: true })
    window.addEventListener('scroll', onViewport, { passive: true, capture: true })
  }

  const unbindViewport = () => {
    if (!positioned || typeof window === 'undefined') return
    positioned = false
    window.removeEventListener('resize', onViewport)
    window.removeEventListener('scroll', onViewport, true)
  }

  const seedFolders = () => {
    const panel = self.$refs.panel
    if (!panel) return
    panel.querySelectorAll<HTMLElement>('[data-kxed-app-folder]').forEach((folder) => {
      const key = folder.dataset.kxedAppFolder || ''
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
      const hay = (item.dataset.kxedAppSearch || '').toLowerCase()
      const matched = !searching || hay.includes(needle)
      item.hidden = !matched
      if (matched) matchedCount += 1
    })

    panel.querySelectorAll<HTMLElement>('[data-kxed-app-folder]').forEach((folder) => {
      const key = folder.dataset.kxedAppFolder || ''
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
      seedFolders()
      self.$watch('query', () => {
        applyFilter()
      })
      self.$watch('open', (value) => {
        if (value) {
          bindViewport()
          self.$nextTick(() => {
            syncPosition()
            requestAnimationFrame(syncPosition)
          })
        } else {
          unbindViewport()
          finishLeaveIfStalled(self.$refs.panel)
        }
      })
    },
    destroy() {
      unbindViewport()
    },
    toggle() {
      if (self.open) self.close()
      else self.openAt(false)
    },
    openAt(last) {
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
      const key = folder.dataset.kxedAppFolder || ''
      const next = folder.dataset.kxedFolderOpen !== 'true'
      if (key) manualFolders.set(key, next)
      setFolderVisual(folder, next)
    },
    panelKey(event) {
      if (!self.open) return
      const panel = self.$refs.panel
      if (!panel) return
      const inSearch = document.activeElement === self.$refs.search
      if (event.key !== 'ArrowDown' && event.key !== 'ArrowUp' && event.key !== 'Home' && event.key !== 'End') return
      if (inSearch && (event.key === 'Home' || event.key === 'End')) return
      const items = visibleTargets(panel)
      if (items.length === 0) return
      event.preventDefault()
      const idx = items.indexOf(document.activeElement as HTMLElement)
      let next = 0
      if (event.key === 'ArrowDown') next = idx < 0 ? 0 : (idx + 1) % items.length
      else if (event.key === 'ArrowUp') next = idx <= 0 ? items.length - 1 : idx - 1
      else if (event.key === 'End') next = items.length - 1
      items[next]?.focus()
    },
  }
}
