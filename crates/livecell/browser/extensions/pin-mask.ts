import { needsCarrierSync } from '../dom/field-write'
import type { KxedPlugin } from './hooks'

// PinInput 与 MaskInput 的编辑行为。可见输入框只是编辑面，整值写进带 data-kxed-carrier 的隐藏载体后派发 input，runtime 照常从载体回传；长度、字符集与 mask 由服务端复核，这里只负责手感。
const CELL = 'input[data-kxed-pin-index]'
const CARRIER = 'input[data-kxed-carrier]'

export type MaskToken = { slot: 'digit' | 'letter' | 'any' } | { literal: string }

export function pinAccepts(kind: string, character: string): boolean {
  return kind === 'alphanumeric' ? /^[A-Za-z0-9]$/.test(character) : /^[0-9]$/.test(character)
}

export function pinCharacters(kind: string, text: string): string[] {
  return Array.from(text).filter((character) => pinAccepts(kind, character))
}

// 从 start 起逐格写入，返回写完后应聚焦的格。
export function distribute(values: string[], start: number, characters: readonly string[]): number {
  let index = start
  for (const character of characters) {
    if (index >= values.length) break
    values[index] = character
    index += 1
  }
  return Math.min(index, values.length - 1)
}

function writeCarrier(carrier: HTMLInputElement | null, value: string, complete: boolean) {
  if (!carrier || carrier.value === value) return
  carrier.value = value
  carrier.dispatchEvent(new Event('input', { bubbles: true }))
  if (complete) carrier.dispatchEvent(new Event('change', { bubbles: true }))
}

function pinEvent(root: HTMLElement, event: Event) {
  if (event.defaultPrevented || !(event.target instanceof Element) || !event.target.matches(CELL)) return
  const cell = event.target as HTMLInputElement
  if (cell.disabled || cell.readOnly) return
  const cells = Array.from(root.querySelectorAll<HTMLInputElement>(CELL))
  const index = cells.indexOf(cell)
  const kind = root.dataset.livecellPin || 'number'
  const sync = () => {
    const value = cells.map((entry) => entry.value).join('')
    writeCarrier(root.querySelector<HTMLInputElement>(CARRIER), value, value.length === cells.length)
  }
  const fill = (start: number, characters: readonly string[]) => {
    const values = cells.map((entry) => entry.value)
    const next = distribute(values, start, characters)
    values.forEach((value, position) => {
      cells[position].value = value
    })
    cells[next].focus()
    sync()
  }
  if (event.type === 'focusin') return cell.select()
  if (event.type === 'paste') {
    event.preventDefault()
    const characters = pinCharacters(kind, (event as ClipboardEvent).clipboardData?.getData('text') || '')
    if (characters.length > 0) fill(characters.length >= cells.length ? 0 : index, characters)
    return
  }
  if (event.type === 'keydown') return pinKey(cells, index, event as KeyboardEvent, sync)
  if (event.type !== 'input' || (event as InputEvent).isComposing) return
  const input = event as InputEvent
  // 格里已有字符时键入会拼出两个字符，只保留新键入的那一个。
  if (input.inputType === 'insertText' && input.data && Array.from(input.data).length === 1) {
    if (!pinAccepts(kind, input.data)) {
      cell.value = pinCharacters(kind, cell.value)[0] || ''
      return sync()
    }
    cell.value = input.data
    if (index + 1 < cells.length) cells[index + 1].focus()
    return sync()
  }
  const characters = pinCharacters(kind, cell.value)
  if (characters.length > 1) return fill(index, characters)
  cell.value = characters[0] || ''
  sync()
}

function pinKey(cells: HTMLInputElement[], index: number, event: KeyboardEvent, sync: () => void) {
  if (event.altKey || event.ctrlKey || event.metaKey) return
  if (event.key === 'Backspace' && cells[index].value === '' && index > 0) {
    event.preventDefault()
    cells[index - 1].value = ''
    cells[index - 1].focus()
    return sync()
  }
  const targets: Record<string, number> = { ArrowLeft: index - 1, ArrowRight: index + 1, Home: 0, End: cells.length - 1 }
  const next = targets[event.key]
  if (next === undefined || next < 0 || next >= cells.length || next === index) return
  event.preventDefault()
  cells[next].focus()
}

export function parseMask(pattern: string): MaskToken[] {
  const tokens: MaskToken[] = []
  const characters = Array.from(pattern)
  for (let index = 0; index < characters.length; index += 1) {
    const character = characters[index]
    if (character === '9') tokens.push({ slot: 'digit' })
    else if (character === 'a') tokens.push({ slot: 'letter' })
    else if (character === '*') tokens.push({ slot: 'any' })
    else if (character === '\\') {
      index += 1
      tokens.push({ literal: index < characters.length ? characters[index] : '\\' })
    } else tokens.push({ literal: character })
  }
  return tokens
}

// 与服务端 char::is_control 一致：C0、DEL 与 C1 控制字符不进任何槽位。
function slotAccepts(slot: 'digit' | 'letter' | 'any', character: string): boolean {
  if (slot === 'digit') return /^[0-9]$/.test(character)
  if (slot === 'letter') return /^[A-Za-z]$/.test(character)
  const code = character.codePointAt(0) || 0
  return !(code <= 0x1f || (code >= 0x7f && code <= 0x9f))
}

// 从任意文本里按顺序取出槽位字符：与当前位置字面量相同的字符算作字面量，其余字面量视为自动补全后跳过，放不进当前槽位的字符丢弃。
export function extractMask(tokens: readonly MaskToken[], text: string): string {
  let raw = ''
  let position = 0
  for (const character of Array.from(text)) {
    while (position < tokens.length) {
      const token = tokens[position]
      if (!('literal' in token) || token.literal === character) break
      position += 1
    }
    if (position >= tokens.length) break
    const token = tokens[position]
    if ('literal' in token) position += 1
    else if (slotAccepts(token.slot, character)) {
      raw += character
      position += 1
    }
  }
  return raw
}

// 与服务端 Mask::format 同一规则：字面量只在其后有槽位被填时输出，填满后补上结尾字面量。
export function formatMask(tokens: readonly MaskToken[], raw: string): string {
  const characters = Array.from(raw)
  let output = ''
  let pending = ''
  let next = 0
  for (const token of tokens) {
    if ('literal' in token) {
      pending += token.literal
      continue
    }
    if (next >= characters.length) return output
    output += pending + characters[next]
    pending = ''
    next += 1
  }
  return output + pending
}

// 第 rawBefore 个槽位字符之后的 UTF-16 偏移，光标因此停在用户刚输入的字符之后。
export function maskCaret(tokens: readonly MaskToken[], formatted: string, rawBefore: number): number {
  if (rawBefore <= 0) return 0
  const characters = Array.from(formatted)
  let offset = 0
  let count = 0
  for (let index = 0; index < characters.length; index += 1) {
    offset += characters[index].length
    if (index < tokens.length && 'slot' in tokens[index]) {
      count += 1
      if (count === rawBefore) return offset
    }
  }
  return offset
}

function commitMask(input: HTMLInputElement, tokens: readonly MaskToken[], raw: string, caretRaw: number) {
  const formatted = formatMask(tokens, raw)
  if (formatted !== input.value) {
    input.value = formatted
    const at = maskCaret(tokens, formatted, caretRaw)
    input.setSelectionRange(at, at)
  }
  const slots = tokens.filter((token) => 'slot' in token).length
  const carried = input.dataset.kxedMaskUnmasked === undefined ? formatted : raw
  writeCarrier(input.parentElement?.querySelector<HTMLInputElement>(CARRIER) || null, carried, raw.length === slots)
}

// 光标紧邻分隔字面量（如 `) `、`-`）右侧时，原生退格只会删掉字面量随后又被补回；这里跨过字面量直接删除前一个槽位字符。
function maskBackspace(input: HTMLInputElement, tokens: readonly MaskToken[], event: KeyboardEvent) {
  if (event.key !== 'Backspace' || event.altKey || event.ctrlKey || event.metaKey || event.isComposing) return
  const start = input.selectionStart
  const end = input.selectionEnd ?? start
  if (start === null || start !== end || start <= 0) return
  const prefixChars = Array.from(input.value.slice(0, start))
  const prevIndex = prefixChars.length - 1
  if (prevIndex >= tokens.length || !('literal' in tokens[prevIndex])) return
  event.preventDefault()
  const rawBefore = Array.from(extractMask(tokens, input.value.slice(0, start))).length
  if (rawBefore <= 0) return input.setSelectionRange(0, 0)
  const rawChars = Array.from(extractMask(tokens, input.value))
  rawChars.splice(rawBefore - 1, 1)
  const nextRaw = rawChars.join('')
  const formatted = formatMask(tokens, nextRaw)
  input.value = formatted
  const at = maskCaret(tokens, formatted, rawBefore - 1)
  input.setSelectionRange(at, at)
  const slots = tokens.filter((token) => 'slot' in token).length
  const carried = input.dataset.kxedMaskUnmasked === undefined ? formatted : nextRaw
  writeCarrier(input.parentElement?.querySelector<HTMLInputElement>(CARRIER) || null, carried, nextRaw.length === slots)
}

// 拦截粘贴以绕过浏览器 maxlength 对带分隔符长文本的提前截断。
function maskPaste(input: HTMLInputElement, tokens: readonly MaskToken[], event: ClipboardEvent) {
  const pasted = event.clipboardData?.getData('text')
  if (pasted === undefined) return
  event.preventDefault()
  const text = input.value
  const start = input.selectionStart ?? text.length
  const end = input.selectionEnd ?? start
  const merged = text.slice(0, start) + pasted + text.slice(end)
  const raw = extractMask(tokens, merged)
  const caretRaw = extractMask(tokens, text.slice(0, start) + pasted).length
  commitMask(input, tokens, raw, caretRaw)
}

function maskEvent(field: HTMLElement, event: Event) {
  if (event.target !== field) return
  const input = field as HTMLInputElement
  if (input.disabled || input.readOnly) return
  const tokens = parseMask(input.dataset.livecellMask || '')
  if (event.type === 'keydown') return maskBackspace(input, tokens, event as KeyboardEvent)
  if (event.type === 'paste') return maskPaste(input, tokens, event as ClipboardEvent)
  if (event.type !== 'input' || (event as InputEvent).isComposing) return
  const text = input.value
  const caret = input.selectionStart ?? text.length
  const raw = extractMask(tokens, text)
  const caretRaw = extractMask(tokens, text.slice(0, caret)).length
  commitMask(input, tokens, raw, caretRaw)
}

export function syncCarriers(scope: Element) {
  for (const input of scope.querySelectorAll<HTMLInputElement>('input[data-livecell-mask]')) {
    if (!needsCarrierSync(input)) continue
    const tokens = parseMask(input.dataset.livecellMask || '')
    const raw = extractMask(tokens, input.value)
    commitMask(input, tokens, raw, Array.from(raw).length)
  }
  for (const root of scope.querySelectorAll<HTMLElement>('[data-livecell-pin]')) {
    const cells = Array.from(root.querySelectorAll<HTMLInputElement>(CELL))
    if (cells.some(needsCarrierSync)) {
      const value = cells.map((cell) => cell.value).join('')
      writeCarrier(root.querySelector<HTMLInputElement>(CARRIER), value, value.length === cells.length)
    }
  }
}

export const pinMaskPlugin: KxedPlugin = {
  name: 'kxed:pin-mask',
  setup(kxed) {
    const pin = kxed.directive('pin', ['input', 'keydown', 'paste', 'focusin'], (root, event) => pinEvent(root, event))
    const mask = kxed.directive('mask', ['input', 'keydown', 'paste'], (field, event) => maskEvent(field, event))
    return () => {
      pin()
      mask()
    }
  },
}
