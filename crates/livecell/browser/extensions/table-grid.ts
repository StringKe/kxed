import { reportError } from '../client/errors'
import { applyCopyFeedback, writeClipboardText } from './copy'
import type { KxedPlugin } from './hooks'
import { applyColumnWidth, buildLogicalGrid, measureAutoFitWidth, MIN_COL_WIDTH, restoreTableWidths, saveColumnWidth, updateSelectionStats } from './table-grid-helpers'

const FOCUSED_ATTR = 'data-kxed-cell-focused'
const COPIED_FLASH_ATTR = 'data-kxed-cell-copied'
const COPIED_FLASH_MS = 180
const cellFlashTimers = new WeakMap<HTMLElement, number>()
const cellFlashShadows = new WeakMap<HTMLElement, string>()

function flashCopiedCell(cell: HTMLElement) {
  const prev = cellFlashTimers.get(cell)
  if (prev !== undefined) window.clearTimeout(prev)
  if (!cellFlashShadows.has(cell)) cellFlashShadows.set(cell, cell.style.boxShadow)
  cell.setAttribute(COPIED_FLASH_ATTR, 'true')
  cell.style.boxShadow = 'inset 0 0 0 2px var(--kxed-primary, #3b82f6)'
  const timer = window.setTimeout(() => {
    cell.removeAttribute(COPIED_FLASH_ATTR)
    cell.style.boxShadow = cellFlashShadows.get(cell) ?? ''
    cellFlashShadows.delete(cell)
    cellFlashTimers.delete(cell)
  }, COPIED_FLASH_MS)
  cellFlashTimers.set(cell, timer)
}
const RESIZING_ATTR = 'data-resizing'
const INTERACTIVE =
  'a,button,input,select,textarea,label,summary,[role="button"],[role="link"],[role="checkbox"],[role="menuitem"],[role="switch"],[role="option"],[role="combobox"],[role="dialog"],.kxed-menu-panel,.kxed-overlay-panel,.kxed-modal,[contenteditable=""],[contenteditable="true"],[contenteditable="plaintext-only"],[data-kxed-copy],[data-livecell-copy],[data-livecell-click],[data-livecell-update],[data-livecell-navigate],[data-kxed-col-resize]'
const EDITABLE = 'input,textarea,select,[contenteditable=""],[contenteditable="true"],[contenteditable="plaintext-only"],trix-editor'
const OPEN_OVERLAY = '.kxed-modal:not([x-cloak], .kxed-modal-leave, [hidden]), .kxed-drawer:not([x-cloak], .kxed-drawer-leave, [hidden]), [role="dialog"][aria-modal="true"]:not([hidden])'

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
  if (hasStart) scroll.setAttribute('data-shadow-start', 'true')
  else scroll.removeAttribute('data-shadow-start')
  if (hasEnd) scroll.setAttribute('data-shadow-end', 'true')
  else scroll.removeAttribute('data-shadow-end')
}

function syncStickyHeadOffset(table: HTMLTableElement) {
  const headRows = table.tHead?.rows
  if (!headRows || headRows.length < 2) return
  const firstHeight = Math.round(headRows[0].getBoundingClientRect().height || 0)
  if (firstHeight > 0) table.style.setProperty('--kxed-head-row-1-height', `${firstHeight}px`)
}

export function syncPinnedColumns(table: HTMLTableElement) {
  const scroll = table.closest<HTMLElement>('.kxed-table-scroll')
  if (scroll) syncScrollShadows(scroll)
  syncStickyHeadOffset(table)
  const sections = [...(table.tHead ? [table.tHead] : []), ...Array.from(table.tBodies), ...(table.tFoot ? [table.tFoot] : [])]
  // 先读后写：基于逻辑列网格测出每个固定逻辑列的宽度，避免多级表头叶列偏移归零与逐行强制回流。
  const colWidths = new Map<number, number>()
  const colPins = new Map<number, 'start' | 'end'>()
  const sectionGrids = sections.map((section) => buildLogicalGrid(Array.from(section.rows)))
  for (const grid of sectionGrids) {
    for (const [cell, span] of grid.entries()) {
      if (span.colEnd - span.colStart !== 1) continue
      const pin = cell.getAttribute('data-pin')
      if ((pin === 'start' || pin === 'end') && isVisibleCell(cell)) {
        if (!colPins.has(span.colStart)) colPins.set(span.colStart, pin)
        if (!colWidths.has(span.colStart)) colWidths.set(span.colStart, cellWidth(cell))
      }
    }
  }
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
  for (const grid of sectionGrids) {
    for (const [cell, span] of grid.entries()) {
      const pin = cell.getAttribute('data-pin')
      if ((pin !== 'start' && pin !== 'end') || !isVisibleCell(cell)) {
        cell.removeAttribute('data-pin-edge')
        cell.style.removeProperty('--kxed-pin-offset')
        continue
      }
      const isStart = pin === 'start'
      const offset = (isStart ? startOffsets.get(span.colStart) : endOffsets.get(span.colEnd - 1)) ?? 0
      cell.style.setProperty('--kxed-pin-offset', `${offset}px`)
      const isEdge = isStart ? span.colEnd - 1 === startEdgeCol : span.colStart === endEdgeCol
      if (isEdge) cell.setAttribute('data-pin-edge', pin)
      else cell.removeAttribute('data-pin-edge')
    }
  }
}

function setFocusedCell(cell: HTMLTableCellElement | null) {
  const previous = document.querySelectorAll<HTMLElement>(`:is(td, th)[${FOCUSED_ATTR}="true"]`)
  for (let i = 0; i < previous.length; i += 1) {
    if (previous[i] !== cell) previous[i].removeAttribute(FOCUSED_ATTR)
  }
  if (!cell) return
  cell.setAttribute(FOCUSED_ATTR, 'true')
  if (!cell.hasAttribute('tabindex')) cell.tabIndex = -1
  cell.focus({ preventScroll: false })
  cell.scrollIntoView?.({ block: 'nearest', inline: 'nearest' })
}

function hasTextSelection(): boolean {
  if (typeof window === 'undefined' || typeof window.getSelection !== 'function') return false
  const text = window.getSelection()?.toString()
  return typeof text === 'string' && text.length > 0
}

function moveFocusByArrow(current: HTMLTableCellElement, key: string): boolean {
  const row = current.closest('tr')
  const tbody = row?.closest('tbody')
  if (!row || !tbody) return false
  const rows = Array.from(tbody.querySelectorAll<HTMLTableRowElement>(':scope > tr')).filter((tr) => tr.cells.length > 0 && !tr.hidden && !tr.classList.contains('kxed-table-group-header') && !tr.classList.contains('kxed-table-expanded-row'))
  const rowIdx = rows.indexOf(row)
  const colIdx = Array.from(row.cells).indexOf(current)
  if (rowIdx < 0 || colIdx < 0) return false
  const rtl = window.getComputedStyle(tbody).direction === 'rtl'
  let nextRowIdx = rowIdx
  let nextColIdx = colIdx
  if (key === 'ArrowUp') nextRowIdx = Math.max(0, rowIdx - 1)
  else if (key === 'ArrowDown') nextRowIdx = Math.min(rows.length - 1, rowIdx + 1)
  else if (key === 'ArrowLeft') nextColIdx = rtl ? colIdx + 1 : colIdx - 1
  else if (key === 'ArrowRight') nextColIdx = rtl ? colIdx - 1 : colIdx + 1
  else return false
  const targetRow = rows[nextRowIdx]
  if (!targetRow || targetRow.cells.length === 0) return false
  const clampedCol = Math.max(0, Math.min(targetRow.cells.length - 1, nextColIdx))
  const targetCell = targetRow.cells[clampedCol]
  if (targetCell) setFocusedCell(targetCell)
  return true
}

// 表格网格交互引擎：多列固定偏移、表头列宽拖拽与双击自适应、单元格方向键导航与复制、选中行即时汇总。
export const tableGridPlugin: KxedPlugin = {
  name: 'kxed:table-grid',
  setup(kxed) {
    const observed = new Set<Element>()
    let suppressClickHandle: Element | null = null
    let scrollRaf = 0
    const pendingScrolls = new Set<HTMLElement>()
    const resizeObserver =
      typeof ResizeObserver !== 'undefined'
        ? new ResizeObserver((entries) => {
            const tables = new Set<HTMLTableElement>()
            for (const entry of entries) {
              const target = entry.target
              if (!target.isConnected) continue
              const table = target instanceof HTMLTableElement ? target : target.classList.contains('kxed-table-scroll') ? target.querySelector('table') : target.closest('table')
              if (table instanceof HTMLTableElement) tables.add(table)
            }
            for (const table of tables) syncPinnedColumns(table)
          })
        : null

    const pruneObserved = () => {
      if (!resizeObserver) return
      for (const el of Array.from(observed)) {
        if (!el.isConnected) {
          resizeObserver.unobserve(el)
          observed.delete(el)
        }
      }
    }

    const observeEl = (el: Element | null) => {
      if (!resizeObserver || !el || observed.has(el)) return
      observed.add(el)
      resizeObserver.observe(el)
    }

    const observeTable = (table: HTMLTableElement) => {
      observeEl(table)
      observeEl(table.closest('.kxed-table-scroll'))
      table.querySelectorAll<HTMLElement>('thead th[data-pin]').forEach((th) => observeEl(th))
    }

    const refreshScope = (scope: ParentNode) => {
      pruneObserved()
      const tables: HTMLTableElement[] = []
      if (scope instanceof HTMLTableElement) tables.push(scope)
      scope.querySelectorAll<HTMLTableElement>('table').forEach((t) => tables.push(t))
      for (const table of tables) {
        restoreTableWidths(table)
        observeTable(table)
        syncPinnedColumns(table)
        updateSelectionStats(table)
      }
    }

    const onPointerDown = (event: PointerEvent) => {
      if (event.defaultPrevented || event.button !== 0 || !(event.target instanceof Element)) return
      const handle = event.target.closest<HTMLElement>('[data-kxed-col-resize]')
      if (!handle) return
      const th = handle.closest('th')
      const table = th?.closest('table')
      if (!th || !(table instanceof HTMLTableElement)) return
      event.preventDefault()
      event.stopPropagation()
      const startX = event.clientX
      const startWidth = th.getBoundingClientRect().width || th.offsetWidth || MIN_COL_WIDTH
      const dir = window.getComputedStyle(table).direction === 'rtl' ? -1 : 1
      const colKey = handle.getAttribute('data-kxed-col-resize') || ''
      let lastWidth = Math.max(MIN_COL_WIDTH, Math.round(startWidth))
      handle.setAttribute(RESIZING_ATTR, 'true')
      suppressClickHandle = handle

      const onMove = (moveEvent: PointerEvent) => {
        const delta = (moveEvent.clientX - startX) * dir
        lastWidth = Math.max(MIN_COL_WIDTH, Math.round(startWidth + delta))
        applyColumnWidth(table, th, lastWidth)
        syncPinnedColumns(table)
      }
      const onUp = () => {
        handle.removeAttribute(RESIZING_ATTR)
        window.removeEventListener('pointermove', onMove)
        window.removeEventListener('pointerup', onUp)
        window.removeEventListener('pointercancel', onUp)
        saveColumnWidth(table, colKey, lastWidth)
        syncPinnedColumns(table)
        window.setTimeout(() => {
          if (suppressClickHandle === handle) suppressClickHandle = null
        }, 0)
      }
      window.addEventListener('pointermove', onMove)
      window.addEventListener('pointerup', onUp)
      window.addEventListener('pointercancel', onUp)
    }

    const onDblClick = (event: MouseEvent) => {
      if (event.defaultPrevented || !(event.target instanceof Element)) return
      const handle = event.target.closest<HTMLElement>('[data-kxed-col-resize]')
      if (!handle) return
      const th = handle.closest('th')
      const table = th?.closest('table')
      if (!th || !(table instanceof HTMLTableElement)) return
      event.preventDefault()
      event.stopPropagation()
      const fitWidth = measureAutoFitWidth(table, th)
      applyColumnWidth(table, th, fitWidth)
      saveColumnWidth(table, handle.getAttribute('data-kxed-col-resize') || '', fitWidth)
      syncPinnedColumns(table)
    }

    const onClick = (event: MouseEvent) => {
      if (event.defaultPrevented || event.button !== 0 || !(event.target instanceof Element)) return
      const resizeHandle = event.target.closest('[data-kxed-col-resize]')
      if (resizeHandle && resizeHandle === suppressClickHandle) {
        event.preventDefault()
        event.stopPropagation()
        suppressClickHandle = null
        return
      }
      if (event.metaKey || event.ctrlKey || event.altKey || hasTextSelection()) return
      const selectAll = event.target.closest('.kxed-table-select-all')
      if (selectAll) {
        const table = selectAll.closest('table')
        if (table instanceof HTMLTableElement) queueMicrotask(() => updateSelectionStats(table))
      }
      const cell = event.target.closest<HTMLTableCellElement>('tbody td')
      if (!cell) return
      const hit = event.target.closest(INTERACTIVE)
      if (hit && cell.contains(hit)) return
      setFocusedCell(cell)
    }

    const onChange = (event: Event) => {
      if (!(event.target instanceof HTMLInputElement) || event.target.type !== 'checkbox') return
      const table = event.target.closest('table')
      if (table instanceof HTMLTableElement) updateSelectionStats(table)
    }

    const onKeydown = (event: KeyboardEvent) => {
      if (event.defaultPrevented) return
      if (event.target instanceof Element && event.target.closest(EDITABLE)) return
      const current = document.querySelector<HTMLTableCellElement>(`:is(td, th)[${FOCUSED_ATTR}="true"]`)
      if (!current) return
      if (event.key === 'Escape') {
        if (document.querySelector(OPEN_OVERLAY)) return
        setFocusedCell(null)
        return
      }
      if (event.key === 'ArrowUp' || event.key === 'ArrowDown' || event.key === 'ArrowLeft' || event.key === 'ArrowRight') {
        if (moveFocusByArrow(current, event.key)) event.preventDefault()
        return
      }
      if ((event.ctrlKey || event.metaKey) && !event.altKey && !event.shiftKey && event.key.toLowerCase() === 'c') {
        if (hasTextSelection()) return
        const text = (current.innerText ?? current.textContent ?? '').trim()
        if (!text) return
        event.preventDefault()
        void writeClipboardText(text).then(
          () => {
            applyCopyFeedback(current, true)
            flashCopiedCell(current)
            current.dispatchEvent(new CustomEvent('kxed:cell-copied', { bubbles: true, detail: { text } }))
          },
          (error) => {
            applyCopyFeedback(current, false)
            reportError(error)
          },
        )
      }
    }

    const onScroll = (event: Event) => {
      if (!(event.target instanceof HTMLElement) || !event.target.classList.contains('kxed-table-scroll')) return
      pendingScrolls.add(event.target)
      if (scrollRaf) return
      scrollRaf = window.requestAnimationFrame(() => {
        scrollRaf = 0
        for (const el of pendingScrolls) {
          if (el.isConnected) syncScrollShadows(el)
        }
        pendingScrolls.clear()
      })
    }

    refreshScope(document)
    document.addEventListener('pointerdown', onPointerDown)
    document.addEventListener('dblclick', onDblClick)
    document.addEventListener('click', onClick, true)
    document.addEventListener('change', onChange)
    document.addEventListener('scroll', onScroll, { capture: true, passive: true })
    window.addEventListener('keydown', onKeydown)
    const disposers = [
      kxed.hook('morph.updated', (detail) => refreshScope((detail as { element?: Element } | undefined)?.element || document)),
      kxed.hook('page.changed', () => {
        setFocusedCell(null)
        refreshScope(document)
      }),
    ]

    return () => {
      if (scrollRaf) window.cancelAnimationFrame(scrollRaf)
      resizeObserver?.disconnect()
      observed.clear()
      document.removeEventListener('pointerdown', onPointerDown)
      document.removeEventListener('dblclick', onDblClick)
      document.removeEventListener('click', onClick, true)
      document.removeEventListener('change', onChange)
      document.removeEventListener('scroll', onScroll, true)
      window.removeEventListener('keydown', onKeydown)
      for (const dispose of disposers) dispose()
      setFocusedCell(null)
    }
  },
}
