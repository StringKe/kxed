import { expect, it, vi } from 'vite-plus/test'
import { captureFieldFocus, restoreFieldFocus } from '../page-restore'
import { fake } from '#tests/fake'

// 换页整根替换后，正在输入的无 key 字段（表格搜索框）要按 model 路径认回焦点与光标。
class FakeElement {
  model: string | null
  focused = false
  range: number[] | null = null
  selectionStart = 2
  selectionEnd = 2
  type = 'search'
  declare value?: string

  constructor(model: string | null) {
    this.model = model
  }

  getAttribute(name: string) {
    return name === 'data-livecell-model' ? this.model : null
  }

  focus() {
    doc.activeElement = this
    this.focused = true
  }

  setSelectionRange(start: number, end: number) {
    this.range = [start, end]
  }
}

const body = {}
const doc = { body, activeElement: body }
const root = (...inputs: FakeElement[]) =>
  fake<HTMLElement>({
    contains: (node: FakeElement) => inputs.includes(node),
    querySelector: (selector: string) => inputs.find((input) => selector.includes(`[data-livecell-model="${input.model}"]`)) ?? null,
  })

vi.stubGlobal('HTMLElement', FakeElement)
vi.stubGlobal('HTMLInputElement', FakeElement)
vi.stubGlobal('HTMLTextAreaElement', class {})
vi.stubGlobal('document', doc)

it('换页后按 model 路径把焦点和光标还给新根里的同名输入', () => {
  const before = new FakeElement('field:$table.users.search')
  doc.activeElement = before
  const captured = captureFieldFocus(root(before))
  doc.activeElement = body
  const after = new FakeElement('field:$table.users.search')
  restoreFieldFocus(root(after), captured)
  expect(document.activeElement).toBe(after)
  expect(after.range).toStrictEqual([2, 2])
})

it('number 输入换页后带回未提交的值', () => {
  const before = Object.assign(new FakeElement('field:$table.users.filters.amount_max'), { type: 'number', value: '500', defaultValue: '' })
  doc.activeElement = before
  const captured = captureFieldFocus(root(before))
  doc.activeElement = body
  const after = Object.assign(new FakeElement(before.model), { type: 'number', value: '', defaultValue: '' })
  restoreFieldFocus(root(after), captured)
  expect(document.activeElement).toBe(after)
  expect(after.value).toBe('500')
  expect(after.range).toBe(null)
})

// 弹层触发键与弹层里的按钮：按 aria-controls 认回触发键。
const node = (attributes: Record<string, string>, parentElement: object | null = null, visible = true) =>
  Object.assign(new FakeElement(null), {
    id: attributes['id'] ?? '',
    type: 'button',
    parentElement,
    getAttribute: (name: string) => attributes[name] ?? null,
    getClientRects: () => (visible ? [{}] : []),
  })
const popupRoot = (...triggers: ReturnType<typeof node>[]) =>
  fake<HTMLElement>({
    contains: () => true,
    querySelector: (selector: string) => triggers.find((trigger) => selector === `[aria-haspopup][aria-controls="${trigger.getAttribute('aria-controls')}"]`) ?? null,
  })

it('换页后焦点还给弹层触发键，触发键藏在收起的弹层里时交给外层触发键', () => {
  const drawer = node({ id: 'drawer' })
  const trigger = node({ 'aria-haspopup': 'dialog', 'aria-controls': 'calendar' }, drawer)
  const submit = node({}, drawer)
  const opener = node({ 'aria-haspopup': 'dialog', 'aria-controls': 'drawer' })
  for (const [active, inner, expected] of [
    [trigger, true, 'calendar'],
    [trigger, false, 'drawer'],
    [submit, false, 'drawer'],
  ] as const) {
    doc.activeElement = active
    const captured = captureFieldFocus(popupRoot())
    doc.activeElement = body
    const next = node({ 'aria-haspopup': 'dialog', 'aria-controls': 'calendar' }, null, inner)
    restoreFieldFocus(popupRoot(next, opener), captured)
    expect(document.activeElement).toBe(expected === 'calendar' ? next : opener)
  }
})

it('焦点已落在别处时不抢焦点', () => {
  const before = new FakeElement('field:a')
  doc.activeElement = before
  const captured = captureFieldFocus(root(before))
  const other = new FakeElement('field:b')
  doc.activeElement = other
  restoreFieldFocus(root(new FakeElement('field:a')), captured)
  expect(document.activeElement).toBe(other)
})
