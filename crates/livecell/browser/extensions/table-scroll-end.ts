const TABLE_SCROLL = '.kxed-table-scroll'

interface ScrollEndState {
  client: number
  content: number
  scrolled: boolean
}

let tableScrollObserver: ResizeObserver | null = null
let observedTableScrolls = new WeakSet<Element>()
let tableScrollSizes = new WeakMap<HTMLElement, ScrollEndState>()

function readTableScrollEnd(element: HTMLElement): boolean {
  return element.scrollWidth > element.clientWidth + 1 && Math.abs(element.scrollLeft) + element.clientWidth < element.scrollWidth - 1
}

function writeTableScrollEnd(element: HTMLElement, canScrollRight: boolean) {
  if (!element.isConnected) return
  if (canScrollRight) {
    if (element.dataset.kxedScrollEnd !== 'true') element.dataset.kxedScrollEnd = 'true'
  } else if (element.dataset.kxedScrollEnd !== undefined) {
    delete element.dataset.kxedScrollEnd
  }
}

export function syncTableScrollEnd(element: HTMLElement) {
  writeTableScrollEnd(element, readTableScrollEnd(element))
}

export function handleTableScroll(event: Event) {
  const target = event.target
  if (!(target instanceof HTMLElement) || !target.matches(TABLE_SCROLL)) return
  const state = tableScrollSizes.get(target)
  if (state) state.scrolled = true
  syncTableScrollEnd(target)
}

export function startTableScrollObserver() {
  if (typeof ResizeObserver !== 'function') return
  observedTableScrolls = new WeakSet<Element>()
  tableScrollSizes = new WeakMap()
  tableScrollObserver = new ResizeObserver((entries) => {
    const touched = new Set<HTMLElement>()
    for (const entry of entries) {
      const target = entry.target
      if (!(target instanceof HTMLElement)) continue
      const isContainer = target.matches(TABLE_SCROLL)
      const container = isContainer ? target : target.closest<HTMLElement>(TABLE_SCROLL)
      if (!container) continue
      const state = tableScrollSizes.get(container) ?? { client: 0, content: 0, scrolled: false }
      const box = Array.isArray(entry.borderBoxSize) ? entry.borderBoxSize[0] : entry.borderBoxSize
      if (isContainer) state.client = entry.contentRect.width
      else state.content = box?.inlineSize ?? entry.contentRect.width
      tableScrollSizes.set(container, state)
      touched.add(container)
    }
    for (const container of touched) {
      const state = tableScrollSizes.get(container)
      if (!state || state.scrolled) syncTableScrollEnd(container)
      else if (state.client > 0) writeTableScrollEnd(container, state.content > state.client + 1)
    }
  })
}

export function stopTableScrollObserver() {
  tableScrollObserver?.disconnect()
  tableScrollObserver = null
  observedTableScrolls = new WeakSet<Element>()
  tableScrollSizes = new WeakMap()
}

export function syncTableScrolls(scope: ParentNode) {
  const containers = Array.from(scope.querySelectorAll<HTMLElement>(TABLE_SCROLL))
  if (scope instanceof HTMLElement && scope.matches(TABLE_SCROLL)) containers.push(scope)
  if (containers.length === 0) return
  for (const container of containers) {
    if (tableScrollObserver && !observedTableScrolls.has(container)) {
      observedTableScrolls.add(container)
      tableScrollObserver.observe(container)
      const table = container.querySelector('table')
      if (table && !observedTableScrolls.has(table)) {
        observedTableScrolls.add(table)
        tableScrollObserver.observe(table)
      }
    } else if (!tableScrollObserver) {
      syncTableScrollEnd(container)
    }
  }
}
