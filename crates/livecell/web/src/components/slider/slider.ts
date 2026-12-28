import { decimalPlaces, trimDecimal } from '#runtime/dom/decimal'
import { isRtl } from '#runtime/dom/direction'
import { setFieldValue } from '#runtime/dom/field-write'
import type { KxedPlugin } from '#runtime/behavior/contract'

// 自定义 Slider：替代浏览器原生 range，确保 RTL 拖拽与按步长取值准确。
export function quantizeSlider(raw: number, min: number, max: number, step: number): string {
  if (!Number.isFinite(min) || !Number.isFinite(max) || max <= min) return String(min)
  const safeStep = Number.isFinite(step) && step > 0 ? step : 1
  const snapped = min + Math.round((raw - min) / safeStep) * safeStep
  const clamped = Math.max(min, Math.min(max, snapped))
  const places = Math.max(decimalPlaces(String(safeStep)), decimalPlaces(String(min)))
  const fixed = clamped.toFixed(Math.min(10, places))
  const normalized = trimDecimal(fixed, 0)
  return normalized === '-0' ? '0' : normalized
}

export function sliderPercent(value: number, min: number, max: number): number {
  if (!Number.isFinite(value) || !Number.isFinite(min) || !Number.isFinite(max) || max <= min) return 0
  return Math.round(Math.max(0, Math.min(1, (value - min) / (max - min))) * 10000) / 100
}

function sliderLocked(root: HTMLElement, carrier: HTMLInputElement | null): boolean {
  return root.dataset.disabled === 'true' || root.dataset.readonly === 'true' || Boolean(carrier?.disabled)
}

function commitSlider(root: HTMLElement, carrier: HTMLInputElement, valueText: string, emitChange: boolean) {
  const min = Number(root.dataset.min ?? '0')
  const max = Number(root.dataset.max ?? '100')
  const numeric = Number(valueText)
  const pct = sliderPercent(numeric, min, max)
  root.style.setProperty('--kxed-slider-fill', `${pct}%`)
  const thumb = root.querySelector<HTMLElement>('.kxed-slider-thumb')
  if (thumb) thumb.setAttribute('aria-valuenow', valueText)
  const tooltip = root.querySelector<HTMLElement>('.kxed-slider-tooltip')
  if (tooltip) tooltip.textContent = valueText
  for (const mark of Array.from(root.querySelectorAll<HTMLElement>('.kxed-slider-mark'))) {
    const mk = Number(mark.dataset.kxedMarkValue ?? 'NaN')
    mark.dataset.kxedFilled = Number.isFinite(mk) && mk <= numeric ? 'true' : 'false'
  }
  setFieldValue(carrier, valueText, emitChange)
}

const sliderDrags = new WeakMap<HTMLElement, number>()

function applySliderClientX(root: HTMLElement, carrier: HTMLInputElement, clientX: number, emitChange: boolean) {
  const track = root.querySelector<HTMLElement>('.kxed-slider-track')
  if (!track) return
  const rect = track.getBoundingClientRect()
  if (rect.width <= 0) return
  const min = Number(root.dataset.min ?? '0')
  const max = Number(root.dataset.max ?? '100')
  const step = Number(root.dataset.step ?? '1')
  const ratio = isRtl(track) ? (rect.right - clientX) / rect.width : (clientX - rect.left) / rect.width
  const value = quantizeSlider(min + Math.max(0, Math.min(1, ratio)) * (max - min), min, max, step)
  commitSlider(root, carrier, value, emitChange)
}

function sliderEvent(root: HTMLElement, event: Event) {
  const carrier = root.querySelector<HTMLInputElement>('input[type="hidden"]')
  if (!carrier || sliderLocked(root, carrier) || !(event.target instanceof Element)) return

  if (event.type === 'pointerdown') {
    const track = event.target.closest<HTMLElement>('.kxed-slider-track')
    if (!track) return
    const pe = event as PointerEvent
    sliderDrags.set(root, pe.pointerId)
    root.dataset.kxedDragging = 'true'
    if (typeof track.setPointerCapture === 'function') track.setPointerCapture(pe.pointerId)
    root.querySelector<HTMLElement>('.kxed-slider-thumb')?.focus()
    applySliderClientX(root, carrier, pe.clientX, false)
    return
  }

  if (event.type === 'pointermove' || event.type === 'pointerup' || event.type === 'pointercancel') {
    const pointerId = sliderDrags.get(root)
    if (pointerId === undefined) return
    const pe = event as PointerEvent
    if (pe.pointerId !== pointerId) return
    if (event.type !== 'pointercancel') applySliderClientX(root, carrier, pe.clientX, event.type === 'pointerup')
    if (event.type !== 'pointermove') {
      sliderDrags.delete(root)
      delete root.dataset.kxedDragging
    }
    return
  }

  if (event.type === 'keydown') {
    const ke = event as KeyboardEvent
    if (ke.altKey || ke.ctrlKey || ke.metaKey) return
    const thumb = event.target.closest<HTMLElement>('.kxed-slider-thumb')
    if (!thumb) return
    const min = Number(root.dataset.min ?? '0')
    const max = Number(root.dataset.max ?? '100')
    const step = Number(root.dataset.step ?? '1')
    const current = Number(carrier.value)
    const base = Number.isFinite(current) ? current : min
    const rtl = isRtl(root)
    const page = Math.max(step, (max - min) / 10)
    let target: number | null = null
    if (ke.key === 'ArrowRight') target = base + (rtl ? -step : step)
    else if (ke.key === 'ArrowLeft') target = base + (rtl ? step : -step)
    else if (ke.key === 'ArrowUp') target = base + step
    else if (ke.key === 'ArrowDown') target = base - step
    else if (ke.key === 'PageUp') target = base + page
    else if (ke.key === 'PageDown') target = base - page
    else if (ke.key === 'Home') target = min
    else if (ke.key === 'End') target = max
    if (target === null) return
    ke.preventDefault()
    commitSlider(root, carrier, quantizeSlider(target, min, max, step), true)
  }
}

export const sliderPlugin: KxedPlugin = {
  name: 'kxed:slider',
  setup(kxed) {
    return kxed.directive('slider', ['pointerdown', 'pointermove', 'pointerup', 'pointercancel', 'keydown'], (root, event) => sliderEvent(root, event))
  },
}
