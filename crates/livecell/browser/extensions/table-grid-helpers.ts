import { isRtl } from '../dom/direction'

export const MIN_COL_WIDTH = 72
const MAX_AUTOFIT_WIDTH = 640
const STORAGE_PREFIX = 'kxed:table-col-widths:'
const FORBIDDEN_KEYS = new Set(['__proto__', 'constructor', 'prototype'])
// 按 storageKey 内存缓存已解析列宽，避免每次 morph.updated 重复读 localStorage 与 JSON.parse。
const widthsCache = new Map<string, Record<string, number>>()
let cachedStorage: Storage | null = null

function getLocalStorage(): Storage | null {
  try {
    return typeof window !== 'undefined' ? (window.localStorage ?? null) : null
  } catch {
    return null
  }
}

function syncCacheStorage(): Storage | null {
  const storage = getLocalStorage()
  if (storage !== cachedStorage) {
    widthsCache.clear()
    cachedStorage = storage
  }
  return storage
}

export function clearTableWidthsCache() {
  widthsCache.clear()
  cachedStorage = null
}

export function tableStorageKey(table: Element): string | null {
  return table.getAttribute('data-livecell-key') || table.closest('[data-livecell-key]')?.getAttribute('data-livecell-key') || table.id || null
}

function readWidths(storageKey: string): Record<string, number> {
  const storage = syncCacheStorage()
  const cached = widthsCache.get(storageKey)
  if (cached) return cached
  const out = Object.create(null) as Record<string, number>
  try {
    const raw = storage?.getItem(`${STORAGE_PREFIX}${storageKey}`)
    if (raw) {
      const parsed: unknown = JSON.parse(raw)
      if (parsed && typeof parsed === 'object' && !Array.isArray(parsed)) {
        for (const [key, value] of Object.entries(parsed as Record<string, unknown>)) {
          if (FORBIDDEN_KEYS.has(key)) continue
          if (typeof value === 'number' && Number.isFinite(value) && value >= MIN_COL_WIDTH) {
            out[key] = Math.round(value)
          }
        }
      }
    }
  } catch {
    return out
  }
  widthsCache.set(storageKey, out)
  return out
}

export function saveColumnWidth(table: Element, colKey: string, width: number) {
  if (!colKey || FORBIDDEN_KEYS.has(colKey)) return
  const key = tableStorageKey(table)
  if (!key) return
  const storage = syncCacheStorage()
  const widths = readWidths(key)
  widths[colKey] = Math.max(MIN_COL_WIDTH, Math.round(width))
  widthsCache.set(key, widths)
  try {
    storage?.setItem(`${STORAGE_PREFIX}${key}`, JSON.stringify(widths))
  } catch {
    // 隐私模式或配额满时静默忽略持久化失败。
  }
}

export function applyColumnWidth(table: HTMLTableElement, th: HTMLElement, width: number) {
  const clamped = Math.max(MIN_COL_WIDTH, Math.round(width))
  const px = `${clamped}px`
  if (th.style.width !== px) th.style.width = px
  if (th.style.minWidth !== px) th.style.minWidth = px
  th.querySelector('[data-kxed-col-resize]')?.setAttribute('aria-valuenow', String(clamped))
  const row = th.parentElement
  if (!row) return
  const colIndex = Array.from(row.children).indexOf(th)
  if (colIndex < 0) return
  const cols = table.querySelectorAll('colgroup > col')
  const col = cols[colIndex]
  if (col instanceof HTMLElement && col.style.width !== px) col.style.width = px
}

// 键盘调宽：左右键各 16px，Shift 为 48px，RTL 下方向取反；返回是否处理了该键。
export function resizeColumnByKey(event: KeyboardEvent, resizer: HTMLElement): boolean {
  const th = resizer.closest('th')
  const table = th?.closest('table')
  if (!th || !(table instanceof HTMLTableElement)) return false
  const rtl = isRtl(table)
  const step = (event.shiftKey ? 48 : 16) * ((event.key === 'ArrowRight') !== rtl ? 1 : -1)
  const width = Math.max(MIN_COL_WIDTH, Math.round(th.getBoundingClientRect().width + step))
  event.preventDefault()
  applyColumnWidth(table, th, width)
  saveColumnWidth(table, resizer.getAttribute('data-kxed-col-resize') || '', width)
  return true
}

// 可聚焦的 separator 必须带 aria-valuenow（axe aria-required-attr），首次挂载时按实际列宽补上。
function syncResizeValues(table: HTMLTableElement) {
  table.querySelectorAll<HTMLElement>('th [data-kxed-col-resize]').forEach((handle) => {
    if (handle.hasAttribute('aria-valuenow')) return
    handle.setAttribute('aria-valuenow', String(Math.round(handle.closest('th')?.getBoundingClientRect().width ?? 0)))
  })
}

export function restoreTableWidths(table: HTMLTableElement) {
  syncResizeValues(table)
  const key = tableStorageKey(table)
  if (!key) return
  const widths = readWidths(key)
  let hasStored = false
  for (const _ in widths) {
    hasStored = true
    break
  }
  if (!hasStored) return
  const handles = table.querySelectorAll<HTMLElement>('th [data-kxed-col-resize]')
  for (let i = 0; i < handles.length; i += 1) {
    const handle = handles[i]
    const th = handle.closest('th')
    const colKey = handle.getAttribute('data-kxed-col-resize') || ''
    if (!th || !colKey || !Object.hasOwn(widths, colKey)) continue
    const target = Math.max(MIN_COL_WIDTH, Math.round(widths[colKey]))
    const px = `${target}px`
    if (th.style.width === px && th.style.minWidth === px) continue
    applyColumnWidth(table, th, target)
  }
}

export function buildLogicalGrid(rows: Iterable<HTMLTableRowElement>): Map<HTMLElement, { colStart: number; colEnd: number }> {
  const map = new Map<HTMLElement, { colStart: number; colEnd: number }>()
  const occupied: boolean[][] = []
  let rowIndex = 0
  for (const row of rows) {
    if (!occupied[rowIndex]) occupied[rowIndex] = []
    let col = 0
    for (let i = 0; i < row.children.length; i += 1) {
      const cell = row.children[i]
      if (!(cell instanceof HTMLElement) || (cell.tagName !== 'TH' && cell.tagName !== 'TD')) continue
      while (occupied[rowIndex][col]) col += 1
      const colSpan = Math.max(1, Number(cell.getAttribute('colspan')) || 1)
      const rowSpan = Math.max(1, Number(cell.getAttribute('rowspan')) || 1)
      map.set(cell, { colStart: col, colEnd: col + colSpan })
      for (let r = rowIndex; r < rowIndex + rowSpan; r += 1) {
        if (!occupied[r]) occupied[r] = []
        for (let c = col; c < col + colSpan; c += 1) occupied[r][c] = true
      }
      col += colSpan
    }
    rowIndex += 1
  }
  return map
}

function headerDataRows(table: HTMLTableElement): HTMLTableRowElement[] {
  const tHead = table.tHead
  if (!tHead) return []
  return Array.from(tHead.rows).filter((tr) => !tr.classList.contains('kxed-table-search-row') && !tr.querySelector('input[type="search"], input[data-kxed-column-search]'))
}

function headerLabelMap(table: HTMLTableElement): Map<number, string> {
  const labels = new Map<number, string>()
  const rows = headerDataRows(table)
  const grid = buildLogicalGrid(rows)
  for (const [cell, span] of grid.entries()) {
    if (span.colEnd - span.colStart !== 1) continue
    const clone = cell.cloneNode(true) as HTMLElement
    clone.querySelectorAll('.kxed-sort-index, .kxed-sr-only, [data-kxed-col-resize]').forEach((n) => n.remove())
    const text = (clone.textContent || '').trim()
    if (text) labels.set(span.colStart, text)
  }
  return labels
}

function measureCellIntrinsicWidth(cell: HTMLElement): number {
  const style = window.getComputedStyle(cell)
  const handleExtra = cell.querySelector('[data-kxed-col-resize]') ? 16 : 8
  const extras = (Number.parseFloat(style.paddingLeft) || 0) + (Number.parseFloat(style.paddingRight) || 0) + (Number.parseFloat(style.borderLeftWidth) || 0) + (Number.parseFloat(style.borderRightWidth) || 0) + handleExtra
  const nodes = Array.from(cell.childNodes).filter((node) => {
    if (node instanceof Element && node.matches('[data-kxed-col-resize]')) return false
    return node.nodeType === Node.ELEMENT_NODE || Boolean(node.textContent?.trim())
  })
  if (nodes.length === 0) return MIN_COL_WIDTH
  const range = document.createRange()
  range.setStartBefore(nodes[0])
  range.setEndAfter(nodes[nodes.length - 1])
  const contentWidth = range.getBoundingClientRect().width
  return Math.ceil(contentWidth + extras)
}

export function measureAutoFitWidth(table: HTMLTableElement, th: HTMLElement): number {
  const headGrid = buildLogicalGrid(headerDataRows(table))
  const span = headGrid.get(th)
  const colIndex = span ? span.colStart : th.parentElement ? Array.from(th.parentElement.children).indexOf(th) : -1
  if (colIndex < 0) return MIN_COL_WIDTH
  let maxWidth = measureCellIntrinsicWidth(th)
  const sections = [...Array.from(table.tBodies), ...(table.tFoot ? [table.tFoot] : [])]
  for (const section of sections) {
    for (let i = 0; i < section.rows.length; i += 1) {
      const tr = section.rows[i]
      if (tr.classList.contains('kxed-table-group-header') || tr.classList.contains('kxed-table-expanded-row')) continue
      const cell = tr.cells[colIndex]
      if (cell) maxWidth = Math.max(maxWidth, measureCellIntrinsicWidth(cell))
    }
  }
  return Math.min(MAX_AUTOFIT_WIDTH, Math.max(MIN_COL_WIDTH, maxWidth))
}

function extractPrimaryCellText(cell: HTMLElement): string {
  const attr = cell.getAttribute('data-numeric-value')
  if (attr !== null && attr.trim() !== '') return attr.trim()
  let out = ''
  for (const node of Array.from(cell.childNodes)) {
    if (node instanceof Element && node.matches('.kxed-table-description, .kxed-sr-only, button, [data-kxed-copy], [data-livecell-copy]')) continue
    const piece = (node.textContent || '').trim()
    if (!piece) continue
    out = out ? `${out} ${piece}` : piece
  }
  return out
}

function parseNumericCell(raw: string): { value: number; decimals: number } | null {
  let text = raw.trim().replace(/\u2212/g, '-')
  if (!text) return null
  let negative = false
  if (text.startsWith('(') && text.endsWith(')')) {
    negative = true
    text = text.slice(1, -1).trim()
  }
  text = text.replace(/^(?:R\$|US\$|HK\$|NT\$|[¥￥$€£])\s*/, '').trim()
  if (text.startsWith('-')) {
    negative = !negative
    text = text.slice(1).trim()
  }
  if (/^\d{1,3}(?:\.\d{3})+,\d+$/.test(text)) {
    text = text.replace(/\./g, '').replace(',', '.')
  } else if (/^\d{1,3}(?:,\d{3})+(?:\.\d+)?$/.test(text)) {
    text = text.replace(/,/g, '')
  }
  if (!/^\d+(?:\.\d+)?$/.test(text)) return null
  const num = Number(text)
  if (!Number.isFinite(num)) return null
  const dot = text.indexOf('.')
  const decimals = dot >= 0 ? Math.min(4, text.length - dot - 1) : 0
  return { value: negative ? -num : num, decimals }
}

function findStatsTarget(table: HTMLTableElement): HTMLElement | null {
  const wrap = table.closest('.kxed-table-wrap')
  const inWrap = wrap?.querySelector<HTMLElement>('[data-kxed-selection-stats]')
  if (inWrap) return inWrap
  const inParent = table.parentElement?.querySelector<HTMLElement>('[data-kxed-selection-stats]')
  if (inParent) return inParent
  const key = tableStorageKey(table)
  if (!key) return null
  const escaped = typeof CSS !== 'undefined' && typeof CSS.escape === 'function' ? CSS.escape(key) : key.replace(/["\\]/g, '\\$&')
  return document.querySelector<HTMLElement>(`[data-kxed-selection-stats="${escaped}"]`)
}

function formatNumber(sum: number, decimals: number): string {
  const normalized = Math.round(sum * 1e6) / 1e6
  return normalized.toLocaleString(undefined, {
    minimumFractionDigits: decimals,
    maximumFractionDigits: Math.max(decimals, 2),
  })
}

function clearStatsTarget(target: HTMLElement) {
  if (target.textContent !== '') target.textContent = ''
  if (target.hasAttribute('data-selected-count')) target.removeAttribute('data-selected-count')
}

export function updateSelectionStats(table: HTMLTableElement) {
  const target = findStatsTarget(table)
  if (!target) return
  // 无选中控件或没有任何勾选/aria-selected 行时提前退出，避免每次 morph.updated 全量扫描 tbody.rows。
  if (typeof table.querySelector === 'function' && table.querySelector('tbody tr[aria-selected="true"], tbody input[type="checkbox"]:checked') === null) {
    clearStatsTarget(target)
    return
  }
  const selectedRows: HTMLTableRowElement[] = []
  for (const tbody of Array.from(table.tBodies)) {
    for (let i = 0; i < tbody.rows.length; i += 1) {
      const row = tbody.rows[i]
      if (row.getAttribute('aria-selected') === 'true' || row.querySelector('input[type="checkbox"]:checked') !== null) {
        selectedRows.push(row)
      }
    }
  }
  if (selectedRows.length === 0) {
    clearStatsTarget(target)
    return
  }
  const labels = headerLabelMap(table)
  const sums = new Map<number, { label: string; sum: number; decimals: number }>()
  for (const row of selectedRows) {
    for (let colIdx = 0; colIdx < row.cells.length; colIdx += 1) {
      const cell = row.cells[colIdx]
      if (!cell.matches('.kxed-table-number, [data-numeric="true"]')) continue
      const parsed = parseNumericCell(extractPrimaryCellText(cell))
      if (!parsed) continue
      const existing = sums.get(colIdx)
      if (existing) {
        existing.sum += parsed.value
        existing.decimals = Math.max(existing.decimals, parsed.decimals)
      } else {
        sums.set(colIdx, { label: labels.get(colIdx) || '', sum: parsed.value, decimals: parsed.decimals })
      }
    }
  }
  const hasActionBar = table.closest('.kxed-table-wrap')?.querySelector('.kxed-action-bar') !== null
  if (sums.size === 0 && hasActionBar) {
    clearStatsTarget(target)
    return
  }
  const isZh = (document.documentElement.lang || '').toLowerCase().startsWith('zh')
  // 先写进离屏容器再比对：aria-live 区域内容没变就不动，读屏器不会重复播报。
  const next = document.createElement('div')
  const countSpan = document.createElement('span')
  countSpan.setAttribute('data-kxed-stats-count', '')
  const countStrong = document.createElement('strong')
  countStrong.textContent = String(selectedRows.length)
  if (isZh) {
    countSpan.append('已选 ', countStrong, ' 行')
  } else {
    countSpan.append(countStrong, ' selected')
  }
  next.append(countSpan)
  for (const [colIdx, entry] of sums.entries()) {
    const sumSpan = document.createElement('span')
    sumSpan.setAttribute('data-kxed-stats-sum', String(colIdx))
    const valueStrong = document.createElement('strong')
    valueStrong.textContent = formatNumber(entry.sum, entry.decimals)
    const prefix = isZh ? (entry.label ? `${entry.label}合计：` : '合计：') : entry.label ? `${entry.label} sum: ` : 'Sum: '
    sumSpan.append(prefix, valueStrong)
    next.append(sumSpan)
  }
  target.setAttribute('data-selected-count', String(selectedRows.length))
  if (target.innerHTML !== next.innerHTML) target.replaceChildren(...Array.from(next.childNodes))
}
