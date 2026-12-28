import assert from 'node:assert/strict'
import { test } from 'vite-plus/test'
import { dispatchFieldEvents, setFieldValue } from '../../src/dom/field-write.ts'

function control(value = '') {
  const events = []
  return {
    value,
    events,
    dispatchEvent(event) {
      events.push([event.type, event.bubbles])
    },
  }
}

test('dispatchFieldEvents sends input and change, or input only', () => {
  const both = control()
  dispatchFieldEvents(both)
  assert.deepEqual(both.events, [
    ['input', true],
    ['change', true],
  ])
  const inputOnly = control()
  dispatchFieldEvents(inputOnly, false)
  assert.deepEqual(inputOnly.events, [['input', true]])
})

test('setFieldValue skips input when unchanged but still honours change', () => {
  const same = control('a')
  setFieldValue(same, 'a', true)
  assert.deepEqual(same.events, [['change', true]])
  const changed = control('a')
  setFieldValue(changed, 'b', false)
  assert.equal(changed.value, 'b')
  assert.deepEqual(changed.events, [['input', true]])
  const both = control('a')
  setFieldValue(both, 'b', true)
  assert.deepEqual(both.events, [
    ['input', true],
    ['change', true],
  ])
})
