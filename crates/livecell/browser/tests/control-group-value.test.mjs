import assert from 'node:assert/strict'
import { test } from 'vite-plus/test'
import { controlGroupValue, fieldValue } from '../dom/field-value.ts'
import { writeFieldValue } from '../dom/field-write.ts'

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
    ['text', [new FakeInput('text', 'hi')], 'hi'],
    ['unchecked checkbox', [new FakeInput('checkbox', 'on', false)], false],
    ['checked checkbox', [new FakeInput('checkbox', 'on', true)], true],
    ['radio picks checked', [new FakeInput('radio', 'x'), new FakeInput('radio', 'y', true)], 'y'],
    ['radio none checked', [new FakeInput('radio', 'x')], undefined],
    ['checkbox array', [new FakeInput('checkbox', 'p', true, { livecellValue: 'array' }), new FakeInput('checkbox', 'q', false), new FakeInput('checkbox', 'r', true)], ['p', 'r']],
    ['hidden array', [new FakeInput('hidden', 'a, b,,c', false, { livecellValue: 'array' })], ['a', 'b', 'c']],
    ['array select', [new FakeSelect(options, { livecellValue: 'array' })], ['a', 'c']],
    ['tags unique', [new FakeInput('text', 'a,b,a', false, { livecellValue: 'tags', livecellUnique: '' })], ['a', 'b']],
    ['multiple select', [new FakeSelect(options, {}, true)], ['a', 'c']],
    ['json document', [new FakeInput('hidden', '{"type":"doc","content":[]}', false, { livecellValue: 'json' })], { type: 'doc', content: [] }],
    ['empty json', [new FakeInput('hidden', '', false, { livecellValue: 'json' })], null],
    ['broken json', [new FakeInput('hidden', '{"type":', false, { livecellValue: 'json' })], undefined],
  ]
  for (const [name, controls, expected] of cases) assert.deepEqual(controlGroupValue(controls), expected, name)
})

test('a json carrier takes an object or null and reads back the same value', () => {
  globalThis.HTMLInputElement = FakeInput
  globalThis.HTMLSelectElement = FakeSelect
  const carrier = new FakeInput('hidden', '', false, { livecellValue: 'json' })
  for (const value of [{ type: 'doc', content: [{ type: 'paragraph' }] }, null]) {
    writeFieldValue([carrier], value)
    assert.deepEqual(fieldValue(carrier), value)
  }
  assert.equal(carrier.value, '')
})

test('writeFieldValue selects options of a plain multiple select and round-trips through fieldValue', () => {
  globalThis.HTMLInputElement = FakeInput
  globalThis.HTMLSelectElement = FakeSelect
  const select = new FakeSelect(
    options.map((option) => ({ ...option, selected: false })),
    {},
    true,
  )
  const selected = () => select.options.filter((option) => option.selected).map((option) => option.value)
  writeFieldValue([select], ['a', 'b', 'c'])
  assert.deepEqual(selected(), ['a', 'b', 'c'])
  assert.deepEqual(fieldValue(select), ['a', 'b', 'c'])
  writeFieldValue([select], 'b')
  assert.deepEqual(selected(), ['b'])
  writeFieldValue([select], [])
  assert.deepEqual(selected(), [])
  writeFieldValue([select], null)
  assert.deepEqual(fieldValue(select), [])
})

test('fieldValue reads a plain multiple select as all selected values', () => {
  globalThis.HTMLInputElement = FakeInput
  globalThis.HTMLSelectElement = FakeSelect
  const three = options.map((option) => ({ ...option, selected: true }))
  const none = options.map((option) => ({ ...option, selected: false }))
  assert.deepEqual(fieldValue(new FakeSelect(three, {}, true)), ['a', 'b', 'c'])
  assert.deepEqual(fieldValue(new FakeSelect(none, {}, true)), [])
})
