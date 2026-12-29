import { expect, it } from 'vite-plus/test'
import { controlGroupValue, fieldValue } from '../field-value'
import { writeFieldValue } from '../field-write'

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

it('controlGroupValue 按声明的形状读取每一类控件', () => {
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
  ]
  for (const [name, controls, expected] of cases) expect(controlGroupValue(controls), name).toStrictEqual(expected)
})

it('writeFieldValue 选中普通多选下拉的选项，经 fieldValue 读回一致', () => {
  globalThis.HTMLInputElement = FakeInput
  globalThis.HTMLSelectElement = FakeSelect
  const select = new FakeSelect(
    options.map((option) => ({ ...option, selected: false })),
    {},
    true,
  )
  const selected = () => select.options.filter((option) => option.selected).map((option) => option.value)
  writeFieldValue([select], ['a', 'b', 'c'])
  expect(selected()).toStrictEqual(['a', 'b', 'c'])
  expect(fieldValue(select)).toStrictEqual(['a', 'b', 'c'])
  writeFieldValue([select], 'b')
  expect(selected()).toStrictEqual(['b'])
  writeFieldValue([select], [])
  expect(selected()).toStrictEqual([])
  writeFieldValue([select], null)
  expect(fieldValue(select)).toStrictEqual([])
})

it('fieldValue 把普通多选下拉读成全部选中值', () => {
  globalThis.HTMLInputElement = FakeInput
  globalThis.HTMLSelectElement = FakeSelect
  const three = options.map((option) => ({ ...option, selected: true }))
  const none = options.map((option) => ({ ...option, selected: false }))
  expect(fieldValue(new FakeSelect(three, {}, true))).toStrictEqual(['a', 'b', 'c'])
  expect(fieldValue(new FakeSelect(none, {}, true))).toStrictEqual([])
})
