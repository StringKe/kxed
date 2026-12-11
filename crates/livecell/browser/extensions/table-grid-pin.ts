import { buildLogicalGrid } from './table-grid-helpers'

const tablesWithPinOffset = new WeakSet<HTMLTableElement>()

function cellWidth(cell: HTMLElement): number {
  return cell.getBoundingClientRect().width || cell.offsetWidth || 0
}

function isVisibleCell(cell: HTMLElement): boolean {
  return cell.getClientRects().length > 0 && window.getComputedStyle(cell).display !== 'none'
}

export function syncScrollShadows(scroll: HTMLElement) {
  // 已由 Alpine kxedScrollShadow() 管理的容器不重复写入，避免双写冲突。
  if (scroll.hasAttribute('x-bind:data-shadow-start') || scroll.hasAttribute('x-bind:data-shadow-end')) return
  const left = Math.abs(scroll.scrollLeft)
  const hasStart = left > 1.5
  const hasEnd = left + scroll.clientWidth < scroll.scrollWidth - 2
  if (hasStart) {
    if (scroll.getAttribute('data-shadow-start') !== 'true') scroll.setAttribute('data-shadow-start', 'true')
  } else if (scroll.hasAttribute('data-shadow-start')) {
    scroll.removeAttribute('data-shadow-start')
  }
  if (hasEnd) {
    if (scroll.getAttribute('data-shadow-end') !== 'true') scroll.setAttribute('data-shadow-end', 'true')
  } else if (scroll.hasAttribute('data-shadow-end')) {
    scroll.removeAttribute('data-shadow-end')
  }
}

function syncStickyHeadOffset(table: HTMLTableElement) {
  const headRows = table.tHead?.rows
  if (!headRows || headRows.length < 2) return
  const firstHeight = Math.round(headRows[0].getBoundingClientRect().height || 0)
  if (firstHeight > 0) {
    const value = `${firstHeight}px`
    if (table.style.getPropertyValue('--kxed-head-row-1-height') !== value) {
      table.style.setProperty('--kxed-head-row-1-height', value)
    }
  }
}

export function syncPinnedColumns(table: HTMLTableElement) {
  const scroll = table.closest<HTMLElement>('.kxed-table-scroll')
  if (scroll) syncScrollShadows(scroll)
  syncStickyHeadOffset(table)
  if (!tablesWithPinOffset.has(table) && typeof table.querySelector === 'function' && !table.querySelector('[data-pin]')) return
  const sections = [...(table.tHead ? [table.tHead] : []), ...Array.from(table.tBodies), ...(table.tFoot ? [table.tFoot] : [])]
  // 先读后写：读阶段一次性测出固定列宽度与单元格可见性，写阶段禁止触发布局回流。
  const colWidths = new Map<number, number>()
  const colPins = new Map<number, 'start' | 'end'>()
  const visibleCells = new WeakSet<HTMLElement>()
  const sectionGrids = sections.map((section) => buildLogicalGrid(Array.from(section.rows)))
  for (const grid of sectionGrids) {
    for (const [cell, span] of grid.entries()) {
      const pin = cell.getAttribute('data-pin')
      if (pin !== 'start' && pin !== 'end') continue
      if (!isVisibleCell(cell)) continue
      visibleCells.add(cell)
      if (span.colEnd - span.colStart !== 1) continue
      if (!colPins.has(span.colStart)) colPins.set(span.colStart, pin)
      if (!colWidths.has(span.colStart)) colWidths.set(span.colStart, cellWidth(cell))
    }
  }
  if (colPins.size === 0 && !tablesWithPinOffset.has(table)) return
  const startCols = Array.from(colPins.entries())
    .filter(([, p]) => p === 'start')
    .map(([c]) => c)
    .sort((a, b) => a - b)
  const endCols = Array.from(colPins.entries())
    .filter(([, p]) => p === 'end')
    .map(([c]) => c)
    .sort((a, b) => a - b)
  const startOffsets = new Map<number, number>()
  const endOffsets = new Map<number, number>()
  let accStart = 0
  for (const col of startCols) {
    startOffsets.set(col, Math.floor(accStart))
    accStart += colWidths.get(col) || 0
  }
  let accEnd = 0
  for (let i = endCols.length - 1; i >= 0; i -= 1) {
    endOffsets.set(endCols[i], Math.floor(accEnd))
    accEnd += colWidths.get(endCols[i]) || 0
  }
  const startEdgeCol = startCols[startCols.length - 1] ?? -1
  const endEdgeCol = endCols[0] ?? -1
  let wrotePinOffset = false
  for (const grid of sectionGrids) {
    for (const [cell, span] of grid.entries()) {
      const pin = cell.getAttribute('data-pin')
      if ((pin !== 'start' && pin !== 'end') || !visibleCells.has(cell)) {
        if (cell.hasAttribute('data-pin-edge')) cell.removeAttribute('data-pin-edge')
        if (cell.style.getPropertyValue('--kxed-pin-offset')) cell.style.removeProperty('--kxed-pin-offset')
        continue
      }
      const isStart = pin === 'start'
      const offset = (isStart ? startOffsets.get(span.colStart) : endOffsets.get(span.colEnd - 1)) ?? 0
      const nextOffset = `${offset}px`
      if (cell.style.getPropertyValue('--kxed-pin-offset') !== nextOffset) {
        cell.style.setProperty('--kxed-pin-offset', nextOffset)
      }
      wrotePinOffset = true
      const isEdge = isStart ? span.colEnd - 1 === startEdgeCol : span.colStart === endEdgeCol
      if (isEdge) {
        if (cell.getAttribute('data-pin-edge') !== pin) cell.setAttribute('data-pin-edge', pin)
      } else if (cell.hasAttribute('data-pin-edge')) {
        cell.removeAttribute('data-pin-edge')
      }
    }
  }
  if (wrotePinOffset) tablesWithPinOffset.add(table)
  else tablesWithPinOffset.delete(table)
}
