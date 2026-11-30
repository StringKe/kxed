import type { KxedPlugin } from './hooks'

// 自定义 Slider 与 NumberInput 步进交互：彻底替代浏览器原生 range 与 number spinner，确保 RTL 拖拽与精确十进制算术零误差。
const DECIMAL = /^[+-]?(?:\d+\.?\d*|\.\d+)$/

function decimalPlaces(text: string): number {
  const dot = text.indexOf('.')
  return dot < 0 ? 0 : text.length - dot - 1
}

function trimDecimal(text: string, minPlaces: number): string {
  if (!text.includes('.')) return text
  const [whole, fraction] = text.split('.')
  let end = fraction.length
  while (end > minPlaces && fraction[end - 1] === '0') end -= 1
  return end === 0 ? whole : `${whole}.${fraction.slice(0, end)}`
}

// 按 scale 位十进制放大为 BigInt，消除 IEEE 754 浮点舍入（如 0.1 + 0.2 = 0.30000000000000004）。
function toScaledBigInt(raw: string, scale: number): bigint | null {
  const trimmed = raw.trim()
  if (!DECIMAL.test(trimmed)) return null
  const negative = trimmed.startsWith('-')
  const unsigned = trimmed.replace(/^[+-]/, '')
  const [wholeRaw, fracRaw = ''] = unsigned.split('.')
  const whole = wholeRaw || '0'
  const padded = fracRaw.length >= scale ? fracRaw.slice(0, scale) : fracRaw.padEnd(scale, '0')
  const value = BigInt(whole + padded)
  return negative ? -value : value
}

function fromScaledBigInt(value: bigint, scale: number, minPlaces: number): string {
  const negative = value < BigInt(0)
  const digits = (negative ? -value : value).toString()
  if (scale === 0) return `${negative ? '-' : ''}${digits}`
  const padded = digits.padStart(scale + 1, '0')
  const split = padded.length - scale
  const formatted = `${padded.slice(0, split)}.${padded.slice(split)}`
  return `${negative ? '-' : ''}${trimDecimal(formatted, minPlaces)}`
}

export function stepDecimal(current: string, delta: 1 | -1, stepRaw?: string, minRaw?: string, maxRaw?: string): string {
  const stepText = stepRaw && stepRaw !== 'any' && DECIMAL.test(stepRaw.trim()) && Number(stepRaw) > 0 ? stepRaw.trim() : '1'
  const minText = minRaw && DECIMAL.test(minRaw.trim()) ? minRaw.trim() : ''
  const maxText = maxRaw && DECIMAL.test(maxRaw.trim()) ? maxRaw.trim() : ''
  const curText = current.trim()
  const stepPlaces = decimalPlaces(stepText)
  const scale = Math.min(10, Math.max(stepPlaces, DECIMAL.test(curText) ? decimalPlaces(curText) : 0, minText ? decimalPlaces(minText) : 0, maxText ? decimalPlaces(maxText) : 0))
  const step = toScaledBigInt(stepText, scale) ?? BigInt(1)
  const min = minText ? toScaledBigInt(minText, scale) : null
  const max = maxText ? toScaledBigInt(maxText, scale) : null
  const parsed = toScaledBigInt(curText, scale)

  let next: bigint
  if (parsed === null) {
    if (delta > 0) next = min !== null ? min : step
    else next = max !== null ? max : -step
  } else {
    next = parsed + (delta > 0 ? step : -step)
  }
  if (min !== null && next < min) next = min
  if (max !== null && next > max) next = max
  return fromScaledBigInt(next, scale, stepPlaces)
}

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

function isRtl(element: HTMLElement): boolean {
  if (typeof getComputedStyle === 'function') {
    try {
      return getComputedStyle(element).direction === 'rtl'
    } catch {
      // 测试替身无 getComputedStyle 时退回到元素或祖先 dir 属性。
    }
  }
  return element.closest('[dir]')?.getAttribute('dir')?.toLowerCase() === 'rtl'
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
  if (carrier.value !== valueText) {
    carrier.value = valueText
    carrier.dispatchEvent(new Event('input', { bubbles: true }))
  }
  if (emitChange) carrier.dispatchEvent(new Event('change', { bubbles: true }))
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

function numberStep(root: HTMLElement, input: HTMLInputElement, delta: 1 | -1) {
  if (input.disabled || input.readOnly) return
  const next = stepDecimal(input.value, delta, root.dataset.step, root.dataset.min, root.dataset.max)
  if (input.value !== next) {
    input.value = next
    input.dispatchEvent(new Event('input', { bubbles: true }))
  }
  input.dispatchEvent(new Event('change', { bubbles: true }))
}

function numberEvent(root: HTMLElement, event: Event) {
  const input = root.querySelector<HTMLInputElement>('input.kxed-input')
  if (!input || input.disabled || input.readOnly || !(event.target instanceof Element)) return
  if (event.type === 'click') {
    const button = event.target.closest<HTMLButtonElement>('button[data-kxed-number-step]')
    if (!button || button.disabled) return
    numberStep(root, input, button.dataset.kxedNumberStep === 'down' ? -1 : 1)
    return
  }
  if (event.type === 'keydown' && event.target === input) {
    const ke = event as KeyboardEvent
    if (ke.altKey || ke.ctrlKey || ke.metaKey) return
    if (ke.key !== 'ArrowUp' && ke.key !== 'ArrowDown') return
    ke.preventDefault()
    numberStep(root, input, ke.key === 'ArrowUp' ? 1 : -1)
  }
}

export const customSliderNumberPlugin: KxedPlugin = {
  name: 'kxed:custom-slider-number',
  setup(kxed) {
    const slider = kxed.directive('slider', ['pointerdown', 'pointermove', 'pointerup', 'pointercancel', 'keydown'], (root, event) => sliderEvent(root, event))
    const number = kxed.directive('number-input', ['click', 'keydown'], (root, event) => numberEvent(root, event))
    return () => {
      slider()
      number()
    }
  },
}
