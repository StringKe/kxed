import type { KxedPlugin } from './hooks'

// 自定义取色器（HSV <-> HEX 双向同步）与时间/日期时间面板交互，彻底替代浏览器原生 color/time/datetime-local 弹窗。
export interface HsvColor {
  h: number
  s: number
  v: number
}

const HEX3 = /^#([0-9a-f]{3})$/i
const HEX6 = /^#([0-9a-f]{6})$/i

export function normalizeHex(raw: string): string | null {
  const text = raw.trim()
  const short = HEX3.exec(text)
  if (short) {
    const [r, g, b] = short[1].toLowerCase()
    return `#${r}${r}${g}${g}${b}${b}`
  }
  const full = HEX6.exec(text)
  return full ? `#${full[1].toLowerCase()}` : null
}

export function hexToHsv(raw: string): HsvColor | null {
  const hex = normalizeHex(raw)
  if (!hex) return null
  const [r, g, b] = [1, 3, 5].map((i) => Number.parseInt(hex.slice(i, i + 2), 16) / 255)
  const max = Math.max(r, g, b)
  const delta = max - Math.min(r, g, b)
  let h = 0
  if (delta > 0) h = max === r ? 60 * (((g - b) / delta + 6) % 6) : max === g ? 60 * ((b - r) / delta + 2) : 60 * ((r - g) / delta + 4)
  return { h: Math.round(h) % 360, s: max === 0 ? 0 : (delta / max) * 100, v: max * 100 }
}

export function hsvToHex(h: number, s: number, v: number): string {
  const hue = ((h % 360) + 360) % 360
  const sat = clamp(s, 0, 100) / 100
  const val = clamp(v, 0, 100) / 100
  const chroma = val * sat
  const x = chroma * (1 - Math.abs(((hue / 60) % 2) - 1))
  const m = val - chroma
  const sectors: Array<[number, number, number]> = [
    [chroma, x, 0],
    [x, chroma, 0],
    [0, chroma, x],
    [0, x, chroma],
    [x, 0, chroma],
    [chroma, 0, x],
  ]
  const [rf, gf, bf] = sectors[Math.min(5, Math.floor(hue / 60))]
  const byte = (ch: number) =>
    Math.round((ch + m) * 255)
      .toString(16)
      .padStart(2, '0')
  return `#${byte(rf)}${byte(gf)}${byte(bf)}`
}

export function parseTimeSeconds(raw: string): number | null {
  const match = /^(\d{2}):(\d{2})(?::(\d{2}))?$/.exec(raw.trim())
  if (!match) return null
  const [h, m, s] = [Number(match[1]), Number(match[2]), match[3] ? Number(match[3]) : 0]
  return h <= 23 && m <= 59 && s <= 59 ? h * 3600 + m * 60 + s : null
}

export function isTimeOutOfBounds(seconds: number, min?: string, max?: string): boolean {
  const lo = min ? parseTimeSeconds(min) : null
  const hi = max ? parseTimeSeconds(max) : null
  return (lo !== null && seconds < lo) || (hi !== null && seconds > hi)
}

export function formatTimeValue(hour: number, minute: number, second: number, withSeconds: boolean): string {
  const hh = String(clamp(hour, 0, 23)).padStart(2, '0')
  const mm = String(clamp(minute, 0, 59)).padStart(2, '0')
  return withSeconds ? `${hh}:${mm}:${String(clamp(second, 0, 59)).padStart(2, '0')}` : `${hh}:${mm}`
}

export function composeDateTime(current: string, fallbackDate: string, time: string): string {
  const datePart = current.split('T')[0]?.trim()
  const date = /^\d{4}-\d{2}-\d{2}$/.test(datePart || '') ? datePart : fallbackDate
  return date ? `${date}T${time}` : time
}

function clamp(value: number, lo: number, hi: number): number {
  return Math.max(lo, Math.min(hi, value))
}

function emitValue(input: HTMLInputElement, value: string, emitChange: boolean) {
  if (input.value !== value) {
    input.value = value
    input.dispatchEvent(new Event('input', { bubbles: true }))
  }
  if (emitChange) input.dispatchEvent(new Event('change', { bubbles: true }))
}

function readHsv(root: HTMLElement): HsvColor {
  return {
    h: Number(root.dataset.kxedHue || '210') || 0,
    s: Number(root.dataset.kxedSat || '85') || 0,
    v: Number(root.dataset.kxedVal || '90') || 0,
  }
}

function paintColor(root: HTMLElement, hsv: HsvColor, hex: string) {
  const h = String(Math.round(hsv.h))
  root.dataset.kxedHue = h
  root.dataset.kxedSat = hsv.s.toFixed(2)
  root.dataset.kxedVal = hsv.v.toFixed(2)
  const preview = root.querySelector<HTMLElement>('[data-kxed-color-preview]')
  if (preview) preview.style.backgroundColor = hex
  const sat = root.querySelector<HTMLElement>('[data-kxed-color-sat]')
  if (sat) {
    sat.style.setProperty('--kxed-color-hue', h)
    sat.style.setProperty('--kxed-color-x', `${hsv.s.toFixed(2)}%`)
    sat.style.setProperty('--kxed-color-y', `${(100 - hsv.v).toFixed(2)}%`)
  }
  const hue = root.querySelector<HTMLElement>('[data-kxed-color-hue]')
  if (hue) {
    hue.style.setProperty('--kxed-color-hue', h)
    hue.style.setProperty('--kxed-color-hue-pct', `${((hsv.h / 360) * 100).toFixed(2)}%`)
    hue.setAttribute('aria-valuenow', h)
  }
  for (const item of Array.from(root.querySelectorAll<HTMLButtonElement>('[data-kxed-color-swatch]'))) {
    item.setAttribute('aria-pressed', (item.dataset.kxedColorSwatch || '').toLowerCase() === hex.toLowerCase() ? 'true' : 'false')
  }
}

const colorDrags = new WeakMap<HTMLElement, { kind: 'sat' | 'hue'; pointerId: number }>()

function applyColorPoint(root: HTMLElement, kind: 'sat' | 'hue', target: HTMLElement, clientX: number, clientY: number, emitChange: boolean) {
  const input = root.querySelector<HTMLInputElement>('input.kxed-color-input')
  if (!input || input.disabled || input.readOnly) return
  const rect = target.getBoundingClientRect()
  if (rect.width <= 0) return
  const hsv = readHsv(root)
  if (kind === 'sat') {
    if (rect.height <= 0) return
    hsv.s = clamp(((clientX - rect.left) / rect.width) * 100, 0, 100)
    hsv.v = clamp((1 - (clientY - rect.top) / rect.height) * 100, 0, 100)
  } else {
    hsv.h = clamp(((clientX - rect.left) / rect.width) * 360, 0, 360)
  }
  const hex = hsvToHex(hsv.h, hsv.s, hsv.v)
  paintColor(root, hsv, hex)
  emitValue(input, hex, emitChange)
}

function colorKeydown(root: HTMLElement, input: HTMLInputElement, target: Element, ke: KeyboardEvent) {
  const sat = target.closest<HTMLElement>('[data-kxed-color-sat]')
  const hue = target.closest<HTMLElement>('[data-kxed-color-hue]')
  if (!sat && !hue) return
  const hsv = readHsv(root)
  let changed = false
  if (sat) {
    const step = ke.shiftKey ? 10 : 2
    if (ke.key === 'ArrowLeft') [hsv.s, changed] = [clamp(hsv.s - step, 0, 100), true]
    else if (ke.key === 'ArrowRight') [hsv.s, changed] = [clamp(hsv.s + step, 0, 100), true]
    else if (ke.key === 'ArrowUp') [hsv.v, changed] = [clamp(hsv.v + step, 0, 100), true]
    else if (ke.key === 'ArrowDown') [hsv.v, changed] = [clamp(hsv.v - step, 0, 100), true]
  } else if (hue) {
    const hStep = ke.shiftKey ? 15 : 5
    if (ke.key === 'ArrowLeft' || ke.key === 'ArrowDown') [hsv.h, changed] = [clamp(hsv.h - hStep, 0, 360), true]
    else if (ke.key === 'ArrowRight' || ke.key === 'ArrowUp') [hsv.h, changed] = [clamp(hsv.h + hStep, 0, 360), true]
    else if (ke.key === 'Home') [hsv.h, changed] = [0, true]
    else if (ke.key === 'End') [hsv.h, changed] = [360, true]
  }
  if (!changed) return
  ke.preventDefault()
  const hex = hsvToHex(hsv.h, hsv.s, hsv.v)
  paintColor(root, hsv, hex)
  emitValue(input, hex, true)
}

function colorEvent(root: HTMLElement, event: Event) {
  const input = root.querySelector<HTMLInputElement>('input.kxed-color-input')
  if (!input || input.disabled || input.readOnly || !(event.target instanceof Element)) return

  if (event.type === 'input' || event.type === 'change') {
    if (event.target !== input) return
    const hex = normalizeHex(input.value)
    if (!hex) return
    // 拖动色板到纯黑/纯白时冒泡回来的同色值不重算 HSV，避免把当前色相归零。
    const current = readHsv(root)
    if (hsvToHex(current.h, current.s, current.v) === hex) return
    const hsv = hexToHsv(hex)
    if (hsv) paintColor(root, hsv, hex)
    return
  }

  if (event.type === 'click') {
    const swatch = event.target.closest<HTMLButtonElement>('[data-kxed-color-swatch]')
    if (!swatch || swatch.disabled) return
    const hex = normalizeHex(swatch.dataset.kxedColorSwatch || '')
    const hsv = hex ? hexToHsv(hex) : null
    if (!hex || !hsv) return
    paintColor(root, hsv, hex)
    emitValue(input, hex, true)
    return
  }

  if (event.type === 'pointerdown') {
    const sat = event.target.closest<HTMLElement>('[data-kxed-color-sat]')
    const hue = event.target.closest<HTMLElement>('[data-kxed-color-hue]')
    const surface = sat || hue
    if (!surface) return
    const pe = event as PointerEvent
    const kind = sat ? 'sat' : 'hue'
    colorDrags.set(root, { kind, pointerId: pe.pointerId })
    if (typeof surface.setPointerCapture === 'function') surface.setPointerCapture(pe.pointerId)
    applyColorPoint(root, kind, surface, pe.clientX, pe.clientY, false)
    return
  }

  if (event.type === 'pointermove' || event.type === 'pointerup' || event.type === 'pointercancel') {
    const drag = colorDrags.get(root)
    const pe = event as PointerEvent
    if (!drag || pe.pointerId !== drag.pointerId) return
    const surface = root.querySelector<HTMLElement>(drag.kind === 'sat' ? '[data-kxed-color-sat]' : '[data-kxed-color-hue]')
    if (event.type !== 'pointercancel' && surface) applyColorPoint(root, drag.kind, surface, pe.clientX, pe.clientY, event.type === 'pointerup')
    if (event.type !== 'pointermove') colorDrags.delete(root)
    return
  }

  if (event.type === 'keydown') colorKeydown(root, input, event.target, event as KeyboardEvent)
}

function readTimeParts(raw: string): { hour: number; minute: number; second: number; hasValue: boolean } {
  const part = raw.includes('T') ? raw.split('T')[1] || '' : raw
  const match = /^(\d{2}):(\d{2})(?::(\d{2}))?/.exec(part.trim())
  return match ? { hour: Number(match[1]), minute: Number(match[2]), second: match[3] ? Number(match[3]) : 0, hasValue: true } : { hour: 0, minute: 0, second: 0, hasValue: false }
}

function syncTimeUi(root: HTMLElement, raw: string) {
  const { hour, minute, second, hasValue } = readTimeParts(raw)
  const min = root.dataset.kxedTimeMin || ''
  const max = root.dataset.kxedTimeMax || ''
  const mode = root.dataset.kxedTimeMode || 'time'
  for (const button of Array.from(root.querySelectorAll<HTMLButtonElement>('button[data-kxed-time-part]'))) {
    const part = button.dataset.kxedTimePart
    const num = Number(button.dataset.kxedTimeValue || '0')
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
    chip.setAttribute('aria-selected', chip.dataset.kxedTimePreset === raw ? 'true' : 'false')
  }
}

function timeEvent(root: HTMLElement, event: Event) {
  const input = root.querySelector<HTMLInputElement>('.kxed-input-wrap > input.kxed-input')
  if (!input || input.disabled || input.readOnly || !(event.target instanceof Element)) return
  if (event.type === 'input' || event.type === 'change') {
    if (event.target === input) syncTimeUi(root, input.value)
    return
  }
  if (event.type !== 'click') return

  const preset = event.target.closest<HTMLButtonElement>('button[data-kxed-time-preset]')
  if (preset && !preset.disabled) {
    const value = preset.dataset.kxedTimePreset || ''
    syncTimeUi(root, value)
    emitValue(input, value, true)
    return
  }

  const cell = event.target.closest<HTMLButtonElement>('button[data-kxed-time-part]')
  if (!cell || cell.disabled) return
  const parts = readTimeParts(input.value)
  const picked = Number(cell.dataset.kxedTimeValue || '0')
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
    emitValue(input, time, true)
    return
  }
  const next = composeDateTime(input.value, root.dataset.kxedDefaultDate || '', time)
  syncTimeUi(root, next)
  emitValue(input, next, true)
}

// DatePicker 快捷芯片与无 WS 静态演示页下的日格点击兜底；存在 livecell page 时交由服务端 $field.* 接管。
function dateEvent(root: HTMLElement, event: Event) {
  if (event.type !== 'click' || !(event.target instanceof Element)) return
  const input = root.querySelector<HTMLInputElement>('.kxed-input-wrap > input.kxed-input')
  if (!input || input.disabled || input.readOnly) return
  const preset = event.target.closest<HTMLButtonElement>('button[data-kxed-time-preset]')
  if (preset && !preset.disabled && !root.hasAttribute('data-livecell-time-picker')) {
    return emitValue(input, preset.dataset.kxedTimePreset || '', true)
  }
  if (root.closest('[data-livecell-page]')) return
  const day = event.target.closest<HTMLButtonElement>('button[data-kxed-date]')
  if (!day || day.disabled) return
  const picked = day.dataset.kxedDate || ''
  if (!picked) return
  const value = root.dataset.kxedTimeMode === 'datetime' ? `${picked}T${input.value.split('T')[1] || '00:00'}` : picked
  for (const peer of Array.from(root.querySelectorAll<HTMLButtonElement>('button[data-kxed-date]'))) {
    peer.setAttribute('aria-selected', peer === day ? 'true' : 'false')
  }
  emitValue(input, value, true)
}

export const customColorTimePlugin: KxedPlugin = {
  name: 'kxed:custom-color-time',
  setup(kxed) {
    const color = kxed.directive('color-picker', ['pointerdown', 'pointermove', 'pointerup', 'pointercancel', 'click', 'input', 'change', 'keydown'], (root, event) => colorEvent(root, event))
    const time = kxed.directive('time-picker', ['click', 'input', 'change'], (root, event) => timeEvent(root, event))
    const date = kxed.directive('date-picker', ['click'], (root, event) => dateEvent(root, event))
    return () => {
      color()
      time()
      date()
    }
  },
}
