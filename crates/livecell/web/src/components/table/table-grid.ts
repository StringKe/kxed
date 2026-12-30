import { reportError } from '#runtime/protocol/errors'
import { isRtl } from '#runtime/dom/direction'
import type { KxedPlugin } from '#runtime/behavior/contract'
import { applyCopyFeedback, writeClipboardText } from '#components/copy'
import { applyColumnWidth, clearColumnWidths, followStoredWidths, measureAutoFitWidth, MIN_COL_WIDTH, resizeColumnByKey, restoreTableWidths, saveColumnWidth, syncColumnResets } from './table-grid-helpers'
import { preparePinnedColumns, syncPinnedColumns } from './table-grid-pin'
import { updateSelectionStats } from './table-grid-stats'
import { hasOpenOverlay, hasTextSelection } from './table-row-highlight'
import { rowLinkFor } from './table-row-link'

export { syncPinnedColumns }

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
const EDITABLE = 'input,textarea,select,[contenteditable=""],[contenteditable="true"],[contenteditable="plaintext-only"]'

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

function moveFocusByArrow(current: HTMLTableCellElement, key: string) {
  const row = current.closest('tr')
  const tbody = row?.closest('tbody')
  if (!row || !tbody) return false
  const rows = Array.from(tbody.querySelectorAll<HTMLTableRowElement>(':scope > tr')).filter((tr) => tr.cells.length > 0 && !tr.hidden && !tr.classList.contains('kxed-table-group-header') && !tr.classList.contains('kxed-table-expanded-row'))
  const rowIdx = rows.indexOf(row)
  const colIdx = Array.from(row.cells).indexOf(current)
  if (rowIdx < 0 || colIdx < 0) return false
  const rtl = isRtl(tbody)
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

// 展开键上按行尾方向键展开、行首方向键收起。
function toggleByArrow(event: KeyboardEvent) {
  if (event.altKey || event.ctrlKey || event.metaKey || event.shiftKey || !(event.target instanceof Element)) return false
  const toggle = event.target.closest<HTMLButtonElement>('button.kxed-table-tree-toggle')
  if (!toggle) return false
  const [open, close] = isRtl(toggle) ? ['ArrowLeft', 'ArrowRight'] : ['ArrowRight', 'ArrowLeft']
  if (event.key !== open && event.key !== close) return false
  event.preventDefault()
  if ((toggle.getAttribute('aria-expanded') === 'true') === (event.key === close)) toggle.click()
  return true
}

// 表格网格交互引擎：多列固定偏移、表头列宽拖拽与双击自适应、单元格方向键导航与复制、选中行即时汇总。
export const tableGridPlugin: KxedPlugin = {
  name: 'kxed:table-grid',
  setup(kxed) {
    const observed = new Set<Element>()
    let suppressClickHandle: Element | null = null
    let pinRaf = 0
    const pendingPinTables = new Set<HTMLTableElement>()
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
            const commits: Array<() => void> = []
            for (const table of tables) {
              const commit = preparePinnedColumns(table)
              if (commit) commits.push(commit)
            }
            if (commits.length > 0) {
              queueMicrotask(() => {
                for (const commit of commits) commit()
              })
            }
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

    const flushPinnedTables = () => {
      pinRaf = 0
      const tables = Array.from(pendingPinTables)
      pendingPinTables.clear()
      const commits: Array<() => void> = []
      for (const table of tables) {
        if (!table.isConnected) continue
        const commit = preparePinnedColumns(table)
        if (commit) commits.push(commit)
      }
      for (const commit of commits) commit()
    }

    const schedulePinnedSync = (table: HTMLTableElement) => {
      if (typeof window === 'undefined' || typeof window.requestAnimationFrame !== 'function') {
        syncPinnedColumns(table)
        return
      }
      pendingPinTables.add(table)
      if (pinRaf) return
      pinRaf = window.requestAnimationFrame(flushPinnedTables)
    }

    const refreshScope = (scope: ParentNode, deferPin = false) => {
      pruneObserved()
      const tables: HTMLTableElement[] = []
      if (scope instanceof HTMLTableElement) tables.push(scope)
      scope.querySelectorAll<HTMLTableElement>('table').forEach((t) => tables.push(t))
      for (const table of tables) {
        const isNewTable = !observed.has(table)
        restoreTableWidths(table)
        observeTable(table)
        // 新挂载的表格由 ResizeObserver 在首次布局后自动回调；已有表格在 morph.updated 下合入 rAF，避免紧接列宽写入后同步强排。
        if (!isNewTable || !resizeObserver) {
          if (deferPin) schedulePinnedSync(table)
          else syncPinnedColumns(table)
        }
        updateSelectionStats(table)
      }
      syncColumnResets()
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
      const dir = isRtl(table) ? -1 : 1
      const colKey = handle.getAttribute('data-kxed-col-resize') ?? ''
      let lastWidth = Math.max(MIN_COL_WIDTH, Math.round(startWidth))
      let resizeRaf = 0
      handle.setAttribute(RESIZING_ATTR, 'true')
      suppressClickHandle = handle

      const flushResize = () => {
        resizeRaf = 0
        applyColumnWidth(table, th, lastWidth)
        syncPinnedColumns(table)
      }

      const onMove = (moveEvent: PointerEvent) => {
        const delta = (moveEvent.clientX - startX) * dir
        lastWidth = Math.max(MIN_COL_WIDTH, Math.round(startWidth + delta))
        if (resizeRaf) return
        resizeRaf = window.requestAnimationFrame(flushResize)
      }
      const onUp = () => {
        if (resizeRaf) {
          window.cancelAnimationFrame(resizeRaf)
          resizeRaf = 0
        }
        handle.removeAttribute(RESIZING_ATTR)
        window.removeEventListener('pointermove', onMove)
        window.removeEventListener('pointerup', onUp)
        window.removeEventListener('pointercancel', onUp)
        applyColumnWidth(table, th, lastWidth)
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
      saveColumnWidth(table, handle.getAttribute('data-kxed-col-resize') ?? '', fitWidth)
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
      const reset = event.target.closest('[data-kxed-columns-reset]')
      if (reset) {
        // 不拦事件：列显示不是默认时按钮带着更新目标，会话层照常写一次列集合；只改过列宽时没有目标，不发请求。
        clearColumnWidths(reset).forEach(syncPinnedColumns)
        return
      }
      if (event.metaKey || event.ctrlKey || event.altKey || hasTextSelection()) return
      const selectAll = event.target.closest('.kxed-table-select-all')
      if (selectAll) {
        const table = selectAll.closest('table')
        if (table instanceof HTMLTableElement) queueMicrotask(() => updateSelectionStats(table))
      }
      const cell = event.target.closest<HTMLTableCellElement>('tbody td, tbody th.kxed-table-cell')
      if (!cell) return
      const hit = event.target.closest(INTERACTIVE)
      if ((hit && cell.contains(hit)) || rowLinkFor(event.target)) return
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
      if (toggleByArrow(event)) return
      const resizer = event.target instanceof Element ? event.target.closest<HTMLElement>('[data-kxed-col-resize]') : null
      if (resizer && (event.key === 'ArrowLeft' || event.key === 'ArrowRight')) {
        const table = resizer.closest('table')
        if (resizeColumnByKey(event, resizer) && table) syncPinnedColumns(table)
        return
      }
      const current = document.querySelector<HTMLTableCellElement>(`:is(td, th)[${FOCUSED_ATTR}="true"]`)
      if (!current || !(event.target instanceof Node) || !current.closest('table')?.contains(event.target)) return
      if (event.key === 'Escape') {
        if (hasOpenOverlay()) return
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

    refreshScope(document)
    const lifetime = new AbortController()
    const { signal } = lifetime
    document.addEventListener('pointerdown', onPointerDown, { signal })
    document.addEventListener('dblclick', onDblClick, { signal })
    document.addEventListener('click', onClick, { capture: true, signal })
    document.addEventListener('change', onChange, { signal })
    window.addEventListener('keydown', onKeydown, { signal })
    window.addEventListener('storage', (event) => followStoredWidths(event.key).forEach(syncPinnedColumns), { signal })
    const disposers = [
      kxed.hook('morph.updated', (detail) => refreshScope((detail as { element?: Element } | undefined)?.element ?? document, true)),
      kxed.hook('page.changed', () => {
        setFocusedCell(null)
      }),
    ]

    return () => {
      if (pinRaf) window.cancelAnimationFrame(pinRaf)
      pendingPinTables.clear()
      resizeObserver?.disconnect()
      observed.clear()
      lifetime.abort()
      for (const dispose of disposers) dispose()
      setFocusedCell(null)
    }
  },
}
