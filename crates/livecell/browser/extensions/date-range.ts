import { carrierWasSet, needsCarrierSync } from '../dom/field-write'
import type { KxedBrowser, KxedPlugin } from './hooks'

// RangePicker 的起止文本框与自定义区间月历浮层交互：支持纯前端翻月、两次点选自动排序起止日期、区间高亮及单端禁用，最终把 `start/end` 写进隐藏载体派发 input/change。
const PART = 'input[data-kxed-range-part]'
const CARRIER = 'input[data-kxed-carrier]'
const ISO_DATE = /^\d{4}-\d{2}-\d{2}$/
const DEFAULT_MONTHS = ['January', 'February', 'March', 'April', 'May', 'June', 'July', 'August', 'September', 'October', 'November', 'December']

function closePicker(root: HTMLElement) {
  const alpine = typeof window !== 'undefined' ? (window.Alpine as { $data?: (element: Element) => { open?: unknown } | undefined } | undefined) : undefined
  const scope = alpine?.$data?.(root)
  if (scope && typeof scope.open === 'boolean') scope.open = false
}

function hasRangeError(root: HTMLElement, start: HTMLInputElement, end: HTMLInputElement, carrier: HTMLInputElement | null, startVal: string, endVal: string): boolean {
  if (!ISO_DATE.test(startVal) || !ISO_DATE.test(endVal) || startVal > endVal) return true
  const min = root.dataset.kxedRangeMin || ''
  const max = root.dataset.kxedRangeMax || ''
  if (min && (startVal < min || endVal < min)) return true
  if (max && (startVal > max || endVal > max)) return true
  if (start.getAttribute('aria-invalid') === 'true' || end.getAttribute('aria-invalid') === 'true' || carrier?.getAttribute('aria-invalid') === 'true') return true
  return typeof root.closest === 'function' && root.closest('[data-livecell-invalid="true"]') !== null
}

export function joinRange(start: string, end: string): string {
  const left = start.trim()
  const right = end.trim()
  return left || right ? `${left}/${right}` : ''
}

// 规范 ISO 日期的字典序就是时间序，空串表示这一侧没有约束。
export function laterBound(left: string, right: string): string {
  if (!left || !right) return left || right
  return left > right ? left : right
}

export function earlierBound(left: string, right: string): string {
  if (!left || !right) return left || right
  return left < right ? left : right
}

export function shiftYearMonth(ym: string, delta: number): { year: number; month: number; key: string } {
  const [rawY, rawM] = ym.split('-').map(Number)
  const baseYear = Number.isInteger(rawY) && rawY >= 1 && rawY <= 9999 ? rawY : new Date().getUTCFullYear()
  const baseMonth = Number.isInteger(rawM) && rawM >= 1 && rawM <= 12 ? rawM : new Date().getUTCMonth() + 1
  const ordinal = Math.max(12, Math.min(9999 * 12 + 11, baseYear * 12 + (baseMonth - 1) + delta))
  const year = Math.floor(ordinal / 12)
  const month = (ordinal % 12) + 1
  return { year, month, key: `${String(year).padStart(4, '0')}-${String(month).padStart(2, '0')}` }
}

export function monthDays(year: number, month: number, firstColumn = 1): Array<string | null> {
  const total = new Date(Date.UTC(year, month, 0)).getUTCDate()
  const firstWeekday = new Date(Date.UTC(year, month - 1, 1)).getUTCDay()
  const lead = (firstWeekday + 7 - (firstColumn % 7)) % 7
  const cells: Array<string | null> = Array.from({ length: lead }, () => null)
  const ym = `${String(year).padStart(4, '0')}-${String(month).padStart(2, '0')}`
  for (let day = 1; day <= total; day += 1) cells.push(`${ym}-${String(day).padStart(2, '0')}`)
  while (cells.length % 7 !== 0) cells.push(null)
  return cells
}

// 两次点选区间状态机：首点设为起点并清空终点，次点按先后自动排序；单端禁用时只改另一端。
export function pickRangeDate(state: { start: string; end: string; picking: boolean; disableStart: boolean; disableEnd: boolean }, iso: string): { start: string; end: string; picking: boolean } | null {
  if (state.disableStart && state.disableEnd) return null
  if (state.disableStart) {
    if (state.start && iso < state.start) return null
    return { start: state.start, end: iso, picking: false }
  }
  if (state.disableEnd) {
    if (state.end && iso > state.end) return null
    return { start: iso, end: state.end, picking: false }
  }
  if (!state.picking || !state.start) return { start: iso, end: '', picking: true }
  return iso < state.start ? { start: iso, end: state.start, picking: false } : { start: state.start, end: iso, picking: false }
}

function readParts(root: HTMLElement) {
  const parts = Array.from(root.querySelectorAll<HTMLInputElement>(PART))
  return {
    start: parts.find((part) => part.dataset.kxedRangePart === 'start') || null,
    end: parts.find((part) => part.dataset.kxedRangePart === 'end') || null,
    carrier: root.querySelector<HTMLInputElement>(CARRIER),
  }
}

function writeCarrier(carrier: HTMLInputElement | null, value: string, emitChange: boolean) {
  if (!carrier) return
  if (carrier.value !== value) {
    carrier.value = value
    carrier.dispatchEvent(new Event('input', { bubbles: true }))
  }
  if (emitChange) carrier.dispatchEvent(new Event('change', { bubbles: true }))
}

const programmaticParts = new WeakSet<HTMLInputElement>()

function hasLiveModel(input: HTMLInputElement): boolean {
  return !input.disabled && !input.readOnly && Boolean(input.dataset.livecellModel)
}

function writeDualParts(start: HTMLInputElement, end: HTMLInputElement, nextStart: string, nextEnd: string, emitInput: boolean, emitChange: boolean, forceSync = false) {
  for (const [input, next] of [
    [start, nextStart],
    [end, nextEnd],
  ] as const) {
    const changed = input.value !== next
    if (changed) input.value = next
    const sync = !input.disabled && !input.readOnly && (changed || forceSync)
    if (emitInput && sync) {
      programmaticParts.add(input)
      input.dispatchEvent(new Event('input', { bubbles: true }))
    }
    if (emitChange && sync) {
      programmaticParts.add(input)
      input.dispatchEvent(new Event('change', { bubbles: true }))
    }
  }
}

// 双键模式下起止框各自绑定 livecell-model，若分两次事件提交，面板模式会在第一端触发 navigate 换页丢弃第二端，
// 草稿模式会在 picking 期间被 150ms input debounce 的重渲抹掉选区态。因此 picking 期间只改值，选定/预设/清除时单次 batch 原子提交。
function commitDualRange(start: HTMLInputElement, end: HTMLInputElement, nextStart: string, nextEnd: string, commit: boolean, kxed?: KxedBrowser, forceSync = false) {
  if (commit && typeof kxed?.request?.batch === 'function' && (hasLiveModel(start) || hasLiveModel(end))) {
    writeDualParts(start, end, nextStart, nextEnd, false, false)
    const updates = (
      [
        [start, nextStart],
        [end, nextEnd],
      ] as const
    )
      .filter(([input]) => hasLiveModel(input) && Boolean(input.dataset.livecellModel))
      .map(([input, value]) => ({ path: input.dataset.livecellModel!, value }))
    if (updates.length > 0) void kxed.request.batch({ updates, calls: [] }).catch(() => {})
    return
  }
  writeDualParts(start, end, nextStart, nextEnd, commit, commit, forceSync)
}

export function syncDateRanges(scope: Element) {
  for (const root of scope.querySelectorAll<HTMLElement>('[data-livecell-date-range]')) {
    const { start, end, carrier } = readParts(root)
    if (!start || !end || !carrier || ![start, end].some(needsCarrierSync)) continue
    writeCarrier(carrier, joinRange(start.value, end.value), false)
  }
}

function parseMonthNames(root: HTMLElement): string[] {
  try {
    const parsed = JSON.parse(root.dataset.kxedRangeMonths || '[]')
    if (Array.isArray(parsed) && parsed.length === 12) return parsed.map(String)
  } catch {
    // 缺省或格式非法时回退到英文月份名。
  }
  return DEFAULT_MONTHS
}

function paintDayButton(button: HTMLButtonElement, iso: string, start: string, end: string, min: string, max: string, locked: boolean) {
  const isStart = Boolean(start) && iso === start
  const isEnd = Boolean(end) && iso === end
  const inRange = Boolean(start && end) && iso > start && iso < end
  const blocked = locked || (Boolean(min) && iso < min) || (Boolean(max) && iso > max)
  button.disabled = blocked
  button.setAttribute('aria-selected', isStart || isEnd ? 'true' : 'false')
  if (isStart && isEnd) button.dataset.kxedRangeEdge = 'both'
  else if (isStart) button.dataset.kxedRangeEdge = 'start'
  else if (isEnd) button.dataset.kxedRangeEdge = 'end'
  else delete button.dataset.kxedRangeEdge
  if (inRange) button.dataset.kxedInRange = 'true'
  else delete button.dataset.kxedInRange
}

function refreshHighlights(root: HTMLElement, start: string, end: string, locked: boolean) {
  const min = root.dataset.kxedRangeMin || ''
  const max = root.dataset.kxedRangeMax || ''
  for (const button of Array.from(root.querySelectorAll<HTMLButtonElement>('button[data-kxed-range-date]'))) {
    const iso = button.dataset.kxedRangeDate || ''
    if (iso) paintDayButton(button, iso, start, end, min, max, locked)
  }
}

function renderMonth(root: HTMLElement, ym: string, start: string, end: string, locked: boolean) {
  const { year, month, key } = shiftYearMonth(ym, 0)
  root.dataset.kxedRangeMonth = key
  const titleText = `${parseMonthNames(root)[month - 1]} ${year}`
  const title = root.querySelector<HTMLElement>('[data-kxed-range-title]')
  if (title) title.textContent = titleText
  const grid = root.querySelector<HTMLElement>('.kxed-calendar-grid')
  if (grid) grid.setAttribute('aria-label', titleText)
  const body = root.querySelector<HTMLElement>('[data-kxed-range-body]')
  if (!body || typeof document === 'undefined') return
  const firstColumn = Number(root.dataset.kxedFirstDay || '1') || 1
  const min = root.dataset.kxedRangeMin || ''
  const max = root.dataset.kxedRangeMax || ''
  const cells = monthDays(year, month, firstColumn)
  body.textContent = ''
  for (let rowStart = 0; rowStart < cells.length; rowStart += 7) {
    const tr = document.createElement('tr')
    for (let offset = 0; offset < 7; offset += 1) {
      const td = document.createElement('td')
      td.className = 'kxed-calendar-cell'
      const iso = cells[rowStart + offset]
      if (iso) {
        const button = document.createElement('button')
        button.type = 'button'
        button.className = 'kxed-calendar-day'
        button.dataset.kxedRangeDate = iso
        button.textContent = String(Number(iso.slice(8, 10)))
        paintDayButton(button, iso, start, end, min, max, locked)
        td.append(button)
      }
      tr.append(td)
    }
    body.append(tr)
  }
}

function rangeClick(root: HTMLElement, target: Element, kxed?: KxedBrowser) {
  const { start, end, carrier } = readParts(root)
  const isDual = root.dataset.kxedRangeMode === 'dual'
  if (!start || !end || (!isDual && !carrier)) return
  const locked = (start.disabled && end.disabled) || (start.readOnly && end.readOnly)

  const nav = target.closest<HTMLButtonElement>('button[data-kxed-range-nav]')
  if (nav) {
    if (nav.disabled || locked) return
    const delta = Number(nav.dataset.kxedRangeNav || '0')
    if (!delta) return
    const next = shiftYearMonth(root.dataset.kxedRangeMonth || '', delta)
    renderMonth(root, next.key, start.value.trim(), end.value.trim(), locked)
    return
  }

  const preset = target.closest<HTMLButtonElement>('button[data-kxed-range-preset]')
  if (preset) {
    if (preset.disabled || locked) return
    const [fallbackStart = '', fallbackEnd = ''] = (preset.dataset.kxedRangeValue || '').split('/')
    const nextStart = (preset.dataset.start ?? fallbackStart).trim()
    const nextEnd = (preset.dataset.end ?? fallbackEnd).trim()
    if (!nextStart && !nextEnd) return
    const disableStart = start.disabled || start.readOnly
    const disableEnd = end.disabled || end.readOnly
    const appliedStart = disableStart ? start.value.trim() : nextStart
    const appliedEnd = disableEnd ? end.value.trim() : nextEnd
    delete root.dataset.kxedRangePhase
    commitDualRange(start, end, appliedStart, appliedEnd, true, kxed)
    if (ISO_DATE.test(appliedStart)) renderMonth(root, appliedStart.slice(0, 7), appliedStart, appliedEnd, locked)
    else if (ISO_DATE.test(appliedEnd)) renderMonth(root, appliedEnd.slice(0, 7), appliedStart, appliedEnd, locked)
    else refreshHighlights(root, appliedStart, appliedEnd, locked)
    const joined = joinRange(appliedStart, appliedEnd)
    for (const button of Array.from(root.querySelectorAll<HTMLButtonElement>('button[data-kxed-range-preset]'))) {
      const btnVal = button.dataset.kxedRangeValue || joinRange(button.dataset.start || '', button.dataset.end || '')
      button.setAttribute('aria-pressed', btnVal === joined ? 'true' : 'false')
    }
    writeCarrier(carrier, joined, true)
    if (!hasRangeError(root, start, end, carrier, appliedStart, appliedEnd)) closePicker(root)
    return
  }

  const clear = target.closest<HTMLButtonElement>('button[data-kxed-range-clear]')
  if (clear && (isDual || !root.closest('[data-livecell-page]'))) {
    if (locked) return
    delete root.dataset.kxedRangePhase
    commitDualRange(start, end, '', '', true, kxed)
    refreshHighlights(root, '', '', locked)
    writeCarrier(carrier, '', true)
    return
  }

  const day = target.closest<HTMLButtonElement>('button[data-kxed-range-date]')
  if (!day || day.disabled || locked) return
  const iso = day.dataset.kxedRangeDate || ''
  if (!ISO_DATE.test(iso)) return
  const next = pickRangeDate(
    {
      start: start.value.trim(),
      end: end.value.trim(),
      picking: root.dataset.kxedRangePhase === 'picking',
      disableStart: start.disabled || start.readOnly,
      disableEnd: end.disabled || end.readOnly,
    },
    iso,
  )
  if (!next) return
  if (next.picking) root.dataset.kxedRangePhase = 'picking'
  else delete root.dataset.kxedRangePhase
  const commitParts = isDual ? !next.picking : true
  if (isDual) commitDualRange(start, end, next.start, next.end, commitParts, kxed, !next.picking)
  else writeDualParts(start, end, next.start, next.end, true, true)
  refreshHighlights(root, next.start, next.end, locked)
  writeCarrier(carrier, joinRange(next.start, next.end), true)
  if (!next.picking && !hasRangeError(root, start, end, carrier, next.start, next.end)) closePicker(root)
}

function rangeHover(root: HTMLElement, event: Event) {
  if (root.dataset.kxedRangePhase !== 'picking') return
  const { start, end } = readParts(root)
  if (!start || !end) return
  const locked = (start.disabled && end.disabled) || (start.readOnly && end.readOnly)
  if (locked) return
  const anchor = start.value.trim()
  if (!ISO_DATE.test(anchor)) return
  if (event.type === 'pointerout') {
    const related = (event as PointerEvent).relatedTarget
    if (related instanceof Element && related.closest('[data-kxed-range-body]')) return
    refreshHighlights(root, anchor, end.value.trim(), locked)
    return
  }
  if (!(event.target instanceof Element)) return
  const day = event.target.closest<HTMLButtonElement>('button[data-kxed-range-date]')
  if (!day || day.disabled) return
  const hover = day.dataset.kxedRangeDate || ''
  if (!ISO_DATE.test(hover)) return
  const [previewStart, previewEnd] = hover < anchor ? [hover, anchor] : [anchor, hover]
  refreshHighlights(root, previewStart, previewEnd, locked)
}

function rangeEvent(root: HTMLElement, event: Event, kxed?: KxedBrowser) {
  if (!(event.target instanceof Element)) return
  if (event.type === 'click') return rangeClick(root, event.target, kxed)
  if (event.type === 'pointerover' || event.type === 'pointerout') return rangeHover(root, event)
  if (!event.target.matches(PART)) return
  const partInput = event.target as HTMLInputElement
  if (programmaticParts.has(partInput)) {
    programmaticParts.delete(partInput)
    return
  }
  if (event.type === 'change' && carrierWasSet(partInput)) return
  const { start, end, carrier } = readParts(root)
  const isDual = root.dataset.kxedRangeMode === 'dual'
  if (!start || !end || (!isDual && !carrier)) return
  const locked = (start.disabled && end.disabled) || (start.readOnly && end.readOnly)
  delete root.dataset.kxedRangePhase
  const startVal = start.value.trim()
  const endVal = end.value.trim()
  if (ISO_DATE.test(startVal) && event.target === start) renderMonth(root, startVal.slice(0, 7), startVal, endVal, locked)
  else if (ISO_DATE.test(endVal) && event.target === end) renderMonth(root, endVal.slice(0, 7), startVal, endVal, locked)
  else refreshHighlights(root, startVal, endVal, locked)
  writeCarrier(carrier, joinRange(startVal, endVal), event.type === 'change')
}

export const dateRangePlugin: KxedPlugin = {
  name: 'kxed:date-range',
  setup(kxed) {
    return kxed.directive('date-range', ['input', 'change', 'click', 'pointerover', 'pointerout'], (root, event) => rangeEvent(root, event, kxed))
  },
}
