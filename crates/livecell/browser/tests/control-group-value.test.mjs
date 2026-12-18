import assert from 'node:assert/strict'
import { test } from 'vite-plus/test'
import { controlGroupValue } from '../dom/field-value.ts'

class FakeInput {
  constructor(type, value, checked = false, dataset = {}) {
    Object.assign(this, { type, value, checked, dataset })
  }
}

class FakeSelect {
  constructor(options, dataset = {}, multiple = false) {
    Object.assign(this, { options, dataset, multiple, value: options.find((o) => o.selected)?.value ?? '' })
  }
}

const options = [
  { selected: true, value: 'a' },
  { selected: false, value: 'b' },
  { selected: true, value: 'c' },
]

test('controlGroupValue reads each control kind with its declared shape', () => {
  globalThis.HTMLInputElement = FakeInput
  globalThis.HTMLSelectElement = FakeSelect
  const cases = [
    ['text', [new FakeInput('text', 'hi')], false, 'hi'],
    ['unchecked checkbox', [new FakeInput('checkbox', 'on', false)], false, false],
    ['checked checkbox', [new FakeInput('checkbox', 'on', true)], false, true],
    ['radio picks checked', [new FakeInput('radio', 'x'), new FakeInput('radio', 'y', true)], false, 'y'],
    ['radio none checked', [new FakeInput('radio', 'x')], false, undefined],
    ['checkbox array', [new FakeInput('checkbox', 'p', true, { livecellValue: 'array' }), new FakeInput('checkbox', 'q', false), new FakeInput('checkbox', 'r', true)], false, ['p', 'r']],
    ['hidden array', [new FakeInput('hidden', 'a, b,,c', false, { livecellValue: 'array' })], false, ['a', 'b', 'c']],
    ['array select', [new FakeSelect(options, { livecellValue: 'array' })], false, ['a', 'c']],
    ['tags unique', [new FakeInput('text', 'a,b,a', false, { livecellValue: 'tags', livecellUnique: '' })], false, ['a', 'b']],
    ['multiple select, string default', [new FakeSelect(options, {}, true)], false, 'a'],
    ['multiple select, array opt-in', [new FakeSelect(options, {}, true)], true, ['a', 'c']],
  ]
  for (const [name, controls, multipleAsArray, expected] of cases) assert.deepEqual(controlGroupValue(controls, multipleAsArray), expected, name)
})
