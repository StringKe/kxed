import { reportError } from '../client/errors'
import type { KxedPlugin } from './hooks'
import { applyColumnWidth, measureAutoFitWidth, MIN_COL_WIDTH, restoreTableWidths, saveColumnWidth, updateSelectionStats } from './table-grid-helpers'

const FOCUSED_ATTR = 'data-kxed-cell-focused'
const RESIZING_ATTR = 'data-resizing'
const INTERACTIVE = 'a,button,input,select,textarea,label,summary,[role="button"],[role="link"],[role="checkbox"],[role="menuitem"],[contenteditable=""],[contenteditable="true"],[data-kxed-copy],[data-livecell-copy],[data-kxed-col-resize]'
const EDITABLE = 'input,textarea,select,[contenteditable=""],[contenteditable="true"],[contenteditable="plaintext-only"],trix-editor'

function cellWidth(cell: HTMLElement): number {
  return Math.round(cell.getBoundingClientRect().width || cell.offsetWidth || 0)
}

export function syncScrollShadows(scroll: HTMLElement) {
  const left = Math.abs(scroll.scrollLeft)
  const hasStart = left > 1
  const hasEnd = left + scroll.clientWidth < scroll.scrollWidth - 1
  if (hasStart) scroll.setAttribute('data-shadow-start', 'true')
  else scroll.removeAttribute('data-shadow-start')
  if (hasEnd) scroll.setAttribute('data-shadow-end', 'true')
  else scroll.removeAttribute('data-shadow-end')
}

export function syncPinnedColumns(table: HTMLTableElement) {
  const scroll = table.closest<HTMLElement>('.kxed-table-scroll')
  if (scroll) syncScrollShadows(scroll)
  const rows = table.querySelectorAll('tr')
  for (let r = 0; r < rows.length; r += 1) {
    const cells = Array.from(rows[r].children).filter((el): el is HTMLElement => el instanceof HTMLElement && (el.tagName === 'TH' || el.tagName === 'TD'))
    const startCells: HTMLElement[] = []
    const endCells: HTMLElement[] = []
    for (const cell of cells) {
      const pin = cell.getAttribute('data-pin')
      if (pin === 'start') {
        startCells.push(cell)
      } else if (pin === 'end') {
        endCells.push(cell)
      } else {
        cell.removeAttribute('data-pin-edge')
        cell.style.removeProperty('--kxed-pin-offset')
      }
    }
    let startOffset = 0
    for (let i = 0; i < startCells.length; i += 1) {
      const cell = startCells[i]
      cell.style.setProperty('--kxed-pin-offset', `${startOffset}px`)
      if (i === startCells.length - 1) cell.setAttribute('data-pin-edge', 'start')
      else cell.removeAttribute('data-pin-edge')
      startOffset += cellWidth(cell)
    }
    let endOffset = 0
    for (let i = endCells.length - 1; i >= 0; i -= 1) {
      const cell = endCells[i]
      cell.style.setProperty('--kxed-pin-offset', `${endOffset}px`)
      if (i === 0) cell.setAttribute('data-pin-edge', 'end')
      else cell.removeAttribute('data-pin-edge')
      endOffset += cellWidth(cell)
    }
  }
}

function setFocusedCell(cell: HTMLTableCellElement | null) {
  const previous = document.querySelectorAll<HTMLElement>(`td[${FOCUSED_ATTR}="true"]`)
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
  const rows = Array.from(tbody.querySelectorAll<HTMLTableRowElement>(':scope > tr')).filter((tr) => tr.cells.length > 0 && !tr.hidden)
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
    const observed = new WeakSet<Element>()
    let suppressClickHandle: Element | null = null
    const resizeObserver =
      typeof ResizeObserver !== 'undefined'
        ? new ResizeObserver((entries) => {
            const tables = new Set<HTMLTableElement>()
            for (const entry of entries) {
              const table = entry.target instanceof HTMLTableElement ? entry.target : entry.target.closest('table')
              if (table instanceof HTMLTableElement) tables.add(table)
            }
            for (const table of tables) syncPinnedColumns(table)
          })
        : null

    const observeTable = (table: HTMLTableElement) => {
      if (!resizeObserver) return
      if (!observed.has(table)) {
        observed.add(table)
        resizeObserver.observe(table)
      }
      const pinnedHeaders = table.querySelectorAll<HTMLElement>('thead th[data-pin]')
      for (let i = 0; i < pinnedHeaders.length; i += 1) {
        if (!observed.has(pinnedHeaders[i])) {
          observed.add(pinnedHeaders[i])
          resizeObserver.observe(pinnedHeaders[i])
        }
      }
    }

    const refreshScope = (scope: ParentNode) => {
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
      if (event.shiftKey) {
        const sortLink = event.target.closest<HTMLAnchorElement>('a[data-kxed-multi-sort-url]')
        const multiUrl = sortLink?.getAttribute('data-kxed-multi-sort-url')
        if (sortLink && multiUrl) {
          event.preventDefault()
          event.stopPropagation()
          window.location.assign(multiUrl)
          return
        }
      }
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
      const current = document.querySelector<HTMLTableCellElement>(`td[${FOCUSED_ATTR}="true"]`)
      if (!current) return
      if (event.key === 'ArrowUp' || event.key === 'ArrowDown' || event.key === 'ArrowLeft' || event.key === 'ArrowRight') {
        if (moveFocusByArrow(current, event.key)) event.preventDefault()
        return
      }
      if ((event.ctrlKey || event.metaKey) && !event.altKey && !event.shiftKey && event.key.toLowerCase() === 'c') {
        if (hasTextSelection()) return
        const text = (current.innerText ?? current.textContent ?? '').trim()
        if (!text) return
        event.preventDefault()
        const written = navigator.clipboard?.writeText(text) ?? Promise.reject(new Error('Clipboard is unavailable'))
        void written.then(
          () => {
            current.dispatchEvent(new CustomEvent('kxed:cell-copied', { bubbles: true, detail: { text } }))
          },
          (error) => reportError(error),
        )
      }
    }

    const onScroll = (event: Event) => {
      if (event.target instanceof HTMLElement && event.target.classList.contains('kxed-table-scroll')) {
        syncScrollShadows(event.target)
      }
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
      resizeObserver?.disconnect()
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
