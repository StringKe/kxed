import type { BindableElement } from './field-value'

// $set 只更新载体。可见格可能改回原文，故跨 runtime 与按需脚本只标记最后写入方，不存 PIN。
const editedAfterSet = Symbol.for('kxed.editedAfterSet')
type CarrierEditor = HTMLInputElement & { [editedAfterSet]?: boolean }

function noteEdit(this: CarrierEditor) {
  this[editedAfterSet] = true
}

// 程序写控件后通知 runtime 与表单脏检测：input 总发，change 按需。
export function dispatchFieldEvents(control: EventTarget, emitChange = true) {
  if (typeof Event !== 'function' || typeof control.dispatchEvent !== 'function') return
  control.dispatchEvent(new Event('input', { bubbles: true }))
  if (emitChange) control.dispatchEvent(new Event('change', { bubbles: true }))
}

// 值没变时不发 input；change 由调用方决定，值没变也可以发（提交语义与值是否变化无关）。
export function setFieldValue(control: HTMLInputElement, value: string, emitChange: boolean) {
  if (control.value !== value) {
    control.value = value
    dispatchFieldEvents(control, false)
  }
  if (emitChange) control.dispatchEvent(new Event('change', { bubbles: true }))
}

// 用 execCommand 替换 textarea 的 [from, to)，改动才进浏览器撤销栈；它自己派发 input。
// execCommand 已废弃但没有替代 API。返回 false 时退回 setRangeText 并手动派发 input，撤销栈无该步。
export function replaceTextRange(editor: HTMLTextAreaElement, from: number, to: number, text: string) {
  editor.focus()
  editor.setSelectionRange(from, to)
  if (document.execCommand(text === '' ? 'delete' : 'insertText', false, text)) return
  editor.setRangeText(text, from, to, 'end')
  dispatchFieldEvents(editor, false)
}

export function carrierWasSet(input: CarrierEditor): boolean {
  return input[editedAfterSet] === false
}

export function needsCarrierSync(input: CarrierEditor): boolean {
  if (input.disabled || input.readOnly) return false
  const edited = input[editedAfterSet]
  if (edited) delete input[editedAfterSet]
  return edited ?? input.value !== input.defaultValue
}

// $set 的 DOM 写入是 fieldValue 的逆运算：tags/array/radio/checkbox 的形状约定必须与读取端一致，否则写进去的值下一轮读出来就换了形状，脏值回传会把错误形状灌进服务端 field_store。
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
    if (shape !== 'array' && !element.multiple) {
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
      element.checked = (shape === 'boolean' ? asBooleanOption(value) : asText(value)) === element.value
      return true
    }
  }
  element.value = asText(value)
  if (element.dataset.kxedCarrier !== undefined && element.parentElement) {
    for (const editor of element.parentElement.querySelectorAll<CarrierEditor>('input[data-livecell-mask],input[data-kxed-pin-index],input[data-kxed-range-part]')) {
      editor[editedAfterSet] = false
      editor.addEventListener('input', noteEdit, { capture: true, once: true })
    }
  }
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

// 真值判定与服务端 sdui value::boolean_state 同一套集合，避免同一份 store 值在两侧解出不同勾选态。
function booleanState(value: unknown): boolean | undefined {
  if (typeof value === 'boolean') return value
  if (typeof value === 'number') return Number.isNaN(value) ? undefined : value !== 0
  if (typeof value !== 'string') return undefined
  const text = value.trim().toLowerCase()
  if (text === 'true' || text === 'on' || text === 'yes') return true
  if (text === 'false' || text === 'off' || text === 'no') return false
  if (!DECIMAL.test(text)) return undefined
  const number = Number(text)
  return Number.isFinite(number) ? number !== 0 : undefined
}

// 只认十进制文本，Rust f64 解析不接受 0x/0b 前缀，两端才不会各判一套。
const DECIMAL = /^[+-]?(\d+\.?\d*|\.\d+)(e[+-]?\d+)?$/

function asFlag(value: unknown): boolean {
  return booleanState(value) === true
}

// 布尔单选的选项值固定是 "1"/"0"，服务端 boolean_value 同样先归一再比较。
function asBooleanOption(value: unknown): string {
  const state = booleanState(value)
  return state === undefined ? asText(value) : state ? '1' : '0'
}
