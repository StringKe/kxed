import assert from 'node:assert/strict'
import { test } from 'vite-plus/test'
import { captureFieldFocus, restoreFieldFocus } from '../../src/client/page-restore.ts'

// 换页整根替换后，正在输入的无 key 字段（表格搜索框）要按 model 路径认回焦点与光标。
class FakeElement {
  constructor(model) {
    this.model = model
    this.focused = false
    this.range = null
    this.selectionStart = 2
    this.selectionEnd = 2
    this.type = 'search'
  }
  getAttribute(name) {
    return name === 'data-livecell-model' ? this.model : null
  }
  focus() {
    document.activeElement = this
    this.focused = true
  }
  setSelectionRange(start, end) {
    this.range = [start, end]
  }
}

const body = {}
const root = (...inputs) => ({
  contains: (node) => inputs.includes(node),
  querySelector: (selector) => inputs.find((input) => selector.includes(`[data-livecell-model="${input.model}"]`)) ?? null,
})

globalThis.HTMLElement = FakeElement
globalThis.HTMLInputElement = FakeElement
globalThis.HTMLTextAreaElement = class {}
globalThis.document = { body, activeElement: body }

test('换页后按 model 路径把焦点和光标还给新根里的同名输入', () => {
  const before = new FakeElement('field:$table.users.search')
  document.activeElement = before
  const captured = captureFieldFocus(root(before))
  document.activeElement = body
  const after = new FakeElement('field:$table.users.search')
  restoreFieldFocus(root(after), captured)
  assert.equal(document.activeElement, after)
  assert.deepEqual(after.range, [2, 2])
})

test('number 输入换页后带回未提交的值', () => {
  const before = Object.assign(new FakeElement('field:$table.users.filters.amount_max'), { type: 'number', value: '500', defaultValue: '' })
  document.activeElement = before
  const captured = captureFieldFocus(root(before))
  document.activeElement = body
  const after = Object.assign(new FakeElement(before.model), { type: 'number', value: '', defaultValue: '' })
  restoreFieldFocus(root(after), captured)
  assert.equal(document.activeElement, after)
  assert.equal(after.value, '500')
  assert.equal(after.range, null)
})

// 弹层触发键与弹层里的按钮：按 aria-controls 认回触发键。
const node = (attributes, parentElement = null, visible = true) =>
  Object.assign(new FakeElement(null), {
    id: attributes.id ?? '',
    type: 'button',
    parentElement,
    getAttribute: (name) => attributes[name] ?? null,
    getClientRects: () => (visible ? [{}] : []),
  })
const popupRoot = (...triggers) => ({
  contains: () => true,
  querySelector: (selector) => triggers.find((trigger) => selector === `[aria-haspopup][aria-controls="${trigger.getAttribute('aria-controls')}"]`) ?? null,
})

test('换页后焦点还给弹层触发键，触发键藏在收起的弹层里时交给外层触发键', () => {
  const drawer = node({ id: 'drawer' })
  const trigger = node({ 'aria-haspopup': 'dialog', 'aria-controls': 'calendar' }, drawer)
  const submit = node({}, drawer)
  const opener = node({ 'aria-haspopup': 'dialog', 'aria-controls': 'drawer' })
  for (const [active, inner, expected] of [
    [trigger, true, 'calendar'],
    [trigger, false, 'drawer'],
    [submit, false, 'drawer'],
  ]) {
    document.activeElement = active
    const captured = captureFieldFocus(popupRoot())
    document.activeElement = body
    const next = node({ 'aria-haspopup': 'dialog', 'aria-controls': 'calendar' }, null, inner)
    restoreFieldFocus(popupRoot(next, opener), captured)
    assert.equal(document.activeElement, expected === 'calendar' ? next : opener)
  }
})

test('焦点已落在别处时不抢焦点', () => {
  const before = new FakeElement('field:a')
  document.activeElement = before
  const captured = captureFieldFocus(root(before))
  const other = new FakeElement('field:b')
  document.activeElement = other
  restoreFieldFocus(root(new FakeElement('field:a')), captured)
  assert.equal(document.activeElement, other)
})
