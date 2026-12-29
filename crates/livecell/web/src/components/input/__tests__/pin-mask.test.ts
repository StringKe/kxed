import { expect, it, vi } from 'vite-plus/test'
import { fake } from '#tests/fake'
import type { KxedBrowser, KxedDirectiveHandler } from '#runtime/behavior/contract'
import { distribute, extractMask, formatMask, maskCaret, parseMask, pinCharacters, pinMaskPlugin } from '../pin-mask'

let focused: FakeElement | null = null

class FakeElement {
  tagName: string
  attributes: Record<string, string>
  dataset: Record<string, string>
  children: FakeElement[] = []
  parentElement: FakeElement | null = null
  value = ''
  disabled = false
  readOnly = false
  selectionStart: number | null = null
  selectionEnd: number | null = null
  selection: [number, number] | null = null
  selected = 0
  events: string[] = []

  constructor(tagName: string, attributes: Record<string, string> = {}, dataset: Record<string, string> = {}) {
    this.tagName = tagName
    this.attributes = attributes
    this.dataset = dataset
  }
  append(child: FakeElement) {
    child.parentElement = this
    this.children.push(child)
    return child
  }
  matches(selector: string) {
    const [, tag, name] = selector.match(/^(\w*)\[([\w-]+)\]$/) ?? []
    if (!name) return false
    return (!tag || tag.toUpperCase() === this.tagName) && name in this.attributes
  }
  descendants(): FakeElement[] {
    return this.children.flatMap((child) => [child, ...child.descendants()])
  }
  querySelectorAll(selector: string) {
    return this.descendants().filter((element) => element.matches(selector))
  }
  querySelector(selector: string) {
    return this.querySelectorAll(selector)[0] ?? null
  }
  focus() {
    focused = this
  }
  select() {
    this.selected += 1
  }
  setSelectionRange(start: number, end: number) {
    this.selection = [start, end]
  }
  dispatchEvent(event: Event) {
    this.events.push(event.type)
    return true
  }
}

function install() {
  vi.stubGlobal('Element', FakeElement)
  const handlers: Record<string, { events: string[]; callback: KxedDirectiveHandler }> = {}
  pinMaskPlugin.setup(
    fake<KxedBrowser>({
      directive(name: string, events: string[], callback: KxedDirectiveHandler) {
        handlers[name] = { events, callback }
        return () => {}
      },
    }),
  )
  return handlers
}

function mountPin(kind = 'number', length = 4) {
  const handlers = install()
  const root = new FakeElement('DIV', { 'data-livecell-pin': kind }, { livecellPin: kind })
  const cells = Array.from({ length }, (_, index) => root.append(new FakeElement('INPUT', { 'data-kxed-pin-index': String(index) })))
  const carrier = root.append(new FakeElement('INPUT', { 'data-kxed-carrier': '' }))
  const fire = (target: FakeElement, type: string, extra = {}) => {
    const event = { type, target, defaultPrevented: false, preventDefault: vi.fn<() => void>(), ...extra }
    handlers.pin.callback(fake<HTMLElement>(root), fake<Event>(event), kind)
    return event
  }
  const type = (cell: FakeElement, data: string) => fire(cell, 'input', { inputType: 'insertText', data, isComposing: false })
  return { root, cells, carrier, fire, type }
}

function mountMask(pattern: string, unmasked = false) {
  const handlers = install()
  const wrap = new FakeElement('DIV')
  const dataset: Record<string, string> = unmasked ? { livecellMask: pattern, kxedMaskUnmasked: '' } : { livecellMask: pattern }
  const input = wrap.append(new FakeElement('INPUT', { 'data-livecell-mask': pattern }, dataset))
  const carrier = wrap.append(new FakeElement('INPUT', { 'data-kxed-carrier': '' }))
  const edit = (value: string, caret = value.length, extra = {}) => {
    input.value = value
    input.selectionStart = caret
    input.selectionEnd = caret
    handlers.mask.callback(fake<HTMLElement>(input), fake<InputEvent>({ type: 'input', target: input, isComposing: false, ...extra }), pattern)
  }
  const keydown = (key: string, start: number, end = start, extra = {}) => {
    input.selectionStart = start
    input.selectionEnd = end
    const event = { type: 'keydown', target: input, key, isComposing: false, preventDefault: vi.fn<() => void>(), ...extra }
    handlers.mask.callback(fake<HTMLElement>(input), fake<Event>(event), pattern)
    return event
  }
  const paste = (text: string, start = input.value.length, end = start) => {
    input.selectionStart = start
    input.selectionEnd = end
    const event = { type: 'paste', target: input, clipboardData: { getData: () => text }, preventDefault: vi.fn<() => void>() }
    handlers.mask.callback(fake<HTMLElement>(input), fake<Event>(event), pattern)
    return event
  }
  return { input, carrier, edit, keydown, paste }
}

it('插件注册 pin 与 mask 指令，并监听它们处理的事件', () => {
  const handlers = install()
  expect(pinMaskPlugin.name).toBe('kxed:pin-mask')
  expect(handlers.pin.events).toStrictEqual(['input', 'keydown', 'paste', 'focusin'])
  expect(handlers.mask.events).toStrictEqual(['input', 'keydown', 'paste'])
})

it('pin 字符按格子类型过滤，distribute 写到最后一格为止', () => {
  expect(pinCharacters('number', '1a-2 3')).toStrictEqual(['1', '2', '3'])
  expect(pinCharacters('alphanumeric', 'a1-B2')).toStrictEqual(['a', '1', 'B', '2'])
  const values = ['', '', '', '']
  expect(distribute(values, 1, ['7', '8'])).toBe(3)
  expect(values).toStrictEqual(['', '7', '8', ''])
  expect(distribute(values, 2, ['1', '2', '3'])).toBe(3)
  expect(values).toStrictEqual(['', '7', '1', '2'])
})

it('输入时填入一格、跳到下一格并写入载体', () => {
  const { cells, carrier, type } = mountPin()
  cells[0].value = '7'
  type(cells[0], '7')
  expect(focused).toBe(cells[1])
  expect(carrier.value).toBe('7')
  expect(carrier.events).toStrictEqual(['input'])
  cells[1].value = '89'
  type(cells[1], '9')
  expect(cells[1].value).toBe('9')
  expect(carrier.value).toBe('79')
  cells[2].value = '1'
  type(cells[2], '1')
  cells[3].value = '2'
  type(cells[3], '2')
  expect(focused).toBe(cells[3])
  expect(carrier.value).toBe('7912')
  expect(carrier.events.slice(-2)).toStrictEqual(['input', 'change'])
})

it('不属于格子类型的字符被丢弃', () => {
  const { cells, carrier, type } = mountPin()
  cells[0].value = 'a'
  type(cells[0], 'a')
  expect(cells[0].value).toBe('')
  expect(carrier.events.length).toBe(0)
  cells[0].value = '5x'
  type(cells[0], 'x')
  expect(cells[0].value).toBe('5')
  expect(carrier.value).toBe('5')

  const letters = mountPin('alphanumeric')
  letters.cells[0].value = 'Q'
  letters.type(letters.cells[0], 'Q')
  expect(letters.carrier.value).toBe('Q')
})

it('空格子里按 Backspace 清掉前一格，方向键在格子间移动', () => {
  const { cells, carrier, fire } = mountPin()
  cells.forEach((cell, index) => {
    cell.value = String(index + 1)
  })
  cells[3].value = ''
  const filled = fire(cells[2], 'keydown', { key: 'Backspace' })
  expect(filled.preventDefault.mock.calls.length).toBe(0)
  const back = fire(cells[3], 'keydown', { key: 'Backspace' })
  expect(back.preventDefault.mock.calls.length).toBe(1)
  expect(cells[2].value).toBe('')
  expect(focused).toBe(cells[2])
  expect(carrier.value).toBe('12')
  expect(fire(cells[0], 'keydown', { key: 'Backspace' }).preventDefault.mock.calls.length).toBe(0)

  fire(cells[1], 'keydown', { key: 'ArrowRight' })
  expect(focused).toBe(cells[2])
  fire(cells[1], 'keydown', { key: 'ArrowLeft' })
  expect(focused).toBe(cells[0])
  fire(cells[1], 'keydown', { key: 'End' })
  expect(focused).toBe(cells[3])
  fire(cells[2], 'keydown', { key: 'Home' })
  expect(focused).toBe(cells[0])
  focused = null
  expect(fire(cells[0], 'keydown', { key: 'ArrowLeft' }).preventDefault.mock.calls.length).toBe(0)
  expect(fire(cells[1], 'keydown', { key: 'ArrowLeft', ctrlKey: true }).preventDefault.mock.calls.length).toBe(0)
  expect(focused).toBe(null)
})

it('粘贴时把过滤后的验证码分到各格', () => {
  const { cells, carrier, fire } = mountPin()
  const clipboard = (text: string) => ({ clipboardData: { getData: () => text } })
  const full = fire(cells[2], 'paste', clipboard('12-34'))
  expect(full.preventDefault.mock.calls.length).toBe(1)
  expect(cells.map((cell) => cell.value)).toStrictEqual(['1', '2', '3', '4'])
  expect(carrier.value).toBe('1234')
  expect(carrier.events).toStrictEqual(['input', 'change'])
  fire(cells[2], 'paste', clipboard('98'))
  expect(cells.map((cell) => cell.value)).toStrictEqual(['1', '2', '9', '8'])
  expect(focused).toBe(cells[3])
  fire(cells[0], 'paste', clipboard('abc'))
  expect(carrier.value).toBe('1298')
})

it('自动填充进一个格子的验证码按粘贴方式分发', () => {
  const { cells, carrier, fire } = mountPin('number', 6)
  cells[0].value = '482193'
  fire(cells[0], 'input', { inputType: 'insertReplacementText', data: null })
  expect(cells.map((cell) => cell.value)).toStrictEqual(['4', '8', '2', '1', '9', '3'])
  expect(carrier.value).toBe('482193')
  expect(focused).toBe(cells[5])
})

it('聚焦时选中格子内容；禁用格子、输入法组合中与载体事件被忽略', () => {
  const { cells, carrier, fire } = mountPin()
  fire(cells[1], 'focusin')
  expect(cells[1].selected).toBe(1)
  fire(carrier, 'input')
  expect(carrier.events.length).toBe(0)
  cells[0].value = '1'
  fire(cells[0], 'input', { inputType: 'insertCompositionText', data: '1', isComposing: true })
  expect(carrier.events.length).toBe(0)
  cells[0].disabled = true
  fire(cells[0], 'input', { inputType: 'insertText', data: '1' })
  cells[1].readOnly = true
  fire(cells[1], 'paste', { clipboardData: { getData: () => '1234' } })
  expect(carrier.events.length).toBe(0)
})

it('掩码辅助函数提取占位字符、按需格式化并定位光标', () => {
  const tokens = parseMask('(999) 999-9999')
  expect(tokens.length).toBe(14)
  expect(extractMask(tokens, '(555) 123-4567')).toBe('5551234567')
  expect(extractMask(tokens, '555abc1234567')).toBe('5551234567')
  expect(formatMask(tokens, '')).toBe('')
  expect(formatMask(tokens, '555')).toBe('(555')
  expect(formatMask(tokens, '5551')).toBe('(555) 1')
  expect(formatMask(tokens, '5551234567')).toBe('(555) 123-4567')
  expect(maskCaret(tokens, '(555) 1', 4)).toBe(7)
  expect(maskCaret(tokens, '(555) 1', 0)).toBe(0)

  const escaped = parseMask('+\\9 999%')
  expect(escaped.slice(0, 2)).toStrictEqual([{ literal: '+' }, { literal: '9' }])
  expect(formatMask(escaped, '123')).toBe('+9 123%')
  const mixed = parseMask('aa-*9')
  expect(extractMask(mixed, 'A1B-#2')).toBe('AB#2')
  expect(formatMask(mixed, 'AB#2')).toBe('AB-#2')
  expect(extractMask(mixed, 'AB-\u0007#2')).toBe('AB#2')
})

it('掩码输入框边输入边格式化，保持光标并写入载体', () => {
  const { input, carrier, edit } = mountMask('(999) 999-9999')
  edit('5551')
  expect(input.value).toBe('(555) 1')
  expect(input.selection).toStrictEqual([7, 7])
  expect(carrier.value).toBe('(555) 1')
  expect(carrier.events).toStrictEqual(['input'])
  edit('(55) 123-4567', 3)
  expect(input.value).toBe('(551) 234-567')
  expect(input.selection).toStrictEqual([3, 3])
  edit('5551234567')
  expect(carrier.value).toBe('(555) 123-4567')
  expect(carrier.events.slice(-2)).toStrictEqual(['input', 'change'])
})

it('unmasked 输入框让载体带原始值，组合输入中或禁用时不处理', () => {
  const { input, carrier, edit } = mountMask('(999) 999-9999', true)
  edit('(555) 123-4567')
  expect(input.value).toBe('(555) 123-4567')
  expect(input.selection).toBe(null)
  expect(carrier.value).toBe('5551234567')
  edit('55a', 3, { isComposing: true })
  expect(input.value).toBe('55a')
  input.disabled = true
  edit('77')
  expect(input.value).toBe('77')
  expect(carrier.value).toBe('5551234567')
})

it('电话掩码格式化实际数字，Backspace 跳过字面分隔符，并能处理粘贴', () => {
  const format = (digits: string) => `(${digits.slice(0, 3)}) ${digits.slice(3, 6)}-${digits.slice(6, 10)}`
  for (let seed = 0; seed < 10; seed++) {
    const { input, carrier, edit, keydown, paste } = mountMask('(999) 999-9999')
    const digits = Array.from({ length: 11 }, (_, i) => (seed + i) % 10).join('')
    edit(digits)
    expect(input.value).toBe(format(digits))
    expect(carrier.value).toBe(input.value)
    expect(carrier.events.slice(-2)).toStrictEqual(['input', 'change'])
    let raw = digits.slice(0, 10)
    for (const index of seed % 2 ? [2, 5] : [5, 2]) {
      const pos = index === 2 ? 6 : 10
      const back = keydown('Backspace', pos)
      expect(back.preventDefault.mock.calls.length).toBe(1)
      raw = raw.slice(0, index) + raw.slice(index + 1)
      expect(input.value).toBe(format(raw))
      expect(carrier.value).toBe(input.value)
      const caret = index === 2 ? 3 : 8
      expect(input.selection).toStrictEqual([caret, caret])
    }
    const pasted = paste(digits.split('').join(seed % 2 ? ' ' : '-'), 0, input.value.length)
    expect(pasted.preventDefault.mock.calls.length).toBe(1)
    expect(input.value).toBe(format(digits))
    expect(carrier.value).toBe(input.value)
  }
})
