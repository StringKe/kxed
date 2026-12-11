import { buildLogicalGrid } from './table-grid-helpers'

const tablesWithPinOffset = new WeakSet<HTMLTableElement>()

function cellWidth(cell: HTMLElement): number {
  return cell.getBoundingClientRect().width || cell.offsetWidth || 0
}

function isVisibleCell(cell: HTMLElement): boolean {
  return cell.getClientRects().length > 0 && window.getComputedStyle(cell).display !== 'none'
}

function readScrollShadows(scroll: HTMLElement): { hasStart: boolean; hasEnd: boolean } | null {
  // 已由 Alpine kxedScrollShadow() 管理的容器不重复写入，避免双写冲突。
  if (scroll.hasAttribute('x-bind:data-shadow-start') || scroll.hasAttribute('x-bind:data-shadow-end')) return null
  const left = Math.abs(scroll.scrollLeft)
  return {
    hasStart: left > 1.5,
    hasEnd: left + scroll.clientWidth < scroll.scrollWidth - 2,
  }
}

function writeScrollShadows(scroll: HTMLElement, state: { hasStart: boolean; hasEnd: boolean }) {
  if (state.hasStart) {
    if (scroll.getAttribute('data-shadow-start') !== 'true') scroll.setAttribute('data-shadow-start', 'true')
  } else if (scroll.hasAttribute('data-shadow-start')) {
    scroll.removeAttribute('data-shadow-start')
  }
  if (state.hasEnd) {
    if (scroll.getAttribute('data-shadow-end') !== 'true') scroll.setAttribute('data-shadow-end', 'true')
  } else if (scroll.hasAttribute('data-shadow-end')) {
    scroll.removeAttribute('data-shadow-end')
  }
}

export function syncScrollShadows(scroll: HTMLElement) {
  const state = readScrollShadows(scroll)
  if (state) writeScrollShadows(scroll, state)
}

function readStickyHeadOffset(table: HTMLTableElement): string | null {
  const headRows = table.tHead?.rows
  if (!headRows || headRows.length < 2) return null
  const firstHeight = Math.round(headRows[0].getBoundingClientRect().height || 0)
  return firstHeight > 0 ? `${firstHeight}px` : null
}

function writeStickyHeadOffset(table: HTMLTableElement, value: string | null) {
  if (value && table.style.getPropertyValue('--kxed-head-row-1-height') !== value) {
    table.style.setProperty('--kxed-head-row-1-height', value)
  }
}

export function preparePinnedColumns(table: HTMLTableElement): (() => void) | null {
  const scroll = table.closest<HTMLElement>('.kxed-table-scroll')
  // 先读后写：滚动阴影、双行表头高度与固定列宽度全部在读阶段完成，写阶段可由调用方延后至微任务与其它 ResizeObserver 批量提交。
  const scrollShadowState = scroll ? readScrollShadows(scroll) : null
  const stickyHeadValue = readStickyHeadOffset(table)
  const hasPins = tablesWithPinOffset.has(table) || typeof table.querySelector !== 'function' || Boolean(table.querySelector('[data-pin]'))
  if (!hasPins) {
    if (!scrollShadowState && !stickyHeadValue) return null
    return () => {
      if (scroll && scrollShadowState) writeScrollShadows(scroll, scrollShadowState)
      writeStickyHeadOffset(table, stickyHeadValue)
    }
  }
  const sections = [...(table.tHead ? [table.tHead] : []), ...Array.from(table.tBodies), ...(table.tFoot ? [table.tFoot] : [])]
  const colWidths = new Map<number, number>()
  const colPins = new Map<number, 'start' | 'end'>()
  const visibleCells = new WeakSet<HTMLElement>()
  const sectionGrids = sections.map((section) => buildLogicalGrid(Array.from(section.rows)))
  for (const grid of sectionGrids) {
    for (const [cell, span] of grid.entries()) {
      const pin = cell.getAttribute('data-pin')
      if (pin !== 'start' && pin !== 'end') continue
      const singleCol = span.colEnd - span.colStart === 1
      if (singleCol && colPins.get(span.colStart) === pin && colWidths.has(span.colStart)) {
        if (!cell.hidden && cell.style.getPropertyValue('display') !== 'none') visibleCells.add(cell)
        continue
      }
      if (!isVisibleCell(cell)) continue
      visibleCells.add(cell)
      if (!singleCol) continue
      if (!colPins.has(span.colStart)) colPins.set(span.colStart, pin)
      if (!colWidths.has(span.colStart)) colWidths.set(span.colStart, cellWidth(cell))
    }
  }
  const hadPins = tablesWithPinOffset.has(table)
  return () => {
    if (scroll && scrollShadowState) writeScrollShadows(scroll, scrollShadowState)
    writeStickyHeadOffset(table, stickyHeadValue)
    if (colPins.size === 0 && !hadPins) return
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
        const currentOffset = cell.style.getPropertyValue('--kxed-pin-offset')
        // CSS 默认值已是 0px（var(--kxed-pin-offset, 0px)）：偏移为 0 且未写过该属性时不再写 inline style，
        // 避免触发表头/固定格的 :has([style*=...]) 祖先样式失效与整表二次 UpdateLayoutTree。
        if (offset > 0 || currentOffset !== '') {
          const nextOffset = `${offset}px`
          if (currentOffset !== nextOffset) {
            cell.style.setProperty('--kxed-pin-offset', nextOffset)
          }
        }
        wrotePinOffset = true
        const isEdge = isStart ? span.colEnd - 1 === startEdgeCol : span.colStart === endEdgeCol
        const ssrEdgeClass = isStart ? 'kxed-table-fixed-start-edge' : 'kxed-table-fixed-end-edge'
        if (isEdge) {
          const hasSsrEdge = Boolean(cell.classList?.contains(ssrEdgeClass))
          if (!hasSsrEdge && cell.getAttribute('data-pin-edge') !== pin) cell.setAttribute('data-pin-edge', pin)
        } else if (cell.hasAttribute('data-pin-edge')) {
          cell.removeAttribute('data-pin-edge')
        }
      }
    }
    if (wrotePinOffset) tablesWithPinOffset.add(table)
    else tablesWithPinOffset.delete(table)
  }
}

export function syncPinnedColumns(table: HTMLTableElement) {
  preparePinnedColumns(table)?.()
}
