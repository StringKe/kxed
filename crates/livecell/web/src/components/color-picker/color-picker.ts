import { clamp } from '#runtime/dom/decimal'
import { setFieldValue } from '#runtime/dom/field-write'
import { roveFocus, stepIndex } from '#runtime/dom/roving'
import type { KxedPlugin } from '#runtime/behavior/contract'

// 自定义取色器（HSV <-> HEX 双向同步），替代浏览器原生 color 弹窗。
interface HsvColor {
  h: number
  s: number
  v: number
}

const HEX3 = /^#([0-9a-f]{3})$/i
const HEX6 = /^#([0-9a-f]{6})$/i

export function normalizeHex(raw: string) {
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

export function hsvToHex(h: number, s: number, v: number) {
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
    const s = String(Math.round(hsv.s))
    sat.setAttribute('aria-valuenow', s)
    const template = sat.dataset.kxedValuetext
    if (template) sat.setAttribute('aria-valuetext', template.replace('{s}', s).replace('{v}', String(Math.round(hsv.v))))
  }
  const hue = root.querySelector<HTMLElement>('[data-kxed-color-hue]')
  if (hue) {
    hue.style.setProperty('--kxed-color-hue', h)
    hue.style.setProperty('--kxed-color-hue-pct', `${((hsv.h / 360) * 100).toFixed(2)}%`)
    hue.setAttribute('aria-valuenow', h)
    hue.setAttribute('aria-valuetext', `${h}°`)
  }
  const swatches = Array.from(root.querySelectorAll<HTMLButtonElement>('[data-kxed-color-swatch]'))
  const selected = swatches.find((item) => (item.dataset.kxedColorSwatch ?? '').toLowerCase() === hex.toLowerCase())
  for (const item of swatches) {
    item.setAttribute('aria-selected', String(item === selected))
    // 没有对应色块时 Tab 停靠点留在原处。
    if (selected) item.tabIndex = item === selected ? 0 : -1
  }
}

// 与 color-input.css 色块网格的列数一致。
const SWATCH_COLUMNS = 7

// 方向键只移动焦点，Enter 与空格走按钮原生点击来选中。
function swatchKeydown(root: HTMLElement, swatch: HTMLElement, ke: KeyboardEvent) {
  const swatches = Array.from(root.querySelectorAll<HTMLElement>('[data-kxed-color-swatch]'))
  const index = swatches.indexOf(swatch)
  let next = index
  if (ke.key === 'ArrowUp') next = index - SWATCH_COLUMNS
  else if (ke.key === 'ArrowDown') next = index + SWATCH_COLUMNS
  else if (ke.key === 'ArrowLeft') next = stepIndex(index, swatches.length, 'ArrowUp')
  else if (ke.key === 'ArrowRight') next = stepIndex(index, swatches.length, 'ArrowDown')
  else if (ke.key === 'Home' || ke.key === 'End') next = stepIndex(index, swatches.length, ke.key)
  else return
  ke.preventDefault()
  const target = swatches.at(next)
  if (next >= 0 && target) roveFocus(swatches, target)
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
  setFieldValue(input, hex, emitChange)
}

function colorKeydown(root: HTMLElement, input: HTMLInputElement, target: Element, ke: KeyboardEvent) {
  const swatch = target.closest<HTMLElement>('[data-kxed-color-swatch]')
  if (swatch) return swatchKeydown(root, swatch, ke)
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
  setFieldValue(input, hex, true)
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
    const hex = normalizeHex(swatch.dataset.kxedColorSwatch ?? '')
    const hsv = hex ? hexToHsv(hex) : null
    if (!hex || !hsv) return
    paintColor(root, hsv, hex)
    setFieldValue(input, hex, true)
    return
  }

  if (event.type === 'pointerdown') {
    const sat = event.target.closest<HTMLElement>('[data-kxed-color-sat]')
    const hue = event.target.closest<HTMLElement>('[data-kxed-color-hue]')
    const surface = sat ?? hue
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

export const colorPickerPlugin: KxedPlugin = {
  name: 'kxed:color-picker',
  setup(kxed) {
    return kxed.directive('color-picker', ['pointerdown', 'pointermove', 'pointerup', 'pointercancel', 'click', 'input', 'change', 'keydown'], (root, event) => colorEvent(root, event))
  },
}
