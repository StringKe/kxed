import assert from 'node:assert/strict'
import { afterEach, test, vi } from 'vite-plus/test'
import { binding, Element, Input, setup } from './interaction-support.mjs'

afterEach(() => {
  vi.useRealTimers()
  vi.unstubAllGlobals()
})

test('input change focus and blur call independent actions with typed values and batched model updates', () => {
  const host = setup()
  const input = new Input({ livecellModel: 'field:name', livecellEvents: 'input,change,focus,blur' })
  input.value = 'Alice'
  for (const [event, attribute, method] of [
    ['input', 'Input', 'search'],
    ['change', 'Change', 'select'],
    ['focusin', 'Focus', 'opened'],
    ['focusout', 'Blur', 'validate'],
  ]) {
    input.dataset[`livecellOn${attribute}`] = binding(method, { params: [42], metadata: { source: 'field' }, value: true })
    const fired = host.fire(event, input)
    const call = host.calls.at(-1)
    assert.equal(call[0], method)
    assert.deepEqual(call[2], [42, 'Alice'])
    assert.deepEqual(call[3], { source: 'field' })
    assert.deepEqual(call[4], [{ path: 'field:name', value: 'Alice' }])
    assert.equal(fired.defaultPrevented, false)
  }
  assert.equal(host.updates.length, 0)
  assert.equal(vi.getTimerCount(), 0)
  input.type = 'checkbox'
  input.checked = true
  host.fire('change', input)
  assert.deepEqual(host.calls.at(-1)[2], [42, true])
})

test('keyboard action key filters and self modifiers preserve other native events', () => {
  const host = setup()
  const input = new Input({ livecellOnKeydown: binding('search', { key: 'Enter', prevent: true, value: true }) })
  input.value = 'rust'
  assert.equal(host.fire('keydown', input, { key: 'Escape' }).defaultPrevented, false)
  assert.equal(host.calls.length, 0)
  assert.equal(host.fire('keydown', input, { key: 'Enter' }).defaultPrevented, true)
  assert.deepEqual(host.calls[0][2], ['rust'])
  const parent = new Element({ livecellOnClick: binding('parent', { self: true }) })
  const child = new Element({}, parent)
  assert.equal(host.fire('click', child).defaultPrevented, false)
  assert.equal(host.calls.length, 1)
  assert.equal(host.fire('click', parent).defaultPrevented, true)
  assert.equal(host.calls.at(-1)[0], 'parent')
  const form = new Element({ livecellOnSubmit: binding('save') })
  assert.equal(host.fire('submit', form).defaultPrevented, true)
  assert.equal(host.calls.at(-1)[0], 'save')
})

test('action-only checkbox groups radio groups and multiselects preserve typed selection values', () => {
  const host = setup()
  const group = new Element({ livecellField: 'roles' })
  const inputs = ['admin', 'editor', 'other'].map((value) => {
    const input = new Input({ livecellValue: 'array', livecellOnChange: binding('select', { value: true }) }, group)
    input.type = 'checkbox'
    input.name = value === 'other' ? 'unrelated' : 'roles'
    input.value = value
    input.checked = true
    return input
  })
  group.querySelectorAll = () => inputs
  host.fire('change', inputs[0])
  assert.deepEqual(host.calls.at(-1)[2], [['admin', 'editor']])
  for (const input of inputs) {
    input.type = 'radio'
    delete input.dataset.livecellValue
  }
  inputs[0].checked = false
  host.fire('change', inputs[1])
  assert.deepEqual(host.calls.at(-1)[2], ['editor'])
  const select = new HTMLSelectElement({ livecellValue: 'array', livecellOnChange: binding('select', { value: true }) })
  select.options = [
    { value: 'a', selected: true },
    { value: 'b', selected: false },
    { value: 'c', selected: true },
  ]
  host.fire('change', select)
  assert.deepEqual(host.calls.at(-1)[2], [['a', 'c']])
})

test('debounced actions use the latest event value and preserve independent event timers', () => {
  const host = setup()
  const input = new Input({ livecellOnInput: binding('search', { debounce: 100, value: true }), livecellOnBlur: binding('validate', { debounce: 50, value: true }) })
  input.value = 'A'
  host.fire('input', input)
  vi.advanceTimersByTime(50)
  input.value = 'AB'
  host.fire('input', input)
  host.fire('focusout', input)
  vi.advanceTimersByTime(50)
  assert.deepEqual(
    host.calls.map((call) => [call[0], call[2]]),
    [['validate', ['AB']]],
  )
  vi.advanceTimersByTime(50)
  assert.deepEqual(
    host.calls.map((call) => [call[0], call[2]]),
    [
      ['validate', ['AB']],
      ['search', ['AB']],
    ],
  )
})

test('an in-flight focus action does not discard later blur or input events', () => {
  const host = setup()
  const input = new Input({ kxedBusy: 'true', livecellOnFocus: binding('opened'), livecellOnBlur: binding('closed'), livecellOnInput: binding('search'), livecellOnClick: binding('clicked') })
  host.fire('focusin', input)
  host.fire('input', input)
  host.fire('focusout', input)
  host.fire('click', input)
  assert.deepEqual(
    host.calls.map((call) => call[0]),
    ['opened', 'search', 'closed'],
  )
})

test('throttled actions stop on page replacement clear and disconnected elements', () => {
  const host = setup()
  const input = new Input({ livecellOnInput: binding('search', { throttle: 100, value: true }) })
  input.value = 'A'
  host.fire('input', input)
  input.value = 'B'
  host.fire('input', input)
  vi.advanceTimersByTime(100)
  assert.deepEqual(
    host.calls.map((call) => call[2]),
    [['A'], ['B']],
  )
  host.fire('input', input)
  host.page('page-b')
  vi.advanceTimersByTime(100)
  assert.equal(host.calls.length, 2)
  host.fire('input', input)
  input.isConnected = false
  vi.advanceTimersByTime(100)
  assert.equal(host.calls.length, 2)
  input.isConnected = true
  host.fire('input', input)
  host.interactions.clear()
  vi.advanceTimersByTime(100)
  assert.equal(host.calls.length, 2)
})

test('invalid action data and values fail without evaluating expressions or dispatching models', () => {
  const host = setup()
  const input = new Input({ livecellModel: 'field:query', livecellOnInput: 'alert(1)' })
  host.fire('input', input)
  input.dataset.livecellOnInput = binding('bad', { params: {} })
  host.fire('input', input)
  const container = new Element({ livecellOnClick: binding('bad', { value: true }) })
  host.fire('click', container)
  vi.advanceTimersByTime(200)
  assert.equal(host.errors.length, 3)
  assert.equal(host.calls.length, 0)
  assert.equal(host.updates.length, 0)
})
