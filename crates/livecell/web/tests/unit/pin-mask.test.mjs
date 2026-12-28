import assert from 'node:assert/strict'
import { test, vi } from 'vite-plus/test'
import { distribute, extractMask, formatMask, maskCaret, parseMask, pinCharacters, pinMaskPlugin } from '../../src/extensions/pin-mask.ts'

class FakeElement {
  constructor(tagName, attributes = {}, dataset = {}) {
    this.tagName = tagName
    this.attributes = attributes
    this.dataset = dataset
    this.children = []
    this.parentElement = null
    this.value = ''
    this.disabled = false
    this.readOnly = false
    this.selectionStart = null
    this.selection = null
    this.selected = 0
    this.events = []
  }
  append(child) {
    child.parentElement = this
    this.children.push(child)
    return child
  }
  matches(selector) {
    const [, tag, name] = selector.match(/^(\w*)\[([\w-]+)\]$/) || []
    if (!name) return false
    return (!tag || tag.toUpperCase() === this.tagName) && name in this.attributes
  }
  descendants() {
    return this.children.flatMap((child) => [child, ...child.descendants()])
  }
  querySelectorAll(selector) {
    return this.descendants().filter((element) => element.matches(selector))
  }
  querySelector(selector) {
    return this.querySelectorAll(selector)[0] || null
  }
  focus() {
    globalThis.focused = this
  }
  select() {
    this.selected += 1
  }
  setSelectionRange(start, end) {
    this.selection = [start, end]
  }
  dispatchEvent(event) {
    this.events.push(event.type)
    return true
  }
}

function install() {
  vi.stubGlobal('Element', FakeElement)
  const handlers = {}
  pinMaskPlugin.setup({
    directive(name, events, callback) {
      handlers[name] = { events, callback }
      return () => {}
    },
  })
  return handlers
}

function mountPin(kind = 'number', length = 4) {
  const handlers = install()
  const root = new FakeElement('DIV', { 'data-livecell-pin': kind }, { livecellPin: kind })
  const cells = Array.from({ length }, (_, index) => root.append(new FakeElement('INPUT', { 'data-kxed-pin-index': String(index) })))
  const carrier = root.append(new FakeElement('INPUT', { 'data-kxed-carrier': '' }))
  const fire = (target, type, extra = {}) => {
    const event = { type, target, defaultPrevented: false, preventDefault: vi.fn(), ...extra }
    handlers.pin.callback(root, event, kind)
    return event
  }
  const type = (cell, data) => fire(cell, 'input', { inputType: 'insertText', data, isComposing: false })
  return { root, cells, carrier, fire, type }
}

function mountMask(pattern, unmasked = false) {
  const handlers = install()
  const wrap = new FakeElement('DIV')
  const dataset = unmasked ? { livecellMask: pattern, kxedMaskUnmasked: '' } : { livecellMask: pattern }
  const input = wrap.append(new FakeElement('INPUT', { 'data-livecell-mask': pattern }, dataset))
  const carrier = wrap.append(new FakeElement('INPUT', { 'data-kxed-carrier': '' }))
  const edit = (value, caret = value.length, extra = {}) => {
    input.value = value
    input.selectionStart = caret
    input.selectionEnd = caret
    handlers.mask.callback(input, { type: 'input', target: input, isComposing: false, ...extra }, pattern)
  }
  const keydown = (key, start, end = start, extra = {}) => {
    input.selectionStart = start
    input.selectionEnd = end
    const event = { type: 'keydown', target: input, key, isComposing: false, preventDefault: vi.fn(), ...extra }
    handlers.mask.callback(input, event, pattern)
    return event
  }
  const paste = (text, start = input.value.length, end = start) => {
    input.selectionStart = start
    input.selectionEnd = end
    const event = { type: 'paste', target: input, clipboardData: { getData: () => text }, preventDefault: vi.fn() }
    handlers.mask.callback(input, event, pattern)
    return event
  }
  return { input, carrier, edit, keydown, paste }
}

test('the plugin registers the pin and mask directives on the events it handles', () => {
  const handlers = install()
  assert.equal(pinMaskPlugin.name, 'kxed:pin-mask')
  assert.deepEqual(handlers.pin.events, ['input', 'keydown', 'paste', 'focusin'])
  assert.deepEqual(handlers.mask.events, ['input', 'keydown', 'paste'])
})

test('pin characters follow the cell type and distribute clamps to the last cell', () => {
  assert.deepEqual(pinCharacters('number', '1a-2 3'), ['1', '2', '3'])
  assert.deepEqual(pinCharacters('alphanumeric', 'a1-B2'), ['a', '1', 'B', '2'])
  const values = ['', '', '', '']
  assert.equal(distribute(values, 1, ['7', '8']), 3)
  assert.deepEqual(values, ['', '7', '8', ''])
  assert.equal(distribute(values, 2, ['1', '2', '3']), 3)
  assert.deepEqual(values, ['', '7', '1', '2'])
})

test('typing fills one cell, jumps to the next and writes the carrier', () => {
  const { cells, carrier, type } = mountPin()
  cells[0].value = '7'
  type(cells[0], '7')
  assert.equal(globalThis.focused, cells[1])
  assert.equal(carrier.value, '7')
  assert.deepEqual(carrier.events, ['input'])
  cells[1].value = '89'
  type(cells[1], '9')
  assert.equal(cells[1].value, '9')
  assert.equal(carrier.value, '79')
  cells[2].value = '1'
  type(cells[2], '1')
  cells[3].value = '2'
  type(cells[3], '2')
  assert.equal(globalThis.focused, cells[3])
  assert.equal(carrier.value, '7912')
  assert.deepEqual(carrier.events.slice(-2), ['input', 'change'])
})

test('characters outside the cell type are dropped', () => {
  const { cells, carrier, type } = mountPin()
  cells[0].value = 'a'
  type(cells[0], 'a')
  assert.equal(cells[0].value, '')
  assert.equal(carrier.events.length, 0)
  cells[0].value = '5x'
  type(cells[0], 'x')
  assert.equal(cells[0].value, '5')
  assert.equal(carrier.value, '5')

  const letters = mountPin('alphanumeric')
  letters.cells[0].value = 'Q'
  letters.type(letters.cells[0], 'Q')
  assert.equal(letters.carrier.value, 'Q')
})

test('backspace in an empty cell clears the previous one and arrows move between cells', () => {
  const { cells, carrier, fire } = mountPin()
  cells.forEach((cell, index) => {
    cell.value = String(index + 1)
  })
  cells[3].value = ''
  const filled = fire(cells[2], 'keydown', { key: 'Backspace' })
  assert.equal(filled.preventDefault.mock.calls.length, 0)
  const back = fire(cells[3], 'keydown', { key: 'Backspace' })
  assert.equal(back.preventDefault.mock.calls.length, 1)
  assert.equal(cells[2].value, '')
  assert.equal(globalThis.focused, cells[2])
  assert.equal(carrier.value, '12')
  assert.equal(fire(cells[0], 'keydown', { key: 'Backspace' }).preventDefault.mock.calls.length, 0)

  fire(cells[1], 'keydown', { key: 'ArrowRight' })
  assert.equal(globalThis.focused, cells[2])
  fire(cells[1], 'keydown', { key: 'ArrowLeft' })
  assert.equal(globalThis.focused, cells[0])
  fire(cells[1], 'keydown', { key: 'End' })
  assert.equal(globalThis.focused, cells[3])
  fire(cells[2], 'keydown', { key: 'Home' })
  assert.equal(globalThis.focused, cells[0])
  globalThis.focused = null
  assert.equal(fire(cells[0], 'keydown', { key: 'ArrowLeft' }).preventDefault.mock.calls.length, 0)
  assert.equal(fire(cells[1], 'keydown', { key: 'ArrowLeft', ctrlKey: true }).preventDefault.mock.calls.length, 0)
  assert.equal(globalThis.focused, null)
})

test('paste spreads the filtered code across cells', () => {
  const { cells, carrier, fire } = mountPin()
  const clipboard = (text) => ({ clipboardData: { getData: () => text } })
  const full = fire(cells[2], 'paste', clipboard('12-34'))
  assert.equal(full.preventDefault.mock.calls.length, 1)
  assert.deepEqual(
    cells.map((cell) => cell.value),
    ['1', '2', '3', '4'],
  )
  assert.equal(carrier.value, '1234')
  assert.deepEqual(carrier.events, ['input', 'change'])
  fire(cells[2], 'paste', clipboard('98'))
  assert.deepEqual(
    cells.map((cell) => cell.value),
    ['1', '2', '9', '8'],
  )
  assert.equal(globalThis.focused, cells[3])
  fire(cells[0], 'paste', clipboard('abc'))
  assert.equal(carrier.value, '1298')
})

test('an autofilled code in one cell is distributed like a paste', () => {
  const { cells, carrier, fire } = mountPin('number', 6)
  cells[0].value = '482193'
  fire(cells[0], 'input', { inputType: 'insertReplacementText', data: null })
  assert.deepEqual(
    cells.map((cell) => cell.value),
    ['4', '8', '2', '1', '9', '3'],
  )
  assert.equal(carrier.value, '482193')
  assert.equal(globalThis.focused, cells[5])
})

test('focus selects the cell while disabled cells, composition and carrier events are ignored', () => {
  const { cells, carrier, fire } = mountPin()
  fire(cells[1], 'focusin')
  assert.equal(cells[1].selected, 1)
  fire(carrier, 'input')
  assert.equal(carrier.events.length, 0)
  cells[0].value = '1'
  fire(cells[0], 'input', { inputType: 'insertCompositionText', data: '1', isComposing: true })
  assert.equal(carrier.events.length, 0)
  cells[0].disabled = true
  fire(cells[0], 'input', { inputType: 'insertText', data: '1' })
  cells[1].readOnly = true
  fire(cells[1], 'paste', { clipboardData: { getData: () => '1234' } })
  assert.equal(carrier.events.length, 0)
})

test('mask helpers extract slot characters, format lazily and place the caret', () => {
  const tokens = parseMask('(999) 999-9999')
  assert.equal(tokens.length, 14)
  assert.equal(extractMask(tokens, '(555) 123-4567'), '5551234567')
  assert.equal(extractMask(tokens, '555abc1234567'), '5551234567')
  assert.equal(formatMask(tokens, ''), '')
  assert.equal(formatMask(tokens, '555'), '(555')
  assert.equal(formatMask(tokens, '5551'), '(555) 1')
  assert.equal(formatMask(tokens, '5551234567'), '(555) 123-4567')
  assert.equal(maskCaret(tokens, '(555) 1', 4), 7)
  assert.equal(maskCaret(tokens, '(555) 1', 0), 0)

  const escaped = parseMask('+\\9 999%')
  assert.deepEqual(escaped.slice(0, 2), [{ literal: '+' }, { literal: '9' }])
  assert.equal(formatMask(escaped, '123'), '+9 123%')
  const mixed = parseMask('aa-*9')
  assert.equal(extractMask(mixed, 'A1B-#2'), 'AB#2')
  assert.equal(formatMask(mixed, 'AB#2'), 'AB-#2')
  assert.equal(extractMask(mixed, 'AB-\u0007#2'), 'AB#2')
})

test('mask input formats while typing, keeps the caret and writes the carrier', () => {
  const { input, carrier, edit } = mountMask('(999) 999-9999')
  edit('5551')
  assert.equal(input.value, '(555) 1')
  assert.deepEqual(input.selection, [7, 7])
  assert.equal(carrier.value, '(555) 1')
  assert.deepEqual(carrier.events, ['input'])
  edit('(55) 123-4567', 3)
  assert.equal(input.value, '(551) 234-567')
  assert.deepEqual(input.selection, [3, 3])
  edit('5551234567')
  assert.equal(carrier.value, '(555) 123-4567')
  assert.deepEqual(carrier.events.slice(-2), ['input', 'change'])
})

test('unmasked inputs carry the raw value and composition or disabled inputs are left alone', () => {
  const { input, carrier, edit } = mountMask('(999) 999-9999', true)
  edit('(555) 123-4567')
  assert.equal(input.value, '(555) 123-4567')
  assert.equal(input.selection, null)
  assert.equal(carrier.value, '5551234567')
  edit('55a', 3, { isComposing: true })
  assert.equal(input.value, '55a')
  input.disabled = true
  edit('77')
  assert.equal(input.value, '77')
  assert.equal(carrier.value, '5551234567')
})

test('phone mask formats real digits, skips literal separators on backspace and handles paste', () => {
  const format = (digits) => `(${digits.slice(0, 3)}) ${digits.slice(3, 6)}-${digits.slice(6, 10)}`
  for (let seed = 0; seed < 10; seed++) {
    const { input, carrier, edit, keydown, paste } = mountMask('(999) 999-9999')
    const digits = Array.from({ length: 11 }, (_, i) => (seed + i) % 10).join('')
    edit(digits)
    assert.equal(input.value, format(digits))
    assert.equal(carrier.value, input.value)
    assert.deepEqual(carrier.events.slice(-2), ['input', 'change'])
    let raw = digits.slice(0, 10)
    for (const index of seed % 2 ? [2, 5] : [5, 2]) {
      const pos = index === 2 ? 6 : 10
      const back = keydown('Backspace', pos)
      assert.equal(back.preventDefault.mock.calls.length, 1)
      raw = raw.slice(0, index) + raw.slice(index + 1)
      assert.equal(input.value, format(raw))
      assert.equal(carrier.value, input.value)
      const caret = index === 2 ? 3 : 8
      assert.deepEqual(input.selection, [caret, caret])
    }
    const pasted = paste(digits.split('').join(seed % 2 ? ' ' : '-'), 0, input.value.length)
    assert.equal(pasted.preventDefault.mock.calls.length, 1)
    assert.equal(input.value, format(digits))
    assert.equal(carrier.value, input.value)
  }
})
