import { decimalPlaces, trimDecimal } from '#runtime/dom/decimal'
import { setFieldValue } from '#runtime/dom/field-write'
import type { KxedPlugin } from '#runtime/behavior/contract'

// 自定义 NumberInput 步进交互：替代浏览器原生 number spinner，确保精确十进制算术零误差。
const DECIMAL = /^[+-]?(?:\d+\.?\d*|\.\d+)$/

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

function numberStep(root: HTMLElement, input: HTMLInputElement, delta: 1 | -1) {
  if (input.disabled || input.readOnly) return
  const next = stepDecimal(input.value, delta, root.dataset.step, root.dataset.min, root.dataset.max)
  setFieldValue(input, next, true)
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

export const numberInputPlugin: KxedPlugin = {
  name: 'kxed:number-input',
  setup(kxed) {
    return kxed.directive('number-input', ['click', 'keydown'], (root, event) => numberEvent(root, event))
  },
}
