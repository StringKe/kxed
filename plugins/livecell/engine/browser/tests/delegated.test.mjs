import assert from 'node:assert/strict'
import { afterEach, test, vi } from 'vite-plus/test'
import { matchesShortcut } from '../extensions/affordances.ts'
import { reorderPlugin } from '../extensions/reorder.ts'
import { Element, Input, setup } from './interaction-support.mjs'

afterEach(() => {
  vi.useRealTimers()
  vi.unstubAllGlobals()
})

test('data-livecell-update sends its JSON value on click for buttons and on change for form controls', () => {
  const harness = setup()
  const button = new Element({ livecellUpdate: 'field:rows.expanded', livecellUpdateValue: '{"$toggle":"r1"}' })
  const clicked = harness.fire('click', button)
  assert.equal(clicked.defaultPrevented, true)
  const checkbox = new Input({ livecellUpdate: 'field:rows.selected', livecellUpdateValue: '{"$toggle":"r2"}' })
  checkbox.type = 'checkbox'
  harness.fire('click', checkbox)
  harness.fire('change', checkbox)
  assert.deepEqual(harness.updates, [
    ['page-a', 'field:rows.expanded', { $toggle: 'r1' }, button],
    ['page-a', 'field:rows.selected', { $toggle: 'r2' }, checkbox],
  ])
  assert.deepEqual(harness.calls, [])
})

test('data-livecell-update without a value or while busy does not send', () => {
  const harness = setup()
  harness.fire('click', new Element({ livecellUpdate: 'field:rows.expanded' }))
  assert.equal(harness.errors.length, 1)
  harness.fire('click', new Element({ livecellUpdate: 'field:rows.expanded', livecellUpdateValue: 'true', kxedBusy: 'true' }))
  assert.deepEqual(harness.updates, [])
})

class Row {
  constructor(container, index, key) {
    this.container = container
    this.dataset = { livecellReorderIndex: String(index), livecellReorderKey: key }
  }
  closest(selector) {
    return selector === '[data-livecell-reorder-index]' ? this : this.container
  }
}

test('reorder directive calls the declared action with the dragged index, drop index and key', async () => {
  vi.stubGlobal('Element', Row)
  let handler
  const calls = []
  reorderPlugin.setup({
    directive(name, events, callback) {
      assert.equal(name, 'reorder')
      assert.deepEqual(events, ['dragstart', 'dragover', 'drop', 'dragend'])
      handler = callback
      return () => {}
    },
    request: { call: (method, params) => (calls.push([method, params]), Promise.resolve()) },
  })
  const table = {}
  const other = {}
  const first = new Row(table, 0, 'a')
  const third = new Row(table, 2, 'c')
  const foreign = new Row(other, 1, 'x')
  const event = (type, target) => {
    const value = { type, target, prevented: false, dataTransfer: { setData() {} }, preventDefault: () => (value.prevented = true) }
    return value
  }
  handler(table, event('dragstart', first), '$table.reorder')
  const over = event('dragover', third)
  handler(table, over, '$table.reorder')
  assert.equal(over.prevented, true)
  handler(other, event('drop', foreign), '$other.reorder')
  handler(table, event('drop', third), '$table.reorder')
  handler(table, event('drop', third), '$table.reorder')
  assert.deepEqual(calls, [['$table.reorder', [0, 2, 'a']]])
})

test('shortcut bindings follow the SDUI syntax and reject unusable keys', () => {
  const key = (value, modifiers = {}) => ({ key: value, metaKey: false, ctrlKey: false, altKey: false, shiftKey: false, ...modifiers })
  assert.equal(matchesShortcut('mod+s', key('s', { metaKey: true })), true)
  assert.equal(matchesShortcut('mod+s', key('S', { ctrlKey: true })), true)
  assert.equal(matchesShortcut('mod+s', key('s')), false)
  assert.equal(matchesShortcut('shift+d', key('D', { shiftKey: true })), true)
  assert.equal(matchesShortcut('escape', key('Escape')), true)
  assert.equal(matchesShortcut("mod+'", key("'", { metaKey: true })), false)
  assert.equal(matchesShortcut('ctrl', key('Control', { ctrlKey: true })), false)
})
