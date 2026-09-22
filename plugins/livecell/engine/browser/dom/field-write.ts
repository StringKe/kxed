import type { BindableElement } from './field-value'

// $set 的 DOM 写入是 fieldValue 的逆运算：tags/array/radio/checkbox 的形状约定必须与读取端
// 一致，否则写进去的值下一轮读出来就换了形状，脏值回传会把错误形状灌进服务端 field_store。
export function writeFieldValue(elements: readonly BindableElement[], value: unknown): boolean {
  let written = false
  for (const element of elements) written = writeControl(element, value) || written
  return written
}

function writeControl(element: BindableElement, value: unknown): boolean {
  const shape = element.dataset.livecellValue
  if (shape === 'tags') {
    element.value = joinValues(value, element.dataset.livecellSeparator || ',')
    return true
  }
  if (typeof HTMLSelectElement !== 'undefined' && element instanceof HTMLSelectElement) {
    if (shape !== 'array') {
      element.value = asText(value)
      return true
    }
    const wanted = new Set(asList(value))
    for (let index = 0; index < element.options.length; index += 1) element.options[index].selected = wanted.has(element.options[index].value)
    return true
  }
  if (typeof HTMLInputElement !== 'undefined' && element instanceof HTMLInputElement) {
    // searchable Select 的 combobox hidden input 用分隔符拼接承载多选值。
    if (shape === 'array' && element.type === 'hidden') {
      element.value = joinValues(value, element.dataset.livecellSeparator || ',')
      return true
    }
    if (element.type === 'checkbox') {
      element.checked = shape === 'array' ? asList(value).indexOf(element.value) >= 0 : asFlag(value)
      return true
    }
    if (element.type === 'radio') {
      element.checked = asText(value) === element.value
      return true
    }
  }
  element.value = asText(value)
  return true
}

function joinValues(value: unknown, separator: string): string {
  return asList(value).join(separator)
}

function asList(value: unknown): string[] {
  if (Array.isArray(value)) return value.map(asText)
  const text = asText(value)
  return text ? [text] : []
}

function asText(value: unknown): string {
  if (value === null || value === undefined) return ''
  if (typeof value === 'string') return value
  if (typeof value === 'number' || typeof value === 'boolean') return String(value)
  try {
    return JSON.stringify(value) ?? ''
  } catch {
    return ''
  }
}

// checkbox 的真值判定与服务端 bind_flag 一致，避免同一份 store 值在两侧解出不同勾选态。
function asFlag(value: unknown): boolean {
  if (typeof value === 'boolean') return value
  if (typeof value === 'number') return value === 1
  return value === 'true' || value === '1' || value === 'on'
}
