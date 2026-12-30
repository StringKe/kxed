import { clamp } from '#runtime/dom/decimal'
import { setFieldValue } from '#runtime/dom/field-write'
import { temporalDisplayText } from '#runtime/dom/optimistic-value'
import type { KxedPlugin } from '#runtime/behavior/contract'

// 时间与日期时间面板的点击合成：值写进隐藏载体并派发 input/change，触发按钮里的文字同步重画，替代浏览器原生 time/datetime-local 弹窗。

function parseTimeSeconds(raw: string) {
  const match = /^(\d{2}):(\d{2})(?::(\d{2}))?$/.exec(raw.trim())
  if (!match) return null
  const [h, m, s] = [Number(match[1]), Number(match[2]), match[3] ? Number(match[3]) : 0]
  return h <= 23 && m <= 59 && s <= 59 ? h * 3600 + m * 60 + s : null
}

export function isTimeOutOfBounds(seconds: number, min?: string, max?: string) {
  const lo = min ? parseTimeSeconds(min) : null
  const hi = max ? parseTimeSeconds(max) : null
  return (lo !== null && seconds < lo) || (hi !== null && seconds > hi)
}

export function formatTimeValue(hour: number, minute: number, second: number, withSeconds: boolean) {
  const hh = String(clamp(hour, 0, 23)).padStart(2, '0')
  const mm = String(clamp(minute, 0, 59)).padStart(2, '0')
  return withSeconds ? `${hh}:${mm}:${String(clamp(second, 0, 59)).padStart(2, '0')}` : `${hh}:${mm}`
}

export function composeDateTime(current: string, fallbackDate: string, time: string) {
  const datePart = current.split('T')[0]?.trim()
  const date = /^\d{4}-\d{2}-\d{2}$/.test(datePart || '') ? datePart : fallbackDate
  return date ? `${date}T${time}` : time
}

function readTimeParts(raw: string) {
  const part = raw.includes('T') ? raw.split('T')[1] || '' : raw
  const match = /^(\d{2}):(\d{2})(?::(\d{2}))?/.exec(part.trim())
  return match ? { hour: Number(match[1]), minute: Number(match[2]), second: match[3] ? Number(match[3]) : 0, hasValue: true } : { hour: 0, minute: 0, second: 0, hasValue: false }
}

function valueCarrier(root: HTMLElement) {
  return root.querySelector<HTMLInputElement>('input[data-kxed-carrier]')
}

function paintDisplay(root: HTMLElement, value: string) {
  const text = root.querySelector<HTMLElement>('[data-kxed-date-text]')
  if (!text) return
  const placeholder = text.dataset.kxedPlaceholder
  if (value) text.textContent = temporalDisplayText(value)
  else if (placeholder !== undefined) text.textContent = placeholder
  if (placeholder !== undefined) text.classList.toggle('kxed-date-input-placeholder', !value)
}

// 清空键随服务端更新被摘掉，焦点先交回触发按钮。页面内的写值走键上的 `$field.select`，无 page 的静态页在这里写。日期时间根上两个指令都会进来，重复执行无副作用。
function clearEvent(root: HTMLElement, input: HTMLInputElement, event: Event) {
  if (event.type !== 'click' || !(event.target instanceof Element) || !event.target.closest('button[data-kxed-temporal-clear]')) return false
  root.querySelector<HTMLElement>('.kxed-date-input')?.focus()
  if (!root.closest('[data-livecell-page]') && input.value) commitTemporal(root, input, '')
  return true
}

function commitTemporal(root: HTMLElement, input: HTMLInputElement, value: string) {
  paintDisplay(root, value)
  setFieldValue(input, value, true)
}

// 每列的 Tab 停靠点跟着已选格走，没有已选时落在第一个可用格。
function roveTimeColumns(root: HTMLElement) {
  for (const list of Array.from(root.querySelectorAll<HTMLElement>('.kxed-time-col-list'))) {
    const cells = Array.from(list.querySelectorAll<HTMLButtonElement>('button[data-kxed-time-part]'))
    const enabled = cells.filter((cell) => !cell.disabled)
    const stop = enabled.find((cell) => cell.getAttribute('aria-selected') === 'true') ?? enabled[0]
    for (const cell of cells) cell.tabIndex = cell === stop ? 0 : -1
  }
}

function syncTimeUi(root: HTMLElement, raw: string) {
  const { hour, minute, second, hasValue } = readTimeParts(raw)
  const min = root.dataset.kxedTimeMin ?? ''
  const max = root.dataset.kxedTimeMax ?? ''
  const mode = root.dataset.kxedTimeMode || 'time'
  for (const button of Array.from(root.querySelectorAll<HTMLButtonElement>('button[data-kxed-time-part]'))) {
    const part = button.dataset.kxedTimePart
    const num = Number(button.dataset.kxedTimeValue ?? '0')
    const selected = hasValue && ((part === 'hour' && num === hour) || (part === 'minute' && num === minute) || (part === 'second' && num === second))
    button.setAttribute('aria-selected', selected ? 'true' : 'false')
    if (mode === 'time' && (min || max)) {
      if (part === 'minute') {
        const start = hour * 3600 + num * 60
        button.disabled = isTimeOutOfBounds(start + 59, min, undefined) || isTimeOutOfBounds(start, undefined, max)
      } else if (part === 'second') {
        button.disabled = isTimeOutOfBounds(hour * 3600 + minute * 60 + num, min, max)
      }
    }
  }
  for (const chip of Array.from(root.querySelectorAll<HTMLButtonElement>('button[data-kxed-time-preset]'))) {
    chip.setAttribute('aria-pressed', chip.dataset.kxedTimePreset === raw ? 'true' : 'false')
  }
  roveTimeColumns(root)
}

function timeEvent(root: HTMLElement, event: Event) {
  const input = valueCarrier(root)
  if (!input || input.disabled || input.readOnly || !(event.target instanceof Element)) return
  if (clearEvent(root, input, event)) return
  if (event.type === 'input' || event.type === 'change') {
    if (event.target === input) {
      syncTimeUi(root, input.value)
      paintDisplay(root, input.value)
    }
    return
  }
  if (event.type !== 'click') return

  const preset = event.target.closest<HTMLButtonElement>('button[data-kxed-time-preset]')
  if (preset && !preset.disabled) {
    const value = preset.dataset.kxedTimePreset ?? ''
    syncTimeUi(root, value)
    commitTemporal(root, input, value)
    return
  }

  const cell = event.target.closest<HTMLButtonElement>('button[data-kxed-time-part]')
  if (!cell || cell.disabled) return
  const parts = readTimeParts(input.value)
  const picked = Number(cell.dataset.kxedTimeValue ?? '0')
  if (cell.dataset.kxedTimePart === 'hour') parts.hour = picked
  else if (cell.dataset.kxedTimePart === 'minute') parts.minute = picked
  else if (cell.dataset.kxedTimePart === 'second') parts.second = picked

  const withSeconds = root.dataset.kxedTimeSeconds === 'true'
  let time = formatTimeValue(parts.hour, parts.minute, parts.second, withSeconds)
  if ((root.dataset.kxedTimeMode || 'time') === 'time') {
    const secs = parseTimeSeconds(time)
    const minS = root.dataset.kxedTimeMin ? parseTimeSeconds(root.dataset.kxedTimeMin) : null
    const maxS = root.dataset.kxedTimeMax ? parseTimeSeconds(root.dataset.kxedTimeMax) : null
    if (secs !== null) {
      const clamped = clamp(secs, minS ?? 0, maxS ?? 86399)
      if (clamped !== secs) time = formatTimeValue(Math.floor(clamped / 3600), Math.floor((clamped % 3600) / 60), clamped % 60, withSeconds)
    }
    syncTimeUi(root, time)
    commitTemporal(root, input, time)
    return
  }
  const next = composeDateTime(input.value, root.dataset.kxedDefaultDate ?? '', time)
  syncTimeUi(root, next)
  commitTemporal(root, input, next)
}

function syncDays(root: HTMLElement, value: string) {
  const days = Array.from(root.querySelectorAll<HTMLButtonElement>('button[data-kxed-date]'))
  const picked = days.find((day) => day.dataset.kxedDate === value.split('T')[0])
  for (const day of days) {
    day.parentElement?.setAttribute('aria-selected', day === picked ? 'true' : 'false')
    if (picked) day.tabIndex = day === picked ? 0 : -1
  }
}

// 载体改值（选时刻会补上默认日期）后重画日格；DatePicker 快捷芯片与无 WS 静态演示页下的日格点击兜底，存在 livecell page 时交由服务端 $field.* 接管。
function dateEvent(root: HTMLElement, event: Event) {
  if (!(event.target instanceof Element)) return
  const input = valueCarrier(root)
  if (!input || input.disabled || input.readOnly || clearEvent(root, input, event)) return
  if (event.type !== 'click') {
    if (event.target === input) syncDays(root, input.value)
    return
  }
  const preset = event.target.closest<HTMLButtonElement>('button[data-kxed-time-preset]')
  if (preset && !preset.disabled && !root.hasAttribute('data-livecell-time-picker')) {
    return commitTemporal(root, input, preset.dataset.kxedTimePreset ?? '')
  }
  if (root.closest('[data-livecell-page]')) return
  const day = event.target.closest<HTMLButtonElement>('button[data-kxed-date]')
  if (!day || day.disabled) return
  const picked = day.dataset.kxedDate ?? ''
  if (!picked) return
  const value = root.dataset.kxedTimeMode === 'datetime' ? `${picked}T${input.value.split('T')[1] || '00:00'}` : picked
  commitTemporal(root, input, value)
}

export const temporalPickerPlugin: KxedPlugin = {
  name: 'kxed:temporal-picker',
  setup(kxed) {
    const time = kxed.directive('time-picker', ['click', 'input', 'change'], (root, event) => timeEvent(root, event))
    const date = kxed.directive('date-picker', ['click', 'input', 'change'], (root, event) => dateEvent(root, event))
    return () => {
      time()
      date()
    }
  },
}
