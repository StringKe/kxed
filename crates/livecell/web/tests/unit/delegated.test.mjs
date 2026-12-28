import assert from 'node:assert/strict'
import { afterEach, test, vi } from 'vite-plus/test'
import { matchesShortcut } from '../../src/extensions/affordances.ts'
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
