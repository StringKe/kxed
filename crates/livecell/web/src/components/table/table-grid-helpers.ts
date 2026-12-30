import { isRtl } from '#runtime/dom/direction'
import { FORBIDDEN_KEYS } from '#runtime/protocol/json'

export const MIN_COL_WIDTH = 72
const MAX_AUTOFIT_WIDTH = 640
const STORAGE_PREFIX = 'kxed:table-col-widths:'
// 按 storageKey 内存缓存已解析列宽，避免每次 morph.updated 重复读 localStorage 与 JSON.parse。raw 是缓存对应的存储原文。
const widthsCache = new Map<string, { raw: string | null; widths: Record<string, number> }>()
// 没有「重置」入口的表格不写存储，拖过的列宽只留在内存里供局部更新后恢复，刷新页面即回到声明宽度。
const sessionWidths = new Map<string, Record<string, number>>()
let cachedStorage: Storage | null = null
// 浏览器改写前表头（或它引用的宽度变量）与 col 的宽度。px 是最近一次写上去的值，对不上说明局部更新换过声明，要重新记。
const declaredWidths = new WeakMap<HTMLElement, { px: string; width: string; minWidth: string; col: string }>()
// 已按数据行量过最小宽度的表头，局部更新时不再量。
const flooredHeaders = new WeakSet<HTMLElement>()
const SPANNING_ROWS = ['kxed-table-group-header', 'kxed-table-expanded-row']

function getLocalStorage() {
  try {
    return typeof window !== 'undefined' ? (window.localStorage ?? null) : null
  } catch {
    return null
  }
}

function syncCacheStorage() {
  const storage = getLocalStorage()
  if (storage !== cachedStorage) {
    widthsCache.clear()
    cachedStorage = storage
  }
  return storage
}

export function tableStorageKey(table: Element) {
  return table.getAttribute('data-livecell-key') || table.closest('[data-livecell-key]')?.getAttribute('data-livecell-key') || table.id || null
}

function storedText(storageKey: string) {
  try {
    return syncCacheStorage()?.getItem(`${STORAGE_PREFIX}${storageKey}`) ?? null
  } catch {
    return null
  }
}

// recheck 用在写入前与收到 storage 事件时：存储原文变了说明别的标签页改过，以存储为准；没变就沿用缓存，写不进存储时内存里的列宽才不会丢。
function readWidths(storageKey: string, recheck = false) {
  syncCacheStorage()
  const cached = widthsCache.get(storageKey)
  if (cached && !recheck) return cached.widths
  const raw = storedText(storageKey)
  if (cached?.raw === raw) return cached.widths
  const widths = parseWidths(raw)
  widthsCache.set(storageKey, { raw, widths })
  return widths
}

function parseWidths(raw: string | null) {
  const out = Object.create(null) as Record<string, number>
  try {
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
    // 内容损坏按没有已存列宽处理。
  }
  return out
}

// 认的是服务端渲染的按钮在不在，不看它可不可见：窄屏卡片只用 CSS 藏起列设置，仍是同一张有面板的表。
function hasReset(table: Element, key: string) {
  return Array.from(table.closest('.kxed-table-wrap')?.querySelectorAll('button[data-kxed-columns-reset]') ?? []).some((button) => tableStorageKey(button) === key)
}

function tableWidths(table: Element, key: string, recheck = false) {
  return hasReset(table, key) ? readWidths(key, recheck) : (sessionWidths.get(key) ?? (Object.create(null) as Record<string, number>))
}

export function saveColumnWidth(table: Element, colKey: string, width: number) {
  if (!colKey || FORBIDDEN_KEYS.has(colKey)) return
  const key = tableStorageKey(table)
  if (!key) return
  const widths = tableWidths(table, key, true)
  widths[colKey] = Math.max(MIN_COL_WIDTH, Math.round(width))
  if (!hasReset(table, key)) {
    sessionWidths.set(key, widths)
    return
  }
  try {
    syncCacheStorage()?.setItem(`${STORAGE_PREFIX}${key}`, JSON.stringify(widths))
  } catch {
    // 隐私模式或配额满时静默忽略持久化失败。
  }
  widthsCache.set(key, { raw: storedText(key), widths })
  syncColumnResets()
}

const WIDTH_PROPERTY = /^var\((--kxed-col-[\w-]+),/

// 声明了宽度的列，表头与每行单元格都读表上的同一个变量，调宽改变量；没声明的列只改表头。
function headerWidth(table: HTMLTableElement, th: HTMLElement) {
  const property = WIDTH_PROPERTY.exec(th.style.width)?.[1]
  return property ? table.style.getPropertyValue(property).trim() : th.style.width
}

function setHeaderWidth(table: HTMLTableElement, th: HTMLElement, width: string) {
  const property = WIDTH_PROPERTY.exec(th.style.width)?.[1]
  if (property) table.style.setProperty(property, width)
  else th.style.width = width
}

function columnElement(table: HTMLTableElement, th: HTMLElement) {
  const index = Array.from(th.parentElement?.children ?? []).indexOf(th)
  const col = index < 0 ? null : table.querySelectorAll('colgroup > col')[index]
  return col instanceof HTMLElement ? col : null
}

function columnIndex(table: HTMLTableElement, th: HTMLElement) {
  const span = buildLogicalGrid(headerDataRows(table)).get(th)
  return span ? span.colStart : Array.from(th.parentElement?.children ?? []).indexOf(th)
}

// 单元格的最小宽度（列声明的 min-width，截断列由样式表给）会把整列撑住，调到更窄也不生效。同列各行一致，读第一行；还没有数据行时等行出来再量。
function columnFloor(table: HTMLTableElement, th: HTMLElement) {
  const index = columnIndex(table, th)
  for (const row of table.tBodies[0]?.rows ?? []) {
    const cell = row.cells[index]
    if (!cell || cell.colSpan > 1 || SPANNING_ROWS.some((name) => row.classList.contains(name))) continue
    flooredHeaders.add(th)
    return Math.max(MIN_COL_WIDTH, Math.ceil(Number.parseFloat(window.getComputedStyle(cell).minWidth) || 0))
  }
  return MIN_COL_WIDTH
}

/** 返回实际用上的宽度，要保存的是这个值。 */
export function applyColumnWidth(table: HTMLTableElement, th: HTMLElement, width: number) {
  const clamped = Math.max(columnFloor(table, th), Math.round(width))
  const px = `${clamped}px`
  const col = columnElement(table, th)
  const known = declaredWidths.get(th)
  const colWidth = col?.style.width ?? ''
  const current = headerWidth(table, th)
  const { minWidth } = th.style
  declaredWidths.set(th, {
    px,
    width: current === known?.px ? known.width : current,
    minWidth: minWidth === known?.px ? known.minWidth : minWidth,
    col: colWidth === known?.px ? known.col : colWidth,
  })
  if (current !== px) setHeaderWidth(table, th, px)
  if (th.style.minWidth !== px) th.style.minWidth = px
  th.querySelector('[data-kxed-col-resize]')?.setAttribute('aria-valuenow', String(clamped))
  if (col && col.style.width !== px) col.style.width = px
  return clamped
}

/** 「重置」按钮所属的表格：删掉已存列宽，表头回到服务端声明的宽度。返回动过的表格。 */
export function clearColumnWidths(button: Element) {
  const key = tableStorageKey(button)
  if (!key) return []
  try {
    syncCacheStorage()?.removeItem(`${STORAGE_PREFIX}${key}`)
  } catch {
    // 存储不可用时只清内存里的列宽。
  }
  // 留一个空记录而不是删缓存：存储读得到却删不掉时，旧列宽不会再读回来。
  widthsCache.set(key, { raw: storedText(key), widths: Object.create(null) as Record<string, number> })
  return reapplyWidths([key])
}

/** 别的标签页改了已存列宽（key 为 null 是整个存储被清空）：缓存以存储为准，页面上的表格跟着变。返回动过的表格。 */
export function followStoredWidths(storageKey: string | null) {
  const keys = Array.from(widthsCache.keys()).filter((key) => storageKey === null || storageKey === `${STORAGE_PREFIX}${key}`)
  for (const key of keys) readWidths(key, true)
  return reapplyWidths(keys)
}

// 有已存列宽的列套用存储的值，其余的列回到服务端声明的宽度。
function reapplyWidths(keys: string[]) {
  const tables = Array.from(document.querySelectorAll('table')).filter((table) => {
    const key = tableStorageKey(table)
    return key !== null && keys.includes(key) && hasReset(table, key)
  })
  for (const table of tables) {
    restoreTableWidths(table)
    const widths = readWidths(tableStorageKey(table) ?? '')
    table.querySelectorAll<HTMLElement>('th [data-kxed-col-resize]').forEach((handle) => {
      if (Object.hasOwn(widths, handle.getAttribute('data-kxed-col-resize') ?? '')) return
      handle.removeAttribute('aria-valuenow')
      const th = handle.closest('th')
      const declared = th && declaredWidths.get(th)
      if (!declared) return
      declaredWidths.delete(th)
      if (headerWidth(table, th) === declared.px) setHeaderWidth(table, th, declared.width)
      if (th.style.minWidth === declared.px) th.style.minWidth = declared.minWidth
      const col = columnElement(table, th)
      if (col?.style.width === declared.px) col.style.width = declared.col
    })
    syncResizeValues(table)
  }
  syncColumnResets()
  return tables
}

/** 列宽只存在浏览器里，服务端只按列显示决定「重置」是否置灰；有已存列宽时这里把按钮放开。 */
export function syncColumnResets() {
  document.querySelectorAll<HTMLButtonElement>('button[data-kxed-columns-reset]').forEach((button) => {
    const key = tableStorageKey(button)
    // 服务端只在列显示不是默认时才写更新目标。
    const disabled = !button.hasAttribute('data-livecell-update') && (!key || Object.keys(readWidths(key)).length === 0)
    if (button.disabled !== disabled) button.disabled = disabled
  })
}

// 键盘调宽：左右键各 16px，Shift 为 48px，RTL 下方向取反；返回是否处理了该键。
export function resizeColumnByKey(event: KeyboardEvent, resizer: HTMLElement) {
  const th = resizer.closest('th')
  const table = th?.closest('table')
  if (!th || !(table instanceof HTMLTableElement)) return false
  const rtl = isRtl(table)
  const step = (event.shiftKey ? 48 : 16) * ((event.key === 'ArrowRight') !== rtl ? 1 : -1)
  event.preventDefault()
  const width = applyColumnWidth(table, th, th.getBoundingClientRect().width + step)
  saveColumnWidth(table, resizer.getAttribute('data-kxed-col-resize') ?? '', width)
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
  const widths = tableWidths(table, key)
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
    const colKey = handle.getAttribute('data-kxed-col-resize') ?? ''
    if (!th || !colKey || !Object.hasOwn(widths, colKey)) continue
    const px = `${widths[colKey]}px`
    if (flooredHeaders.has(th) && headerWidth(table, th) === px && th.style.minWidth === px) continue
    // 夹取后的值记回内存，下次写存储时一并更正。
    widths[colKey] = applyColumnWidth(table, th, widths[colKey])
  }
}

export function buildLogicalGrid(rows: Iterable<HTMLTableRowElement>) {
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

export function headerDataRows(table: HTMLTableElement) {
  const tHead = table.tHead
  if (!tHead) return []
  return Array.from(tHead.rows).filter((tr) => !tr.classList.contains('kxed-table-search-row') && !tr.querySelector('input[type="search"], input[data-kxed-column-search]'))
}

function measureCellIntrinsicWidth(cell: HTMLElement) {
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
  // 按列宽截断的取值量到的只是当前可见宽度，补上被省略的部分才能自适应到全文。
  const cut = cell.querySelector('.kxed-table-truncate-text')
  const hidden = cut ? cut.scrollWidth - cut.clientWidth : 0
  return Math.ceil(range.getBoundingClientRect().width + hidden + extras)
}

export function measureAutoFitWidth(table: HTMLTableElement, th: HTMLElement) {
  const colIndex = columnIndex(table, th)
  if (colIndex < 0) return MIN_COL_WIDTH
  let maxWidth = measureCellIntrinsicWidth(th)
  const sections = [...Array.from(table.tBodies), ...(table.tFoot ? [table.tFoot] : [])]
  for (const section of sections) {
    for (let i = 0; i < section.rows.length; i += 1) {
      const tr = section.rows[i]
      if (SPANNING_ROWS.some((name) => tr.classList.contains(name))) continue
      const cell = tr.cells[colIndex]
      if (cell) maxWidth = Math.max(maxWidth, measureCellIntrinsicWidth(cell))
    }
  }
  return Math.min(MAX_AUTOFIT_WIDTH, Math.max(MIN_COL_WIDTH, maxWidth))
}
