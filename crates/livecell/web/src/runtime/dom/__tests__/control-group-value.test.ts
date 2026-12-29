import { expect, it, vi } from 'vite-plus/test'
import { fake } from '#tests/fake'
import { controlGroupValue, fieldValue } from '../field-value'
import { writeFieldValue } from '../field-write'

class FakeInput {
  type: string
  value: string
  checked: boolean
  dataset: DOMStringMap

  constructor(type: string, value: string, checked = false, dataset: DOMStringMap = {}) {
    this.type = type
    this.value = value
    this.checked = checked
    this.dataset = dataset
  }
}

class FakeSelect {
  // HTMLSelectElement 带数字索引签名，类实例要声明它才能交给 fake。
  [index: number]: unknown
  options: typeof options
  dataset: DOMStringMap
  multiple: boolean
  value: string

  constructor(choices: typeof options, dataset: DOMStringMap = {}, multiple = false) {
    this.options = choices
    this.dataset = dataset
    this.multiple = multiple
    this.value = choices.find((o) => o.selected)?.value ?? ''
  }
}

const options = [
  { selected: true, value: 'a' },
  { selected: false, value: 'b' },
  { selected: true, value: 'c' },
]

const input = (...args: ConstructorParameters<typeof FakeInput>) => fake<HTMLInputElement>(new FakeInput(...args))

it('controlGroupValue 按声明的形状读取每一类控件', () => {
  vi.stubGlobal('HTMLInputElement', FakeInput)
  vi.stubGlobal('HTMLSelectElement', FakeSelect)
  const cases: [string, Parameters<typeof controlGroupValue>[0], unknown][] = [
    ['text', [input('text', 'hi')], 'hi'],
    ['unchecked checkbox', [input('checkbox', 'on', false)], false],
    ['checked checkbox', [input('checkbox', 'on', true)], true],
    ['radio picks checked', [input('radio', 'x'), input('radio', 'y', true)], 'y'],
    ['radio none checked', [input('radio', 'x')], undefined],
    ['checkbox array', [input('checkbox', 'p', true, { livecellValue: 'array' }), input('checkbox', 'q', false), input('checkbox', 'r', true)], ['p', 'r']],
    ['hidden array', [input('hidden', 'a, b,,c', false, { livecellValue: 'array' })], ['a', 'b', 'c']],
    ['array select', [fake<HTMLSelectElement>(new FakeSelect(options, { livecellValue: 'array' }))], ['a', 'c']],
    ['tags unique', [input('text', 'a,b,a', false, { livecellValue: 'tags', livecellUnique: '' })], ['a', 'b']],
    ['multiple select', [fake<HTMLSelectElement>(new FakeSelect(options, {}, true))], ['a', 'c']],
  ]
  for (const [name, controls, expected] of cases) expect(controlGroupValue(controls), name).toStrictEqual(expected)
})

it('writeFieldValue 选中普通多选下拉的选项，经 fieldValue 读回一致', () => {
  vi.stubGlobal('HTMLInputElement', FakeInput)
  vi.stubGlobal('HTMLSelectElement', FakeSelect)
  const part = new FakeSelect(
    options.map((option) => ({ ...option, selected: false })),
    {},
    true,
  )
  const select = fake<HTMLSelectElement>(part)
  const selected = () => part.options.filter((option) => option.selected).map((option) => option.value)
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
  vi.stubGlobal('HTMLInputElement', FakeInput)
  vi.stubGlobal('HTMLSelectElement', FakeSelect)
  const three = options.map((option) => ({ ...option, selected: true }))
  const none = options.map((option) => ({ ...option, selected: false }))
  expect(fieldValue(fake<HTMLSelectElement>(new FakeSelect(three, {}, true)))).toStrictEqual(['a', 'b', 'c'])
  expect(fieldValue(fake<HTMLSelectElement>(new FakeSelect(none, {}, true)))).toStrictEqual([])
})
