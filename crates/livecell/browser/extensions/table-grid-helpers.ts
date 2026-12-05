export const MIN_COL_WIDTH = 72
const MAX_AUTOFIT_WIDTH = 640
const STORAGE_PREFIX = 'kxed:table-col-widths:'
const FORBIDDEN_KEYS = new Set(['__proto__', 'constructor', 'prototype'])

export function tableStorageKey(table: Element): string | null {
  return table.getAttribute('data-livecell-key') || table.closest('[data-livecell-key]')?.getAttribute('data-livecell-key') || table.id || null
}

function readWidths(storageKey: string): Record<string, number> {
  const out = Object.create(null) as Record<string, number>
  try {
    const raw = window.localStorage.getItem(`${STORAGE_PREFIX}${storageKey}`)
    if (!raw) return out
    const parsed: unknown = JSON.parse(raw)
    if (!parsed || typeof parsed !== 'object' || Array.isArray(parsed)) return out
    for (const [key, value] of Object.entries(parsed as Record<string, unknown>)) {
      if (FORBIDDEN_KEYS.has(key)) continue
      if (typeof value === 'number' && Number.isFinite(value) && value >= MIN_COL_WIDTH) {
        out[key] = Math.round(value)
      }
    }
  } catch {
    return out
  }
  return out
}

export function saveColumnWidth(table: Element, colKey: string, width: number) {
  if (!colKey || FORBIDDEN_KEYS.has(colKey)) return
  const key = tableStorageKey(table)
  if (!key) return
  const widths = readWidths(key)
  widths[colKey] = Math.max(MIN_COL_WIDTH, Math.round(width))
  try {
    window.localStorage.setItem(`${STORAGE_PREFIX}${key}`, JSON.stringify(widths))
  } catch {
    // 隐私模式或配额满时静默忽略持久化失败。
  }
}

export function applyColumnWidth(table: HTMLTableElement, th: HTMLElement, width: number) {
  const clamped = Math.max(MIN_COL_WIDTH, Math.round(width))
  const px = `${clamped}px`
  th.style.width = px
  th.style.minWidth = px
  const row = th.parentElement
  if (!row) return
  const colIndex = Array.from(row.children).indexOf(th)
  if (colIndex < 0) return
  const cols = table.querySelectorAll('colgroup > col')
  const col = cols[colIndex]
  if (col instanceof HTMLElement) col.style.width = px
}

export function restoreTableWidths(table: HTMLTableElement) {
  const key = tableStorageKey(table)
  if (!key) return
  const widths = readWidths(key)
  const handles = table.querySelectorAll<HTMLElement>('th [data-kxed-col-resize]')
  for (let i = 0; i < handles.length; i += 1) {
    const handle = handles[i]
    const th = handle.closest('th')
    const colKey = handle.getAttribute('data-kxed-col-resize') || ''
    if (!th || !colKey || !Object.hasOwn(widths, colKey)) continue
    applyColumnWidth(table, th, widths[colKey])
  }
}

function measureCellIntrinsicWidth(cell: HTMLElement): number {
  const style = window.getComputedStyle(cell)
  const extras = (Number.parseFloat(style.paddingLeft) || 0) + (Number.parseFloat(style.paddingRight) || 0) + (Number.parseFloat(style.borderLeftWidth) || 0) + (Number.parseFloat(style.borderRightWidth) || 0) + 8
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
  const row = th.parentElement
  if (!row) return MIN_COL_WIDTH
  const colIndex = Array.from(row.children).indexOf(th)
  if (colIndex < 0) return MIN_COL_WIDTH
  let maxWidth = measureCellIntrinsicWidth(th)
  const sections = [...Array.from(table.tBodies), ...(table.tFoot ? [table.tFoot] : [])]
  for (const section of sections) {
    for (let i = 0; i < section.rows.length; i += 1) {
      const cell = section.rows[i].cells[colIndex]
      if (cell) maxWidth = Math.max(maxWidth, measureCellIntrinsicWidth(cell))
    }
  }
  return Math.min(MAX_AUTOFIT_WIDTH, Math.max(MIN_COL_WIDTH, maxWidth))
}

function parseNumericCell(text: string): { value: number; decimals: number } | null {
  const cleaned = text.replace(/[\s,¥￥$€£+]/g, '')
  if (!/^-?\d+(?:\.\d+)?$/.test(cleaned)) return null
  const value = Number(cleaned)
  if (!Number.isFinite(value)) return null
  const dot = cleaned.indexOf('.')
  const decimals = dot >= 0 ? Math.min(4, cleaned.length - dot - 1) : 0
  return { value, decimals }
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

export function updateSelectionStats(table: HTMLTableElement) {
  const target = findStatsTarget(table)
  if (!target) return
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
    target.textContent = ''
    target.removeAttribute('data-selected-count')
    return
  }
  const headRows = table.tHead?.rows
  const headerRow = headRows && headRows.length > 0 ? headRows[headRows.length - 1] : null
  const sums = new Map<number, { label: string; sum: number; decimals: number }>()
  for (const row of selectedRows) {
    for (let colIdx = 0; colIdx < row.cells.length; colIdx += 1) {
      const cell = row.cells[colIdx]
      if (!cell.matches('.kxed-table-number, [data-numeric="true"]')) continue
      const parsed = parseNumericCell(cell.textContent ?? '')
      if (!parsed) continue
      const existing = sums.get(colIdx)
      if (existing) {
        existing.sum += parsed.value
        existing.decimals = Math.max(existing.decimals, parsed.decimals)
      } else {
        const label = headerRow?.cells[colIdx]?.textContent?.trim() || ''
        sums.set(colIdx, { label, sum: parsed.value, decimals: parsed.decimals })
      }
    }
  }
  const isZh = (document.documentElement.lang || '').toLowerCase().startsWith('zh')
  target.setAttribute('data-selected-count', String(selectedRows.length))
  target.textContent = ''
  const countSpan = document.createElement('span')
  countSpan.setAttribute('data-kxed-stats-count', '')
  const countStrong = document.createElement('strong')
  countStrong.textContent = String(selectedRows.length)
  if (isZh) {
    countSpan.append('已选 ', countStrong, ' 行')
  } else {
    countSpan.append(countStrong, ' selected')
  }
  target.append(countSpan)
  for (const [colIdx, entry] of sums.entries()) {
    const sumSpan = document.createElement('span')
    sumSpan.setAttribute('data-kxed-stats-sum', String(colIdx))
    const valueStrong = document.createElement('strong')
    valueStrong.textContent = formatNumber(entry.sum, entry.decimals)
    const prefix = isZh ? (entry.label ? `${entry.label}合计：` : '合计：') : entry.label ? `${entry.label} sum: ` : 'Sum: '
    sumSpan.append(prefix, valueStrong)
    target.append(sumSpan)
  }
}
