import { announce } from '#runtime/ui/announce'
import { buildLogicalGrid, headerDataRows, tableStorageKey } from './table-grid-helpers'

function headerLabelMap(table: HTMLTableElement) {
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

function extractPrimaryCellText(cell: HTMLElement) {
  const attr = cell.getAttribute('data-numeric-value')
  if (attr !== null && attr.trim() !== '') return attr.trim()
  let out = ''
  for (const node of Array.from(cell.childNodes)) {
    if (node instanceof Element && node.matches('.kxed-table-description, .kxed-sr-only, button, [data-kxed-copy], [data-livecell-copy]')) continue
    const piece = (node.textContent ?? '').trim()
    if (!piece) continue
    out = out ? `${out} ${piece}` : piece
  }
  return out
}

function parseNumericCell(raw: string) {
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

function findStatsTarget(table: HTMLTableElement) {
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

function formatNumber(sum: number, decimals: number) {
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

const ROW_SELECTED = 'input[data-kxed-row-select]:checked'

export function updateSelectionStats(table: HTMLTableElement) {
  const target = findStatsTarget(table)
  if (!target) return
  // 只认行的选择状态：开关列等单元格里的勾选框不算选中。没有选中行时提前退出，避免每次 morph.updated 全量扫描 tbody.rows。
  if (typeof table.querySelector === 'function' && table.querySelector(`tbody tr[aria-selected="true"], tbody ${ROW_SELECTED}`) === null) {
    clearStatsTarget(target)
    return
  }
  const selectedRows: HTMLTableRowElement[] = []
  for (const tbody of Array.from(table.tBodies)) {
    for (let i = 0; i < tbody.rows.length; i += 1) {
      const row = tbody.rows[i]
      if (row.getAttribute('aria-selected') === 'true' || row.querySelector(ROW_SELECTED) !== null) {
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
      // data-numeric="false" 用于排序号这类相加没有意义的数值列。
      if (!cell.matches('.kxed-table-number:not([data-numeric="false"]), [data-numeric="true"]')) continue
      const parsed = parseNumericCell(extractPrimaryCellText(cell))
      if (!parsed) continue
      const existing = sums.get(colIdx)
      if (existing) {
        existing.sum += parsed.value
        existing.decimals = Math.max(existing.decimals, parsed.decimals)
      } else {
        sums.set(colIdx, { label: labels.get(colIdx) ?? '', sum: parsed.value, decimals: parsed.decimals })
      }
    }
  }
  // 已选条数由批量操作条显示，这里只写合计。
  if (sums.size === 0) {
    clearStatsTarget(target)
    return
  }
  const isZh = (document.documentElement.lang || '').toLowerCase().startsWith('zh')
  // 先写进离屏容器再比对：内容没变就不动，也不重复播报。
  const next = document.createElement('div')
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
  if (target.innerHTML === next.innerHTML) return
  target.replaceChildren(...Array.from(next.childNodes))
  announce(Array.from(target.children, (sum) => sum.textContent).join(' '))
}
