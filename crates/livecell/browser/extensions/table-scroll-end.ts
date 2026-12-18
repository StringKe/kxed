import { isRtl } from '../dom/direction'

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

// 固定列 sticky 盖在内容列上方，浏览器的聚焦滚动只看滚动区边界、不知道被盖住；
// scroll-padding 会把固定列自身里的控件也判成被盖而乱滚，所以只对非固定格里的焦点补滚。
export function handleTableFocus(event: Event) {
  const target = event.target
  if (!(target instanceof HTMLElement)) return
  const scroll = target.closest<HTMLElement>(TABLE_SCROLL)
  const cell = target.closest('td, th')
  const row = cell?.parentElement
  if (!scroll || !cell || !row || cell.hasAttribute('data-pin')) return
  const sign = isRtl(scroll) ? -1 : 1
  // 换成行内方向坐标：start 小、end 大，RTL 下镜像。
  const span = (rect: DOMRect) => (sign === 1 ? [rect.left, rect.right] : [-rect.right, -rect.left])
  const [from, to] = span(target.getBoundingClientRect())
  let move = 0
  for (const pinned of row.querySelectorAll<HTMLElement>('[data-pin]')) {
    const [pinFrom, pinTo] = span(pinned.getBoundingClientRect())
    if (to <= pinFrom || from >= pinTo) continue
    if (pinned.getAttribute('data-pin') === 'end') move = Math.max(move, to - pinFrom)
    else move = Math.min(move, from - pinTo)
  }
  if (move !== 0) scroll.scrollBy({ left: sign * move })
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
