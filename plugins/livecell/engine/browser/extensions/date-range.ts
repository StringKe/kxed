import type { KxedPlugin } from './hooks'

// RangePicker 的两端控件只是编辑面：整值按 ISO 8601 区间写法 `start/end` 写进带 data-kxed-carrier 的载体后
// 派发 input，runtime 照常从载体回传。两端 min/max 在本地互相收紧只为手感，顺序与边界由服务端规则复核。
const PART = 'input[data-kxed-range-part]'
const CARRIER = 'input[data-kxed-carrier]'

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

function setBound(input: HTMLInputElement, name: 'min' | 'max', value: string) {
  if (value) input.setAttribute(name, value)
  else input.removeAttribute(name)
}

function rangeEvent(root: HTMLElement, event: Event) {
  if (!(event.target instanceof Element) || !event.target.matches(PART)) return
  const parts = Array.from(root.querySelectorAll<HTMLInputElement>(PART))
  const start = parts.find((part) => part.dataset.kxedRangePart === 'start')
  const end = parts.find((part) => part.dataset.kxedRangePart === 'end')
  const carrier = root.querySelector<HTMLInputElement>(CARRIER)
  if (!start || !end || !carrier) return
  setBound(end, 'min', laterBound(start.value, root.dataset.kxedRangeMin || ''))
  setBound(start, 'max', earlierBound(end.value, root.dataset.kxedRangeMax || ''))
  const value = joinRange(start.value, end.value)
  if (carrier.value !== value) {
    carrier.value = value
    carrier.dispatchEvent(new Event('input', { bubbles: true }))
  }
  // 原生日期控件选定时先后派发 input 与 change；change 那一次载体已是新值，仍要转发给按 change 绑定的字段。
  if (event.type === 'change') carrier.dispatchEvent(new Event('change', { bubbles: true }))
}

export const dateRangePlugin: KxedPlugin = {
  name: 'kxed:date-range',
  setup(kxed) {
    return kxed.directive('date-range', ['input', 'change'], (root, event) => rangeEvent(root, event))
  },
}
